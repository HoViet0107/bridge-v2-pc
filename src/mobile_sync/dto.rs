//! Authoritative `snake_case` `MobileSyncStateDto` JSON schema and zero-disk snapshot projection
//! for Stage M1 <-> Stage M2 (`v2-mobile-ios/` SwiftUI `Codable` wire contract).

use crate::adapters::{QuotaSnapshot, QuotaWindow, SessionSummary, SlotConnectionState, SlotOperationState};
use crate::governance::{ApprovalStatus, OwnershipState};
use crate::markdown::MarkdownRenderCache;
use crate::orchestration::{
    BudgetReservationState, ExecutionAttempt, ExecutionMode, OperationKind, OperationState,
    OrchestrationControlState, OrchestratedTask, RuntimeOperation, TaskState,
};
use crate::runtime::bridge_docs::GitignoreBridgeStatus;
use crate::runtime::translator::translation_source_hash;
use crate::runtime::{
    can_fast_accept_verified_task, fast_accept_unpassed_cases_warning,
    format_session_title_with_label, slot_model_badge, AgentSlotRuntimeView, LiveMessage,
    RuntimeSnapshot, SlotId,
};
use crate::storage::{
    clamp_shared_budget_limit, default_shared_budget_limit, AppSettingsRecord, PairedMobileDevice,
    RegisteredProjectRecord, DEFAULT_EVIDENCE_HANDOVER_MAX_BYTES, DEFAULT_MAX_RETAINED_JOURNAL_ROWS,
    DEFAULT_REASSESSMENT_FAILURE_THRESHOLD, DEFAULT_TOAST_DURATION_SECS,
    DEFAULT_TRANSLATOR_IDLE_TIMEOUT_SECS,
};
use chrono::{DateTime, Local, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::UNIX_EPOCH;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileNotificationDto {
    pub tone: String,
    pub title: String,
    pub body: String,
    pub target_page: i32,
    pub target_slot: i32,
    #[serde(default)]
    pub target_task_id: String,
    #[serde(default)]
    pub target_turn_id: String,
    #[serde(default)]
    pub target_plan_uid: String,
    #[serde(default = "default_true_bool")]
    pub allow_sound_and_lockscreen: bool,
}

fn default_true_bool() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileSyncEventDto {
    pub seq_id: u64,
    pub timestamp_ms: i64,
    pub kind: String,
    pub summary: String,
    pub tone: String,
    pub title: String,
    pub body: String,
    pub target_page: i32,
    pub target_slot: i32,
    pub notification: Option<MobileNotificationDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileProjectDto {
    pub project_id: String,
    pub name: String,
    pub workspace_path: String,
    pub is_selected: bool,
    pub status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileQuotasDto {
    pub codex_5h_pct: i32,
    pub codex_wk_pct: i32,
    pub codex_summary: String,
    pub agy_5h_pct: i32,
    pub agy_wk_pct: i32,
    pub agy_summary: String,
    pub refreshing: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobilePlanCardDto {
    pub plan_uid: String,
    pub title: String,
    pub objective: String,
    pub complexity: String,
    pub risk_level: String,
    pub target_paths: Vec<String>,
    pub executor_slot: String,
    pub verifier_slot: String,
    pub steps_summary: Vec<String>,
    pub is_valid: bool,
    pub validation_warning: String,
    pub linked_task_id: String,
    pub is_approving: bool,
    pub raw_plan_markdown: String,
    #[serde(default)]
    pub acceptance_mode: String,
    #[serde(default)]
    pub acceptance_scenario_vi: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MobileChatImageDto {
    pub image_id: String,
    pub file_name: String,
    pub mime_type: String,
    pub download_url: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileMessageDto {
    pub id: u64,
    pub message_uid: String,
    pub translation_key: String,
    pub slot_id: String,
    pub sender_kind: String,
    pub author: String,
    pub model_badge: String,
    pub meta: String,
    pub body: String,
    pub translated_vi: String,
    pub is_translating: bool,
    pub translation_error: String,
    pub status: String,
    pub status_text: String,
    pub streaming: bool,
    pub created_at_ms: i64,
    pub plan_card: Option<MobilePlanCardDto>,
    // Item 2B: Real send timestamp, exact Flowcard turn link, and human-readable long report summary
    #[serde(default)]
    pub sent_time_label: String,
    #[serde(default)]
    pub flowcard_code: String,
    #[serde(default)]
    pub flowcard_step_title: String,
    #[serde(default)]
    pub flowcard_turn_label: String,
    #[serde(default)]
    pub flowcard_executed_at: String,
    #[serde(default)]
    pub flowcard_result_at: String,
    #[serde(default)]
    pub flowcard_task_id: String,
    #[serde(default)]
    pub flowcard_turn_id: String,
    #[serde(default)]
    pub flowcard_status_label: String,
    #[serde(default)]
    pub flowcard_status_tone: String,
    #[serde(default)]
    pub flowcard_missing_note: String,
    #[serde(default)]
    pub is_long_report: bool,
    #[serde(default)]
    pub report_summary_headline: String,
    #[serde(default)]
    pub report_summary_impact: String,
    #[serde(default)]
    pub report_summary_action: String,
    #[serde(default)]
    pub report_verdict_label: String,
    #[serde(default)]
    pub report_verdict_tone: String,
    #[serde(default)]
    pub body_truncated: bool,
    #[serde(default)]
    pub full_body_bytes: usize,
    #[serde(default)]
    pub images: Vec<MobileChatImageDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileSlotDto {
    pub slot_id: String,
    pub slot_number: String,
    pub display_name: String,
    pub provider: String,
    pub connection_state: String,
    pub is_connected: bool,
    pub is_connecting: bool,
    pub is_busy: bool,
    pub is_cancelling: bool,
    pub operation_state: String,
    pub selected_session_id: String,
    pub selected_session_title: String,
    pub model_label: String,
    pub effort_label: String,
    pub role_label: String,
    pub current_assignment: String,
    pub error: String,
    pub pending_approval_count: usize,
    pub needs_unknown_ack: bool,
    pub needs_ownership_reconcile: bool,
    pub history_has_more: bool,
    pub history_loading: bool,
    #[serde(default)]
    pub is_orchestrator: bool,
    #[serde(default)]
    pub is_read_only: bool,
    #[serde(default)]
    pub supports_session_recovery: bool,
    #[serde(default)]
    pub runtime_capabilities_label: String,
    #[serde(default)]
    pub active_recovery_session_id: String,
    #[serde(default)]
    pub active_recovery_workflow_id: String,
    #[serde(default)]
    pub active_recovery_step_id: String,
    pub messages: Vec<MobileMessageDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileSessionSummaryDto {
    pub session_id: String,
    pub provider: String,
    pub title: String,
    pub cwd: String,
    pub status: String,
    pub updated_at: String,
    pub updated_unix: i64,
    pub is_favorite: bool,
    pub bound_slot_id: String,
    pub assigned_slot: String,
    pub is_available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileFavoriteSessionDto {
    pub provider: String,
    pub session_id: String,
    pub title: String,
    pub cwd: String,
    pub last_updated_at: String,
    pub updated_at: String,
    pub starred_at: String,
    pub is_favorite: bool,
    pub assigned_slot: String,
    pub is_available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileDiscoveredSessionsDto {
    pub codex_sessions: Vec<MobileSessionSummaryDto>,
    pub agy_sessions: Vec<MobileSessionSummaryDto>,
    pub favorites: Vec<MobileFavoriteSessionDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileTaskDto {
    pub task_id: String,
    pub project_id: String,
    pub workspace_path: String,
    pub title: String,
    pub objective: String,
    pub state: String,
    pub state_label: String,
    pub state_tone: String,
    pub executor_slot: String,
    pub verifier_slot: String,
    pub target_paths: Vec<String>,
    pub depends_on_tasks: Vec<String>,
    pub technical_accepted: bool,
    pub user_accepted: bool,
    pub reassessment_required: bool,
    pub reassessment_completed: bool,
    pub consecutive_revision_failures: u32,
    pub blocker_reason: String,
    pub completed_steps: usize,
    pub total_steps: usize,
    pub updated_at: String,
    #[serde(default)]
    pub created_at_label: String,
    #[serde(default)]
    pub created_at_full_label: String,
    #[serde(default)]
    pub display_title: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileStepDto {
    pub operation_id: String,
    pub task_id: String,
    pub sequence_order: i32,
    pub kind: String,
    pub kind_label: String,
    pub slot_id: String,
    pub slot_name: String,
    pub state: String,
    pub state_label: String,
    pub state_tone: String,
    pub complexity: String,
    pub model_tier: String,
    pub effort: String,
    pub routing_rationale: String,
    pub objective_summary: String,
    pub target_paths: Vec<String>,
    pub gate_summary: String,
    pub gates_passed: usize,
    pub gates_total: usize,
    pub gate_blocker: String,
    pub has_outcome: bool,
    pub evidence_text: String,
    pub evidence_key: String,
    pub translated_evidence_vi: String,
    pub is_translating: bool,
    pub translation_error: String,
    pub prompt_text: String,
    pub prompt_truncated: bool,
    pub assembly_mode: String,
    pub is_blind_review: bool,
    pub can_retry: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileBannerActionDto {
    pub id: String,
    pub label: String,
    pub busy_label: String,
    pub style: String,
    pub command: String,
    pub payload: serde_json::Value,
    pub confirm_prompt: Option<String>,
    pub navigate_tab: Option<i32>,
    pub enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileBannerDto {
    pub kind: String,
    pub tone: String,
    pub icon: String,
    pub title: String,
    pub body: String,
    pub actions: Vec<MobileBannerActionDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileWorkflowTurnDto {
    pub turn_id: String,
    pub attempt_id: String,
    pub operation_id: String,
    pub task_id: String,
    pub attempt_index: i32,
    pub sequence_order: i32,
    pub kind: String,
    pub action_label: String,
    pub slot_id: String,
    pub slot_name: String,
    pub time_label: String,
    pub started_time_label: String,
    pub ended_time_label: String,
    pub outcome_kind: String,
    pub outcome_label: String,
    pub outcome_tone: String,
    pub headline: String,
    pub summary_line: String,
    pub has_report: bool,
    pub missing_report_note: String,
    pub report_text: String,
    pub evidence_key: String,
    pub translated_report_vi: String,
    pub is_translating: bool,
    pub translation_error: String,
    pub prompt_text: String,
    pub prompt_truncated: bool,
    pub assembly_mode: String,
    pub is_blind_review: bool,
    pub routing_badge: String,
    pub routing_rationale: String,
    pub can_retry: bool,
    #[serde(default)]
    pub report_truncated: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn_analysis: Option<crate::runtime::streamlined_wf::LightAnalysisDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileScopeEvidenceRefDto {
    pub path: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line: Option<u32>,
    #[serde(default)]
    pub display_label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileScopeExpansionDto {
    pub approval_id: String,
    /// `"pending"` | `"approved"` | `"rejected"` | `"consumed"` | `"suggested"`
    pub status: String,
    pub status_label: String,
    /// `"rose"` | `"emerald"` | `"amber"` | `"gray"`
    pub status_tone: String,
    /// `"structured_block"` | `"legacy_report_proposal"` | `"manual_flowcard"` | `"workspace_picker"` | `"codex_permission"`
    pub source: String,
    #[serde(default)]
    pub source_label: String,
    pub proposer_label: String,
    pub detected_step_label: String,
    pub source_op_id: String,
    pub score_badge: String,
    pub summary: String,
    #[serde(default)]
    pub passed_summary: String,
    #[serde(default)]
    pub failure_reason: String,
    pub reason: String,
    pub evidence_excerpt: String,
    #[serde(default)]
    pub evidence_refs: Vec<MobileScopeEvidenceRefDto>,
    #[serde(default)]
    pub candidate_paths: Vec<String>,
    /// `"prefilled"` | `"choose_candidates"` | `"workspace_picker"`
    #[serde(default)]
    pub selection_mode: String,
    pub next_step_note: String,
    pub current_paths: Vec<String>,
    pub proposed_add_paths: Vec<String>,
    pub after_paths: Vec<String>,
    pub saved_paths: Vec<String>,
    pub can_approve_da3: bool,
    pub can_run_repair_step: bool,
    pub repair_dispatched_op_id: String,
    pub updated_at_label: String,
    pub decision_note: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileOriginalStepDto {
    pub step_number: usize,
    pub task_id: String,
    pub title: String,
    pub full_title: String,
    pub objective: String,
    pub status_kind: String,
    pub status_label: String,
    pub status_tone: String,
    pub counts_as_passed: bool,
    pub needs_attention: bool,
    pub needs_reverify: bool,
    #[serde(default)]
    pub needs_reassessment: bool,
    #[serde(default)]
    pub reassessment_budget_label: String,
    pub prior_acceptance_note: String,
    pub issue_headline: String,
    pub issue_detail: String,
    pub impact_summary: String,
    pub action_needed: String,
    pub latest_actor: String,
    pub latest_time_label: String,
    pub latest_turn_id: String,
    pub has_fix_proposal: bool,
    pub fix_proposal_turn_id: String,
    pub fix_proposal_text: String,
    pub target_paths: Vec<String>,
    pub activity_count: usize,
    pub turns: Vec<MobileWorkflowTurnDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope_expansion: Option<MobileScopeExpansionDto>,
    /// `"permission"` | `"verification_failed"` | `"disconnected"` | `""`
    #[serde(default)]
    pub blocker_case: String,
    #[serde(default)]
    pub codex_explanation_vi: String,
    #[serde(default)]
    pub attachments: Vec<crate::runtime::streamlined_wf::StepAttachmentDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forward_replan: Option<crate::runtime::streamlined_wf::ForwardReplanSuggestionDto>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub commit_suggestion: Option<crate::runtime::streamlined_wf::CommitSuggestionDto>,
    #[serde(default)]
    pub can_start_step: bool,
    #[serde(default)]
    pub pending_permission_items: Vec<crate::runtime::streamlined_wf::PermissionItemDto>,
    #[serde(default)]
    pub rejected_permission_summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step_analysis: Option<crate::runtime::streamlined_wf::LightAnalysisDto>,
    #[serde(default)]
    pub plan_adjustment_status: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileWorkflowsDto {
    pub control_state: String,
    pub control_label: String,
    pub control_tone: String,
    pub execution_mode: String,
    pub execution_mode_label: String,
    pub is_paused: bool,
    pub is_running: bool,
    pub is_cancelling: bool,
    pub action_busy: bool,
    pub action_busy_label: String,
    pub can_run_primary: bool,
    pub run_button_label: String,
    pub active_task_id: String,
    pub active_task_title: String,
    pub active_task_state_label: String,
    pub active_task_state_tone: String,
    pub tech_accepted: bool,
    pub user_accepted: bool,
    pub completed_steps: usize,
    pub total_steps: usize,
    pub workflow_group_title: String,
    #[serde(default)]
    pub created_at_label: String,
    #[serde(default)]
    pub created_at_full_label: String,
    pub passed_steps_count: usize,
    pub attention_steps_count: usize,
    pub reverify_steps_count: usize,
    pub pending_steps_count: usize,
    pub attention_step_number: usize,
    pub attention_task_id: String,
    pub attention_callout: String,
    pub original_steps: Vec<MobileOriginalStepDto>,
    pub banner_kind: String,
    pub banner_text: String,
    pub banner: Option<MobileBannerDto>,
    pub codex_connected_for_mediation: bool,
    pub can_accept_existing_targets: bool,
    pub can_fast_accept_verified: bool,
    #[serde(default)]
    pub fast_accept_has_unpassed_cases: bool,
    #[serde(default)]
    pub fast_accept_warning_note: String,
    pub can_vcp_commit: bool,
    pub vcp_commit_summary: String,
    pub tasks: Vec<MobileTaskDto>,
    pub active_task_steps: Vec<MobileStepDto>,
    // V3.1 RC2 pure in-memory projections (`#[serde(default)]` for backwards compatibility)
    #[serde(default)]
    pub v31_business_status_label: String,
    #[serde(default)]
    pub v31_business_status_tone: String,
    #[serde(default)]
    pub v31_code_preservation_label: String,
    #[serde(default)]
    pub v31_plan_version: u32,
    #[serde(default)]
    pub v31_acceptance_count: usize,
    #[serde(default)]
    pub v31_grants: Vec<V31GrantDto>,
    #[serde(default)]
    pub v31_permission_requests: Vec<V31PermissionRequestDto>,
    #[serde(default)]
    pub v31_recovery_sessions: Vec<V31RecoverySessionDto>,
    #[serde(default)]
    pub v31_evidence: Vec<V31EvidenceDto>,
    #[serde(default)]
    pub v31_open_defects: Vec<V31DefectDto>,
    #[serde(default)]
    pub v31_commit_candidate: Option<V31CommitCandidateDto>,
    #[serde(default)]
    pub v31_flowcard_answer: Option<V31FlowcardAnswerDto>,
    #[serde(default)]
    pub v31_flowcard_projection: Option<V31FlowcardProjectionDto>,
    #[serde(default)]
    pub v31_codex_proposals: Vec<V31CodexProposalDto>,
    #[serde(default)]
    pub v31_quality_reports: Vec<V31QualityReportDto>,
    #[serde(default)]
    pub v31_luna_runtime_available: bool,
    #[serde(default)]
    pub v31_workflow_commit_eligible: bool,
    #[serde(default)]
    pub workflow_acceptance: Option<MobileWorkflowAcceptanceDto>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MobileAcceptanceVideoOptionDto {
    pub video_id: String,
    pub label: String,
    pub path_hint: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MobileWorkflowAcceptanceDto {
    pub visible: bool,
    pub root_task_id: String,
    pub last_step_task_id: String,
    pub acceptance_mode: String,
    pub scenario_vi: String,
    pub selected_video_id: String,
    pub video_options: Vec<MobileAcceptanceVideoOptionDto>,
    pub status: String,
    pub active_slot_label: String,
    pub progress_line: String,
    pub report_markdown: String,
    pub verdict_summary_vi: String,
    pub evidence_files_count: usize,
    pub tested_video_label: String,
    pub updated_at_label: String,
    pub user_accepted: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct V31FlowcardProjectionDto {
    pub workflow_id: String,
    pub stage_id: String,
    pub stage_title: String,
    pub step_id: String,
    pub step_title: String,
    pub turn_count: u32,
    pub state_key: String,
    pub state_label: String,
    pub state_tone: String,
    pub primary_action_key: String,
    pub primary_action_label: String,
    pub doing_summary: String,
    pub achieved_summary: String,
    pub missing_summary: String,
    pub problem_summary: String,
    pub impact_summary: String,
    pub codex_proposal_summary: String,
    pub next_user_action: String,
    pub technical_details: String,
    pub workflow_commit_eligible: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct V31ProductOptionDto {
    pub option_id: String,
    pub title: String,
    pub description: String,
    pub impact: String,
    pub recommended: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct V31CodexProposalDto {
    pub proposal_id: String,
    pub workflow_id: String,
    pub stage_id: String,
    pub step_id: String,
    pub category_key: String,
    pub category_label: String,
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
    pub product_options: Vec<V31ProductOptionDto>,
    pub selected_option_id: String,
    pub status: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct V31QualityFindingDto {
    pub finding_id: String,
    pub category_key: String,
    pub category_label: String,
    pub severity: String,
    pub title: String,
    pub evidence: String,
    pub file_path: String,
    pub impact: String,
    pub proposed_fix: String,
    pub confirmed: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct V31QualityReportDto {
    pub report_id: String,
    pub workflow_id: String,
    pub stage_id: String,
    pub step_id: String,
    pub scope_key: String,
    pub scope_label: String,
    pub scope_target: String,
    pub category_labels: Vec<String>,
    pub verdict_key: String,
    pub verdict_label: String,
    pub verdict_tone: String,
    pub summary: String,
    pub findings: Vec<V31QualityFindingDto>,
    pub needs_reverify: bool,
    pub proposed_plan_summary: String,
    pub source_digests_count: usize,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct V31GrantDto {
    pub grant_id: String,
    pub workflow_id: String,
    pub step_id: String,
    pub grantee_agent: String,
    pub grant_kind: String,
    pub allowed_operations: Vec<String>,
    pub file_scope: Vec<String>,
    pub command_spec: String,
    pub expires_at_ms: i64,
    pub status: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct V31PermissionRequestDto {
    pub request_id: String,
    pub workflow_id: String,
    pub stage_id: String,
    pub step_id: String,
    pub orchestrator_slot_id: String,
    pub orchestrator_agent: String,
    pub required_op: String,
    pub file_scope: Vec<String>,
    pub command_spec: String,
    pub gui_required: bool,
    pub ttl_minutes: i64,
    pub reason: String,
    pub status: String,
    pub grant_id: String,
    pub created_at_ms: i64,
    pub decided_at_ms: Option<i64>,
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
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct V31RecoverySessionDto {
    pub recovery_session_id: String,
    pub workflow_id: String,
    pub step_id: String,
    #[serde(default)]
    pub slot_id: String,
    pub orchestrator_agent: String,
    pub required_op: String,
    pub reason: String,
    pub grant_id: String,
    #[serde(default)]
    pub native_session_id: String,
    #[serde(default)]
    pub progress_summary: String,
    #[serde(default)]
    pub artifact_paths: Vec<String>,
    pub status: String,
    pub returned_summary: String,
    pub returned_evidence_id: String,
    pub started_at_ms: i64,
    pub finished_at_ms: Option<i64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct V31EvidenceDto {
    pub evidence_id: String,
    pub workflow_id: String,
    pub step_id: String,
    pub agent: String,
    pub plan_version: u32,
    pub kind: String,
    pub title: String,
    pub source_digests_count: usize,
    pub content_ref: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct V31DefectDto {
    pub workflow_id: String,
    pub step_id: String,
    pub defect_code: String,
    pub path: String,
    pub detected_at_sha: String,
    pub message: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct V31DiffHunkDto {
    pub hunk_id: String,
    pub path: String,
    pub owner_workflow_id: String,
    pub owned_by_task: bool,
    pub selected: bool,
    pub overlapping: bool,
    pub preview: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct V31CommitCandidateDto {
    pub candidate_id: String,
    pub workflow_id: String,
    pub plan_version: u32,
    pub acceptance_id: String,
    pub base_head_sha: String,
    pub commit_message: String,
    pub model_id: String,
    pub effort: String,
    pub candidate_digest: String,
    pub status: String,
    pub last_commit_hash: String,
    pub user_staged_paths: Vec<String>,
    pub hunks: Vec<V31DiffHunkDto>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct V31FlowcardAnswerDto {
    pub workflow_id: String,
    pub step_id: String,
    pub kind: String,
    pub verdict: String,
    pub text: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileGovRuleDto {
    pub rule_id: String,
    pub version: String,
    pub layer: String,
    pub tier: String,
    pub effect: String,
    pub source_decisions: String,
    pub summary: String,
    pub active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileGovApprovalDto {
    pub approval_id: String,
    pub action_kind: String,
    pub target_slot_id: String,
    pub slot_id: String,
    pub slot_name: String,
    pub project_id: String,
    pub workspace_path: String,
    pub task_id: String,
    pub scope: String,
    pub status: String,
    pub status_label: String,
    pub granted_by: String,
    pub requested_reason: String,
    pub rationale: String,
    pub decision_note: String,
    pub conditions_summary: String,
    pub can_decide: bool,
    pub can_revoke: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileGovOwnershipDto {
    pub ownership_id: String,
    pub workspace_path: String,
    pub path_scope: Vec<String>,
    pub holder_slot: String,
    pub mode: String,
    pub state: String,
    pub task_id: String,
    pub needs_reconcile: bool,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileGovernanceDto {
    pub rules: Vec<MobileGovRuleDto>,
    pub approvals: Vec<MobileGovApprovalDto>,
    pub ownerships: Vec<MobileGovOwnershipDto>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileBudgetDto {
    pub key: String,
    pub label: String,
    pub used: i32,
    pub limit: i32,
    pub default_limit: i32,
    pub can_reset_used: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileArtifactDto {
    pub artifact_id: String,
    pub project_id: String,
    pub task_id: String,
    pub operation_id: String,
    pub category: String,
    pub artifact_type: String,
    pub title: String,
    pub producer_slot: String,
    pub validity_status: String,
    pub location_ref: String,
    pub summary_md: String,
    pub translation_key: String,
    pub translated_vi: String,
    pub is_translating: bool,
    pub translation_error: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobilePairedDeviceSummaryDto {
    pub device_id: String,
    pub device_name: String,
    pub paired_at: String,
    pub last_seen_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileSettingsDto {
    pub language: String,
    pub startup_behavior: String,
    pub last_active_page: i32,
    pub auto_save_layout: bool,
    pub inspector_collapsed: bool,
    pub notifications_enabled: bool,
    pub sound_notifications_enabled: bool,
    pub default_workspace_path: String,
    pub keep_logs_days: String,
    pub workflow_layout_style: String,
    pub auto_sequence_highlight: bool,
    pub notify_on_handoff: bool,
    pub confirm_external_commands: bool,
    pub confirm_dependency_changes: bool,
    pub vcp_local_commit_enabled: bool,
    pub diagnostics_level: String,
    pub bridge_docs_enabled: bool,
    pub bridge_docs_folder: String,
    pub bridge_docs_auto_gitignore: bool,
    pub evidence_handover_max_bytes: usize,
    pub reassessment_failure_threshold: u32,
    pub translator_idle_timeout_secs: u64,
    pub toast_duration_secs: u64,
    pub max_retained_journal_rows: usize,
    pub mobile_sync_enabled: bool,
    pub mobile_sync_port: u16,
    pub mobile_ntfy_enabled: bool,
    pub mobile_ntfy_server: String,
    pub mobile_ntfy_topic: String,
    pub gitignore_status_label: String,
    pub gitignore_status_tone: String,
    pub exported_plans_count: usize,
    pub state_db_path: String,
    pub warning_text: String,
    pub tailscale_ip: String,
    pub mobile_paired_count: usize,
    pub paired_devices: Vec<MobilePairedDeviceSummaryDto>,
    pub codex_cli_status: String,
    pub codex_cli_version: String,
    pub agy_cli_status: String,
    pub agy_cli_version: String,
    #[serde(default = "default_coordinator_agent")]
    pub coordinator_agent: String,
    #[serde(default)]
    pub codex_quota_exhausted: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MobileSyncStateDto {
    pub server_boot_id: String,
    pub seq_id: u64,
    pub server_time_ms: i64,
    pub pc_name: String,
    pub language: String,
    pub active_project_id: String,
    pub active_project_name: String,
    pub active_workspace_path: String,
    pub projects: Vec<MobileProjectDto>,
    pub quotas: MobileQuotasDto,
    pub group_messages: Vec<MobileMessageDto>,
    pub slots: Vec<MobileSlotDto>,
    pub discovered_sessions: MobileDiscoveredSessionsDto,
    pub workflows: MobileWorkflowsDto,
    pub governance: MobileGovernanceDto,
    pub budgets: Vec<MobileBudgetDto>,
    pub artifacts: Vec<MobileArtifactDto>,
    pub settings: MobileSettingsDto,
    // V3.1 backwards-compatible metadata & policy flags (`#[serde(default)]`)
    #[serde(default = "default_v31_chat_mode")]
    pub default_chat_mode: String,
    #[serde(default = "default_v31_max_no_progress")]
    pub max_no_progress_attempts: u32,
    #[serde(default = "default_v31_luna_model")]
    pub luna_model_id: String,
    #[serde(default = "default_v31_luna_effort")]
    pub luna_effort: String,
    #[serde(default)]
    pub allow_subagent_direct_call: bool,
    #[serde(default)]
    pub domain_revisions: std::collections::BTreeMap<String, u64>,
    #[serde(default)]
    pub v31_mode_suggestion: String,
    #[serde(default = "default_v31_survey_target")]
    pub v31_survey_target: String,
    #[serde(default)]
    pub group_history_has_more: bool,
    // V4.0 additive fields (backward-compatible with older iOS Codable decoders!)
    #[serde(default)]
    pub v4_capabilities: crate::orchestration::v4_department::HostCapabilityCatalog,
    #[serde(default)]
    pub v4_agent_messages: Vec<crate::orchestration::v4_department::AgentMessageEnvelope>,
    #[serde(default)]
    pub v4_delegations: Vec<crate::orchestration::v4_department::TaskDelegationRecord>,
}

fn default_v31_survey_target() -> String {
    "auto".to_string()
}

fn default_coordinator_agent() -> String {
    "codex".to_string()
}
fn default_v31_chat_mode() -> String {
    "exchange".to_string()
}
fn default_v31_max_no_progress() -> u32 {
    crate::orchestration::v31_hardening::MAX_NO_PROGRESS_ATTEMPTS
}
fn default_v31_luna_model() -> String {
    crate::orchestration::v31_hardening::LUNA_MODEL_ID.to_string()
}
fn default_v31_luna_effort() -> String {
    crate::orchestration::v31_hardening::LUNA_EFFORT.to_string()
}

const INLINE_PROMPT_PREVIEW_MAX_BYTES: usize = 512;
const INLINE_OLDER_PROMPT_PREVIEW_MAX_BYTES: usize = 160;
const MAX_MOBILE_PROJECT_TASKS: usize = 40;
const MAX_MOBILE_FAVORITES: usize = 50;
const MAX_MOBILE_SLOT_MESSAGES: usize = 16;
const MAX_MOBILE_GROUP_MESSAGES: usize = 36;
const MAX_MOBILE_HISTORY_WINDOW_BONUS: usize = 200;
const INLINE_RECENT_CHAT_MSG_MAX_BYTES: usize = 20_480;
const INLINE_RECENT_SECONDARY_SLOT_MSG_MAX_BYTES: usize = 3_072;
const INLINE_OLDER_CHAT_MSG_MAX_BYTES: usize = 768;
const INLINE_STEP_EVIDENCE_MAX_BYTES: usize = 8_192;
const INLINE_OLDER_STEP_EVIDENCE_MAX_BYTES: usize = 1_024;
const INLINE_ARTIFACT_LIST_SUMMARY_MAX_BYTES: usize = 800;
const MAX_MOBILE_ARTIFACTS_LIST: usize = 40;

static MOBILE_HISTORY_WINDOW_BONUS: std::sync::atomic::AtomicUsize =
    std::sync::atomic::AtomicUsize::new(0);

pub fn mobile_history_window_bonus() -> usize {
    MOBILE_HISTORY_WINDOW_BONUS.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn bump_mobile_history_window_bonus(delta: usize) -> usize {
    let mut cur = mobile_history_window_bonus();
    loop {
        let next = cur.saturating_add(delta).min(MAX_MOBILE_HISTORY_WINDOW_BONUS);
        match MOBILE_HISTORY_WINDOW_BONUS.compare_exchange_weak(
            cur,
            next,
            std::sync::atomic::Ordering::Relaxed,
            std::sync::atomic::Ordering::Relaxed,
        ) {
            Ok(_) => return next,
            Err(observed) => cur = observed,
        }
    }
}

pub fn reset_mobile_history_window_bonus() {
    MOBILE_HISTORY_WINDOW_BONUS.store(0, std::sync::atomic::Ordering::Relaxed);
}

pub fn is_internal_da2_audit_message(uid: &str, meta: &str, body: &str) -> bool {
    uid.starts_with("da2-audit:")
        || meta.starts_with("DA2 Permission Audit")
        || body.trim_start().starts_with("**[DA2 Permission Review")
}

/// Returns `true` for internal Bridge machine prompts that must never appear as human bubbles in `Kênh Chung`.
pub fn is_internal_bridge_machine_prompt(uid: &str, meta: &str, body: &str) -> bool {
    if is_internal_da2_audit_message(uid, meta, body) {
        return true;
    }
    let trimmed = body.trim_start();
    const MACHINE_PREFIXES: &[&str] = &[
        "[Bridge Governance v",
        "[Bridge V2 ·",
        "[ Bridge V2",
        "[KIỂM THỬ NGHIỆM THU",
        "[PHÂN TÍCH LƯỢT",
        "[PHÂN TÍCH BƯỚC",
        "[ĐIỀU CHỈNH KẾ HOẠCH QUY TRÌNH",
        "**[DA2 Permission Review",
    ];
    MACHINE_PREFIXES.iter().any(|p| trimmed.starts_with(p))
}

/// Strips wire-only context / handover / mode / image-path headers when native session replay
/// surfaces them inside a `"you"` message.
pub fn clean_visible_user_message_body(body: &str) -> String {
    let mut cur = body.trim_start();
    loop {
        let before = cur;
        if cur.starts_with("[VAI TRÒ: CARBON COORDINATOR — CHỈ ĐỌC]") {
            if let Some(pos) = cur.find("\n\n") {
                cur = cur[pos + 2..].trim_start();
            }
        }
        if cur.starts_with("[BÀN GIAO NGỮ CẢNH ĐIỀU PHỐI") {
            if let Some(pos) = cur.find("[KẾT THÚC BÀN GIAO]") {
                cur = cur[pos + "[KẾT THÚC BÀN GIAO]".len()..].trim_start();
            }
        }
        if cur.starts_with("[SỔ NGỮ CẢNH CHUNG DỰ ÁN")
            || cur.starts_with("[NGỮ CẢNH KHẢO SÁT")
            || cur.starts_with("[SHARED PROJECT CONTEXT")
        {
            if let Some(pos) = cur.find("[KẾT THÚC NGỮ CẢNH KẾ THỪA]") {
                cur = cur[pos + "[KẾT THÚC NGỮ CẢNH KẾ THỪA]".len()..].trim_start();
            } else if let Some(pos) = cur.find("[END INHERITED CONTEXT]") {
                cur = cur[pos + "[END INHERITED CONTEXT]".len()..].trim_start();
            }
        }
        if cur.starts_with("[ĐÍNH KÈM ẢNH TỪ NGƯỜI DÙNG") {
            if let Some(pos) = cur.find("[KẾT THÚC ĐÍNH KÈM ẢNH]") {
                cur = cur[pos + "[KẾT THÚC ĐÍNH KÈM ẢNH]".len()..].trim_start();
            }
        }
        if cur.starts_with("[CHẾ ĐỘ: ") {
            let search_cap = cur.len().min(420);
            let mut end = search_cap;
            while end > 0 && !cur.is_char_boundary(end) {
                end -= 1;
            }
            if let Some(pos) = cur[..end].find("]\n\n") {
                cur = cur[pos + 3..].trim_start();
            }
        }
        if cur == before {
            break;
        }
    }
    let cleaned = cur.trim();
    if cleaned.is_empty() {
        body.trim().to_string()
    } else {
        cleaned.to_string()
    }
}

pub fn format_task_created_short_label(rfc3339: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(rfc3339.trim())
        .map(|dt| dt.with_timezone(&Local).format("%d/%m %H:%M").to_string())
        .unwrap_or_default()
}

pub fn format_task_created_full_label(rfc3339: &str) -> String {
    chrono::DateTime::parse_from_rfc3339(rfc3339.trim())
        .map(|dt| dt.with_timezone(&Local).format("%d/%m/%Y %H:%M").to_string())
        .unwrap_or_default()
}

fn truncate_utf8_preview(s: &str, max_bytes: usize) -> (String, bool) {
    if s.len() <= max_bytes {
        return (s.to_string(), false);
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    // Snap back to the last newline within the final 25% of the slice so Markdown tables & lines stay intact.
    let floor = (end * 3) / 4;
    if let Some(nl_pos) = s[..end].rfind('\n') {
        if nl_pos >= floor {
            end = nl_pos;
        }
    }
    let mut preview = s[..end].to_string();
    // Close any unclosed fenced code block so collapsed Markdown previews never swallow subsequent UI text.
    let fence_count = preview
        .lines()
        .filter(|line| line.trim_start().starts_with("```"))
        .count();
    if fence_count % 2 == 1 {
        preview.push_str("\n```");
    }
    (preview, true)
}

fn is_vi_cfg(cfg: &AppSettingsRecord) -> bool {
    !cfg.language.trim().eq_ignore_ascii_case("en")
}

fn format_quota_line(q_opt: Option<&QuotaSnapshot>, vi: bool) -> String {
    let Some(q) = q_opt else {
        return String::new();
    };
    let fmt_w = |lbl_vi: &str, lbl_en: &str, w_opt: Option<&QuotaWindow>| -> String {
        match w_opt {
            Some(w) => {
                let pct = w.remaining_percent.clamp(0, 100);
                let rst = w
                    .resets_at_unix
                    .filter(|&t| t > 0)
                    .and_then(|ts| Local.timestamp_opt(ts, 0).single())
                    .map(|dt| {
                        if dt.date_naive() == Local::now().date_naive() {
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
                    })
                    .unwrap_or_default();
                if vi {
                    format!("{}: còn {}%{}", lbl_vi, pct, rst)
                } else {
                    format!("{}: {}% left{}", lbl_en, pct, rst)
                }
            }
            None => format!("{}: —", if vi { lbl_vi } else { lbl_en }),
        }
    };
    format!(
        "{} | {}",
        fmt_w("5 giờ", "5h", q.primary.as_ref()),
        fmt_w("Tuần", "Weekly", q.secondary.as_ref())
    )
}

fn execution_mode_wire_key(mode: ExecutionMode) -> &'static str {
    match mode {
        ExecutionMode::ReviewOnly => "read_only",
        ExecutionMode::ManualTaskExecution => "manual",
        ExecutionMode::SelectedTaskExecution => "selected_task",
        ExecutionMode::BoundedAutonomousExecution => "bounded_auto",
    }
}

fn execution_mode_human_label(mode: ExecutionMode, vi: bool) -> &'static str {
    match (mode, vi) {
        (ExecutionMode::ReviewOnly, true) => "Chỉ xem xét (Không sửa mã)",
        (ExecutionMode::ReviewOnly, false) => "Review Only",
        (ExecutionMode::ManualTaskExecution, true) => "Thủ công từng bước",
        (ExecutionMode::ManualTaskExecution, false) => "Manual Step-by-Step",
        (ExecutionMode::SelectedTaskExecution, true) => "Tự động theo Tác vụ đã chọn",
        (ExecutionMode::SelectedTaskExecution, false) => "Selected Task Auto",
        (ExecutionMode::BoundedAutonomousExecution, true) => "Tự động có giới hạn (Chuỗi DAG)",
        (ExecutionMode::BoundedAutonomousExecution, false) => "Bounded Autonomous",
    }
}

fn localized_task_state(st: TaskState, vi: bool) -> &'static str {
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

fn localized_op_state(st: OperationState, vi: bool) -> &'static str {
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

fn localized_op_kind(kind: OperationKind, vi: bool) -> &'static str {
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

// ============================================================================
// Shared Workflow Original-Step & Turn Projection (`1:1` Windows PC <-> iPhone)
// ============================================================================

#[derive(Debug, Clone)]
pub struct SharedWorkflowGroupProjection {
    pub workflow_group_title: String,
    pub completed_steps: usize,
    pub total_steps: usize,
    pub passed_steps_count: usize,
    pub attention_steps_count: usize,
    pub reverify_steps_count: usize,
    pub pending_steps_count: usize,
    pub attention_step_number: usize,
    pub attention_task_id: String,
    pub attention_callout: String,
    pub steps: Vec<MobileOriginalStepDto>,
}

/// Computes the truthful workflow-group header badge across all steps in `group`
/// so a single accepted step (e.g. Step 2 in a 2/4 workflow) never marks the entire
/// workflow `"Đã nghiệm thu"` while Steps 3-4 are still pending.
pub fn compute_workflow_group_header_status(
    group: &SharedWorkflowGroupProjection,
    is_running: bool,
    is_paused: bool,
    is_cancelling: bool,
    all_steps_user_accepted: bool,
    vi: bool,
) -> (String, String, bool) {
    if group.total_steps == 0 {
        return (
            if vi { "Sẵn sàng" } else { "Ready" }.to_string(),
            "gray".to_string(),
            false,
        );
    }
    if is_cancelling {
        return (
            if vi { "Đang hủy" } else { "Cancelling" }.to_string(),
            "red".to_string(),
            false,
        );
    }
    if is_running {
        return (
            if vi { "Đang chạy" } else { "Running" }.to_string(),
            "blue".to_string(),
            false,
        );
    }
    if is_paused {
        return (
            if vi { "Tạm dừng" } else { "Paused" }.to_string(),
            "amber".to_string(),
            false,
        );
    }
    if group.attention_steps_count > 0 {
        return (
            if vi { "Cần bạn xử lý" } else { "Action Required" }.to_string(),
            "amber".to_string(),
            false,
        );
    }
    if group.reverify_steps_count > 0 {
        return (
            if vi { "Cần kiểm tra lại" } else { "Needs Reverify" }.to_string(),
            "amber".to_string(),
            false,
        );
    }
    if group.completed_steps >= group.total_steps {
        if all_steps_user_accepted {
            return (
                if vi { "Đã nghiệm thu" } else { "Accepted" }.to_string(),
                "green".to_string(),
                true,
            );
        }
        return (
            if vi { "Đạt kiểm tra" } else { "Verified" }.to_string(),
            "green".to_string(),
            false,
        );
    }
    let next_k = group
        .steps
        .iter()
        .find(|s| !s.counts_as_passed)
        .map(|s| s.step_number)
        .unwrap_or(group.completed_steps + 1);
    (
        if vi {
            format!("Chờ chạy Bước {}", next_k)
        } else {
            format!("Ready for Step {}", next_k)
        },
        "blue".to_string(),
        false,
    )
}

fn format_rfc3339_hhmm(raw: &str, vi: bool) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return if vi {
            "Không rõ giờ".to_string()
        } else {
            "Unknown time".to_string()
        };
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(trimmed) {
        return dt.with_timezone(&Local).format("%H:%M").to_string();
    }
    if trimmed.len() >= 16 && trimmed.as_bytes().get(10) == Some(&b'T') {
        let slice = &trimmed[11..16];
        if slice.chars().all(|c| c.is_ascii_digit() || c == ':') {
            return slice.to_string();
        }
    }
    if vi {
        "Không rõ giờ".to_string()
    } else {
        "Unknown time".to_string()
    }
}

fn strip_bracket_step_prefix(title: &str) -> (Option<(usize, usize)>, &str) {
    let t = title.trim();
    if let Some(rest) = t.strip_prefix('[') {
        if let Some((inside, after)) = rest.split_once(']') {
            if let Some((a, b)) = inside.split_once('/') {
                if let (Ok(idx), Ok(tot)) = (a.trim().parse::<usize>(), b.trim().parse::<usize>()) {
                    if idx >= 1 && tot >= idx {
                        return (Some((idx, tot)), after.trim());
                    }
                }
            }
        }
    }
    (None, t)
}

fn extract_task_group_prefix(clean_title: &str) -> Option<String> {
    let head = clean_title
        .split(['—', '–'])
        .next()
        .unwrap_or(clean_title)
        .trim();
    let parts: Vec<&str> = head.split('-').collect();
    if parts.len() >= 3 && parts.last().is_some_and(|last| last.len() <= 2) {
        Some(parts[..parts.len() - 1].join("-"))
    } else {
        None
    }
}

fn humanize_original_step_title(raw_title: &str) -> String {
    let (_, without_bracket) = strip_bracket_step_prefix(raw_title);
    if let Some((_, rhs)) = without_bracket.split_once(" — ") {
        let clean = rhs.trim();
        if !clean.is_empty() {
            return clean.to_string();
        }
    }
    if let Some((_, rhs)) = without_bracket.split_once(" – ") {
        let clean = rhs.trim();
        if !clean.is_empty() {
            return clean.to_string();
        }
    }
    without_bracket.to_string()
}

/// Resolves the connected original-step chain belonging strictly to the plan/group of `active_task`
/// (unless `view_all_project_steps` is explicitly true).
/// Two separate groups (e.g. a 3-step OCR group and a 4-step Export group) are NEVER merged into 7
/// unless `view_all_project_steps` is explicitly requested!
pub fn collect_viewed_plan_tasks<'a>(
    project_tasks: &[&'a OrchestratedTask],
    active_task: &'a OrchestratedTask,
    view_all_project_steps: bool,
) -> Vec<&'a OrchestratedTask> {
    // Normalize `project_tasks` into chronological order WITHOUT inverting intra-second rowid order!
    // SQLite `ORDER BY created_at DESC` returns distinct `created_at` buckets newest-first, while rows
    // sharing the EXACT same `created_at` stay in insertion (`rowid ASC`) order (`[LP1-1, LP1-2, LP2-1, LP2-2]`).
    // Grouping into consecutive same-`created_at` runs first and reversing ONLY the order of runs when
    // `runs` are newest-first (and reversing inside a run ONLY if that run itself starts with descending `[k/N]`)
    // preserves contiguous legacy `[1/N]..[N/N]` plan boundaries even when newer/older tasks exist in the project!
    let mut ts_runs: Vec<Vec<&'a OrchestratedTask>> = Vec::new();
    for &t in project_tasks {
        if t.task_id != active_task.task_id && t.blocker_reason.starts_with("[SUPERSEDED_REPLAN]") {
            continue;
        }
        if let Some(last_run) = ts_runs.last_mut() {
            if last_run[0].created_at == t.created_at {
                last_run.push(t);
                continue;
            }
        }
        ts_runs.push(vec![t]);
    }
    let runs_are_desc = ts_runs
        .windows(2)
        .any(|w| w[0][0].created_at > w[1][0].created_at);
    if runs_are_desc {
        ts_runs.reverse();
    }
    for run in &mut ts_runs {
        if run.len() >= 2 {
            let first_k = strip_bracket_step_prefix(&run[0].title).0.map(|p| p.0);
            let second_k = strip_bracket_step_prefix(&run[1].title).0.map(|p| p.0);
            if let (Some(k0), Some(k1)) = (first_k, second_k) {
                if k0 > k1 {
                    run.reverse();
                }
            }
        }
    }
    let base_ordered: Vec<&'a OrchestratedTask> = ts_runs.into_iter().flatten().collect();

    // 1. Connected dependency component via explicit `depends_on` edges within `project_tasks`
    let id_set: HashSet<&str> = base_ordered.iter().map(|t| t.task_id.as_str()).collect();
    let mut component: HashSet<&str> = HashSet::new();
    let mut stack: Vec<&str> = vec![active_task.task_id.as_str()];
    while let Some(cur) = stack.pop() {
        if !component.insert(cur) {
            continue;
        }
        for t in &base_ordered {
            if t.task_id == cur {
                for dep in &t.depends_on {
                    if id_set.contains(dep.as_str()) && !component.contains(dep.as_str()) {
                        stack.push(dep.as_str());
                    }
                }
            } else if t.depends_on.iter().any(|d| d == cur) && !component.contains(t.task_id.as_str()) {
                stack.push(t.task_id.as_str());
            }
        }
    }

    let sort_within_group = |mut tasks: Vec<&'a OrchestratedTask>| -> Vec<&'a OrchestratedTask> {
        tasks.sort_by(|a, b| {
            let ia = strip_bracket_step_prefix(&a.title).0.map(|p| p.0).unwrap_or(0);
            let ib = strip_bracket_step_prefix(&b.title).0.map(|p| p.0).unwrap_or(0);
            if ia > 0 && ib > 0 && ia != ib {
                ia.cmp(&ib)
            } else {
                a.created_at
                    .cmp(&b.created_at)
                    .then_with(|| ia.cmp(&ib))
                    .then_with(|| a.task_id.cmp(&b.task_id))
            }
        });
        tasks
    };

    if view_all_project_steps {
        let mut chronological = base_ordered;
        chronological.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        return chronological;
    }

    if component.len() > 1 {
        // If this is a multi-root `[1/N]..[N/N]` workflow (e.g. an independent root `[4/4]` with
        // empty `depends_on` in the exact same `created_at` second), union the contiguous `[1/N]..[N/N]`
        // slice so all steps stay grouped together on the canvas and for independent DAG progression.
        if let (Some((act_k, total_n)), _) = strip_bracket_step_prefix(&active_task.title) {
            if total_n > 1 && act_k >= 1 && act_k <= total_n && component.len() < total_n {
                if let Some(act_pos) = base_ordered
                    .iter()
                    .position(|t| t.task_id == active_task.task_id)
                {
                    if let Some(start_idx) = act_pos.checked_sub(act_k - 1) {
                        if start_idx + total_n <= base_ordered.len() {
                            let slice = &base_ordered[start_idx..start_idx + total_n];
                            let act_sec = active_task.created_at.get(..19).unwrap_or("");
                            let act_dt =
                                chrono::DateTime::parse_from_rfc3339(&active_task.created_at).ok();
                            let slice_ids: HashSet<&str> =
                                slice.iter().map(|t| t.task_id.as_str()).collect();
                            let valid_slice = slice.iter().enumerate().all(|(offset, t)| {
                                let (brk, _) = strip_bracket_step_prefix(&t.title);
                                let same_batch_time = match (
                                    act_dt,
                                    chrono::DateTime::parse_from_rfc3339(&t.created_at).ok(),
                                ) {
                                    (Some(a), Some(b)) => (a - b).num_seconds().abs() <= 5,
                                    _ => {
                                        !act_sec.is_empty()
                                            && t.created_at.get(..19).unwrap_or("") == act_sec
                                    }
                                };
                                brk == Some((offset + 1, total_n))
                                    && same_batch_time
                                    && t.depends_on
                                        .iter()
                                        .all(|d| slice_ids.contains(d.as_str()))
                            });
                            if valid_slice {
                                for t in slice {
                                    component.insert(t.task_id.as_str());
                                }
                            }
                        }
                    }
                }
            }
        }
        let comp_vec: Vec<&'a OrchestratedTask> = base_ordered
            .into_iter()
            .filter(|t| component.contains(t.task_id.as_str()))
            .collect();
        return sort_within_group(comp_vec);
    }

    // 2. Fallback for legacy multi-step plans without `depends_on`:
    //    - If an explicit group code prefix exists (e.g. `GPU-OE-03` from `GPU-OE-03-A`), match exact `total_n` + `prefix`.
    //    - If NO group prefix exists (two separate legacy plans could even have identical step titles and identical `created_at` seconds!),
    //      ONLY group a contiguous `[1/N]..[N/N]` block in `base_ordered` (preserving plan creation order without interleaving steps across plans!)
    //      that explicitly contains `active_task` — NEVER merge two `[1/N]..[N/N]` plans!
    if let (Some((act_k, total_n)), clean_act) = strip_bracket_step_prefix(&active_task.title) {
        if total_n > 1 && act_k >= 1 && act_k <= total_n {
            if let Some(act_prefix) = extract_task_group_prefix(clean_act) {
                let matched: Vec<&'a OrchestratedTask> = base_ordered
                    .iter()
                    .copied()
                    .filter(|t| {
                        let (brk, clean_t) = strip_bracket_step_prefix(&t.title);
                        brk.is_some_and(|(_, tot)| tot == total_n)
                            && extract_task_group_prefix(clean_t)
                                .is_some_and(|pb| act_prefix.eq_ignore_ascii_case(&pb))
                    })
                    .collect();
                if matched.len() > 1 && matched.len() <= total_n {
                    return sort_within_group(matched);
                }
            } else if let Some(act_pos) = base_ordered
                .iter()
                .position(|t| t.task_id == active_task.task_id)
            {
                let expected_start = act_pos.checked_sub(act_k - 1);
                if let Some(start_idx) = expected_start {
                    if start_idx + total_n <= base_ordered.len() {
                        let slice = &base_ordered[start_idx..start_idx + total_n];
                        let act_sec = active_task.created_at.get(..19).unwrap_or("");
                        let valid_contiguous_batch = slice.iter().enumerate().all(|(offset, t)| {
                            let (brk, clean_t) = strip_bracket_step_prefix(&t.title);
                            brk == Some((offset + 1, total_n))
                                && t.depends_on.is_empty()
                                && extract_task_group_prefix(clean_t).is_none()
                                && !act_sec.is_empty()
                                && t.created_at.get(..19).unwrap_or("") == act_sec
                        });
                        if valid_contiguous_batch {
                            return slice.to_vec();
                        }
                    }
                }
            }
        }
    }

    vec![active_task]
}

fn normalize_rel_workspace_key(workspace_path: &str, raw_path: &str) -> String {
    let ws = workspace_path.trim().replace('\\', "/");
    let ws_trim = ws.trim_end_matches('/');
    let p = raw_path.trim().replace('\\', "/");
    let stripped = if !ws_trim.is_empty() && p.to_ascii_lowercase().starts_with(&ws_trim.to_ascii_lowercase()) {
        &p[ws_trim.len()..]
    } else {
        p.as_str()
    };
    stripped.trim_start_matches('/').to_ascii_lowercase()
}

/// Memoized pure in-memory timeline of observed file SHA-256 digests (`0` disk I/O).
fn build_observed_file_digest_timeline_cached(
    tasks: &[OrchestratedTask],
    operations: &[RuntimeOperation],
) -> Arc<HashMap<(String, String), Vec<(String, String)>>> {
    use std::hash::{Hash, Hasher};
    static CACHE: OnceLock<Mutex<HashMap<u64, Arc<HashMap<(String, String), Vec<(String, String)>>>>>> =
        OnceLock::new();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    tasks.len().hash(&mut h);
    for t in tasks {
        t.task_id.hash(&mut h);
        t.workspace_path.hash(&mut h);
        t.verified_digest_json.hash(&mut h);
        t.blocker_reason.hash(&mut h);
    }
    operations.len().hash(&mut h);
    for o in operations {
        o.operation_id.hash(&mut h);
        o.updated_at.hash(&mut h);
        o.state.label().hash(&mut h);
        o.candidate_fingerprint_json.hash(&mut h);
        o.blocker_reason.hash(&mut h);
        o.evidence_summary.len().hash(&mut h);
    }
    let key = h.finish();
    let m = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(g) = m.lock() {
        if let Some(hit) = g.get(&key) {
            return Arc::clone(hit);
        }
    }
    let built = Arc::new(build_observed_file_digest_timeline(tasks, operations));
    if let Ok(mut g) = m.lock() {
        if g.len() > 8 {
            g.clear();
        }
        g.insert(key, Arc::clone(&built));
    }
    built
}

/// Builds a pure in-memory timeline of observed file SHA-256 digests (`(workspace_norm, rel_path_norm) -> Vec<(timestamp_rfc3339, sha256)>`)
/// from already-loaded `RuntimeOperation` snapshots and candidate fingerprints (`0` disk I/O!).
fn build_observed_file_digest_timeline(
    tasks: &[OrchestratedTask],
    operations: &[RuntimeOperation],
) -> HashMap<(String, String), Vec<(String, String)>> {
    let task_ws: HashMap<&str, String> = tasks
        .iter()
        .map(|t| {
            (
                t.task_id.as_str(),
                crate::governance::normalize_workspace_path(&t.workspace_path),
            )
        })
        .collect();
    let mut map: HashMap<(String, String), Vec<(String, String)>> = HashMap::new();

    for op in operations {
        let Some(ws_norm) = task_ws.get(op.task_id.as_str()) else {
            continue;
        };
        let ts = if !op.updated_at.trim().is_empty() {
            op.updated_at.clone()
        } else {
            op.created_at.clone()
        };
        if ts.trim().is_empty() {
            continue;
        }
        if !op.candidate_fingerprint_json.trim().is_empty() {
            if let Ok(manifest) =
                serde_json::from_str::<BTreeMap<String, String>>(&op.candidate_fingerprint_json)
            {
                for (path, sha) in manifest {
                    if !sha.trim().is_empty() {
                        let key = (
                            ws_norm.clone(),
                            normalize_rel_workspace_key(ws_norm, &path),
                        );
                        map.entry(key).or_default().push((ts.clone(), sha));
                    }
                }
            }
        }
        let ingest_snapshot_json = |raw_json: &str, fallback_ts: &str, map: &mut HashMap<(String, String), Vec<(String, String)>>| {
            if raw_json.trim().is_empty() {
                return;
            }
            if let Ok(obs) = serde_json::from_str::<
                crate::orchestration::workspace::WorkspaceObservationSnapshot,
            >(raw_json)
            {
                let snap_ts = if !obs.captured_at.trim().is_empty() {
                    obs.captured_at
                } else {
                    fallback_ts.to_string()
                };
                for dig in obs.target_digests {
                    let sha = if dig.exists {
                        dig.sha256
                    } else {
                        "__ABSENT__".to_string()
                    };
                    if !sha.is_empty() && sha != "unreadable" {
                        let key = (
                            ws_norm.clone(),
                            normalize_rel_workspace_key(ws_norm, &dig.path),
                        );
                        map.entry(key).or_default().push((snap_ts.clone(), sha));
                    }
                }
            }
        };
        let pre_fallback_ts = if !op.created_at.trim().is_empty() {
            op.created_at.as_str()
        } else {
            ts.as_str()
        };
        ingest_snapshot_json(&op.pre_snapshot_json, pre_fallback_ts, &mut map);
        ingest_snapshot_json(&op.post_snapshot_json, &ts, &mut map);
    }

    for list in map.values_mut() {
        list.sort_by(|a, b| a.0.cmp(&b.0));
    }
    map
}

const INLINE_TURN_REPORT_MAX_BYTES: usize = 12_288;
const INLINE_OLDER_TURN_REPORT_MAX_BYTES: usize = 768;
const DISK_SHA_STREAM_CHUNK_BYTES: usize = 65_536;
const DISK_SHA_CACHE_MAX_ENTRIES: usize = 8_192;
const DISK_SHA_BACKGROUND_WORKERS: usize = 2;
const DISK_SHA_READ_ERROR_COOLDOWN_SECS: u64 = 15;

#[derive(Debug, Clone, PartialEq, Eq)]
enum DiskShaLookup {
    Ready(String),
    Absent,
    ReadError,
    Pending,
}

#[derive(Debug, Clone)]
enum DiskShaCacheEntry {
    Digest(String),
    ReadError(std::time::Instant),
}

type DiskShaKey = (PathBuf, u64, u128);

static DISK_SHA_CACHE: OnceLock<Mutex<HashMap<DiskShaKey, DiskShaCacheEntry>>> = OnceLock::new();
static DISK_SHA_COMPLETED_EPOCH: AtomicU64 = AtomicU64::new(0);
static DISK_SHA_NOTIFY_PENDING: AtomicBool = AtomicBool::new(false);
static DISK_SHA_LISTENER: OnceLock<Mutex<Option<Arc<dyn Fn() + Send + Sync>>>> = OnceLock::new();
const DISK_SHA_NOTIFY_COALESCE_MS: u64 = 250;
#[cfg(test)]
thread_local! {
    static DISK_SHA_FORCE_ASYNC_IN_TEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static WF_GROUP_CACHE_FORCE_IN_TEST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

#[cfg(test)]
pub fn set_disk_sha_force_async_in_test(v: bool) {
    DISK_SHA_FORCE_ASYNC_IN_TEST.with(|c| c.set(v));
}

#[cfg(test)]
pub fn set_wf_group_cache_force_in_test(v: bool) {
    WF_GROUP_CACHE_FORCE_IN_TEST.with(|c| c.set(v));
}

pub fn set_disk_sha_completed_listener(cb: Arc<dyn Fn() + Send + Sync>) {
    let slot = DISK_SHA_LISTENER.get_or_init(|| Mutex::new(None));
    if let Ok(mut guard) = slot.lock() {
        *guard = Some(cb);
    }
}

fn schedule_disk_sha_notify() {
    if DISK_SHA_NOTIFY_PENDING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("bridge-disk-sha-notify".to_string())
        .spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(DISK_SHA_NOTIFY_COALESCE_MS));
            DISK_SHA_NOTIFY_PENDING.store(false, Ordering::Release);
            let cb = DISK_SHA_LISTENER
                .get()
                .and_then(|m| m.lock().ok())
                .and_then(|g| g.clone());
            if let Some(f) = cb {
                f();
            }
        });
}

fn disk_sha_cache() -> &'static Mutex<HashMap<DiskShaKey, DiskShaCacheEntry>> {
    DISK_SHA_CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Clears cached read-error entries so that once a previously locked/unreadable target file
/// becomes readable again, an explicit refresh or user re-check immediately re-verifies it.
#[allow(dead_code)]
pub fn clear_disk_sha_read_errors() {
    if let Ok(mut guard) = disk_sha_cache().lock() {
        guard.retain(|_, v| !matches!(v, DiskShaCacheEntry::ReadError(_)));
    }
}

fn file_len_and_mtime_ns(abs_path: &Path) -> Option<(u64, u128)> {
    let meta = std::fs::metadata(abs_path).ok()?;
    if !meta.is_file() {
        return None;
    }
    let len = meta.len();
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    Some((len, mtime_ns))
}

struct StreamingSha256 {
    h: [u32; 8],
    buf: [u8; 64],
    buf_len: usize,
    total_len: u64,
}

impl StreamingSha256 {
    fn new() -> Self {
        Self {
            h: [
                0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
                0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
            ],
            buf: [0u8; 64],
            buf_len: 0,
            total_len: 0,
        }
    }

    fn compress(h: &mut [u32; 8], block: &[u8; 64]) {
        const K: [u32; 64] = [
            0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
            0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
            0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
            0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
            0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
            0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
            0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
            0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
            0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
            0xc67178f2,
        ];
        let mut w = [0u32; 64];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([
                block[i * 4],
                block[i * 4 + 1],
                block[i * 4 + 2],
                block[i * 4 + 3],
            ]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = *h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    fn update(&mut self, mut data: &[u8]) {
        self.total_len = self.total_len.wrapping_add(data.len() as u64);
        if self.buf_len > 0 {
            let take = (64 - self.buf_len).min(data.len());
            self.buf[self.buf_len..self.buf_len + take].copy_from_slice(&data[..take]);
            self.buf_len += take;
            data = &data[take..];
            if self.buf_len == 64 {
                let block = self.buf;
                Self::compress(&mut self.h, &block);
                self.buf_len = 0;
            }
        }
        while data.len() >= 64 {
            let mut block = [0u8; 64];
            block.copy_from_slice(&data[..64]);
            Self::compress(&mut self.h, &block);
            data = &data[64..];
        }
        if !data.is_empty() {
            self.buf[..data.len()].copy_from_slice(data);
            self.buf_len = data.len();
        }
    }

    fn finalize_hex(mut self) -> String {
        let bit_len = self.total_len.wrapping_mul(8);
        self.buf[self.buf_len] = 0x80;
        self.buf_len += 1;
        if self.buf_len > 56 {
            for b in &mut self.buf[self.buf_len..64] {
                *b = 0;
            }
            let block = self.buf;
            Self::compress(&mut self.h, &block);
            self.buf = [0u8; 64];
            self.buf_len = 0;
        } else {
            for b in &mut self.buf[self.buf_len..56] {
                *b = 0;
            }
        }
        self.buf[56..64].copy_from_slice(&bit_len.to_be_bytes());
        let block = self.buf;
        Self::compress(&mut self.h, &block);
        let mut hex = String::with_capacity(64);
        for word in self.h {
            use std::fmt::Write as _;
            let _ = write!(&mut hex, "{:08x}", word);
        }
        hex
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum StreamShaOutcome {
    Computed(String),
    ChangedDuringHash,
    MissingDuringHash,
    ReadError,
}

/// Streams a file in fixed 64 KiB chunks to compute its SHA-256 hex digest without
/// loading large files into RAM. Verifies `(len, mtime_ns)` both before and after
/// hashing; distinguishes mid-hash deletion (`MissingDuringHash`), mid-hash modification
/// (`ChangedDuringHash`), and locked/unreadable errors (`ReadError`).
fn stream_file_sha256_checked(
    abs_path: &Path,
    expected_len: u64,
    expected_mtime_ns: u128,
) -> StreamShaOutcome {
    let mut file = match std::fs::File::open(abs_path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return StreamShaOutcome::MissingDuringHash;
        }
        Err(_) => return StreamShaOutcome::ReadError,
    };
    let mut hasher = StreamingSha256::new();
    let mut buf = [0u8; DISK_SHA_STREAM_CHUNK_BYTES];
    loop {
        match file.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => hasher.update(&buf[..n]),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return StreamShaOutcome::MissingDuringHash;
            }
            Err(_) => return StreamShaOutcome::ReadError,
        }
    }
    let meta = match std::fs::metadata(abs_path) {
        Ok(m) if m.is_file() => m,
        Ok(_) => return StreamShaOutcome::MissingDuringHash,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return StreamShaOutcome::MissingDuringHash;
        }
        Err(_) => return StreamShaOutcome::ReadError,
    };
    let after_len = meta.len();
    let after_mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    if after_len != expected_len || after_mtime_ns != expected_mtime_ns {
        // File changed during hashing: discard stale result so caller can re-verify new version.
        return StreamShaOutcome::ChangedDuringHash;
    }
    StreamShaOutcome::Computed(hasher.finalize_hex())
}

struct DiskShaWorkerPool {
    state: Arc<(Mutex<DiskShaQueueState>, Condvar)>,
}

struct DiskShaQueueState {
    queue: VecDeque<DiskShaKey>,
    in_flight: HashSet<DiskShaKey>,
}

impl DiskShaWorkerPool {
    fn global() -> &'static Self {
        static POOL: OnceLock<DiskShaWorkerPool> = OnceLock::new();
        POOL.get_or_init(|| {
            let state = Arc::new((
                Mutex::new(DiskShaQueueState {
                    queue: VecDeque::new(),
                    in_flight: HashSet::new(),
                }),
                Condvar::new(),
            ));
            for idx in 0..DISK_SHA_BACKGROUND_WORKERS {
                let st = Arc::clone(&state);
                let _ = std::thread::Builder::new()
                    .name(format!("bridge-disk-sha-{}", idx))
                    .spawn(move || loop {
                        let key = {
                            let (lock, cvar) = &*st;
                            let mut guard = match lock.lock() {
                                Ok(g) => g,
                                Err(_) => return,
                            };
                            while guard.queue.is_empty() {
                                guard = match cvar.wait(guard) {
                                    Ok(g) => g,
                                    Err(_) => return,
                                };
                            }
                            guard.queue.pop_front()
                        };
                        let Some(key) = key else {
                            continue;
                        };
                        let (ref path, expected_len, expected_mtime_ns) = key;
                        let outcome =
                            stream_file_sha256_checked(path, expected_len, expected_mtime_ns);
                        // Release old in-flight key before inserting/re-enqueueing/notifying.
                        let requeued_new_version = {
                            if let Ok(mut guard) = st.0.lock() {
                                guard.in_flight.remove(&key);
                                if matches!(outcome, StreamShaOutcome::ChangedDuringHash) {
                                    if let Some((new_len, new_mtime_ns)) =
                                        file_len_and_mtime_ns(path)
                                    {
                                        if new_len != expected_len
                                            || new_mtime_ns != expected_mtime_ns
                                        {
                                            let next_key =
                                                (path.clone(), new_len, new_mtime_ns);
                                            if guard.in_flight.insert(next_key.clone()) {
                                                guard.queue.push_back(next_key);
                                                st.1.notify_one();
                                            }
                                            true
                                        } else {
                                            false
                                        }
                                    } else {
                                        false
                                    }
                                } else {
                                    false
                                }
                            } else {
                                false
                            }
                        };
                        match outcome {
                            StreamShaOutcome::Computed(sha) => {
                                if expected_mtime_ns > 0 {
                                    if let Ok(mut cguard) = disk_sha_cache().lock() {
                                        if cguard.len() >= DISK_SHA_CACHE_MAX_ENTRIES {
                                            cguard.clear();
                                        }
                                        cguard.insert(key.clone(), DiskShaCacheEntry::Digest(sha));
                                    }
                                }
                                DISK_SHA_COMPLETED_EPOCH.fetch_add(1, Ordering::Relaxed);
                                schedule_disk_sha_notify();
                            }
                            StreamShaOutcome::ChangedDuringHash => {
                                // If file was deleted/replaced and not re-queued, still notify UI to re-check.
                                if !requeued_new_version {
                                    schedule_disk_sha_notify();
                                }
                            }
                            StreamShaOutcome::MissingDuringHash => {
                                // File was deleted before open or during hashing: wake idle UI & MobileSync immediately!
                                DISK_SHA_COMPLETED_EPOCH.fetch_add(1, Ordering::Relaxed);
                                schedule_disk_sha_notify();
                            }
                            StreamShaOutcome::ReadError => {
                                // Cache ReadError with cooldown (prevents infinite retry loops while locked)
                                // AND notify idle UI & MobileSync so it exits "Đang đối chiếu tệp" immediately!
                                if let Ok(mut cguard) = disk_sha_cache().lock() {
                                    if cguard.len() >= DISK_SHA_CACHE_MAX_ENTRIES {
                                        cguard.clear();
                                    }
                                    cguard.insert(
                                        key.clone(),
                                        DiskShaCacheEntry::ReadError(std::time::Instant::now()),
                                    );
                                }
                                DISK_SHA_COMPLETED_EPOCH.fetch_add(1, Ordering::Relaxed);
                                schedule_disk_sha_notify();
                            }
                        }
                    });
            }
            DiskShaWorkerPool { state }
        })
    }

    fn enqueue(&self, key: DiskShaKey) {
        let (lock, cvar) = &*self.state;
        if let Ok(mut guard) = lock.lock() {
            if guard.in_flight.insert(key.clone()) {
                guard.queue.push_back(key);
                cvar.notify_one();
            }
        }
    }
}

pub fn disk_sha_completed_epoch() -> u64 {
    DISK_SHA_COMPLETED_EPOCH.load(Ordering::Relaxed)
}

/// Clears cached disk SHA-256 entries and bumps `DISK_SHA_COMPLETED_EPOCH` so manual PC refresh
/// forces a fresh disk & Git status probe across active steps.
pub fn invalidate_disk_sha_cache() {
    if let Ok(mut guard) = disk_sha_cache().lock() {
        guard.clear();
    }
    DISK_SHA_COMPLETED_EPOCH.fetch_add(1, Ordering::Relaxed);
}

/// Pre-seeds `disk_sha_cache` from an already-computed `(rel_path -> sha256)` manifest so UI & MobileSync
/// never flicker through `Đang đối chiếu tệp` right after `Chốt đạt` or verification completion!
pub fn warm_disk_sha_cache_from_manifest(
    workspace_path: &str,
    manifest: &std::collections::BTreeMap<String, String>,
) {
    let ws = Path::new(workspace_path.trim());
    if !ws.is_dir() || manifest.is_empty() {
        return;
    }
    if let Ok(mut guard) = disk_sha_cache().lock() {
        for (rel, sha) in manifest {
            if sha == "__EMPTY_DIR__" {
                continue;
            }
            let abs = ws.join(rel);
            let Ok(meta) = std::fs::metadata(&abs) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            let len = meta.len();
            let mtime_ns = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            if mtime_ns > 0 {
                if guard.len() >= DISK_SHA_CACHE_MAX_ENTRIES {
                    guard.clear();
                }
                guard.insert((abs, len, mtime_ns), DiskShaCacheEntry::Digest(sha.clone()));
            }
        }
    }
}

fn memoized_disk_file_sha256(abs_path: &Path) -> DiskShaLookup {
    let Ok(meta) = std::fs::metadata(abs_path) else {
        return DiskShaLookup::Absent;
    };
    if !meta.is_file() {
        return DiskShaLookup::Ready("__ABSENT__".to_string());
    }
    let len = meta.len();
    let mtime_ns = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let key = (abs_path.to_path_buf(), len, mtime_ns);
    if mtime_ns > 0 {
        if let Ok(mut guard) = disk_sha_cache().lock() {
            match guard.get(&key) {
                Some(DiskShaCacheEntry::Digest(cached)) => {
                    return DiskShaLookup::Ready(cached.clone());
                }
                Some(DiskShaCacheEntry::ReadError(failed_at)) => {
                    if failed_at.elapsed().as_secs() < DISK_SHA_READ_ERROR_COOLDOWN_SECS {
                        return DiskShaLookup::ReadError;
                    }
                    // Cooldown expired: allow one clean re-probe in case the file is readable again!
                    guard.remove(&key);
                }
                None => {}
            }
        }
    }
    #[cfg(test)]
    let run_async = DISK_SHA_FORCE_ASYNC_IN_TEST.with(|c| c.get());
    #[cfg(not(test))]
    let run_async = true;

    if run_async {
        DiskShaWorkerPool::global().enqueue(key);
        return DiskShaLookup::Pending;
    }

    match stream_file_sha256_checked(abs_path, len, mtime_ns) {
        StreamShaOutcome::Computed(sha) => {
            if mtime_ns > 0 {
                if let Ok(mut guard) = disk_sha_cache().lock() {
                    if guard.len() >= DISK_SHA_CACHE_MAX_ENTRIES {
                        guard.clear();
                    }
                    guard.insert(key, DiskShaCacheEntry::Digest(sha.clone()));
                }
            }
            DiskShaLookup::Ready(sha)
        }
        StreamShaOutcome::MissingDuringHash => DiskShaLookup::Absent,
        StreamShaOutcome::ReadError => DiskShaLookup::ReadError,
        StreamShaOutcome::ChangedDuringHash => DiskShaLookup::Pending,
    }
}

fn target_rel_matches_observed(target_norm: &str, observed_norm: &str) -> bool {
    if target_norm.is_empty() || observed_norm.is_empty() {
        return false;
    }
    if target_norm == observed_norm {
        return true;
    }
    let t_dir = target_norm.trim_end_matches('/');
    observed_norm
        .strip_prefix(t_dir)
        .is_some_and(|rest| rest.starts_with('/'))
}

fn check_disk_mtime_strictly_after(abs_path: &Path, verified_at_rfc3339: &str) -> bool {
    fn walk_bounded(p: &Path, ver_ms: i64, depth: usize, visited: &mut usize) -> bool {
        if depth > 4 || *visited > 256 {
            return false;
        }
        *visited += 1;
        let Ok(meta) = std::fs::metadata(p) else {
            return false;
        };
        if meta.is_file() {
            let Ok(mod_sys) = meta.modified() else {
                return false;
            };
            let Ok(dur) = mod_sys.duration_since(UNIX_EPOCH) else {
                return false;
            };
            return (dur.as_millis() as i64) > ver_ms + 1_000;
        } else if meta.is_dir() {
            if let Ok(entries) = std::fs::read_dir(p) {
                for e in entries.flatten() {
                    let cp = e.path();
                    if let Some(name) = cp.file_name().and_then(|n| n.to_str()) {
                        let nl = name.to_ascii_lowercase();
                        if matches!(
                            nl.as_str(),
                            ".git" | "target" | "node_modules" | ".bridge" | "dist" | "build"
                                | ".next" | "out" | "__pycache__" | ".venv" | "venv"
                        ) {
                            continue;
                        }
                    }
                    if walk_bounded(&cp, ver_ms, depth + 1, visited) {
                        return true;
                    }
                }
            }
        }
        false
    }
    let Ok(ver_dt) = DateTime::parse_from_rfc3339(verified_at_rfc3339.trim()) else {
        return false;
    };
    let mut visited = 0usize;
    walk_bounded(abs_path, ver_dt.timestamp_millis(), 0, &mut visited)
}

#[derive(Debug, Clone)]
enum PostVerificationStatus {
    /// Reliable SHA-256 baseline (`verified_digest_json` OR legacy operation snapshot/fingerprint at `<= verified_at`)
    /// exists for every target file and matches current disk / snapshot content (even if `mtime` is newer!).
    IntactVerifiedDigest,
    /// Background streaming SHA-256 verification is currently in progress for 1+ target files.
    /// Distinct from both `IntactVerifiedDigest` and `ConfirmedModified`!
    PendingDiskVerification,
    /// Concrete content-hash proof that 1+ target files actually changed content AFTER verification/acceptance!
    ConfirmedModified(Vec<String>),
    /// 1+ verified target files are missing on disk ("Không tìm thấy tệp để đối chiếu").
    MissingTargetFiles(Vec<String>),
    /// 1+ verified target files could not be opened/read due to lock or permission error ("Không đọc được tệp để đối chiếu").
    UnreadableTargetFiles(Vec<String>),
    /// Legacy `< v8` step lacks a reliable SHA-256 baseline, so content cannot be verified —
    /// `newer_mtime_files` optionally lists files whose disk `mtime` is newer (never claimed as confirmed content change!).
    LegacyMissingBaseline { newer_mtime_files: Vec<String> },
}

/// Evaluates whether a previously verified/accepted step's verification evidence still holds:
/// 1. Modern v8+ (`verified_digest_json` present): compares live disk SHA-256 (memoized) and observed
///    snapshot timeline against the recorded digest map -> `ConfirmedModified` or `IntactVerifiedDigest`.
///    (`mtime` NEVER overrides matching SHA-256 content!)
/// 2. Legacy `< v8` (`verified_digest_json` empty):
///    - ONLY returns `ConfirmedModified(files)` when there is concrete CONTENT-HASH proof that a target file's
///      SHA-256 changed after `verified_at` (either `post_sha != baseline_sha` in timeline or `live_sha != baseline_sha` on disk).
///    - Merely having a newer disk `mtime` or a later operation mentioning the path is NEVER sufficient to claim
///      `"Đã xác nhận tệp thay đổi"`!
///    - If every target path has a reliable `<= verified_at` SHA-256 baseline in `timeline` AND its current
///      disk/post-timeline SHA-256 matches that baseline -> `IntactVerifiedDigest` (even if `mtime` is newer!).
///    - Otherwise -> `LegacyMissingBaseline { newer_mtime_files }` (requires re-verification with honest
///      missing-baseline wording, never falsely claiming confirmed content modification!).
fn evaluate_post_verification_evidence(
    task: &OrchestratedTask,
    task_ops: &[&RuntimeOperation],
    all_tasks: &[OrchestratedTask],
    all_ops: &[RuntimeOperation],
    timeline: &HashMap<(String, String), Vec<(String, String)>>,
) -> PostVerificationStatus {
    // Collect downstream dependent tasks in the same workflow that have already run at least one write turn:
    // If Step 2 or Step 3 legitimately builds on a file from Step 1, Step 1's completion MUST remain intact!
    let mut downstream_ids: HashSet<&str> = HashSet::new();
    let mut frontier: Vec<&str> = vec![task.task_id.as_str()];
    while let Some(cur) = frontier.pop() {
        for dt in all_tasks {
            if dt.task_id != task.task_id
                && !downstream_ids.contains(dt.task_id.as_str())
                && dt.depends_on.iter().any(|d| d == cur)
            {
                downstream_ids.insert(dt.task_id.as_str());
                frontier.push(dt.task_id.as_str());
            }
        }
    }
    let ws_norm_for_ds = crate::governance::normalize_workspace_path(&task.workspace_path);
    let superseded_by_downstream = |rel: &str| -> bool {
        if downstream_ids.is_empty() {
            return false;
        }
        let rel_norm = normalize_rel_workspace_key(&ws_norm_for_ds, rel);
        all_tasks.iter().any(|dt| {
            if !downstream_ids.contains(dt.task_id.as_str()) {
                return false;
            }
            let targets_match = dt.target_paths.iter().any(|tp| {
                let tp_norm = normalize_rel_workspace_key(&ws_norm_for_ds, tp);
                target_rel_matches_observed(&tp_norm, &rel_norm)
                    || target_rel_matches_observed(&rel_norm, &tp_norm)
            });
            if !targets_match {
                return false;
            }
            dt.user_accepted
                || dt.technical_accepted
                || all_ops.iter().any(|o| {
                    o.task_id == dt.task_id
                        && o.kind.is_write_capable()
                        && (o.state == OperationState::Completed
                            || o.state.is_in_flight()
                            || !o.post_snapshot_json.is_empty())
                })
        })
    };
    let verified_at = task_ops
        .iter()
        .filter(|o| {
            o.state == OperationState::Completed
                && matches!(
                    o.kind,
                    OperationKind::IndependentVerification | OperationKind::TechnicalReview
                )
                && crate::orchestration::plan::response_requests_revision(&o.evidence_summary)
                    .is_none()
        })
        .map(|o| o.updated_at.as_str())
        .chain(std::iter::once(task.updated_at.as_str()))
        .filter(|s| !s.trim().is_empty())
        .max()
        .unwrap_or(task.updated_at.as_str());

    let ws_norm = crate::governance::normalize_workspace_path(&task.workspace_path);
    let ws_root = Path::new(task.workspace_path.trim());
    let ws_exists_on_disk = !task.workspace_path.trim().is_empty() && ws_root.is_dir();

    // Case A: Modern v8+ step with explicit `verified_digest_json`
    if !task.verified_digest_json.trim().is_empty() {
        if let Ok(verified_map) =
            serde_json::from_str::<BTreeMap<String, String>>(&task.verified_digest_json)
        {
            if !verified_map.is_empty() {
                let mut changed = Vec::new();
                let mut missing_files = Vec::new();
                let mut unreadable_files = Vec::new();
                let mut any_pending_disk = false;
                for (rel_path, expected_sha) in &verified_map {
                    let mut is_modified = false;
                    let mut is_missing = false;
                    let mut is_unreadable = false;
                    if ws_exists_on_disk {
                        let candidate_path = if Path::new(rel_path).is_absolute() {
                            PathBuf::from(rel_path)
                        } else {
                            ws_root.join(rel_path)
                        };
                        match memoized_disk_file_sha256(&candidate_path) {
                            DiskShaLookup::Ready(live_sha) => {
                                if &live_sha != expected_sha {
                                    is_modified = true;
                                }
                            }
                            DiskShaLookup::Absent => {
                                if expected_sha != "__ABSENT__" {
                                    is_missing = true;
                                }
                            }
                            DiskShaLookup::ReadError => {
                                is_unreadable = true;
                            }
                            DiskShaLookup::Pending => {
                                any_pending_disk = true;
                            }
                        }
                    }
                    if !is_modified && !is_missing && !is_unreadable {
                        let key = (
                            ws_norm.clone(),
                            normalize_rel_workspace_key(&ws_norm, rel_path),
                        );
                        if let Some(events) = timeline.get(&key) {
                            if let Some((obs_ts, latest_sha)) = events.last() {
                                if obs_ts.as_str() >= verified_at && latest_sha != expected_sha {
                                    is_modified = true;
                                }
                            }
                        }
                    }
                    if is_modified && !superseded_by_downstream(rel_path) {
                        changed.push(rel_path.clone());
                    } else if is_missing {
                        missing_files.push(rel_path.clone());
                    } else if is_unreadable {
                        unreadable_files.push(rel_path.clone());
                    }
                }
                return if !changed.is_empty() {
                    PostVerificationStatus::ConfirmedModified(changed)
                } else if !missing_files.is_empty() {
                    PostVerificationStatus::MissingTargetFiles(missing_files)
                } else if !unreadable_files.is_empty() {
                    PostVerificationStatus::UnreadableTargetFiles(unreadable_files)
                } else if any_pending_disk {
                    PostVerificationStatus::PendingDiskVerification
                } else {
                    PostVerificationStatus::IntactVerifiedDigest
                };
            }
        }
    }

    // Case B: Legacy / migrated task missing `verified_digest_json`
    if task.target_paths.is_empty() {
        return PostVerificationStatus::LegacyMissingBaseline {
            newer_mtime_files: Vec::new(),
        };
    }

    // Build a STRICT, PROVENANCE-VERIFIED baseline map (`rel_norm -> sha256`) representing ONLY
    // the exact file version that was actually verified/approved for THIS task:
    // - ONLY use `candidate_fingerprint_json` or `post_snapshot_json` recorded directly on THIS task's
    //   latest passing `IndependentVerification` or `TechnicalReview` operation.
    // - NEVER fall back to an earlier write op's snapshot based on `depends_on_ops`, `sequence_order`,
    //   or absence of intervening Bridge write ops (external out-of-Bridge edits can occur between write and verify!).
    // - NEVER use `pre_snapshot_json` (captured BEFORE editing!) and NEVER use snapshots from OTHER tasks!
    let extract_op_post_digests = |op: &RuntimeOperation| -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        if !op.candidate_fingerprint_json.trim().is_empty() {
            if let Ok(mf) =
                serde_json::from_str::<BTreeMap<String, String>>(&op.candidate_fingerprint_json)
            {
                for (p, sha) in mf {
                    if !sha.trim().is_empty() {
                        out.insert(normalize_rel_workspace_key(&ws_norm, &p), sha);
                    }
                }
            }
        }
        if !op.post_snapshot_json.trim().is_empty() {
            if let Ok(obs) = serde_json::from_str::<
                crate::orchestration::workspace::WorkspaceObservationSnapshot,
            >(&op.post_snapshot_json)
            {
                for dig in obs.target_digests {
                    let sha = if dig.exists {
                        dig.sha256
                    } else {
                        "__ABSENT__".to_string()
                    };
                    if !sha.is_empty() && sha != "unreadable" {
                        out.entry(normalize_rel_workspace_key(&ws_norm, &dig.path))
                            .or_insert(sha);
                    }
                }
            }
        }
        out
    };

    let passing_verify_ops: Vec<&RuntimeOperation> = task_ops
        .iter()
        .copied()
        .filter(|o| {
            o.state == OperationState::Completed
                && matches!(
                    o.kind,
                    OperationKind::IndependentVerification | OperationKind::TechnicalReview
                )
                && crate::orchestration::plan::response_requests_revision(&o.evidence_summary)
                    .is_none()
        })
        .collect();

    let mut trusted_baseline: BTreeMap<String, String> = BTreeMap::new();
    // Direct fingerprint/post_snapshot recorded on THIS task's passing verification/review op
    for vop in passing_verify_ops.iter().rev() {
        let digs = extract_op_post_digests(vop);
        if !digs.is_empty() {
            for (k, v) in digs {
                trusted_baseline.entry(k).or_insert(v);
            }
            break;
        }
    }

    let mut confirmed_changed: Vec<String> = Vec::new();
    let mut missing_targets: Vec<String> = Vec::new();
    let mut unreadable_targets: Vec<String> = Vec::new();
    let mut newer_mtime_without_baseline: Vec<String> = Vec::new();
    let mut all_targets_verified_intact = true;
    let mut any_pending_disk = false;

    for raw_target in &task.target_paths {
        let target_norm = normalize_rel_workspace_key(&ws_norm, raw_target);
        if target_norm.is_empty() {
            all_targets_verified_intact = false;
            continue;
        }
        let mut modified = false;
        let mut missing = false;
        let mut unreadable = false;
        let mut target_has_matching_baseline = false;

        // Compare ONLY against `trusted_baseline` (proven to represent the verified version of THIS task)!
        for (base_rel, base_sha) in &trusted_baseline {
            if !target_rel_matches_observed(&target_norm, base_rel) {
                continue;
            }
            // Check post-verification timeline events strictly after `verified_at`
            let key = (ws_norm.clone(), base_rel.clone());
            let post_event = timeline.get(&key).and_then(|events| {
                events
                    .iter()
                    .rev()
                    .find(|(ts, _)| !verified_at.is_empty() && ts.as_str() > verified_at)
            });
            if let Some((_, post_sha)) = post_event {
                if base_sha != post_sha {
                    modified = true;
                    break;
                }
            }
            if ws_exists_on_disk {
                let disk_p = ws_root.join(base_rel);
                match memoized_disk_file_sha256(&disk_p) {
                    DiskShaLookup::Ready(live_sha) => {
                        if &live_sha != base_sha {
                            modified = true;
                            break;
                        } else {
                            target_has_matching_baseline = true;
                        }
                    }
                    DiskShaLookup::Absent => {
                        if base_sha != "__ABSENT__" {
                            missing = true;
                            break;
                        } else {
                            target_has_matching_baseline = true;
                        }
                    }
                    DiskShaLookup::ReadError => {
                        unreadable = true;
                        break;
                    }
                    DiskShaLookup::Pending => {
                        any_pending_disk = true;
                        target_has_matching_baseline = true;
                    }
                }
            } else if post_event.is_some() {
                target_has_matching_baseline = true;
            }
        }

        if modified {
            confirmed_changed.push(raw_target.clone());
            all_targets_verified_intact = false;
        } else if missing {
            missing_targets.push(raw_target.clone());
            all_targets_verified_intact = false;
        } else if unreadable {
            unreadable_targets.push(raw_target.clone());
            all_targets_verified_intact = false;
        } else if !target_has_matching_baseline {
            all_targets_verified_intact = false;
            // Record newer disk `mtime` ONLY as an informational note under `LegacyMissingBaseline`,
            // NEVER as `ConfirmedModified`!
            if ws_exists_on_disk && !verified_at.is_empty() {
                let candidate_path = if Path::new(raw_target).is_absolute() {
                    PathBuf::from(raw_target)
                } else {
                    ws_root.join(raw_target)
                };
                if check_disk_mtime_strictly_after(&candidate_path, verified_at) {
                    newer_mtime_without_baseline.push(raw_target.clone());
                }
            }
        }
    }

    if !confirmed_changed.is_empty() {
        PostVerificationStatus::ConfirmedModified(confirmed_changed)
    } else if !missing_targets.is_empty() {
        PostVerificationStatus::MissingTargetFiles(missing_targets)
    } else if !unreadable_targets.is_empty() {
        PostVerificationStatus::UnreadableTargetFiles(unreadable_targets)
    } else if any_pending_disk && all_targets_verified_intact {
        PostVerificationStatus::PendingDiskVerification
    } else if all_targets_verified_intact {
        PostVerificationStatus::IntactVerifiedDigest
    } else {
        PostVerificationStatus::LegacyMissingBaseline {
            newer_mtime_files: newer_mtime_without_baseline,
        }
    }
}

fn clean_markdown_headline_line(line: &str) -> String {
    let mut s = line.trim();
    while let Some(rest) = s.strip_prefix('#') {
        s = rest.trim_start();
    }
    for p in ["- ", "* ", "• ", "> "] {
        if let Some(rest) = s.strip_prefix(p) {
            s = rest.trim_start();
        }
    }
    let cleaned = s.replace("**", "").replace('`', "");
    cleaned.trim().to_string()
}

fn summarize_report_for_human(raw: &str, fallback_title: &str, vi: bool) -> (String, String) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return (fallback_title.to_string(), String::new());
    }
    // 1. Prefer explicit `VERDICT: ... — <reason>` reason if present
    if let Some(v_raw) = crate::orchestration::plan::response_requests_revision(trimmed) {
        let reason = crate::orchestration::plan::extract_clean_verdict_reason(&v_raw);
        let clean_reason = clean_markdown_headline_line(&reason);
        if !clean_reason.is_empty()
            && !clean_reason.eq_ignore_ascii_case("FAIL")
            && !clean_reason.eq_ignore_ascii_case("REVISE")
            && !clean_reason.eq_ignore_ascii_case("REJECT")
        {
            let first_para = trimmed
                .lines()
                .map(clean_markdown_headline_line)
                .find(|l| {
                    !l.is_empty()
                        && !l.to_ascii_uppercase().starts_with("VERDICT")
                        && !l.starts_with("Kết quả")
                        && !l.starts_with("Báo Cáo")
                        && l != &clean_reason
                })
                .unwrap_or_default();
            return (
                truncate_single_line(&clean_reason, 110),
                truncate_single_line(&first_para, 180),
            );
        }
    }

    let mut lines_clean: Vec<String> = Vec::new();
    for ln in trimmed.lines() {
        let c = clean_markdown_headline_line(ln);
        if c.is_empty()
            || c.starts_with("---")
            || c.starts_with("|")
            || c.to_ascii_uppercase().starts_with("VERDICT:")
            || c.starts_with("Kết quả Kiểm chứng")
            || c.starts_with("Kết quả tái kiểm chứng")
            || c.starts_with("Báo Cáo Kiểm Chứng")
            || c.starts_with("1. Đối chiếu")
        {
            continue;
        }
        lines_clean.push(c);
        if lines_clean.len() >= 3 {
            break;
        }
    }
    let head = lines_clean
        .first()
        .cloned()
        .unwrap_or_else(|| {
            if vi {
                fallback_title.to_string()
            } else {
                fallback_title.to_string()
            }
        });
    let detail = lines_clean.get(1).cloned().unwrap_or_default();
    (
        truncate_single_line(&head, 110),
        truncate_single_line(&detail, 180),
    )
}

fn truncate_single_line(s: &str, max_chars: usize) -> String {
    let single = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if single.chars().count() <= max_chars {
        single
    } else {
        let mut out: String = single.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

/// Extracts ONLY the concrete fix proposal section from a failed/halted report, or returns `None` when:
/// - the line negates a proposal (`"không cần bổ sung"`, `"không có đề nghị sửa"`, `"no fix needed"`, etc.),
/// - the report is a passing check (`VERDICT: PASS`), or
/// - legacy free-form report text cannot be isolated into a dedicated proposal section (callers fall back to `"Mở báo cáo"` without showing a misleading `"Xem đề nghị sửa"` button!).
pub fn extract_concrete_fix_proposal(text: &str) -> Option<String> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    // Passing verification/review reports NEVER have an active fix proposal
    let upper = trimmed.to_ascii_uppercase();
    if (upper.contains("VERDICT: PASS") || upper.contains("VERDICT: ACCEPT"))
        && crate::orchestration::plan::response_requests_revision(trimmed).is_none()
    {
        return None;
    }

    let is_negated_cue = |line: &str| -> bool {
        let low = line.to_lowercase();
        low.contains("không cần bổ sung")
            || low.contains("không có đề nghị")
            || low.contains("không đề nghị")
            || low.contains("không cần sửa")
            || low.contains("không có khuyến nghị")
            || low.contains("chưa có đề nghị")
            || low.contains("no fix needed")
            || low.contains("no further changes")
            || low.contains("no recommended fix")
            || low.contains("no proposed fix")
            || low.contains("nothing to fix")
    };

    let is_proposal_header_or_prefix = |line: &str| -> bool {
        if is_negated_cue(line) {
            return false;
        }
        let clean = clean_markdown_headline_line(line);
        let low = clean.to_lowercase();
        low.starts_with("đề nghị sửa")
            || low.starts_with("đề nghị:")
            || low.starts_with("đề nghị ")
            || low.starts_with("phạm vi nhỏ nhất")
            || low.starts_with("hướng xử lý")
            || low.starts_with("hướng khắc phục")
            || low.starts_with("khuyến nghị sửa")
            || low.starts_with("khuyến nghị:")
            || low.starts_with("cần da3 duyệt")
            || low.starts_with("cần mở phạm vi")
            || low.starts_with("minimal fix")
            || low.starts_with("recommended fix")
            || low.starts_with("proposed fix")
            || low.starts_with("fix proposal")
    };

    let lines: Vec<&str> = trimmed.lines().collect();
    let mut start_idx: Option<usize> = None;
    for (idx, ln) in lines.iter().enumerate() {
        if is_proposal_header_or_prefix(ln) {
            start_idx = Some(idx);
            break;
        }
    }

    let start = start_idx?;
    let mut extracted: Vec<&str> = Vec::new();
    for (offset, ln) in lines[start..].iter().enumerate() {
        let t_ln = ln.trim();
        let up_ln = t_ln.to_ascii_uppercase();
        if offset > 0 {
            // Stop before terminal VERDICT line or a subsequent unrelated Markdown heading
            if up_ln.starts_with("VERDICT:") || up_ln.starts_with("**VERDICT:") {
                break;
            }
            if t_ln.starts_with('#') && !is_proposal_header_or_prefix(t_ln) {
                break;
            }
        }
        extracted.push(*ln);
    }

    let section = extracted.join("\n").trim().to_string();
    if section.is_empty() || is_negated_cue(&section) {
        return None;
    }
    // If the extracted section is indistinguishable from the entire report AND there was only 1 non-verdict line,
    // check that it actually carries concrete proposal content (> 12 chars after label).
    let stripped_body = clean_markdown_headline_line(&section);
    if stripped_body.chars().count() < 14 {
        return None;
    }
    Some(section)
}

fn localized_turn_action_label(
    kind: OperationKind,
    attempt_idx: i32,
    total_attempts_on_op: usize,
    is_reassessment_marker: bool,
    vi: bool,
) -> String {
    if is_reassessment_marker {
        return if vi {
            "Tái đánh giá".to_string()
        } else {
            "Reassessment".to_string()
        };
    }
    let base = match (kind, vi) {
        (OperationKind::FrameTaskPrompt, true) => "Định khung kế hoạch",
        (OperationKind::FrameTaskPrompt, false) => "Frame Plan",
        (OperationKind::SurveyOrResearch, true) => "Khảo sát mã nguồn",
        (OperationKind::SurveyOrResearch, false) => "Survey",
        (OperationKind::ImplementChange, true) => "Thực thi bước",
        (OperationKind::ImplementChange, false) => "Implement",
        (OperationKind::ReviseImplementation, true) => "Sửa đổi thực thi",
        (OperationKind::ReviseImplementation, false) => "Revise",
        (OperationKind::IndependentVerification, true) => "Kiểm chứng",
        (OperationKind::IndependentVerification, false) => "Verification",
        (OperationKind::TechnicalReview, true) => "Đánh giá kỹ thuật",
        (OperationKind::TechnicalReview, false) => "Technical Review",
    };
    if total_attempts_on_op > 1 {
        if vi {
            format!("{} (Lần {})", base, attempt_idx.max(1))
        } else {
            format!("{} (Attempt {})", base, attempt_idx.max(1))
        }
    } else {
        base.to_string()
    }
}

fn classify_turn_outcome(
    kind: OperationKind,
    state: OperationState,
    report_or_summary: &str,
    vi: bool,
) -> (&'static str, &'static str, &'static str) {
    match state {
        OperationState::Completed => {
            if matches!(
                kind,
                OperationKind::IndependentVerification | OperationKind::TechnicalReview
            ) {
                if crate::orchestration::plan::response_requests_revision(report_or_summary).is_some()
                {
                    return (
                        "failed_check",
                        if vi { "Chưa đạt" } else { "Not Passed" },
                        "red",
                    );
                }
                if !report_or_summary.trim().is_empty() {
                    return (
                        "passed_check",
                        if vi { "Đạt kiểm tra" } else { "Passed" },
                        "green",
                    );
                }
            }
            (
                "turn_finished",
                if vi { "Lượt đã hoàn tất" } else { "Turn Finished" },
                "green",
            )
        }
        OperationState::Dispatching
        | OperationState::Running
        | OperationState::Verifying
        | OperationState::Recovering => (
            "running",
            if vi { "Đang chạy" } else { "Running" },
            "blue",
        ),
        OperationState::Interrupting | OperationState::Interrupted => (
            "interrupted",
            if vi { "Tạm dừng" } else { "Interrupted" },
            "amber",
        ),
        OperationState::Blocked | OperationState::Unknown => (
            "blocked",
            if vi { "Bị chặn" } else { "Blocked" },
            "amber",
        ),
        OperationState::Failed => (
            "failed",
            if vi { "Thất bại" } else { "Failed" },
            "red",
        ),
        OperationState::Cancelled => (
            "cancelled",
            if vi { "Đã hủy" } else { "Cancelled" },
            "gray",
        ),
        OperationState::Waiting | OperationState::Queued | OperationState::Ready | OperationState::Created => (
            "pending",
            if vi { "Đang chờ" } else { "Pending" },
            "gray",
        ),
    }
}

/// Pre-computes a compact fingerprint covering all inputs of `project_shared_workflow_group`
/// (excluding chat message bodies so streaming `TextDelta`s achieve 100% cache hit rate!).
fn compute_wf_group_cache_key(
    snap: &RuntimeSnapshot,
    viewed_tasks: &[&OrchestratedTask],
    focus_task: &OrchestratedTask,
    view_all_project_steps: bool,
    vi: bool,
) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    // Anchor cache key on the canonical workflow group (NOT per-step `focus_task.task_id`)
    // so multi-step workflows compute ONE projection instead of `K` redundant rebuilds (`O(G)` vs `O(N*K)`)!
    if let Some(anchor) = viewed_tasks.first() {
        anchor.task_id.hash(&mut h);
    } else {
        focus_task.task_id.hash(&mut h);
    }
    view_all_project_steps.hash(&mut h);
    vi.hash(&mut h);
    snap.orchestration.control.control_state.label().hash(&mut h);
    snap.orchestration.control.active_execution_op_id.hash(&mut h);
    snap.orchestration.control.active_task_id.hash(&mut h);
    snap.has_any_orchestration_busy().hash(&mut h);
    snap.v4_delegations.len().hash(&mut h);
    snap.v4_agent_messages.len().hash(&mut h);
    snap.v31.checkpoints.len().hash(&mut h);
    snap.v31.permission_requests.len().hash(&mut h);
    snap.blocked_tool_requests.len().hash(&mut h);
    for sl in &snap.slots {
        sl.connection_state.as_label().hash(&mut h);
    }
    disk_sha_completed_epoch().hash(&mut h);
    crate::runtime::streamlined_wf::git_probe_completed_epoch().hash(&mut h);
    crate::runtime::streamlined_wf::attachment_probe_completed_epoch().hash(&mut h);
    crate::runtime::streamlined_wf::manual_refresh_epoch().hash(&mut h);
    snap.codex_env.availability.as_ref().is_some_and(|a| a.available).hash(&mut h);
    snap.cached_fs.git_workspaces.len().hash(&mut h);
    snap.translations.len().hash(&mut h);
    snap.translating_keys.len().hash(&mut h);
    snap.translation_errors.len().hash(&mut h);
    snap.governance.approvals.len().hash(&mut h);
    for ap in &snap.governance.approvals {
        ap.approval_id.hash(&mut h);
        ap.status.label().hash(&mut h);
        ap.decided_at.hash(&mut h);
    }
    let order_indep_hash = |items: Vec<u64>| -> u64 {
        let mut acc: u64 = 0;
        for v in items {
            acc = acc.wrapping_add(v.wrapping_mul(0x9e3779b97f4a7c15));
        }
        acc
    };
    snap.streamlined.committed_hashes.len().hash(&mut h);
    order_indep_hash(
        snap.streamlined
            .committed_hashes
            .iter()
            .map(|(k, v)| {
                let mut kh = std::collections::hash_map::DefaultHasher::new();
                k.hash(&mut kh);
                v.hash(&mut kh);
                kh.finish()
            })
            .collect(),
    )
    .hash(&mut h);
    snap.streamlined.commit_errors.len().hash(&mut h);
    order_indep_hash(
        snap.streamlined
            .commit_errors
            .iter()
            .map(|(k, v)| {
                let mut kh = std::collections::hash_map::DefaultHasher::new();
                k.hash(&mut kh);
                v.hash(&mut kh);
                kh.finish()
            })
            .collect(),
    )
    .hash(&mut h);
    snap.streamlined.dismissed_commits.len().hash(&mut h);
    order_indep_hash(
        snap.streamlined
            .dismissed_commits
            .iter()
            .map(|k| {
                let mut kh = std::collections::hash_map::DefaultHasher::new();
                k.hash(&mut kh);
                kh.finish()
            })
            .collect(),
    )
    .hash(&mut h);
    snap.streamlined.codex_explanations.len().hash(&mut h);
    order_indep_hash(
        snap.streamlined
            .codex_explanations
            .iter()
            .map(|(k, v)| {
                let mut kh = std::collections::hash_map::DefaultHasher::new();
                k.hash(&mut kh);
                v.len().hash(&mut kh);
                kh.finish()
            })
            .collect(),
    )
    .hash(&mut h);
    snap.streamlined.forward_replans.len().hash(&mut h);
    order_indep_hash(
        snap.streamlined
            .forward_replans
            .iter()
            .map(|(k, v)| {
                let mut kh = std::collections::hash_map::DefaultHasher::new();
                k.hash(&mut kh);
                v.new_total_steps.hash(&mut kh);
                kh.finish()
            })
            .collect(),
    )
    .hash(&mut h);
    snap.v31.survey_target.hash(&mut h);
    snap.streamlined.light_analyses.len().hash(&mut h);
    order_indep_hash(
        snap.streamlined
            .light_analyses
            .iter()
            .map(|(k, v)| {
                let mut kh = std::collections::hash_map::DefaultHasher::new();
                k.hash(&mut kh);
                v.status.hash(&mut kh);
                v.analysis_vi.len().hash(&mut kh);
                kh.finish()
            })
            .collect(),
    )
    .hash(&mut h);
    snap.streamlined.rejected_permissions.len().hash(&mut h);
    order_indep_hash(
        snap.streamlined
            .rejected_permissions
            .iter()
            .map(|(k, v)| {
                let mut kh = std::collections::hash_map::DefaultHasher::new();
                k.hash(&mut kh);
                v.rejected_at_ms.hash(&mut kh);
                kh.finish()
            })
            .collect(),
    )
    .hash(&mut h);
    snap.streamlined.workflow_acceptances.len().hash(&mut h);
    order_indep_hash(
        snap.streamlined
            .workflow_acceptances
            .iter()
            .map(|(k, v)| {
                let mut kh = std::collections::hash_map::DefaultHasher::new();
                k.hash(&mut kh);
                v.status.hash(&mut kh);
                v.selected_video_id.hash(&mut kh);
                v.report_markdown.len().hash(&mut kh);
                v.evidence_files_count.hash(&mut kh);
                kh.finish()
            })
            .collect(),
    )
    .hash(&mut h);
    snap.streamlined.plan_adjustment_status.len().hash(&mut h);
    order_indep_hash(
        snap.streamlined
            .plan_adjustment_status
            .iter()
            .map(|(k, v)| {
                let mut kh = std::collections::hash_map::DefaultHasher::new();
                k.hash(&mut kh);
                v.hash(&mut kh);
                kh.finish()
            })
            .collect(),
    )
    .hash(&mut h);
    snap.v31.recovery_sessions.len().hash(&mut h);
    for r in &snap.v31.recovery_sessions {
        r.recovery_session_id.hash(&mut h);
        r.status.hash(&mut h);
        r.artifact_paths.len().hash(&mut h);
    }
    viewed_tasks.len().hash(&mut h);
    for t in viewed_tasks {
        t.task_id.hash(&mut h);
        t.state.label().hash(&mut h);
        t.updated_at.hash(&mut h);
        t.technical_accepted.hash(&mut h);
        t.user_accepted.hash(&mut h);
        t.reassessment_required.hash(&mut h);
        t.reassessment_completed.hash(&mut h);
        t.target_paths.hash(&mut h);
        t.blocker_reason.hash(&mut h);
        t.verified_digest_json.hash(&mut h);
    }
    snap.orchestration.operations.len().hash(&mut h);
    for o in &snap.orchestration.operations {
        if viewed_tasks.iter().any(|t| t.task_id == o.task_id) {
            o.operation_id.hash(&mut h);
            o.state.label().hash(&mut h);
            o.updated_at.hash(&mut h);
            o.candidate_fingerprint_json.hash(&mut h);
            o.evidence_summary.len().hash(&mut h);
            o.blocker_reason.hash(&mut h);
            o.dispatched_prompt.len().hash(&mut h);
        }
    }
    snap.orchestration.attempts.len().hash(&mut h);
    for a in &snap.orchestration.attempts {
        a.attempt_id.hash(&mut h);
        a.state.label().hash(&mut h);
        a.ended_at.hash(&mut h);
        a.outcome_summary.len().hash(&mut h);
    }
    for b in &snap.budgets {
        if b.key == "reassessment" {
            b.used.hash(&mut h);
            b.limit.hash(&mut h);
        }
    }
    h.finish()
}

fn shared_wf_group_cache() -> &'static Mutex<HashMap<u64, Arc<SharedWorkflowGroupProjection>>> {
    static CACHE: OnceLock<Mutex<HashMap<u64, Arc<SharedWorkflowGroupProjection>>>> =
        OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Zero-copy memoized wrapper returning `Arc<SharedWorkflowGroupProjection>` in `< 0.1 ms` on cache hit!
pub fn project_shared_workflow_group_cached(
    snap: &RuntimeSnapshot,
    project_tasks: &[&OrchestratedTask],
    active_task: Option<&OrchestratedTask>,
    view_all_project_steps: bool,
    vi: bool,
) -> Arc<SharedWorkflowGroupProjection> {
    let Some(focus_task) = active_task else {
        return Arc::new(SharedWorkflowGroupProjection {
            workflow_group_title: String::new(),
            completed_steps: 0,
            total_steps: 0,
            passed_steps_count: 0,
            attention_steps_count: 0,
            reverify_steps_count: 0,
            pending_steps_count: 0,
            attention_step_number: 0,
            attention_task_id: String::new(),
            attention_callout: String::new(),
            steps: Vec::new(),
        });
    };
    let viewed_tasks = collect_viewed_plan_tasks(project_tasks, focus_task, view_all_project_steps);
    #[cfg(not(test))]
    let use_group_cache = true;
    #[cfg(test)]
    let use_group_cache = WF_GROUP_CACHE_FORCE_IN_TEST.with(|c| c.get());
    if !use_group_cache {
        return Arc::new(project_shared_workflow_group_uncached(
            snap,
            &viewed_tasks,
            focus_task,
            view_all_project_steps,
            vi,
        ));
    }
    let key = compute_wf_group_cache_key(snap, &viewed_tasks, focus_task, view_all_project_steps, vi);
    if let Ok(g) = shared_wf_group_cache().lock() {
        if let Some(hit) = g.get(&key) {
            return Arc::clone(hit);
        }
    }
    let built = Arc::new(project_shared_workflow_group_uncached(
        snap,
        &viewed_tasks,
        focus_task,
        view_all_project_steps,
        vi,
    ));
    if let Ok(mut g) = shared_wf_group_cache().lock() {
        if g.len() > 256 {
            g.clear();
        }
        g.insert(key, Arc::clone(&built));
    }
    built
}

/// Authoritative single-source projection used by BOTH Windows Slint (`main.rs`) and iPhone SwiftUI (`dto.rs`).
pub fn project_shared_workflow_group(
    snap: &RuntimeSnapshot,
    project_tasks: &[&OrchestratedTask],
    active_task: Option<&OrchestratedTask>,
    view_all_project_steps: bool,
    vi: bool,
) -> SharedWorkflowGroupProjection {
    (*project_shared_workflow_group_cached(
        snap,
        project_tasks,
        active_task,
        view_all_project_steps,
        vi,
    ))
    .clone()
}

fn project_shared_workflow_group_uncached(
    snap: &RuntimeSnapshot,
    viewed_tasks: &[&OrchestratedTask],
    focus_task: &OrchestratedTask,
    view_all_project_steps: bool,
    vi: bool,
) -> SharedWorkflowGroupProjection {
    // P0-04: Pre-index operations by `task_id` and attempts by `operation_id` in ONE O(N) pass!
    let mut ops_by_task: HashMap<&str, Vec<&RuntimeOperation>> = HashMap::new();
    for o in &snap.orchestration.operations {
        ops_by_task.entry(o.task_id.as_str()).or_default().push(o);
    }
    for v in ops_by_task.values_mut() {
        v.sort_by_key(|o| o.sequence_order);
    }
    let mut attempts_by_op: HashMap<&str, Vec<&ExecutionAttempt>> = HashMap::new();
    for a in &snap.orchestration.attempts {
        attempts_by_op
            .entry(a.operation_id.as_str())
            .or_default()
            .push(a);
    }
    for v in attempts_by_op.values_mut() {
        v.sort_by_key(|a| a.attempt_index);
    }

    let digest_timeline =
        build_observed_file_digest_timeline_cached(&snap.orchestration.tasks, &snap.orchestration.operations);

    let is_running = matches!(
        snap.orchestration.control.control_state,
        OrchestrationControlState::Running
            | OrchestrationControlState::PauseRequested
            | OrchestrationControlState::CancelRequested
    ) || snap.orchestration.control.active_execution_op_id.is_some();
    let action_busy = snap.has_any_orchestration_busy();

    // Derive group title cleanly (prefer matched Codex plan proposal title if linked, else common group title / active task clean title)
    let group_title = if viewed_tasks.len() == 1 {
        humanize_original_step_title(&viewed_tasks[0].title)
    } else {
        let (_, clean_first) = strip_bracket_step_prefix(&viewed_tasks[0].title);
        if let Some(prefix) = extract_task_group_prefix(clean_first) {
            if view_all_project_steps {
                if vi {
                    format!("Toàn bộ quy trình đang mở ({} bước)", viewed_tasks.len())
                } else {
                    format!("All Open Project Steps ({} steps)", viewed_tasks.len())
                }
            } else {
                format!("{} — {}", prefix, humanize_original_step_title(&focus_task.title))
            }
        } else {
            humanize_original_step_title(&focus_task.title)
        }
    };

    let mut projected_steps = Vec::with_capacity(viewed_tasks.len());

    for (idx, task) in viewed_tasks.iter().enumerate() {
        let step_number = idx + 1;
        let task_ops: &[&RuntimeOperation] = ops_by_task
            .get(task.task_id.as_str())
            .map(Vec::as_slice)
            .unwrap_or(&[]);

        let needs_reassessment = task.reassessment_required && !task.reassessment_completed;
        let reassessment_budget_label = snap
            .budgets
            .iter()
            .find(|b| b.key == "reassessment")
            .map(|b| format!("{}/{}", b.used, clamp_shared_budget_limit(b.limit)))
            .unwrap_or_else(|| "0/2".to_string());
        let mut turns: Vec<MobileWorkflowTurnDto> = Vec::new();
        let mut turn_sort_keys: Vec<String> = Vec::new();

        for op in task_ops {
            let op_attempts: &[&ExecutionAttempt] = attempts_by_op
                .get(op.operation_id.as_str())
                .map(Vec::as_slice)
                .unwrap_or(&[]);

            let deps_done = op.depends_on_ops.iter().all(|dep| {
                task_ops
                    .iter()
                    .find(|p| p.operation_id == *dep)
                    .is_some_and(|p| p.state == OperationState::Completed)
            });
            let can_retry_op = !is_running
                && !action_busy
                && !needs_reassessment
                && op.stop_confirmed
                && deps_done
                && matches!(
                    op.state,
                    OperationState::Failed
                        | OperationState::Blocked
                        | OperationState::Interrupted
                        | OperationState::Cancelled
                );
            let (prompt_preview, prompt_truncated) =
                truncate_utf8_preview(&op.dispatched_prompt, INLINE_PROMPT_PREVIEW_MAX_BYTES);
            let routing_badge = if op.slot_id == SlotId::Codex {
                format!("{} · Codex Native", op.complexity_level)
            } else {
                format!(
                    "{} · {} · {}",
                    op.complexity_level,
                    if op.target_model.is_empty() { "standard" } else { &op.target_model },
                    if op.target_effort.is_empty() { "medium" } else { &op.target_effort }
                )
            };

            if !op_attempts.is_empty() {
                let total_atts = op_attempts.len();
                for (a_pos, att) in op_attempts.iter().enumerate() {
                    let is_latest_attempt = a_pos + 1 == total_atts;
                    let raw_att_report = if !att.outcome_summary.trim().is_empty() {
                        Some(att.outcome_summary.clone())
                    } else if !att.error_detail.trim().is_empty() {
                        Some(att.error_detail.clone())
                    } else if total_atts == 1 && !op.evidence_summary.trim().is_empty() {
                        // Safe 1-to-1 fallback ONLY when there is a single attempt on this operation_id!
                        // NEVER copy a newer operation report onto an older attempt when total_atts > 1!
                        Some(op.evidence_summary.clone())
                    } else if total_atts == 1 && !op.blocker_reason.trim().is_empty() {
                        Some(op.blocker_reason.clone())
                    } else {
                        None
                    };

                    let (has_report, report_text, report_truncated, missing_note) = match raw_att_report {
                        Some(txt) => {
                            let max_rep = if is_latest_attempt {
                                INLINE_TURN_REPORT_MAX_BYTES
                            } else {
                                INLINE_OLDER_TURN_REPORT_MAX_BYTES
                            };
                            let (bounded, was_trunc) = truncate_utf8_preview(&txt, max_rep);
                            (true, bounded, was_trunc, String::new())
                        }
                        None => (
                            false,
                            String::new(),
                            false,
                            if total_atts > 1 {
                                if vi {
                                    "Lượt chạy cũ trên cùng mã bước không lưu riêng nội dung báo cáo (không tự gắn báo cáo của lượt mới).".to_string()
                                } else {
                                    "Legacy attempt on shared operation_id has no separate saved report (never substitutes newer attempt report).".to_string()
                                }
                            } else if vi {
                                "Lượt này chưa ghi nhận báo cáo chi tiết.".to_string()
                            } else {
                                "No detailed report recorded for this turn.".to_string()
                            },
                        ),
                    };

                    let action_label = localized_turn_action_label(
                        op.kind,
                        att.attempt_index,
                        total_atts,
                        false,
                        vi,
                    );
                    let (outcome_kind, outcome_label, outcome_tone) =
                        classify_turn_outcome(op.kind, att.state, &report_text, vi);
                    let started_lbl = format_rfc3339_hhmm(&att.started_at, vi);
                    let ended_lbl = if !att.ended_at.trim().is_empty() {
                        format_rfc3339_hhmm(&att.ended_at, vi)
                    } else if att.state.is_in_flight() {
                        if vi { "Đang chạy".to_string() } else { "In flight".to_string() }
                    } else {
                        format_rfc3339_hhmm("", vi)
                    };
                    let display_time = if !att.ended_at.trim().is_empty() {
                        ended_lbl.clone()
                    } else {
                        started_lbl.clone()
                    };
                    let (headline, summary_line) = if has_report {
                        summarize_report_for_human(&report_text, &action_label, vi)
                    } else {
                        (action_label.clone(), missing_note.clone())
                    };

                    let ev_key = if has_report {
                        format!("ev_att:{}", att.attempt_id)
                    } else {
                        String::new()
                    };
                    let ev_hash = translation_source_hash(&report_text);
                    let legacy_op_ev_key = format!("ev:{}", op.operation_id);
                    let translated_vi = if has_report {
                        snap.translations
                            .get(&ev_key)
                            .filter(|r| r.source_hash == ev_hash && !r.translated_vi.trim().is_empty())
                            .or_else(|| {
                                if is_latest_attempt {
                                    snap.translations.get(&legacy_op_ev_key).filter(|r| {
                                        r.source_hash == ev_hash && !r.translated_vi.trim().is_empty()
                                    })
                                } else {
                                    None
                                }
                            })
                            .map(|r| r.translated_vi.clone())
                            .unwrap_or_default()
                    } else {
                        String::new()
                    };
                    let is_tr = (!ev_key.is_empty() && snap.translating_keys.contains(&ev_key))
                        || (is_latest_attempt && snap.translating_keys.contains(&legacy_op_ev_key));
                    let tr_err = snap
                        .translation_errors
                        .get(&ev_key)
                        .or_else(|| {
                            if is_latest_attempt {
                                snap.translation_errors.get(&legacy_op_ev_key)
                            } else {
                                None
                            }
                        })
                        .cloned()
                        .unwrap_or_default();

                    let sort_ts = if !att.started_at.trim().is_empty() {
                        att.started_at.clone()
                    } else if !att.ended_at.trim().is_empty() {
                        att.ended_at.clone()
                    } else {
                        format!("{:06}", op.sequence_order)
                    };
                    turn_sort_keys.push(format!("{}_{:06}_{:03}", sort_ts, op.sequence_order, att.attempt_index));
                    turns.push(MobileWorkflowTurnDto {
                        turn_id: format!("att:{}", att.attempt_id),
                        attempt_id: att.attempt_id.clone(),
                        operation_id: op.operation_id.clone(),
                        task_id: task.task_id.clone(),
                        attempt_index: att.attempt_index,
                        sequence_order: op.sequence_order,
                        kind: op.kind.as_str().to_string(),
                        action_label,
                        slot_id: att.slot_id.id_str().to_string(),
                        slot_name: att.slot_id.display_name().to_string(),
                        time_label: display_time,
                        started_time_label: started_lbl,
                        ended_time_label: ended_lbl,
                        outcome_kind: outcome_kind.to_string(),
                        outcome_label: outcome_label.to_string(),
                        outcome_tone: outcome_tone.to_string(),
                        headline,
                        summary_line,
                        has_report,
                        missing_report_note: missing_note,
                        report_text,
                        evidence_key: ev_key,
                        translated_report_vi: translated_vi,
                        is_translating: is_tr,
                        translation_error: tr_err,
                        prompt_text: prompt_preview.clone(),
                        prompt_truncated,
                        assembly_mode: op.assembly_mode.clone(),
                        is_blind_review: op.kind == OperationKind::IndependentVerification,
                        routing_badge: routing_badge.clone(),
                        routing_rationale: op.routing_rationale.clone(),
                        can_retry: is_latest_attempt && can_retry_op,
                        report_truncated,
                        turn_analysis: snap
                            .streamlined
                            .light_analyses
                            .get(&format!("turn:{}:{}", task.task_id, att.attempt_id))
                            .cloned(),
                    });
                }
            } else {
                // Operation with 0 ExecutionAttempts:
                // Include if it actually ran / failed / blocked / cancelled-with-note / in-flight,
                // OR if it has persisted evidence, while skipping unstarted queued revision triples so history stays honest!
                let should_show_unattempted = matches!(
                    op.state,
                    OperationState::Completed
                        | OperationState::Failed
                        | OperationState::Blocked
                        | OperationState::Interrupted
                        | OperationState::Cancelled
                        | OperationState::Unknown
                        | OperationState::Dispatching
                        | OperationState::Running
                        | OperationState::Verifying
                        | OperationState::Recovering
                ) || !op.evidence_summary.trim().is_empty();

                if should_show_unattempted {
                    let raw_rep = if !op.evidence_summary.trim().is_empty() {
                        Some(op.evidence_summary.clone())
                    } else if !op.blocker_reason.trim().is_empty() {
                        Some(op.blocker_reason.clone())
                    } else {
                        None
                    };
                    let (has_report, report_text, report_truncated, missing_note) = match raw_rep {
                        Some(txt) => {
                            let (bounded, was_trunc) =
                                truncate_utf8_preview(&txt, INLINE_TURN_REPORT_MAX_BYTES);
                            (true, bounded, was_trunc, String::new())
                        }
                        None => (
                            false,
                            String::new(),
                            false,
                            if op.state == OperationState::Cancelled {
                                if vi {
                                    "Lượt này đã bị hủy trước khi thực thi nên không có báo cáo kết quả.".to_string()
                                } else {
                                    "This operation was cancelled before execution, so no report exists.".to_string()
                                }
                            } else if vi {
                                "Dữ liệu lịch sử cũ không có bản ghi lượt (attempt) hoặc báo cáo chi tiết.".to_string()
                            } else {
                                "Legacy operation has no recorded attempt or report details.".to_string()
                            },
                        ),
                    };
                    let action_label = localized_turn_action_label(op.kind, 1, 1, false, vi);
                    let (outcome_kind, outcome_label, outcome_tone) =
                        classify_turn_outcome(op.kind, op.state, &report_text, vi);
                    let ts_lbl = format_rfc3339_hhmm(&op.updated_at, vi);
                    let (headline, summary_line) = if has_report {
                        summarize_report_for_human(&report_text, &action_label, vi)
                    } else {
                        (action_label.clone(), missing_note.clone())
                    };
                    let ev_key = if has_report {
                        format!("ev:{}", op.operation_id)
                    } else {
                        String::new()
                    };
                    let ev_hash = translation_source_hash(&report_text);
                    let translated_vi = if !ev_key.is_empty() {
                        snap.translations
                            .get(&ev_key)
                            .filter(|r| r.source_hash == ev_hash && !r.translated_vi.trim().is_empty())
                            .map(|r| r.translated_vi.clone())
                            .unwrap_or_default()
                    } else {
                        String::new()
                    };
                    let sort_ts = if !op.updated_at.trim().is_empty() {
                        op.updated_at.clone()
                    } else {
                        format!("{:06}", op.sequence_order)
                    };
                    turn_sort_keys.push(format!("{}_{:06}_001", sort_ts, op.sequence_order));
                    turns.push(MobileWorkflowTurnDto {
                        turn_id: format!("op:{}", op.operation_id),
                        attempt_id: String::new(),
                        operation_id: op.operation_id.clone(),
                        task_id: task.task_id.clone(),
                        attempt_index: 1,
                        sequence_order: op.sequence_order,
                        kind: op.kind.as_str().to_string(),
                        action_label,
                        slot_id: op.slot_id.id_str().to_string(),
                        slot_name: op.slot_id.display_name().to_string(),
                        time_label: ts_lbl.clone(),
                        started_time_label: format_rfc3339_hhmm(&op.created_at, vi),
                        ended_time_label: ts_lbl,
                        outcome_kind: outcome_kind.to_string(),
                        outcome_label: outcome_label.to_string(),
                        outcome_tone: outcome_tone.to_string(),
                        headline,
                        summary_line,
                        has_report,
                        missing_report_note: missing_note,
                        report_text,
                        evidence_key: ev_key.clone(),
                        translated_report_vi: translated_vi,
                        is_translating: !ev_key.is_empty() && snap.translating_keys.contains(&ev_key),
                        translation_error: snap
                            .translation_errors
                            .get(&ev_key)
                            .cloned()
                            .unwrap_or_default(),
                        prompt_text: prompt_preview,
                        prompt_truncated,
                        assembly_mode: op.assembly_mode.clone(),
                        is_blind_review: op.kind == OperationKind::IndependentVerification,
                        routing_badge,
                        routing_rationale: op.routing_rationale.clone(),
                        can_retry: can_retry_op,
                        report_truncated,
                        turn_analysis: snap
                            .streamlined
                            .light_analyses
                            .get(&format!("turn:{}:op:{}", task.task_id, op.operation_id))
                            .cloned(),
                    });
                }
            }
        }

        // Group Reassessment budget reservations under this original step!
        let mut reassess_res: Vec<_> = snap
            .orchestration
            .budget_reservations
            .iter()
            .filter(|r| {
                r.budget_key == "reassessment"
                    && r.operation_id == task.task_id
                    && r.state == BudgetReservationState::Consumed
            })
            .collect();
        reassess_res.sort_by(|a, b| a.created_at.cmp(&b.created_at));
        for (r_idx, res) in reassess_res.iter().enumerate() {
            let t_lbl = format_rfc3339_hhmm(&res.created_at, vi);
            let act_lbl = if reassess_res.len() > 1 {
                if vi {
                    format!("Tái đánh giá (Lần {})", r_idx + 1)
                } else {
                    format!("Reassessment (#{})", r_idx + 1)
                }
            } else if vi {
                "Tái đánh giá".to_string()
            } else {
                "Reassessment".to_string()
            };
            let note = if vi {
                format!(
                    "Đã ghi nhận tái đánh giá bắt buộc lúc {} (mã đặt chỗ ngân sách {}).",
                    t_lbl, res.reservation_id
                )
            } else {
                format!(
                    "Recorded mandatory reassessment at {} (reservation {}).",
                    t_lbl, res.reservation_id
                )
            };
            let sort_ts = if !res.created_at.trim().is_empty() {
                res.created_at.clone()
            } else {
                format!("999999_{:03}", r_idx)
            };
            turn_sort_keys.push(format!("{}_990000_{:03}", sort_ts, r_idx));
            turns.push(MobileWorkflowTurnDto {
                turn_id: format!("reassess:{}", res.reservation_id),
                attempt_id: String::new(),
                operation_id: String::new(),
                task_id: task.task_id.clone(),
                attempt_index: (r_idx + 1) as i32,
                sequence_order: 9_000 + (r_idx as i32),
                kind: "reassessment".to_string(),
                action_label: act_lbl.clone(),
                slot_id: "user".to_string(),
                slot_name: if vi { "Người dùng".to_string() } else { "Operator".to_string() },
                time_label: t_lbl.clone(),
                started_time_label: t_lbl.clone(),
                ended_time_label: t_lbl,
                outcome_kind: "turn_finished".to_string(),
                outcome_label: if vi { "Đã ghi nhận".to_string() } else { "Recorded".to_string() },
                outcome_tone: "amber".to_string(),
                headline: act_lbl,
                summary_line: note.clone(),
                has_report: true,
                missing_report_note: String::new(),
                report_text: note,
                report_truncated: false,
                turn_analysis: None,
                evidence_key: String::new(),
                translated_report_vi: String::new(),
                is_translating: false,
                translation_error: String::new(),
                prompt_text: String::new(),
                prompt_truncated: false,
                assembly_mode: String::new(),
                is_blind_review: false,
                routing_badge: String::new(),
                routing_rationale: String::new(),
                can_retry: false,
            });
        }

        // Sort all turns chronologically under the original step
        let mut paired: Vec<(String, MobileWorkflowTurnDto)> =
            turn_sort_keys.into_iter().zip(turns).collect();
        paired.sort_by(|a, b| a.0.cmp(&b.0));
        let mut turns: Vec<MobileWorkflowTurnDto> = paired.into_iter().map(|(_, t)| t).collect();

        // Determine truthful original-step classification across both platforms:
        // Distinguish:
        // - "user_accepted" -> "Đã nghiệm thu"
        // - "passed" -> "Đạt kiểm tra"
        // - "needs_reverify" -> "Cần kiểm tra lại" (preserves prior acceptance history!)
        // - "needs_attention" -> "Cần bạn xử lý"
        // - "running" -> "Đang chạy"
        // - "turn_finished" -> "Lượt đã hoàn tất" (e.g. Implement ran, awaiting verification)
        // - "pending" -> "Đang chờ"
        let post_verify_eval = evaluate_post_verification_evidence(
            task,
            &task_ops,
            &snap.orchestration.tasks,
            &snap.orchestration.operations,
            &digest_timeline,
        );
        let has_in_flight = task_ops.iter().any(|o| o.state.is_in_flight());
        let has_halted_op = task_ops.iter().any(|o| {
            matches!(
                o.state,
                OperationState::Blocked
                    | OperationState::Failed
                    | OperationState::Unknown
                    | OperationState::Interrupted
            ) || o.waiting_reason.is_some()
        });
        let latest_ver_op = task_ops
            .iter()
            .rev()
            .find(|o| {
                o.state == OperationState::Completed
                    && matches!(
                        o.kind,
                        OperationKind::IndependentVerification | OperationKind::TechnicalReview
                    )
            })
            .copied();
        let latest_ver_failed = latest_ver_op.is_some_and(|o| {
            crate::orchestration::plan::response_requests_revision(&o.evidence_summary).is_some()
        });
        let has_passing_verification = task.technical_accepted
            || task.user_accepted
            || task_ops.iter().any(|o| {
                o.state == OperationState::Completed
                    && o.kind == OperationKind::IndependentVerification
                    && crate::orchestration::plan::response_requests_revision(&o.evidence_summary)
                        .is_none()
            });

        let mut prior_acceptance_note = String::new();
        if task.user_accepted {
            let at_lbl = format_rfc3339_hhmm(&task.updated_at, vi);
            prior_acceptance_note = if vi {
                format!("Lịch sử nghiệm thu: Bạn đã nghiệm thu bước này lúc {} (Codex đã duyệt kỹ thuật).", at_lbl)
            } else {
                format!("Acceptance history: User accepted at {} (Codex technically approved).", at_lbl)
            };
        } else if task.technical_accepted {
            let at_lbl = format_rfc3339_hhmm(&task.updated_at, vi);
            prior_acceptance_note = if vi {
                format!("Lịch sử duyệt trước: Codex đã duyệt kỹ thuật lúc {}.", at_lbl)
            } else {
                format!("Prior review history: Codex technically approved at {}.", at_lbl)
            };
        }

        let checking_disk_evidence = has_passing_verification
            && matches!(post_verify_eval, PostVerificationStatus::PendingDiskVerification);
        let requires_reverify_now = has_passing_verification
            && !matches!(
                post_verify_eval,
                PostVerificationStatus::IntactVerifiedDigest
                    | PostVerificationStatus::PendingDiskVerification
            );

        let (status_kind, status_label, status_tone, counts_as_passed, needs_attention, needs_reverify) =
            if has_in_flight {
                (
                    "running",
                    if vi { "Đang chạy" } else { "Running" },
                    "blue",
                    false,
                    false,
                    false,
                )
            } else if task.user_accepted
                && task.state == TaskState::Completed
                && !checking_disk_evidence
                && !requires_reverify_now
            {
                // Explicit user acceptance / DA3 force-pass ALWAYS takes precedence over older failed turns!
                (
                    "user_accepted",
                    if vi { "Đã nghiệm thu" } else { "User Accepted" },
                    "green",
                    true,
                    false,
                    false,
                )
            } else if needs_reassessment
                || matches!(
                    task.state,
                    TaskState::Blocked | TaskState::Failed | TaskState::SuspendedQuota
                )
                || has_halted_op
                || latest_ver_failed
            {
                (
                    "needs_attention",
                    if vi { "Cần bạn xử lý" } else { "Needs Your Action" },
                    "amber",
                    false,
                    true,
                    false,
                )
            } else if checking_disk_evidence {
                (
                    "checking_evidence",
                    if vi { "Đang đối chiếu tệp" } else { "Verifying Files" },
                    "blue",
                    false,
                    false,
                    false,
                )
            } else if requires_reverify_now {
                // Either related target file(s) changed afterwards (`ConfirmedModified`) OR legacy `< v8` step
                // lacks a verification digest baseline (`LegacyMissingBaselineNoModificationProof`).
                // Never assume a hash change, missing baseline, or typecheck means PASS -> require re-verification while keeping prior acceptance note!
                (
                    "needs_reverify",
                    if vi { "Cần kiểm tra lại" } else { "Needs Re-verification" },
                    "amber",
                    false,
                    false,
                    true,
                )
            } else if task.user_accepted && task.state == TaskState::Completed {
                (
                    "user_accepted",
                    if vi { "Đã nghiệm thu" } else { "User Accepted" },
                    "green",
                    true,
                    false,
                    false,
                )
            } else if has_passing_verification
                && (task.technical_accepted
                    || matches!(
                        task.state,
                        TaskState::Accepted
                            | TaskState::WaitingTechnicalAcceptance
                            | TaskState::Completed
                    ))
            {
                (
                    "passed",
                    if vi { "Đạt kiểm tra" } else { "Verified" },
                    "green",
                    true,
                    false,
                    false,
                )
            } else if turns.iter().any(|t| t.outcome_kind == "turn_finished") {
                (
                    "turn_finished",
                    if vi { "Lượt đã hoàn tất" } else { "Turn Finished" },
                    "blue",
                    false,
                    false,
                    false,
                )
            } else {
                (
                    "pending",
                    if vi { "Đang chờ" } else { "Pending" },
                    "gray",
                    false,
                    false,
                    false,
                )
            };

        // Find the most informative diagnostic turn (latest failed verification/review, or latest blocked/completed turn)
        let diagnostic_turn = turns
            .iter()
            .rev()
            .find(|t| t.outcome_kind == "failed_check" && t.has_report)
            .or_else(|| {
                turns
                    .iter()
                    .rev()
                    .find(|t| matches!(t.outcome_kind.as_str(), "blocked" | "failed") && t.has_report)
            })
            .or_else(|| turns.iter().rev().find(|t| t.has_report))
            .or_else(|| turns.last());

        let (latest_actor, latest_time_label, latest_turn_id) = match diagnostic_turn {
            Some(dt) => (
                dt.slot_name.clone(),
                dt.time_label.clone(),
                dt.turn_id.clone(),
            ),
            None => (
                task.executor_slot.display_name().to_string(),
                format_rfc3339_hhmm(&task.updated_at, vi),
                String::new(),
            ),
        };

        // Concrete fix proposal check:
        // ONLY active when the step CURRENTLY needs user action (`needs_attention`) AND the current
        // unresolved diagnostic turn (after any earlier passing verification) has an isolated fix proposal section!
        // Old resolved proposals from prior turns or passing reports with `"không cần bổ sung"` NEVER trigger this!
        let proposal_turn = if needs_attention {
            diagnostic_turn.and_then(|dt| {
                if matches!(dt.outcome_kind.as_str(), "failed_check" | "blocked" | "failed") {
                    extract_concrete_fix_proposal(&dt.report_text)
                        .map(|txt| (dt.turn_id.clone(), txt))
                } else {
                    None
                }
            })
        } else {
            None
        };
        let (has_fix_proposal, fix_proposal_turn_id, fix_proposal_text) = match proposal_turn {
            Some((tid, txt)) => (true, tid, txt),
            None => (false, String::new(), String::new()),
        };

        let (issue_headline, issue_detail, impact_summary, action_needed) = if needs_attention {
            let (h, d) = match diagnostic_turn {
                Some(dt) if dt.has_report => summarize_report_for_human(&dt.report_text, &dt.headline, vi),
                _ if !task.blocker_reason.trim().is_empty() => {
                    summarize_report_for_human(&task.blocker_reason, status_label, vi)
                }
                _ => (
                    if vi {
                        "Bước này đang dừng chờ xử lý".to_string()
                    } else {
                        "This step is paused awaiting action".to_string()
                    },
                    String::new(),
                ),
            };
            let impact = if vi {
                if viewed_tasks.len() > step_number {
                    format!(
                        "Chặn các bước phụ thuộc từ bước {} trở đi; tiến độ bước đạt không tăng cho tới khi kiểm chứng đạt.",
                        step_number + 1
                    )
                } else {
                    "Bước cuối của nhóm quy trình chưa đạt kiểm chứng; chưa thể chốt hoàn tất nhóm.".to_string()
                }
            } else {
                "Downstream steps remain gated until verification passes.".to_string()
            };
            let act = if needs_reassessment {
                if vi {
                    format!(
                        "Đã lặp {} lượt sửa liên tiếp chưa đạt. Hãy xem báo cáo/đề nghị sửa để mở phạm vi hoặc hướng dẫn trước khi tái đánh giá.",
                        task.consecutive_revision_failures.max(1)
                    )
                } else {
                    "Review report/fix proposal before recording reassessment.".to_string()
                }
            } else if vi {
                "Xem báo cáo chi tiết của lượt kiểm tra và quyết định cấp quyền, điều chỉnh phạm vi hoặc chạy lại.".to_string()
            } else {
                "Inspect the turn report and decide how to proceed.".to_string()
            };
            (h, d, impact, act)
        } else if checking_disk_evidence {
            let h = if vi {
                "Đang đối chiếu tệp".to_string()
            } else {
                "Verifying files against digest".to_string()
            };
            let d = if vi {
                "Đang băm SHA-256 ở nền để đối chiếu tệp trên đĩa với mốc kiểm chứng. Cửa sổ vẫn thao tác bình thường trong lúc đối chiếu.".to_string()
            } else {
                "Streaming SHA-256 in the background to verify disk files against the verified digest.".to_string()
            };
            let impact = if !prior_acceptance_note.is_empty() {
                if vi {
                    format!("{} Chưa tính vào số bước đạt cho tới khi đối chiếu tệp hoàn tất.", prior_acceptance_note)
                } else {
                    format!("{} Not yet counted as passed until file verification completes.", prior_acceptance_note)
                }
            } else if vi {
                "Chưa tính vào số bước đạt cho tới khi đối chiếu tệp hoàn tất.".to_string()
            } else {
                "Not yet counted as passed until file verification completes.".to_string()
            };
            let act = if vi {
                "Chờ đối chiếu tệp hoàn tất.".to_string()
            } else {
                "Wait for file verification to finish.".to_string()
            };
            (h, d, impact, act)
        } else if needs_reverify {
            match &post_verify_eval {
                PostVerificationStatus::ConfirmedModified(changed_files) => {
                    let files_list = changed_files.join(", ");
                    let h = if vi {
                        format!(
                            "Đã xác nhận {} tệp liên quan thay đổi sau kiểm chứng",
                            changed_files.len()
                        )
                    } else {
                        format!(
                            "Confirmed {} related file(s) modified after verification",
                            changed_files.len()
                        )
                    };
                    let d = if vi {
                        format!(
                            "Tệp đã thay đổi sau mốc kiểm tra/nghiệm thu: {}.",
                            truncate_single_line(&files_list, 150)
                        )
                    } else {
                        format!(
                            "Modified after verification/acceptance: {}.",
                            truncate_single_line(&files_list, 150)
                        )
                    };
                    let impact = if vi {
                        "Bằng chứng kiểm chứng cũ không còn khớp bản hiện tại; bước này tạm loại khỏi số bước đạt nhưng vẫn giữ nguyên lịch sử nghiệm thu trước.".to_string()
                    } else {
                        "Prior verification no longer matches current files; excluded from current passed steps while preserving prior acceptance history.".to_string()
                    };
                    let act = if vi {
                        "Cần chạy kiểm chứng lại trên bản tệp hiện tại.".to_string()
                    } else {
                        "Re-verify against current file versions.".to_string()
                    };
                    (h, d, impact, act)
                }
                PostVerificationStatus::MissingTargetFiles(missing_files) => {
                    let files_list = missing_files.join(", ");
                    let h = if vi {
                        "Không tìm thấy tệp để đối chiếu".to_string()
                    } else {
                        "Target file(s) missing for verification".to_string()
                    };
                    let d = if vi {
                        format!(
                            "Tệp mục tiêu không còn trên đĩa để đối chiếu dấu vân tay: {}.",
                            truncate_single_line(&files_list, 150)
                        )
                    } else {
                        format!(
                            "Target file(s) no longer found on disk for digest verification: {}.",
                            truncate_single_line(&files_list, 150)
                        )
                    };
                    let impact = if vi {
                        "Không thể xác nhận bản hiện tại khớp mốc kiểm chứng; bước này tạm loại khỏi số bước đạt nhưng vẫn giữ nguyên lịch sử nghiệm thu trước.".to_string()
                    } else {
                        "Cannot confirm current files match verified digest; excluded from passed count while preserving prior acceptance history.".to_string()
                    };
                    let act = if vi {
                        "Kiểm tra lại tệp bị thiếu và chạy kiểm chứng lại.".to_string()
                    } else {
                        "Restore or inspect missing file(s) and re-verify.".to_string()
                    };
                    (h, d, impact, act)
                }
                PostVerificationStatus::UnreadableTargetFiles(unreadable_files) => {
                    let files_list = unreadable_files.join(", ");
                    let h = if vi {
                        "Không đọc được tệp để đối chiếu".to_string()
                    } else {
                        "Unable to read target file(s) for verification".to_string()
                    };
                    let d = if vi {
                        format!(
                            "Tệp đang bị khóa hoặc không có quyền đọc khi đối chiếu dấu vân tay: {}.",
                            truncate_single_line(&files_list, 150)
                        )
                    } else {
                        format!(
                            "Target file(s) locked or unreadable during digest verification: {}.",
                            truncate_single_line(&files_list, 150)
                        )
                    };
                    let impact = if vi {
                        "Chưa thể xác nhận nội dung tệp hiện tại; bước này tạm loại khỏi số bước đạt nhưng vẫn giữ nguyên lịch sử nghiệm thu trước.".to_string()
                    } else {
                        "Cannot verify current file content while unreadable; excluded from passed count while preserving prior acceptance history.".to_string()
                    };
                    let act = if vi {
                        "Đóng ứng dụng đang khóa tệp hoặc cấp quyền đọc rồi làm mới/kiểm chứng lại.".to_string()
                    } else {
                        "Unlock or grant read access to the file(s), then refresh or re-verify.".to_string()
                    };
                    (h, d, impact, act)
                }
                PostVerificationStatus::LegacyMissingBaseline { newer_mtime_files } => {
                    let targets_lbl = if task.target_paths.is_empty() {
                        "—".to_string()
                    } else {
                        truncate_single_line(&task.target_paths.join(", "), 140)
                    };
                    let h = if vi {
                        "Thiếu bằng chứng dấu vân tay tệp lúc kiểm tra trước".to_string()
                    } else {
                        "Missing verification file-fingerprint baseline from legacy record".to_string()
                    };
                    let d = if !newer_mtime_files.is_empty() {
                        let mtime_lbl = truncate_single_line(&newer_mtime_files.join(", "), 120);
                        if vi {
                            format!(
                                "Tệp ({}) có giờ sửa trên đĩa mới hơn mốc kiểm tra nhưng dữ liệu cũ thiếu mã băm đối chiếu nên chưa thể xác nhận nội dung có thay đổi hay không.",
                                mtime_lbl
                            )
                        } else {
                            format!(
                                "Files ({}) have a newer disk mtime than verification, but legacy record lacks a SHA-256 baseline to confirm whether content changed.",
                                mtime_lbl
                            )
                        }
                    } else if vi {
                        format!(
                            "Dữ liệu lịch sử cũ chưa lưu mã băm lúc kiểm tra cho ({}) nên chưa đủ căn cứ xác nhận bản hiện tại còn nguyên vẹn (chưa ghi nhận bằng chứng nội dung tệp bị sửa sau mốc duyệt).",
                            targets_lbl
                        )
                    } else {
                        format!(
                            "Legacy record lacks verification SHA-256 baseline for ({}) — insufficient evidence to confirm current files match (no confirmed post-approval content change).",
                            targets_lbl
                        )
                    };
                    let impact = if vi {
                        "Chưa tính vào số bước đạt hiện tại do thiếu dấu vân tay đối chứng; lịch sử nghiệm thu trước vẫn được giữ nguyên.".to_string()
                    } else {
                        "Excluded from current passed count due to missing baseline fingerprint; prior acceptance history is preserved.".to_string()
                    };
                    let act = if vi {
                        "Chạy kiểm chứng lại để ghi nhận dấu vân tay SHA-256 cho bản hiện tại.".to_string()
                    } else {
                        "Run verification to record a SHA-256 baseline for the current files.".to_string()
                    };
                    (h, d, impact, act)
                }
                PostVerificationStatus::IntactVerifiedDigest
                | PostVerificationStatus::PendingDiskVerification => {
                    (String::new(), String::new(), String::new(), String::new())
                }
            }
        } else if counts_as_passed {
            let (h, d) = match diagnostic_turn {
                Some(dt) if dt.has_report => summarize_report_for_human(&dt.report_text, status_label, vi),
                _ => (status_label.to_string(), task.objective.clone()),
            };
            let impact = if !prior_acceptance_note.is_empty() {
                prior_acceptance_note.clone()
            } else if vi {
                "Dấu vân tay tệp trên đĩa khớp với bản đã kiểm chứng.".to_string()
            } else {
                "File fingerprints match the verified snapshot.".to_string()
            };
            let act = if !task.user_accepted {
                if vi {
                    "Sẵn sàng để bạn bấm Nghiệm thu cuối khi muốn chốt bước.".to_string()
                } else {
                    "Ready for your final User Acceptance.".to_string()
                }
            } else if vi {
                "Không còn việc chờ xử lý ở bước này.".to_string()
            } else {
                "No pending action required.".to_string()
            };
            (h, d, impact, act)
        } else {
            (
                humanize_original_step_title(&task.title),
                truncate_single_line(&task.objective, 170),
                if vi {
                    "Đang chờ hoàn tất các bước trước hoặc chờ bấm chạy.".to_string()
                } else {
                    "Waiting for preceding steps or dispatch.".to_string()
                },
                if vi {
                    "Chưa cần bạn can thiệp.".to_string()
                } else {
                    "No manual action needed yet.".to_string()
                },
            )
        };

        // Project official flowcard scope-expansion approval state (`modify_task_target_scope`)
        let scope_expansion: Option<MobileScopeExpansionDto> = {
            let matching: Vec<&crate::governance::ApprovalRecord> = snap
                .governance
                .approvals
                .iter()
                .filter(|a| {
                    a.action_kind == "modify_task_target_scope" && a.task_id == task.task_id
                })
                .collect();
            let step_already_settled = counts_as_passed
                || matches!(
                    task.state,
                    TaskState::Completed | TaskState::Cancelled | TaskState::Accepted
                );
            let chosen = matching
                .iter()
                .find(|a| {
                    a.status == crate::governance::ApprovalStatus::Pending && !step_already_settled
                })
                .or_else(|| {
                    matching.iter().find(|a| {
                        if a.status != crate::governance::ApprovalStatus::Approved
                            || step_already_settled
                        {
                            return false;
                        }
                        // Only keep Approved scope expansion active while its repair op has NOT yet been dispatched!
                        let consumed = a
                            .conditions
                            .iter()
                            .find_map(|c| {
                                crate::orchestration::plan::ScopeExpansionMetadata::decode_from_description(
                                    &c.description,
                                )
                            })
                            .and_then(|m| m.repair_dispatched_op_id)
                            .is_some();
                        !consumed
                    })
                })
                .or_else(|| {
                    matching.iter().find(|a| {
                        a.status == crate::governance::ApprovalStatus::Rejected
                            && !step_already_settled
                    })
                })
                .copied();
            let any_in_flight = snap.orchestration.control.active_execution_op_id.is_some()
                || snap
                    .orchestration
                    .operations
                    .iter()
                    .any(|o| o.state.is_in_flight())
                || snap.has_any_orchestration_busy();

            if let Some(ap) = chosen {
                let meta = ap
                    .conditions
                    .iter()
                    .find_map(|c| {
                        crate::orchestration::plan::ScopeExpansionMetadata::decode_from_description(
                            &c.description,
                        )
                    })
                    .unwrap_or_default();
                let mut proposed: Vec<String> = ap
                    .conditions
                    .iter()
                    .flat_map(|c| c.allowed_path_prefixes.iter().cloned())
                    .map(|p| crate::orchestration::plan::split_scope_path_and_line(&p).0)
                    .filter(|p| !p.is_empty())
                    .collect();
                proposed.dedup();
                let current_paths = task.target_paths.clone();
                let mut after_paths = current_paths.clone();
                for p in &proposed {
                    if !after_paths.iter().any(|e| e.eq_ignore_ascii_case(p)) {
                        after_paths.push(p.clone());
                    }
                }
                let saved_paths = if !meta.saved_paths.is_empty() {
                    meta.saved_paths.clone()
                } else {
                    current_paths.clone()
                };
                let candidate_paths = if !meta.candidate_paths.is_empty() {
                    meta.candidate_paths.clone()
                } else {
                    proposed.clone()
                };
                let selection_mode = if !meta.selection_mode.is_empty() {
                    meta.selection_mode.clone()
                } else if candidate_paths.len() > 1 {
                    "choose_candidates".to_string()
                } else if candidate_paths.is_empty() {
                    "workspace_picker".to_string()
                } else {
                    "prefilled".to_string()
                };
                let evidence_refs: Vec<MobileScopeEvidenceRefDto> = if !meta.evidence_refs.is_empty() {
                    meta.evidence_refs
                        .iter()
                        .map(|r| MobileScopeEvidenceRefDto {
                            path: r.path.clone(),
                            line: r.line,
                            display_label: if r.display_label.is_empty() {
                                crate::orchestration::plan::ScopeEvidenceRef::from_path_and_line(
                                    &r.path, r.line,
                                )
                                .display_label
                            } else {
                                r.display_label.clone()
                            },
                        })
                        .collect()
                } else {
                    proposed
                        .iter()
                        .map(|p| MobileScopeEvidenceRefDto {
                            path: p.clone(),
                            line: None,
                            display_label: p.clone(),
                        })
                        .collect()
                };
                let source_kind = if meta.source.is_empty() {
                    "structured_block".to_string()
                } else {
                    meta.source.clone()
                };
                let source_label = match source_kind.as_str() {
                    "structured_block" => "Đề nghị có cấu trúc từ báo cáo kiểm chứng".to_string(),
                    "legacy_report_proposal" => "Trích xuất từ đề nghị sửa trong báo cáo kiểm chứng".to_string(),
                    "workspace_picker" => "Chọn từ bộ chọn tệp workspace (DA3)".to_string(),
                    "manual_flowcard" => "Người dùng (DA3) chọn trên flowcard".to_string(),
                    _ => "Yêu cầu mở rộng phạm vi (DA3)".to_string(),
                };
                let status_str = ap.status.as_str().to_string();
                let (st_label, st_tone) = match ap.status {
                    crate::governance::ApprovalStatus::Pending => (
                        if vi {
                            if selection_mode == "choose_candidates" && candidate_paths.len() > 1 {
                                format!("Chờ chọn tệp bổ sung ({} ứng viên)", candidate_paths.len())
                            } else {
                                format!("Chờ duyệt thêm {} tệp", proposed.len().max(1))
                            }
                        } else {
                            format!("Awaiting Approval (+{} file(s))", proposed.len().max(1))
                        },
                        "amber".to_string(),
                    ),
                    crate::governance::ApprovalStatus::Approved => (
                        if vi {
                            format!("Đã lưu phạm vi · {} tệp", current_paths.len())
                        } else {
                            format!("Scope Saved · {} files", current_paths.len())
                        },
                        "emerald".to_string(),
                    ),
                    crate::governance::ApprovalStatus::Rejected => (
                        if vi {
                            "Đã từ chối mở rộng phạm vi".to_string()
                        } else {
                            "Scope Expansion Rejected".to_string()
                        },
                        "amber".to_string(),
                    ),
                    crate::governance::ApprovalStatus::Consumed => (
                        if vi {
                            format!("Đã chạy bước sửa · {} tệp", current_paths.len())
                        } else {
                            format!("Repair Dispatched · {} files", current_paths.len())
                        },
                        "gray".to_string(),
                    ),
                    _ => (ap.status.label().to_string(), "gray".to_string()),
                };
                let score_badge = meta.score_badge.clone().unwrap_or_default();
                let passed_summary = if !meta.passed_summary.trim().is_empty() {
                    meta.passed_summary.clone()
                } else if !score_badge.is_empty() {
                    format!("{} ca kiểm thử đạt.", score_badge)
                } else {
                    String::new()
                };
                let failure_reason = if !meta.failure_reason.trim().is_empty() {
                    meta.failure_reason.clone()
                } else if !meta.summary.trim().is_empty() {
                    meta.summary.clone()
                } else {
                    ap.requested_reason.clone()
                };
                let updated_src = if !ap.decided_at.is_empty() {
                    &ap.decided_at
                } else {
                    &ap.created_at
                };
                Some(MobileScopeExpansionDto {
                    approval_id: ap.approval_id.clone(),
                    status: status_str,
                    status_label: st_label,
                    status_tone: st_tone,
                    source: source_kind,
                    source_label,
                    proposer_label: if meta.proposer_label.is_empty() {
                        "Carbon · lượt kiểm chứng tương ứng".to_string()
                    } else {
                        meta.proposer_label.clone()
                    },
                    detected_step_label: if meta.detected_step_label.is_empty() {
                        "Kiểm chứng độc lập (Carbon)".to_string()
                    } else {
                        meta.detected_step_label.clone()
                    },
                    source_op_id: meta.source_op_id.clone().unwrap_or_default(),
                    score_badge,
                    summary: if meta.summary.is_empty() {
                        failure_reason.clone()
                    } else {
                        meta.summary.clone()
                    },
                    passed_summary,
                    failure_reason,
                    reason: ap.requested_reason.clone(),
                    evidence_excerpt: if meta.evidence_excerpt.is_empty() {
                        ap.requested_reason.clone()
                    } else {
                        meta.evidence_excerpt.clone()
                    },
                    evidence_refs,
                    candidate_paths,
                    selection_mode,
                    next_step_note: if meta.next_step_note.is_empty() {
                        "Neon sửa trong phạm vi đã lưu → Carbon kiểm chứng độc lập → Codex duyệt kỹ thuật.".to_string()
                    } else {
                        meta.next_step_note.clone()
                    },
                    current_paths,
                    proposed_add_paths: proposed,
                    after_paths,
                    saved_paths,
                    can_approve_da3: ap.status == crate::governance::ApprovalStatus::Pending
                        && !any_in_flight,
                    can_run_repair_step: ap.status == crate::governance::ApprovalStatus::Approved
                        && !any_in_flight
                        && !snap.orchestration.control.manual_pause_active
                        && !needs_reassessment,
                    repair_dispatched_op_id: meta
                        .repair_dispatched_op_id
                        .clone()
                        .unwrap_or_default(),
                    updated_at_label: format_rfc3339_hhmm(updated_src, vi),
                    decision_note: ap.decision_note.clone(),
                })
            } else if !matches!(task.state, TaskState::Completed | TaskState::Cancelled) {
                // Historical blocked/revising task without an approval record yet: inspect latest
                // verification/review OR blocked/failed implementation turn for explicit scope edit proposals (zero disk I/O).
                let latest_rev_op = task_ops
                    .iter()
                    .rev()
                    .find(|o| {
                        let txt_is_rev = crate::orchestration::plan::response_requests_revision(
                            &o.evidence_summary,
                        )
                        .is_some()
                            || o.evidence_summary.to_ascii_lowercase().contains("target scope")
                            || o.evidence_summary.to_ascii_lowercase().contains("cần cấp thêm")
                            || o.blocker_reason.to_ascii_lowercase().contains("target scope")
                            || o.blocker_reason.to_ascii_lowercase().contains("cần cấp thêm");
                        (o.state == OperationState::Completed
                            && matches!(
                                o.kind,
                                OperationKind::IndependentVerification | OperationKind::TechnicalReview
                            )
                            && txt_is_rev)
                            || (matches!(
                                o.state,
                                OperationState::Blocked | OperationState::Failed | OperationState::Completed
                            ) && matches!(
                                o.kind,
                                OperationKind::ImplementChange | OperationKind::ReviseImplementation
                            ) && txt_is_rev)
                    });
                latest_rev_op.and_then(|op| {
                    let combined_txt = if op.evidence_summary.trim().is_empty() {
                        op.blocker_reason.clone()
                    } else if op.blocker_reason.trim().is_empty() {
                        op.evidence_summary.clone()
                    } else {
                        format!("{}\n{}", op.blocker_reason, op.evidence_summary)
                    };
                    let leg = crate::orchestration::plan::extract_legacy_scope_expansion_proposal(
                        &combined_txt,
                        &task.target_paths,
                    )?;
                    let current_paths = task.target_paths.clone();
                    let proposed = leg.candidate_paths.clone();
                    let mut after_paths = current_paths.clone();
                    for p in &proposed {
                        if !after_paths.iter().any(|e| e.eq_ignore_ascii_case(p)) {
                            after_paths.push(p.clone());
                        }
                    }
                    let ev_refs: Vec<MobileScopeEvidenceRefDto> = leg
                        .evidence_refs
                        .into_iter()
                        .map(|r| MobileScopeEvidenceRefDto {
                            path: r.path,
                            line: r.line,
                            display_label: r.display_label,
                        })
                        .collect();
                    let st_label = if leg.selection_mode == "choose_candidates" && proposed.len() > 1 {
                        format!("Chờ chọn tệp bổ sung ({} ứng viên)", proposed.len())
                    } else {
                        format!("Chờ duyệt thêm {} tệp", proposed.len().max(1))
                    };
                    Some(MobileScopeExpansionDto {
                        approval_id: String::new(),
                        status: "suggested".to_string(),
                        status_label: st_label,
                        status_tone: "amber".to_string(),
                        source: "legacy_report_proposal".to_string(),
                        source_label: "Trích xuất từ đề nghị sửa trong báo cáo kiểm chứng".to_string(),
                        proposer_label: format!("{} · lượt kiểm chứng tương ứng", op.slot_id.display_name()),
                        detected_step_label: format!("{} ({})", op.kind.label(), op.slot_id.display_name()),
                        source_op_id: op.operation_id.clone(),
                        score_badge: leg.score_badge.unwrap_or_default(),
                        summary: leg.failure_reason.clone(),
                        passed_summary: leg.passed_summary,
                        failure_reason: leg.failure_reason,
                        reason: leg.reason.clone(),
                        evidence_excerpt: leg.reason,
                        evidence_refs: ev_refs,
                        candidate_paths: proposed.clone(),
                        selection_mode: leg.selection_mode,
                        next_step_note: "Neon sửa trong phạm vi đã lưu → Carbon kiểm chứng độc lập → Codex duyệt kỹ thuật.".to_string(),
                        current_paths,
                        proposed_add_paths: proposed,
                        after_paths,
                        saved_paths: Vec::new(),
                        can_approve_da3: !any_in_flight,
                        can_run_repair_step: false,
                        repair_dispatched_op_id: String::new(),
                        updated_at_label: format_rfc3339_hhmm(&op.updated_at, vi),
                        decision_note: String::new(),
                    })
                })
            } else {
                None
            }
        };

        let mut pending_delete_paths: Vec<String> = snap
            .governance
            .approvals
            .iter()
            .filter(|a| {
                a.status == crate::governance::ApprovalStatus::Pending
                    && a.action_kind == "delete_workspace_file"
                    && a.task_id == task.task_id
            })
            .flat_map(|a| {
                a.conditions
                    .iter()
                    .flat_map(|c| c.allowed_path_prefixes.iter().cloned())
            })
            .collect();
        for op in task_ops {
            if let Some(reqs) = snap.blocked_tool_requests.get(&op.operation_id) {
                for req in reqs {
                    if req.action_class == "delete_workspace_file" && !req.hard_da4 {
                        for p in &req.extracted_paths {
                            if !pending_delete_paths.contains(p) {
                                pending_delete_paths.push(p.clone());
                            }
                        }
                    }
                }
            }
        }
        pending_delete_paths.sort();
        pending_delete_paths.dedup();
        let has_pending_scope_modal = scope_expansion
            .as_ref()
            .is_some_and(|s| s.status == "pending" || s.status == "suggested");

        let (
            status_kind,
            status_label,
            status_tone,
            counts_as_passed,
            needs_attention,
            needs_reverify,
        ) = if let Some(ref se) = scope_expansion {
            if se.status == "pending" || se.status == "suggested" {
                (
                    "needs_attention",
                    se.status_label.clone(),
                    "amber",
                    false,
                    true,
                    false,
                )
            } else if se.status == "approved" && needs_reassessment {
                (
                    "needs_attention",
                    if vi {
                        format!("Cần tái đánh giá ({})", reassessment_budget_label)
                    } else {
                        format!("Reassessment ({})", reassessment_budget_label)
                    },
                    "amber",
                    false,
                    true,
                    false,
                )
            } else if se.status == "approved" {
                (
                    "needs_attention",
                    se.status_label.clone(),
                    "green",
                    false,
                    true,
                    false,
                )
            } else if status_kind == "running" {
                (
                    status_kind,
                    status_label.to_string(),
                    status_tone,
                    counts_as_passed,
                    needs_attention,
                    needs_reverify,
                )
            } else {
                (
                    status_kind,
                    status_label.to_string(),
                    status_tone,
                    counts_as_passed,
                    needs_attention,
                    needs_reverify,
                )
            }
        } else if !counts_as_passed && status_kind != "running" && !pending_delete_paths.is_empty() {
            (
                "needs_attention",
                if vi {
                    format!("Chờ duyệt xóa {} tệp", pending_delete_paths.len().max(1))
                } else {
                    format!("Awaiting delete approval ({})", pending_delete_paths.len().max(1))
                },
                "amber",
                false,
                true,
                false,
            )
        } else {
            (
                status_kind,
                status_label.to_string(),
                status_tone,
                counts_as_passed,
                needs_attention,
                needs_reverify,
            )
        };

        let active_cp = snap.v31.checkpoints.get(&task.task_id);
        let (issue_headline, issue_detail, impact_summary, action_needed) =
            if let Some(cp) = active_cp.filter(|c| !counts_as_passed && status_kind != "running" && !c.cause_vi.trim().is_empty()) {
                let mut detail_parts = Vec::new();
                if !cp.evidence_vi.trim().is_empty() {
                    detail_parts.push(format!(
                        "{}: {}",
                        if vi { "Bằng chứng" } else { "Evidence" },
                        cp.evidence_vi.trim()
                    ));
                }
                if !cp.last_probe_summary.trim().is_empty() {
                    detail_parts.push(cp.last_probe_summary.trim().to_string());
                }
                let mut act_parts = Vec::new();
                if !cp.recommendation_vi.trim().is_empty() {
                    act_parts.push(format!(
                        "{}: {}",
                        if vi { "Khuyến nghị" } else { "Recommended" },
                        cp.recommendation_vi.trim()
                    ));
                }
                if !cp.required_decision_or_perm_vi.trim().is_empty() {
                    act_parts.push(format!(
                        "{}: {}",
                        if vi { "Quyền/Quyết định cần thiết" } else { "Required decision/permission" },
                        cp.required_decision_or_perm_vi.trim()
                    ));
                }
                if !cp.resume_condition_vi.trim().is_empty() {
                    act_parts.push(format!(
                        "{}: {}",
                        if vi { "Điều kiện tiếp tục" } else { "Resume condition" },
                        cp.resume_condition_vi.trim()
                    ));
                }
                (
                    cp.cause_vi.clone(),
                    detail_parts.join("\n"),
                    if cp.impact_vi.trim().is_empty() {
                        impact_summary
                    } else {
                        format!(
                            "{}: {}",
                            if vi { "Ảnh hưởng" } else { "Impact" },
                            cp.impact_vi.trim()
                        )
                    },
                    act_parts.join("\n"),
                )
            } else if !counts_as_passed
                && status_kind != "running"
                && !has_pending_scope_modal
                && !pending_delete_paths.is_empty()
            {
                (
                    if vi {
                        format!(
                            "Xin phép xóa {} tệp (tự sao lưu .bridge/trash)",
                            pending_delete_paths.len().max(1)
                        )
                    } else {
                        format!(
                            "Approve deleting {} file(s) (backed up to .bridge/trash)",
                            pending_delete_paths.len().max(1)
                        )
                    },
                    if vi {
                        format!(
                            "Tệp xin xóa: {}. Bản gốc sẽ được sao lưu tự động vào .bridge/trash/{}/ trước khi xóa khỏi mã nguồn.",
                            pending_delete_paths.join(", "),
                            task.task_id
                        )
                    } else {
                        format!(
                            "File(s) requested for deletion: {}. Originals will be backed up to .bridge/trash/{}/ before removal.",
                            pending_delete_paths.join(", "),
                            task.task_id
                        )
                    },
                    if vi {
                        "Thư mục, .git, .env và tệp ngoài dự án vẫn bị cấm cứng (DA4).".to_string()
                    } else {
                        "Directories, .git, .env, and out-of-workspace files remain hard-blocked (DA4).".to_string()
                    },
                    if vi {
                        "Bấm 'Cho phép & Chạy tiếp' để sao lưu vào .bridge/trash/ và cho phép xóa tệp, hoặc 'Nhờ Codex giải thích' / 'Tạm dừng'.".to_string()
                    } else {
                        "Tap 'Allow & Continue' to back up to .bridge/trash/ and authorize deletion, or ask Codex / Pause.".to_string()
                    },
                )
            } else if let Some(ref se) = scope_expansion {
                if se.status == "pending" || se.status == "suggested" {
                    (
                        se.status_label.clone(),
                        if !se.failure_reason.is_empty() {
                            se.failure_reason.clone()
                        } else {
                            se.summary.clone()
                        },
                        format!(
                            "Đề nghị thêm {} tệp ({}) vào phạm vi hiện tại ({} tệp).",
                            se.proposed_add_paths.len(),
                            se.proposed_add_paths.join(", "),
                            se.current_paths.len()
                        ),
                        format!(
                            "Bấm 'Xem và duyệt {} tệp' để đối chiếu và quyết định bằng quyền DA3.",
                            se.proposed_add_paths.len().max(1)
                        ),
                    )
                } else if se.status == "approved" && needs_reassessment {
                    (
                        format!(
                            "Đã lưu {} tệp · Chờ tái đánh giá ({})",
                            se.current_paths.len(),
                            reassessment_budget_label
                        ),
                        format!(
                            "Đã lưu {} tệp trong phạm vi của {}, nhưng cần xác nhận Tái đánh giá sau {} lượt sửa liên tiếp trước khi Chạy bước sửa.",
                            se.current_paths.len(),
                            task.task_id,
                            task.consecutive_revision_failures.max(1)
                        ),
                        se.next_step_note.clone(),
                        format!(
                            "Bước 1: Bấm 'Ghi nhận tái đánh giá ({})'. Bước 2: Bấm 'Chạy bước sửa'.",
                            reassessment_budget_label
                        ),
                    )
                } else if se.status == "approved" {
                    (
                        se.status_label.clone(),
                        format!(
                            "Đã lưu {} tệp trong phạm vi của {}. Sẵn sàng chạy bước sửa.",
                            se.current_paths.len(),
                            task.task_id
                        ),
                        se.next_step_note.clone(),
                        "Bấm 'Chạy bước sửa' khi bạn sẵn sàng kích hoạt 1 lượt sửa mới.".to_string(),
                    )
                } else {
                    (issue_headline, issue_detail, impact_summary, action_needed)
                }
            } else {
                (issue_headline, issue_detail, impact_summary, action_needed)
            };

        let activity_count = turns.len();
        // Build unified permission request checklist items across ALL sources so no escalation is hidden!
        let mut pending_permission_items: Vec<crate::runtime::streamlined_wf::PermissionItemDto> =
            Vec::new();
        let mut seen_perm_keys: HashSet<(String, String)> = HashSet::new();
        let mut push_perm_item =
            |kind: &str, title: String, actor: String, reason: String| {
                let clean_title = title.trim().to_string();
                if clean_title.is_empty() {
                    return;
                }
                let key = (kind.to_string(), clean_title.to_ascii_lowercase());
                if seen_perm_keys.insert(key) {
                    let idx = pending_permission_items.len();
                    pending_permission_items.push(
                        crate::runtime::streamlined_wf::PermissionItemDto {
                            item_id: format!("{}-p-{}", task.task_id, idx),
                            kind: kind.to_string(),
                            title: clean_title,
                            actor_label: actor,
                            reason_vi: reason,
                            selected_by_default: true,
                        },
                    );
                }
            };
        if let Some(ref se) = scope_expansion {
            if se.status == "pending" || se.status == "suggested" {
                let paths = if !se.proposed_add_paths.is_empty() {
                    &se.proposed_add_paths
                } else {
                    &se.candidate_paths
                };
                for p in paths {
                    push_perm_item(
                        "scope_file",
                        p.clone(),
                        se.proposer_label.clone(),
                        se.failure_reason.clone(),
                    );
                }
            }
        }
        for dp in &pending_delete_paths {
            push_perm_item(
                "file_delete",
                dp.clone(),
                format!("Bước {}", step_number),
                format!("Xin phép xóa tệp lẻ (tự sao lưu vào .bridge/trash/{}/)", task.task_id),
            );
        }
        for op in task_ops {
            if let Some(reqs) = snap.blocked_tool_requests.get(&op.operation_id) {
                let actor = format!("{} · {}", op.slot_id.display_name(), op.kind.short_label());
                for req in reqs {
                    if req.hard_da4
                        || req.action_class == "zero_change_gate"
                        || req.tool_label.eq_ignore_ascii_case("zero_change_gate")
                    {
                        continue;
                    }
                    if req.action_class == "delete_workspace_file" {
                        for p in &req.extracted_paths {
                            push_perm_item(
                                "file_delete",
                                p.clone(),
                                actor.clone(),
                                format!("Xin phép xóa tệp lẻ (sao lưu .bridge/trash/{}/)", task.task_id),
                            );
                        }
                    } else if req.action_class == "write_auxiliary_workspace_path"
                        || req.action_class == "modify_task_target_scope"
                    {
                        for p in &req.extracted_paths {
                            push_perm_item(
                                "scope_file",
                                p.clone(),
                                actor.clone(),
                                format!("Cần ghi/sửa tệp nằm ngoài phạm vi hiện tại ({})", req.tool_label),
                            );
                        }
                    } else if !req.command_line.trim().is_empty() {
                        push_perm_item(
                            "command",
                            req.command_line.trim().to_string(),
                            actor.clone(),
                            format!("Xin chạy lệnh kiểm tra/build trong dự án ({})", req.tool_label),
                        );
                    } else if req.tool_label.eq_ignore_ascii_case("session/request_permission") {
                        let valid_paths =
                            crate::orchestration::plan::sanitize_workspace_target_paths(
                                &req.extracted_paths,
                            );
                        for p in valid_paths {
                            push_perm_item(
                                "scope_file",
                                p,
                                actor.clone(),
                                req.reason.clone(),
                            );
                        }
                    } else {
                        push_perm_item(
                            "gui_or_tool",
                            req.tool_label.clone(),
                            actor.clone(),
                            req.reason.clone(),
                        );
                    }
                }
            }
        }
        for pr in &snap.v31.permission_requests {
            if pr.workflow_id == task.task_id && (pr.status == "pending" || pr.status == "needs_info") {
                if !pr.file_scope.is_empty() {
                    for f in &pr.file_scope {
                        push_perm_item("scope_file", f.clone(), pr.orchestrator_agent.clone(), pr.reason.clone());
                    }
                } else if !pr.command_spec.trim().is_empty() {
                    push_perm_item("command", pr.command_spec.clone(), pr.orchestrator_agent.clone(), pr.reason.clone());
                } else {
                    push_perm_item("gui_or_tool", pr.required_op.clone(), pr.orchestrator_agent.clone(), pr.reason.clone());
                }
            }
        }
        let has_pending_perm = !pending_permission_items.is_empty()
            || scope_expansion
                .as_ref()
                .is_some_and(|s| s.status == "pending" || s.status == "suggested")
            || snap.governance.approvals.iter().any(|a| {
                a.status == crate::governance::ApprovalStatus::Pending
                    && (a.task_id == task.task_id
                        || (a.task_id.is_empty()
                            && a.action_kind == "write_workspace_source"
                            && a.target_slot_id == task.executor_slot.id_str()))
            });
        let rejected_perm = snap.streamlined.rejected_permissions.get(&task.task_id);
        let req_slot_disconnected = task_ops
            .iter()
            .find(|o| !matches!(o.state, OperationState::Completed | OperationState::Cancelled))
            .is_some_and(|o| {
                snap.slot(o.slot_id).connection_state
                    != crate::adapters::SlotConnectionState::Connected
            });
        let (status_kind, status_label, status_tone, needs_attention, blocker_case, rejected_permission_summary) =
            if !counts_as_passed && status_kind != "running" {
                if let Some(rp) = rejected_perm {
                    (
                        "needs_attention",
                        if vi {
                            "Đã từ chối quyền".to_string()
                        } else {
                            "Permission Rejected".to_string()
                        },
                        "amber",
                        true,
                        "permission_rejected".to_string(),
                        rp.rejected_items_summary.clone(),
                    )
                } else {
                    let bc = if status_kind == "pending" {
                        String::new()
                    } else if task.state == TaskState::SuspendedQuota {
                        "disconnected".to_string()
                    } else if has_pending_perm {
                        "permission".to_string()
                    } else if active_cp.is_some_and(|c| {
                        c.halted_immediately
                            && c.blocker_category
                                != Some(crate::orchestration::v31_hardening::BlockerCategory::Disconnected)
                    }) {
                        "condition_blocked".to_string()
                    } else if req_slot_disconnected && (needs_attention || status_kind == "turn_finished") {
                        "disconnected".to_string()
                    } else if needs_attention || needs_reverify {
                        "verification_failed".to_string()
                    } else {
                        String::new()
                    };
                    (status_kind, status_label, status_tone, needs_attention, bc, String::new())
                }
            } else {
                (status_kind, status_label, status_tone, needs_attention, String::new(), String::new())
            };
        let codex_explanation_vi = snap
            .streamlined
            .codex_explanations
            .get(&task.task_id)
            .cloned()
            .unwrap_or_default();
        let extra_rec_paths: Vec<String> = snap
            .v31
            .recovery_sessions
            .iter()
            .filter(|r| r.workflow_id == task.task_id)
            .flat_map(|r| r.artifact_paths.iter().cloned())
            .collect();
        let reports_fp = {
            use std::hash::{Hash, Hasher};
            let mut rh = std::collections::hash_map::DefaultHasher::new();
            turns.len().hash(&mut rh);
            for t in &turns {
                t.turn_id.hash(&mut rh);
                t.report_text.hash(&mut rh);
            }
            rh.finish()
        };
        let attachments = crate::runtime::streamlined_wf::collect_step_attachments_nonblocking(
            &task.workspace_path,
            &task.task_id,
            reports_fp,
            || turns.iter().map(|t| t.report_text.clone()).collect(),
            &extra_rec_paths,
        );
        // Keep full report preview (up to 16 KB) only for the latest 2 turns; compact older history
        // so real-time mobile sync frames stay far below WebSocket payload limits.
        let total_turns = turns.len();
        if total_turns > 2 {
            for (t_idx, turn) in turns.iter_mut().enumerate() {
                if t_idx + 2 < total_turns {
                    let (rep, r_trunc) =
                        truncate_utf8_preview(&turn.report_text, INLINE_OLDER_TURN_REPORT_MAX_BYTES);
                    if r_trunc {
                        turn.report_text = rep;
                        turn.report_truncated = true;
                    }
                    if !turn.translated_report_vi.is_empty() {
                        let (tr, tr_trunc) = truncate_utf8_preview(
                            &turn.translated_report_vi,
                            INLINE_OLDER_TURN_REPORT_MAX_BYTES,
                        );
                        if tr_trunc {
                            turn.translated_report_vi = tr;
                            turn.report_truncated = true;
                        }
                    }
                    if !turn.prompt_text.is_empty() {
                        let (pr, p_trunc) = truncate_utf8_preview(
                            &turn.prompt_text,
                            INLINE_OLDER_PROMPT_PREVIEW_MAX_BYTES,
                        );
                        if p_trunc {
                            turn.prompt_text = pr;
                            turn.prompt_truncated = true;
                        }
                    }
                }
            }
        }
        let forward_replan = snap
            .streamlined
            .forward_replans
            .get(&task.task_id)
            .cloned();

        projected_steps.push(MobileOriginalStepDto {
            step_number,
            task_id: task.task_id.clone(),
            title: humanize_original_step_title(&task.title),
            full_title: task.title.clone(),
            objective: task.objective.clone(),
            status_kind: status_kind.to_string(),
            status_label: status_label.to_string(),
            status_tone: status_tone.to_string(),
            counts_as_passed,
            needs_attention,
            needs_reverify,
            needs_reassessment,
            reassessment_budget_label,
            prior_acceptance_note,
            issue_headline,
            issue_detail,
            impact_summary,
            action_needed,
            latest_actor,
            latest_time_label,
            latest_turn_id,
            has_fix_proposal,
            fix_proposal_turn_id,
            fix_proposal_text,
            target_paths: task.target_paths.clone(),
            activity_count,
            turns,
            scope_expansion,
            blocker_case,
            codex_explanation_vi,
            attachments,
            forward_replan,
            commit_suggestion: None,
            can_start_step: false,
            pending_permission_items,
            rejected_permission_summary,
            step_analysis: snap
                .streamlined
                .light_analyses
                .get(&format!("step:{}", task.task_id))
                .cloned(),
            plan_adjustment_status: snap
                .streamlined
                .plan_adjustment_status
                .get(&task.task_id)
                .cloned()
                .unwrap_or_default(),
        });
    }

    // Authoritative step counters computed directly from final `projected_steps` (zero drift!)
    let mut passed_steps_count = 0usize;
    let mut attention_steps_count = 0usize;
    let mut reverify_steps_count = 0usize;
    let mut pending_steps_count = 0usize;
    let mut first_attention: Option<(usize, String)> = None;
    for ps in &projected_steps {
        if ps.counts_as_passed {
            passed_steps_count += 1;
        } else if ps.needs_attention {
            attention_steps_count += 1;
            if first_attention.is_none() {
                first_attention = Some((ps.step_number, ps.task_id.clone()));
            }
        } else if ps.needs_reverify {
            reverify_steps_count += 1;
        } else {
            pending_steps_count += 1;
        }
    }

    let total_steps = projected_steps.len();
    let all_steps_passed = total_steps > 0 && passed_steps_count == total_steps;
    let group_target_paths: Vec<String> = projected_steps
        .iter()
        .flat_map(|s| s.target_paths.iter().cloned())
        .collect::<std::collections::BTreeSet<_>>()
        .into_iter()
        .collect();
    for ps in &mut projected_steps {
        ps.commit_suggestion =
            crate::runtime::streamlined_wf::build_commit_suggestion_for_completed_step(
                snap,
                &ps.task_id,
                ps.step_number,
                total_steps,
                &ps.title,
                ps.counts_as_passed,
                all_steps_passed,
                &group_target_paths,
                &ps.target_paths,
            );
    }

    // Compute `can_start_step` & truthful pending copy for each step (single source of truth for PC & Mobile!)
    let is_paused = snap.orchestration.control.manual_pause_active
        || snap.orchestration.control.control_state == OrchestrationControlState::Paused;
    let is_review_only = snap.orchestration.control.execution_mode == ExecutionMode::ReviewOnly;
    let any_in_flight = is_running
        || action_busy
        || snap
            .orchestration
            .operations
            .iter()
            .any(|o| o.state.is_in_flight());
    let step_done_flags: Vec<bool> = projected_steps
        .iter()
        .enumerate()
        .map(|(i, ps)| {
            ps.counts_as_passed
                || viewed_tasks.get(i).is_some_and(|t| {
                    matches!(t.state, TaskState::Completed | TaskState::Accepted)
                        || t.user_accepted
                        || t.technical_accepted
                })
        })
        .collect();
    let has_explicit_dag = viewed_tasks.iter().any(|t| !t.depends_on.is_empty());
    for idx in 0..projected_steps.len() {
        let Some(task_ref) = viewed_tasks.get(idx) else {
            continue;
        };
        let preceding_all_passed = if has_explicit_dag {
            true
        } else {
            step_done_flags[..idx].iter().all(|&done| done)
        };
        let deps_satisfied = crate::orchestration::task_unsatisfied_ancestor_in_slice(
            &snap.orchestration.tasks,
            &task_ref.task_id,
        )
        .is_none();
        let ps = &mut projected_steps[idx];
        let is_plain_pending = !ps.counts_as_passed
            && ps.blocker_case.is_empty()
            && !ps.needs_attention
            && !ps.needs_reverify
            && !ps.needs_reassessment
            && !matches!(task_ref.state, TaskState::Cancelled | TaskState::Completed);
        let can_start = is_plain_pending
            && !any_in_flight
            && !is_paused
            && !is_review_only
            && preceding_all_passed
            && deps_satisfied;
        ps.can_start_step = can_start;
        if is_plain_pending {
            if can_start {
                ps.impact_summary = if vi {
                    "Các bước trước đã hoàn tất — sẵn sàng bắt đầu bước này.".to_string()
                } else {
                    "Preceding steps completed — ready to start this step.".to_string()
                };
                ps.action_needed = if vi {
                    "Bấm 'Bắt đầu bước này' để Neon thực thi.".to_string()
                } else {
                    "Click 'Start This Step' to dispatch Neon.".to_string()
                };
            } else if !preceding_all_passed || !deps_satisfied {
                let wait_k = (0..idx)
                    .find(|&j| !step_done_flags[j])
                    .map(|j| j + 1)
                    .unwrap_or(1);
                ps.impact_summary = if vi {
                    format!("Đang chờ hoàn tất Bước {} trước khi chạy.", wait_k)
                } else {
                    format!("Waiting for Step {} to finish first.", wait_k)
                };
            } else if is_review_only {
                ps.impact_summary = if vi {
                    "Đang khóa chạy ở chế độ 'Chỉ xem xét (Không sửa mã)'.".to_string()
                } else {
                    "Execution locked in 'Review Only (No Code Changes)' mode.".to_string()
                };
                ps.action_needed = if vi {
                    "Chuyển chế độ sang Tự động hoặc Thủ công để bắt đầu bước này.".to_string()
                } else {
                    "Switch mode to Auto or Manual to start this step.".to_string()
                };
            } else if is_paused {
                ps.impact_summary = if vi {
                    "Quy trình đang tạm dừng — chưa thể bắt đầu bước mới.".to_string()
                } else {
                    "Workflow is paused — cannot start a new step yet.".to_string()
                };
                ps.action_needed = if vi {
                    "Bấm Tiếp tục hoặc bỏ tạm dừng trước khi chạy bước này.".to_string()
                } else {
                    "Resume the workflow before starting this step.".to_string()
                };
            }
        }
    }

    let completed_steps = passed_steps_count;
    let (attention_step_number, attention_task_id, attention_callout) = match first_attention {
        Some((s_num, tid)) => (
            s_num,
            tid,
            if vi {
                format!("Đang chờ bạn xử lý bước {}.", s_num)
            } else {
                format!("Waiting for your action on step {}.", s_num)
            },
        ),
        None => {
            if let Some(rv_step) = projected_steps.iter().find(|s| s.needs_reverify) {
                (
                    rv_step.step_number,
                    rv_step.task_id.clone(),
                    if vi {
                        format!(
                            "Bước {}: {} — cần kiểm tra lại.",
                            rv_step.step_number, rv_step.issue_headline
                        )
                    } else {
                        format!(
                            "Step {}: {} — needs re-verification.",
                            rv_step.step_number, rv_step.issue_headline
                        )
                    },
                )
            } else {
                (0, String::new(), String::new())
            }
        }
    };

    SharedWorkflowGroupProjection {
        workflow_group_title: group_title,
        completed_steps,
        total_steps,
        passed_steps_count,
        attention_steps_count,
        reverify_steps_count,
        pending_steps_count,
        attention_step_number,
        attention_task_id,
        attention_callout,
        steps: projected_steps,
    }
}

fn build_settings_warning(snap: &RuntimeSnapshot, vi: bool) -> String {
    let cfg = &snap.app_settings;
    let mut warnings = Vec::new();
    if cfg.evidence_handover_max_bytes != DEFAULT_EVIDENCE_HANDOVER_MAX_BYTES {
        warnings.push(if vi {
            format!(
                "Giới hạn bàn giao bằng chứng đang ở {} B (mặc định {} B).",
                cfg.evidence_handover_max_bytes, DEFAULT_EVIDENCE_HANDOVER_MAX_BYTES
            )
        } else {
            format!(
                "Evidence handover cap set to {} B (default {} B).",
                cfg.evidence_handover_max_bytes, DEFAULT_EVIDENCE_HANDOVER_MAX_BYTES
            )
        });
    }
    if cfg.reassessment_failure_threshold != DEFAULT_REASSESSMENT_FAILURE_THRESHOLD {
        warnings.push(if vi {
            format!(
                "Ngưỡng tái đánh giá sửa đổi đang ở {} lần (mặc định {}).",
                cfg.reassessment_failure_threshold, DEFAULT_REASSESSMENT_FAILURE_THRESHOLD
            )
        } else {
            format!(
                "Reassessment threshold set to {} (default {}).",
                cfg.reassessment_failure_threshold, DEFAULT_REASSESSMENT_FAILURE_THRESHOLD
            )
        });
    }
    if snap
        .budgets
        .iter()
        .any(|b| default_shared_budget_limit(&b.key).is_some_and(|def| b.limit != def))
    {
        warnings.push(if vi {
            "Trần ngân sách dùng chung đã thay đổi khỏi mặc định 5 / 5 / 3 / 3 / 2.".to_string()
        } else {
            "Shared budget caps differ from default 5 / 5 / 3 / 3 / 2.".to_string()
        });
    }
    if cfg.translator_idle_timeout_secs != DEFAULT_TRANSLATOR_IDLE_TIMEOUT_SECS {
        warnings.push(if vi {
            format!(
                "Tự tắt phiên dịch ngầm: {}s (mặc định 180s).",
                cfg.translator_idle_timeout_secs
            )
        } else {
            format!(
                "Translator idle timeout: {}s (default 180s).",
                cfg.translator_idle_timeout_secs
            )
        });
    }
    if cfg.toast_duration_secs != DEFAULT_TOAST_DURATION_SECS {
        warnings.push(if vi {
            format!("Thời gian thông báo góc: {}s (mặc định 6s).", cfg.toast_duration_secs)
        } else {
            format!("Toast duration: {}s (default 6s).", cfg.toast_duration_secs)
        });
    }
    if cfg.max_retained_journal_rows != DEFAULT_MAX_RETAINED_JOURNAL_ROWS {
        warnings.push(if vi {
            format!(
                "Giới hạn nhật ký vận hành: {} dòng (mặc định 2000).",
                cfg.max_retained_journal_rows
            )
        } else {
            format!(
                "Journal retention cap: {} rows (default 2000).",
                cfg.max_retained_journal_rows
            )
        });
    }
    warnings.join("\n")
}

/// Formats a chat message's real send timestamp (`dd/MM/yyyy · HH:mm` in local timezone).
/// Never uses bulk history-load timestamps (`provenance == "native"` or `"Native History"`) as send time:
/// returns `"Không rõ ngày giờ"` / `"Unknown date/time"` when origin time is missing or synthetic.
pub fn format_chat_message_time(
    created_at_ms: i64,
    provenance: &str,
    meta: &str,
    vi: bool,
) -> String {
    let unknown = if vi {
        "Không rõ ngày giờ"
    } else {
        "Unknown date/time"
    };
    let prov_l = provenance.trim().to_ascii_lowercase();
    let meta_l = meta.trim().to_ascii_lowercase();
    if created_at_ms <= 0
        || prov_l == "native"
        || prov_l == "provider_history"
        || prov_l == "history_replay"
        || meta_l == "native history"
        || meta_l.starts_with("native history")
    {
        return unknown.to_string();
    }
    if let chrono::LocalResult::Single(dt_utc) = Utc.timestamp_millis_opt(created_at_ms) {
        let local = dt_utc.with_timezone(&Local);
        return local.format("%d/%m/%Y · %H:%M").to_string();
    }
    unknown.to_string()
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatFlowcardLink {
    pub code: String,
    pub step_title: String,
    pub turn_label: String,
    pub executed_at: String,
    pub result_at: String,
    pub task_id: String,
    pub turn_id: String,
    pub status_label: String,
    pub status_tone: String,
    pub missing_note: String,
}

fn extract_operation_id_from_text(text: &str) -> Option<String> {
    for token in text.split(|c: char| !c.is_ascii_alphanumeric() && c != '-' && c != '_') {
        let t = token.trim();
        if t.len() >= 7
            && t.starts_with("OP-")
            && t.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '-')
        {
            return Some(t.to_string());
        }
    }
    None
}

#[cfg(test)]
fn parse_rfc3339_ms(raw: &str) -> Option<i64> {
    DateTime::parse_from_rfc3339(raw.trim())
        .ok()
        .map(|dt| dt.timestamp_millis())
}

fn extract_attempt_id_from_message_uid(uid: &str) -> Option<String> {
    // Bridge orchestrated messages embed exact attempt_id: `orch-a:<op_id>:<attempt_id>:<seq>` / `orch-u:...`
    let mut parts = uid.split(':');
    let prefix = parts.next()?;
    if prefix != "orch-a" && prefix != "orch-u" {
        return None;
    }
    let _op = parts.next()?;
    let att = parts.next()?.trim();
    if att.len() >= 5 && att.starts_with("ATT-") {
        Some(att.to_string())
    } else {
        None
    }
}

/// Resolves a chat message to its exact Flowcard step & turn using authoritative Mục 1 IDs (`att:<attempt_id>` / `op:<operation_id>`).
/// Priority:
/// 1. Exact `attempt_id` embedded in `msg.message_uid` (`orch-a:<op_id>:<attempt_id>:<seq>`).
/// 2. Unique non-synthetic `msg.native_turn_id == att.native_turn_id`.
/// 3. Single-attempt operation (`attempts.len() == 1`) with compatible/empty `native_turn_id`.
/// Never guesses by timestamp when multiple attempts exist without a unique turn identifier.
/// When only the step (`task_id`) is known, clears turn_id/turn_label/executed_at/result_at and returns `missing_note`.
pub fn resolve_message_flowcard_link(
    msg: &LiveMessage,
    snap: &RuntimeSnapshot,
    vi: bool,
) -> ChatFlowcardLink {
    let op_id = extract_operation_id_from_text(&msg.meta)
        .or_else(|| extract_operation_id_from_text(&msg.native_turn_id))
        .or_else(|| extract_operation_id_from_text(&msg.message_uid));
    let Some(op_id) = op_id else {
        return ChatFlowcardLink::default();
    };

    let Some(op) = snap
        .orchestration
        .operations
        .iter()
        .find(|o| o.operation_id == op_id)
    else {
        return ChatFlowcardLink {
            code: op_id,
            missing_note: if vi {
                "Thiếu dữ liệu liên kết lượt Flowcard trong lịch sử hiện tại.".to_string()
            } else {
                "Missing Flowcard turn link data in current history.".to_string()
            },
            ..Default::default()
        };
    };

    let task = snap
        .orchestration
        .tasks
        .iter()
        .find(|t| t.task_id == op.task_id);
    let step_title = task
        .map(|t| t.title.clone())
        .unwrap_or_else(|| op.task_id.clone());
    let fc_code = op.task_id.clone();

    let mut attempts: Vec<&ExecutionAttempt> = snap
        .orchestration
        .attempts
        .iter()
        .filter(|a| a.operation_id == op_id)
        .collect();
    attempts.sort_by_key(|a| a.attempt_index);

    let msg_nt = msg.native_turn_id.trim();
    let has_real_native_turn = !msg_nt.is_empty() && !msg_nt.starts_with("agy-load:");

    let (turn_id, turn_label, exec_hhmm, res_hhmm, status_label, status_tone) =
        if attempts.is_empty() {
            // 0 recorded attempts: authoritative Mục 1 turn ID is `op:<operation_id>`
            let tid = format!("op:{}", op.operation_id);
            let tlbl = if vi { "Lượt 1/1" } else { "Turn 1/1" };
            let ex = format_rfc3339_hhmm(&op.created_at, vi);
            let rs = format_rfc3339_hhmm(&op.updated_at, vi);
            let (sl, st) = match op.state {
                OperationState::Completed => (if vi { "Hoàn tất" } else { "Completed" }, "green"),
                OperationState::Running | OperationState::Dispatching => {
                    (if vi { "Đang chạy" } else { "Running" }, "blue")
                }
                OperationState::Failed | OperationState::Blocked => {
                    (if vi { "Cần xử lý" } else { "Needs Action" }, "amber")
                }
                OperationState::Cancelled => (if vi { "Đã hủy" } else { "Cancelled" }, "gray"),
                _ => (if vi { "Đang chờ" } else { "Pending" }, "gray"),
            };
            (tid, tlbl.to_string(), ex, rs, sl.to_string(), st.to_string())
        } else {
            // 1. Exact `attempt_id` from `message_uid`
            let mut chosen: Option<&ExecutionAttempt> =
                extract_attempt_id_from_message_uid(&msg.message_uid).and_then(|aid| {
                    attempts.iter().copied().find(|a| a.attempt_id == aid)
                });

            // 2. Exact unique `native_turn_id` match
            if chosen.is_none() && has_real_native_turn {
                let nt_matches: Vec<&ExecutionAttempt> = attempts
                    .iter()
                    .copied()
                    .filter(|a| !a.native_turn_id.trim().is_empty() && a.native_turn_id.trim() == msg_nt)
                    .collect();
                if nt_matches.len() == 1 {
                    chosen = Some(nt_matches[0]);
                }
            }

            // 3. Single-attempt operation (only when native_turn_id doesn't contradict it)
            if chosen.is_none() && attempts.len() == 1 {
                let only = attempts[0];
                let att_nt = only.native_turn_id.trim();
                if !has_real_native_turn || att_nt.is_empty() || att_nt == msg_nt {
                    chosen = Some(only);
                }
            }

            // No guessing by timestamp when multiple attempts lack a unique identifier:
            // keep `task_id` so UI shows `"Mở bước"`, hide turn number & turn timestamps!
            let Some(att) = chosen else {
                return ChatFlowcardLink {
                    code: fc_code,
                    step_title,
                    task_id: op.task_id.clone(),
                    missing_note: if vi {
                        format!(
                            "Chưa xác định được duy nhất lượt thực thi ({} lượt dùng chung {}); chỉ mở được bước gốc.",
                            attempts.len(),
                            op_id
                        )
                    } else {
                        format!(
                            "Could not uniquely identify execution turn ({} turns share {}); step-only link available.",
                            attempts.len(),
                            op_id
                        )
                    },
                    ..Default::default()
                };
            };

            let total_att = attempts.len().max(1);
            // Authoritative Mục 1 turn ID (`dto.rs:2426`)
            let tid = format!("att:{}", att.attempt_id);
            let tlbl = if vi {
                format!("Lượt {}/{}", att.attempt_index, total_att)
            } else {
                format!("Turn {}/{}", att.attempt_index, total_att)
            };
            let ex = if !att.started_at.trim().is_empty() {
                format_rfc3339_hhmm(&att.started_at, vi)
            } else {
                String::new()
            };
            let rs = if !att.ended_at.trim().is_empty() {
                format_rfc3339_hhmm(&att.ended_at, vi)
            } else {
                String::new()
            };
            let (sl, st) = match att.state {
                OperationState::Completed => {
                    if crate::orchestration::plan::response_requests_revision(&msg.body).is_some() {
                        (if vi { "Chưa đạt" } else { "Failed" }, "red")
                    } else {
                        (if vi { "Đã kiểm tra" } else { "Checked" }, "green")
                    }
                }
                OperationState::Running | OperationState::Dispatching => {
                    (if vi { "Đang chạy" } else { "Running" }, "blue")
                }
                OperationState::Failed | OperationState::Blocked => {
                    (if vi { "Cần xử lý" } else { "Needs Action" }, "amber")
                }
                OperationState::Cancelled => (if vi { "Đã hủy" } else { "Cancelled" }, "gray"),
                _ => (if vi { "Đang chờ" } else { "Pending" }, "gray"),
            };
            (tid, tlbl, ex, rs, sl.to_string(), st.to_string())
        };

    let executed_at = if !exec_hhmm.is_empty() && exec_hhmm != "—" {
        if vi {
            format!("Thực thi lúc: {}", exec_hhmm)
        } else {
            format!("Executed at: {}", exec_hhmm)
        }
    } else {
        String::new()
    };
    let result_at = if !res_hhmm.is_empty() && res_hhmm != "—" && res_hhmm != exec_hhmm {
        if vi {
            format!("Có kết quả lúc: {}", res_hhmm)
        } else {
            format!("Result at: {}", res_hhmm)
        }
    } else {
        String::new()
    };

    ChatFlowcardLink {
        code: fc_code,
        step_title,
        turn_label,
        executed_at,
        result_at,
        task_id: op.task_id.clone(),
        turn_id,
        status_label,
        status_tone,
        missing_note: String::new(),
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChatLongReportSummary {
    pub is_long_report: bool,
    pub headline: String,
    pub impact: String,
    pub action: String,
    pub verdict_label: String,
    pub verdict_tone: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FinalReportVerdict {
    Pass,
    Revise,
    Blocked,
}

/// Reads ONLY a clear final `VERDICT:` conclusion line from the bottom of an Agent report.
/// Ignores quoted `VERDICT:` tokens embedded inside prose or task-dispatch instructions.
fn extract_final_report_verdict(text: &str) -> Option<FinalReportVerdict> {
    for raw_line in text.lines().rev() {
        let stripped = raw_line
            .trim()
            .trim_start_matches(|c: char| matches!(c, '*' | '`' | '#' | '-' | '•' | '>' | ' '))
            .trim_end_matches(|c: char| matches!(c, '*' | '`' | ' '));
        if stripped.is_empty() {
            continue;
        }
        let upper = stripped.to_ascii_uppercase();
        if !upper.starts_with("VERDICT:") {
            continue;
        }
        let after = stripped["VERDICT:".len()..]
            .trim()
            .trim_matches('*')
            .trim_matches('`')
            .trim();
        let first_word = after
            .split(|c: char| c.is_whitespace() || c == '—' || c == '–' || c == '-' || c == ':' || c == ',')
            .next()
            .unwrap_or("")
            .to_ascii_uppercase();
        return match first_word.as_str() {
            "PASS" | "PASSED" | "APPROVE" | "APPROVED" | "ACCEPT" | "ACCEPTED" => {
                Some(FinalReportVerdict::Pass)
            }
            "FAIL" | "FAILED" | "REVISE" | "REJECT" | "REJECTED" | "CHANGES_REQUESTED" => {
                Some(FinalReportVerdict::Revise)
            }
            "BLOCKED" => Some(FinalReportVerdict::Blocked),
            _ => None,
        };
    }
    None
}

/// Summarizes long Agent reports ONLY when a clear final `VERDICT:` conclusion line is present.
/// - Dispatch/orchestrator messages (`sender_kind != "agent"`, `"Bridge Orchestrator"`, `Orchestrated ...`) ALWAYS display verbatim.
/// - Ambiguous reports without a clear final verdict display verbatim and remain fully copyable (`Item 2B`).
pub fn summarize_long_chat_report(
    sender_kind: &str,
    author: &str,
    meta: &str,
    body: &str,
    streaming: bool,
    vi: bool,
) -> ChatLongReportSummary {
    let trimmed = body.trim();
    if streaming || trimmed.len() < 420 {
        return ChatLongReportSummary::default();
    }
    if !sender_kind.eq_ignore_ascii_case("agent")
        || author.eq_ignore_ascii_case("Bridge Orchestrator")
        || meta.trim_start().starts_with("Orchestrated ")
    {
        return ChatLongReportSummary::default();
    }

    let Some(final_verdict) = extract_final_report_verdict(trimmed) else {
        return ChatLongReportSummary::default();
    };

    let (verdict_label, verdict_tone, default_impact, default_action) = match final_verdict {
        FinalReportVerdict::Revise => (
            if vi { "Cần sửa lại" } else { "Needs Revision" },
            "red",
            if vi {
                "Bước kiểm tra chưa đạt yêu cầu; cần xem lý do và quyết định sửa hoặc mở rộng phạm vi."
            } else {
                "Verification did not pass; review the failure reason and decide next steps."
            },
            if vi {
                "Xem đề nghị sửa hoặc mở chi tiết kiểm tra để chốt hướng xử lý."
            } else {
                "Review fix suggestion or expand technical details to proceed."
            },
        ),
        FinalReportVerdict::Blocked => (
            if vi { "Đang bị chặn" } else { "Blocked" },
            "amber",
            if vi {
                "Tác vụ bị chặn do thiếu quyền hoặc phạm vi tệp; chưa thể tiếp tục tự động."
            } else {
                "Task is blocked awaiting permission or scope decision."
            },
            if vi {
                "Cần bạn duyệt phạm vi/quyền hoặc hướng dẫn thêm để tiếp tục."
            } else {
                "Approve scope/permission or provide guidance to continue."
            },
        ),
        FinalReportVerdict::Pass => (
            if vi { "Đạt kiểm tra" } else { "Passed" },
            "green",
            if vi {
                "Các hạng mục kiểm tra đều đạt; toàn bộ mã băm và log kỹ thuật đã được thu gọn bên dưới."
            } else {
                "Verification checks passed; raw hashes and logs are collapsed below."
            },
            if vi {
                "Không cần xử lý thêm (có thể mở chi tiết kiểm tra nếu muốn đối chiếu)."
            } else {
                "No further action required (expand details to inspect raw evidence)."
            },
        ),
    };

    let (headline, detail) = summarize_report_for_human(trimmed, verdict_label, vi);
    let impact = if !detail.is_empty() && detail != headline {
        truncate_single_line(&detail, 180)
    } else {
        default_impact.to_string()
    };

    ChatLongReportSummary {
        is_long_report: true,
        headline: truncate_single_line(&headline, 140),
        impact,
        action: default_action.to_string(),
        verdict_label: verdict_label.to_string(),
        verdict_tone: verdict_tone.to_string(),
    }
}

pub(crate) fn project_message_dto(
    m: &LiveMessage,
    fallback_slot: SlotId,
    active_ws: &str,
    snap: &RuntimeSnapshot,
    plan_cache: &Mutex<MarkdownRenderCache>,
    inline_cap_bytes: usize,
) -> MobileMessageDto {
    let slot_str = if m.slot_id.trim().is_empty() {
        fallback_slot.id_str()
    } else {
        m.slot_id.as_str()
    };
    let uid_part = if m.message_uid.is_empty() {
        m.id.to_string()
    } else {
        m.message_uid.clone()
    };
    let tr_key = format!("msg:{}:{}", slot_str, uid_part);

    let (mut clean_body, plan_opt) = if matches!(slot_str, "codex" | "carbon") && m.sender_kind == "agent" && !m.streaming {
        if let Ok(mut cache) = plan_cache.lock() {
            cache.get_or_extract_plan(m.id, &m.body, active_ws)
        } else {
            crate::orchestration::plan::extract_plan_from_markdown(&m.body, active_ws)
        }
    } else if m.sender_kind == "you" {
        (clean_visible_user_message_body(&m.body), None)
    } else {
        (m.body.clone(), None)
    };

    let src_hash = translation_source_hash(&clean_body);
    let is_translating = snap.translating_keys.contains(&tr_key);
    let mut translated_vi = snap
        .translations
        .get(&tr_key)
        .filter(|r| r.source_hash == src_hash && !r.translated_vi.trim().is_empty())
        .map(|r| r.translated_vi.clone())
        .unwrap_or_default();
    let translation_error = snap
        .translation_errors
        .get(&tr_key)
        .cloned()
        .unwrap_or_default();

    let plan_card = plan_opt.map(|p| {
        let linked_tid = snap
            .plan_task_links
            .get(&p.plan_uid)
            .filter(|tid| snap.orchestration.tasks.iter().any(|t| &t.task_id == *tid))
            .cloned()
            .unwrap_or_default();
        let is_approving = snap.approving_plan_uids.contains(&p.plan_uid);
        let keep_raw_plan = linked_tid.is_empty();
        MobilePlanCardDto {
            plan_uid: p.plan_uid,
            title: p.title,
            objective: p.objective,
            complexity: p.complexity,
            risk_level: p.risk_level,
            target_paths: p.target_paths,
            executor_slot: p.executor_slot.id_str().to_string(),
            verifier_slot: p.verifier_slot.id_str().to_string(),
            steps_summary: p.steps_summary,
            is_valid: p.is_valid,
            validation_warning: p.validation_warning,
            linked_task_id: linked_tid,
            is_approving,
            raw_plan_markdown: if keep_raw_plan {
                m.body.clone()
            } else {
                String::new()
            },
            acceptance_mode: p.acceptance_mode,
            acceptance_scenario_vi: p.acceptance_scenario_vi,
        }
    });

    let vi = !snap.app_settings.language.trim().eq_ignore_ascii_case("en");
    let sent_time_label = format_chat_message_time(m.created_at_ms, &m.provenance, &m.meta, vi);
    let fc_link = resolve_message_flowcard_link(m, snap, vi);
    let report_sum = summarize_long_chat_report(
        &m.sender_kind,
        &m.author,
        &m.meta,
        &clean_body,
        m.streaming,
        vi,
    );

    let has_unlinked_plan = plan_card
        .as_ref()
        .is_some_and(|p| p.linked_task_id.is_empty());
    let full_body_bytes = clean_body.len();
    let mut body_truncated = false;
    if !has_unlinked_plan && !m.streaming {
        let cap = inline_cap_bytes;
        let (bounded_body, body_trunc) = truncate_utf8_preview(&clean_body, cap);
        if body_trunc {
            clean_body = bounded_body;
            body_truncated = true;
        }
        if !translated_vi.is_empty() {
            let (bounded_tr, tr_trunc) = truncate_utf8_preview(&translated_vi, cap);
            if tr_trunc {
                translated_vi = bounded_tr;
                body_truncated = true;
            }
        }
    }

    let images: Vec<MobileChatImageDto> =
        crate::runtime::chat_images::parse_chat_image_ids_from_meta(&m.meta)
            .into_iter()
            .map(|id| MobileChatImageDto {
                file_name: id.clone(),
                mime_type: crate::runtime::chat_images::mime_from_image_ext(&id).to_string(),
                download_url: format!("/api/v1/chat-image?id={}", id),
                image_id: id,
            })
            .collect();

    MobileMessageDto {
        id: m.id,
        message_uid: uid_part,
        translation_key: tr_key,
        slot_id: slot_str.to_string(),
        sender_kind: m.sender_kind.clone(),
        author: m.author.clone(),
        model_badge: m.model_badge.clone(),
        meta: m.meta.clone(),
        body: clean_body,
        translated_vi,
        is_translating,
        translation_error,
        status: m.status.clone(),
        status_text: m.status_text.clone(),
        streaming: m.streaming,
        created_at_ms: m.created_at_ms,
        plan_card,
        sent_time_label,
        flowcard_code: fc_link.code,
        flowcard_step_title: fc_link.step_title,
        flowcard_turn_label: fc_link.turn_label,
        flowcard_executed_at: fc_link.executed_at,
        flowcard_result_at: fc_link.result_at,
        flowcard_task_id: fc_link.task_id,
        flowcard_turn_id: fc_link.turn_id,
        flowcard_status_label: fc_link.status_label,
        flowcard_status_tone: fc_link.status_tone,
        flowcard_missing_note: fc_link.missing_note,
        is_long_report: report_sum.is_long_report,
        report_summary_headline: report_sum.headline,
        report_summary_impact: report_sum.impact,
        report_summary_action: report_sum.action,
        report_verdict_label: report_sum.verdict_label,
        report_verdict_tone: report_sum.verdict_tone,
        body_truncated,
        full_body_bytes,
        images,
    }
}

fn project_slot_dto(
    sid: SlotId,
    view: &AgentSlotRuntimeView,
    active_ws: &str,
    snap: &RuntimeSnapshot,
    plan_cache: &Mutex<MarkdownRenderCache>,
) -> MobileSlotDto {
    let pending_approval_count = snap
        .governance
        .approvals
        .iter()
        .filter(|a| a.target_slot_id == sid.id_str() && a.status == ApprovalStatus::Pending)
        .count();
    let needs_ownership_reconcile = snap.governance.ownerships.iter().any(|o| {
        o.holder_slot == sid.id_str()
            && matches!(
                o.state,
                OwnershipState::Suspended | OwnershipState::UncertainReconciliationRequired
            )
    });
    let session_id = if !view.active_session_id.is_empty() {
        view.active_session_id.clone()
    } else {
        view.selected_session_id.clone()
    };
    let lbl = snap
        .session_labels
        .get(&(view.provider.as_str().to_string(), session_id.clone()));
    let session_title = if session_id.is_empty() {
        String::new()
    } else {
        let raw = if view.selected_session_title.trim().is_empty() {
            None
        } else {
            Some(view.selected_session_title.as_str())
        };
        format_session_title_with_label(raw, &session_id, lbl)
    };
    let model_label = view
        .observed_model
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            if !view.requested_model.is_empty() {
                view.requested_model.clone()
            } else {
                slot_model_badge(view)
            }
        });
    let effort_label = view
        .observed_effort
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            if !view.requested_effort.is_empty() {
                view.requested_effort.clone()
            } else {
                "auto".to_string()
            }
        });

    // Cap per-slot serialized messages (hiding internal DA2 auto-audit logs from Codex chat)
    let visible_msgs: Vec<&LiveMessage> = view
        .messages
        .iter()
        .filter(|m| {
            sid != SlotId::Codex || !is_internal_da2_audit_message(&m.message_uid, &m.meta, &m.body)
        })
        .collect();
    let slot_cap = MAX_MOBILE_SLOT_MESSAGES.saturating_add(mobile_history_window_bonus());
    let start_idx = visible_msgs.len().saturating_sub(slot_cap);
    let msg_slice = &visible_msgs[start_idx..];
    let slice_len = msg_slice.len();
    let messages: Vec<MobileMessageDto> = msg_slice
        .iter()
        .enumerate()
        .map(|(i, m)| {
            let is_recent_tail = i + 2 >= slice_len;
            let cap = if is_recent_tail {
                if sid == SlotId::Codex {
                    INLINE_RECENT_CHAT_MSG_MAX_BYTES
                } else {
                    INLINE_RECENT_SECONDARY_SLOT_MSG_MAX_BYTES
                }
            } else {
                INLINE_OLDER_CHAT_MSG_MAX_BYTES
            };
            project_message_dto(m, sid, active_ws, snap, plan_cache, cap)
        })
        .collect();

    let vi = !snap.app_settings.language.trim().eq_ignore_ascii_case("en");
    let role_label = if sid == SlotId::Agent6 && vi {
        "Khảo sát & Phụ trợ (Helium · Chỉ đọc)".to_string()
    } else {
        view.assigned_role.label().to_string()
    };

    MobileSlotDto {
        slot_id: sid.id_str().to_string(),
        slot_number: sid.slot_number().to_string(),
        display_name: sid.display_name().to_string(),
        provider: view.provider.as_str().to_string(),
        connection_state: view.connection_state.as_label().to_string(),
        is_connected: view.connection_state == SlotConnectionState::Connected,
        is_connecting: matches!(
            view.connection_state,
            SlotConnectionState::Connecting | SlotConnectionState::Reconnecting
        ),
        is_busy: matches!(
            view.operation_state,
            SlotOperationState::Sending | SlotOperationState::Cancelling
        ),
        is_cancelling: view.operation_state == SlotOperationState::Cancelling,
        operation_state: view.operation_state.as_db_str().to_string(),
        selected_session_id: session_id,
        selected_session_title: session_title,
        model_label,
        effort_label,
        role_label,
        current_assignment: view.current_assignment.clone(),
        error: view.error.clone().unwrap_or_default(),
        pending_approval_count,
        needs_unknown_ack: view.operation_state == SlotOperationState::Unknown,
        needs_ownership_reconcile,
        history_has_more: view.history_has_more || start_idx > 0,
        history_loading: view.history_loading,
        is_orchestrator: view.is_orchestrator || sid.is_orchestrator_slot(),
        is_read_only: sid.is_read_only_channel(),
        supports_session_recovery: view.supports_session_recovery,
        runtime_capabilities_label: view.runtime_capabilities_label.clone(),
        active_recovery_session_id: if !view.active_recovery_session_id.is_empty() {
            view.active_recovery_session_id.clone()
        } else if sid.is_orchestrator_slot() {
            view.messages
                .iter()
                .rev()
                .find_map(|m| {
                    m.meta.split('|').find_map(|p| {
                        p.trim().strip_prefix("REC=").map(|v| v.trim().to_string())
                    })
                })
                .unwrap_or_default()
        } else {
            String::new()
        },
        active_recovery_workflow_id: if !view.active_recovery_workflow_id.is_empty() {
            view.active_recovery_workflow_id.clone()
        } else if sid.is_orchestrator_slot() {
            view.messages
                .iter()
                .rev()
                .find_map(|m| {
                    m.meta.split('|').find_map(|p| {
                        p.trim().strip_prefix("WF=").map(|v| v.trim().to_string())
                    })
                })
                .unwrap_or_default()
        } else {
            String::new()
        },
        active_recovery_step_id: if !view.active_recovery_step_id.is_empty() {
            view.active_recovery_step_id.clone()
        } else if sid.is_orchestrator_slot() {
            view.messages
                .iter()
                .rev()
                .find_map(|m| {
                    m.meta.split('|').find_map(|p| {
                        p.trim().strip_prefix("STEP=").map(|v| v.trim().to_string())
                    })
                })
                .unwrap_or_default()
        } else {
            String::new()
        },
        messages,
    }
}

fn project_discovered_session(
    s: &SessionSummary,
    provider: &str,
    snap: &RuntimeSnapshot,
    fav_set: &HashSet<(String, String)>,
) -> MobileSessionSummaryDto {
    let lbl = snap
        .session_labels
        .get(&(provider.to_string(), s.id.clone()));
    let title = format_session_title_with_label(s.name.as_deref(), &s.id, lbl);
    let bound_slot_id = SlotId::ALL
        .iter()
        .find(|&&sid| {
            let sv = snap.slot(sid);
            sv.provider.as_str() == provider
                && (sv.active_session_id == s.id || sv.selected_session_id == s.id)
        })
        .map(|sid| sid.id_str().to_string())
        .unwrap_or_default();

    let is_available = s.status.eq_ignore_ascii_case("available") || bound_slot_id.is_empty();

    MobileSessionSummaryDto {
        session_id: s.id.clone(),
        provider: provider.to_string(),
        title,
        cwd: s.cwd.clone().unwrap_or_default(),
        status: s.status.clone(),
        updated_at: s.updated_at.clone().unwrap_or_default(),
        updated_unix: s.updated_unix,
        is_favorite: fav_set.contains(&(provider.to_string(), s.id.clone())),
        assigned_slot: bound_slot_id.clone(),
        bound_slot_id,
        is_available,
    }
}

/// Authoritative single-source rule determining whether a workflow task still has
/// pending work and belongs in the Windows/iPhone workflow selector dropdowns.
/// Completed + user-accepted tasks that do not require re-verification, attention,
/// disk checking, or execution are omitted from the selector dropdowns while remaining
/// inspectable if currently open or linked from history/reports.
pub fn is_workflow_task_still_pending(
    snap: &RuntimeSnapshot,
    project_tasks: &[&OrchestratedTask],
    task: &OrchestratedTask,
    vi: bool,
) -> bool {
    let viewed = collect_viewed_plan_tasks(project_tasks, task, false);
    let canonical_anchor = viewed.first().copied().unwrap_or(task);
    let single_proj =
        project_shared_workflow_group_cached(snap, project_tasks, Some(canonical_anchor), false, vi);
    match single_proj.steps.iter().find(|s| s.task_id == task.task_id) {
        Some(step) => step.status_kind != "user_accepted",
        None => !(task.user_accepted && task.state == TaskState::Completed),
    }
}

/// Pure in-memory `RuntimeSnapshot -> MobileSyncStateDto` projection (`0` synchronous filesystem or SQLite calls!).
#[allow(clippy::too_many_arguments)]
pub fn project_mobile_sync_state(
    server_boot_id: &str,
    seq_id: u64,
    pc_name: &str,
    tailscale_ip: &str,
    state_db_path: &str,
    paired_devices: &[PairedMobileDevice],
    snap: &RuntimeSnapshot,
    plan_cache: &Mutex<MarkdownRenderCache>,
) -> MobileSyncStateDto {
    let vi = is_vi_cfg(&snap.app_settings);
    let selected_proj: RegisteredProjectRecord = snap
        .registered_projects
        .iter()
        .find(|p| p.is_selected)
        .or_else(|| snap.registered_projects.first())
        .cloned()
        .unwrap_or_else(|| RegisteredProjectRecord {
            project_id: "local".to_string(),
            name: "Local Workspace".to_string(),
            workspace_path: snap.app_settings.default_workspace_path.clone(),
            is_selected: true,
            created_at: String::new(),
            updated_at: String::new(),
        });

    let projects: Vec<MobileProjectDto> = snap
        .registered_projects
        .iter()
        .map(|p| {
            let status = snap
                .cached_fs
                .project_statuses
                .get(&p.project_id)
                .cloned()
                .unwrap_or_else(|| "Local Dir".to_string());
            MobileProjectDto {
                project_id: p.project_id.clone(),
                name: p.name.clone(),
                workspace_path: p.workspace_path.clone(),
                is_selected: p.project_id == selected_proj.project_id,
                status,
            }
        })
        .collect();

    let codex_5h_pct = snap
        .codex_env
        .quota_snapshot
        .as_ref()
        .and_then(|q| q.primary.as_ref())
        .map(|w| w.remaining_percent.clamp(0, 100))
        .unwrap_or(-1);
    let codex_wk_pct = snap
        .codex_env
        .quota_snapshot
        .as_ref()
        .and_then(|q| q.secondary.as_ref())
        .map(|w| w.remaining_percent.clamp(0, 100))
        .unwrap_or(-1);
    let agy_5h_pct = snap
        .agy_env
        .quota_snapshot
        .as_ref()
        .and_then(|q| q.primary.as_ref())
        .map(|w| w.remaining_percent.clamp(0, 100))
        .unwrap_or(-1);
    let agy_wk_pct = snap
        .agy_env
        .quota_snapshot
        .as_ref()
        .and_then(|q| q.secondary.as_ref())
        .map(|w| w.remaining_percent.clamp(0, 100))
        .unwrap_or(-1);

    let quotas = MobileQuotasDto {
        codex_5h_pct,
        codex_wk_pct,
        codex_summary: format_quota_line(snap.codex_env.quota_snapshot.as_ref(), vi),
        agy_5h_pct,
        agy_wk_pct,
        agy_summary: format_quota_line(snap.agy_env.quota_snapshot.as_ref(), vi),
        refreshing: snap.quota_refreshing,
    };

    // Unified Agent Group Chat timeline (excluding raw `"bridge"` machine blobs and internal DA2 audit cards)
    let mut raw_group: Vec<(SlotId, &LiveMessage)> = Vec::new();
    for &sid in &SlotId::ALL {
        for m in &snap.slot(sid).messages {
            if m.sender_kind != "bridge"
                && !is_internal_bridge_machine_prompt(&m.message_uid, &m.meta, &m.body)
            {
                raw_group.push((sid, m));
            }
        }
    }
    raw_group.sort_by_key(|(_, m)| (m.created_at_ms, m.id));
    let grp_cap = MAX_MOBILE_GROUP_MESSAGES.saturating_add(mobile_history_window_bonus());
    let grp_start = raw_group.len().saturating_sub(grp_cap);
    let group_history_has_more =
        grp_start > 0 || SlotId::ALL.iter().any(|&sid| snap.slot(sid).history_has_more);
    let grp_slice = &raw_group[grp_start..];
    let grp_len = grp_slice.len();
    let group_messages: Vec<MobileMessageDto> = grp_slice
        .iter()
        .enumerate()
        .map(|(i, (sid, m))| {
            let is_recent_tail = i + 2 >= grp_len;
            let cap = if is_recent_tail {
                INLINE_RECENT_CHAT_MSG_MAX_BYTES
            } else {
                INLINE_OLDER_CHAT_MSG_MAX_BYTES
            };
            project_message_dto(m, *sid, &selected_proj.workspace_path, snap, plan_cache, cap)
        })
        .collect();

    let slots: Vec<MobileSlotDto> = SlotId::ALL
        .iter()
        .map(|&sid| {
            project_slot_dto(
                sid,
                snap.slot(sid),
                &selected_proj.workspace_path,
                snap,
                plan_cache,
            )
        })
        .collect();

    let fav_set: HashSet<(String, String)> = snap
        .favorites
        .iter()
        .map(|f| (f.provider.clone(), f.session_id.clone()))
        .collect();
    let codex_sessions: Vec<MobileSessionSummaryDto> = snap
        .codex_env
        .discovered_sessions
        .iter()
        .take(50)
        .map(|s| project_discovered_session(s, "codex", snap, &fav_set))
        .collect();
    let agy_sessions: Vec<MobileSessionSummaryDto> = snap
        .agy_env
        .discovered_sessions
        .iter()
        .take(50)
        .map(|s| project_discovered_session(s, "agy", snap, &fav_set))
        .collect();
    let favorites: Vec<MobileFavoriteSessionDto> = snap
        .favorites
        .iter()
        .take(MAX_MOBILE_FAVORITES)
        .map(|f| {
            let assigned_slot = SlotId::ALL
                .iter()
                .find(|&&sid| {
                    let sv = snap.slot(sid);
                    sv.provider.as_str() == f.provider
                        && (sv.active_session_id == f.session_id
                            || sv.selected_session_id == f.session_id)
                })
                .map(|sid| sid.id_str().to_string())
                .unwrap_or_default();
            let is_available = assigned_slot.is_empty();
            MobileFavoriteSessionDto {
                provider: f.provider.clone(),
                session_id: f.session_id.clone(),
                title: f.title.clone(),
                cwd: f.cwd.clone(),
                last_updated_at: f.last_updated_at.clone(),
                updated_at: f.last_updated_at.clone(),
                starred_at: f.starred_at.clone(),
                is_favorite: true,
                assigned_slot,
                is_available,
            }
        })
        .collect();

    let discovered_sessions = MobileDiscoveredSessionsDto {
        codex_sessions,
        agy_sessions,
        favorites,
    };

    // Workflows & Active Task Steps projection
    let ctrl = &snap.orchestration.control;
    let project_tasks: Vec<&OrchestratedTask> = snap
        .orchestration
        .tasks
        .iter()
        .filter(|t| {
            t.project_id.trim().is_empty()
                || t.project_id.eq_ignore_ascii_case(&selected_proj.name)
                || t.project_id.eq_ignore_ascii_case(&selected_proj.project_id)
                || crate::governance::normalize_workspace_path(&t.workspace_path)
                    == crate::governance::normalize_workspace_path(&selected_proj.workspace_path)
        })
        .collect();

    let pending_tasks: Vec<&OrchestratedTask> = project_tasks
        .iter()
        .copied()
        .filter(|t| is_workflow_task_still_pending(snap, &project_tasks, t, vi))
        .collect();

    let active_task: Option<&OrchestratedTask> = if !ctrl.active_task_id.is_empty() {
        project_tasks
            .iter()
            .copied()
            .find(|t| t.task_id == ctrl.active_task_id)
            .or_else(|| pending_tasks.first().copied())
    } else {
        pending_tasks.first().copied()
    };

    let bounded_project_tasks: Vec<&OrchestratedTask> = pending_tasks
        .iter()
        .copied()
        .take(MAX_MOBILE_PROJECT_TASKS)
        .collect();

    let shared_wf_group =
        project_shared_workflow_group_cached(snap, &project_tasks, active_task, false, vi);

    let is_running = matches!(
        ctrl.control_state,
        OrchestrationControlState::Running
            | OrchestrationControlState::PauseRequested
            | OrchestrationControlState::CancelRequested
    ) || ctrl.active_execution_op_id.is_some();
    let is_cancelling = ctrl.control_state == OrchestrationControlState::CancelRequested
        || SlotId::ALL
            .iter()
            .any(|&sid| snap.slot(sid).operation_state == SlotOperationState::Cancelling);
    let is_paused =
        ctrl.manual_pause_active || ctrl.control_state == OrchestrationControlState::Paused;
    let action_busy = snap.has_any_orchestration_busy();
    let action_busy_label = if snap.codex_mediating_permission {
        if !snap.codex_mediating_banner_text.is_empty() {
            snap.codex_mediating_banner_text.clone()
        } else if vi {
            "⏳ Codex (DA2) đang thẩm định quyền kỹ thuật...".to_string()
        } else {
            "⏳ Codex (DA2) is mediating permission...".to_string()
        }
    } else if !snap.orch_busy_action.is_empty() {
        snap.orch_busy_action.clone()
    } else if snap.retry_backoff_in_flight {
        if vi {
            "⏳ Đang chờ tự động thử lại...".to_string()
        } else {
            "⏳ Preparing automatic retry...".to_string()
        }
    } else {
        String::new()
    };

    // Fast O(N_tasks) lightweight card projection for non-active workflow cards (zero FS/Git/markdown I/O!).
    // Reuses the already-computed `shared_wf_group` for the active task group.
    let tasks_dto: Vec<MobileTaskDto> = bounded_project_tasks
        .iter()
        .map(|t| {
            let is_in_active_group = active_task.is_some_and(|at| {
                at.project_id == t.project_id
                    && shared_wf_group.steps.iter().any(|s| s.task_id == t.task_id)
            });
            let (completed_s, total_s, st_lbl, st_tone, card_user_accepted) = if is_in_active_group {
                let all_single_user_accepted = !shared_wf_group.steps.is_empty()
                    && shared_wf_group.completed_steps >= shared_wf_group.total_steps
                    && shared_wf_group.steps.iter().all(|s| s.status_kind == "user_accepted");
                let (l, tn, acc) = if shared_wf_group.total_steps > 1 {
                    compute_workflow_group_header_status(
                        &shared_wf_group,
                        is_running,
                        is_paused,
                        is_cancelling,
                        all_single_user_accepted,
                        vi,
                    )
                } else {
                    let se = shared_wf_group.steps.iter().find(|s| s.task_id == t.task_id);
                    let (ll, tt) = match se {
                        Some(s) => (s.status_label.clone(), s.status_tone.clone()),
                        None => (
                            localized_task_state(t.state, vi).to_string(),
                            t.state.tone().to_string(),
                        ),
                    };
                    (ll, tt, t.user_accepted)
                };
                (shared_wf_group.completed_steps, shared_wf_group.total_steps, l, tn, acc)
            } else {
                let viewed = collect_viewed_plan_tasks(&project_tasks, *t, false);
                let tot = viewed.len().max(1);
                let mut done_cnt = 0usize;
                let mut all_acc = !viewed.is_empty();
                let mut attention_cnt = 0usize;
                let mut reverify_cnt = 0usize;
                for vt in &viewed {
                    let vt_done = vt.user_accepted
                        || vt.technical_accepted
                        || matches!(vt.state, TaskState::Completed | TaskState::Accepted);
                    if vt_done {
                        done_cnt += 1;
                    }
                    if !vt.user_accepted {
                        all_acc = false;
                    }
                    if matches!(vt.state, TaskState::Blocked | TaskState::Failed | TaskState::SuspendedQuota) {
                        attention_cnt += 1;
                    }
                    if vt.reassessment_required {
                        reverify_cnt += 1;
                    }
                }
                let (l, tn, acc) = if tot > 1 {
                    if attention_cnt > 0 {
                        (
                            if vi { "Cần bạn xử lý" } else { "Action Required" }.to_string(),
                            "amber".to_string(),
                            false,
                        )
                    } else if reverify_cnt > 0 {
                        (
                            if vi { "Cần kiểm tra lại" } else { "Needs Reverify" }.to_string(),
                            "amber".to_string(),
                            false,
                        )
                    } else if done_cnt >= tot {
                        if all_acc {
                            (
                                if vi { "Đã nghiệm thu" } else { "Accepted" }.to_string(),
                                "green".to_string(),
                                true,
                            )
                        } else {
                            (
                                if vi { "Đạt kiểm tra" } else { "Verified" }.to_string(),
                                "green".to_string(),
                                false,
                            )
                        }
                    } else if done_cnt > 0 {
                        (
                            if vi {
                                format!("{}/{} bước", done_cnt, tot)
                            } else {
                                format!("{}/{} steps", done_cnt, tot)
                            },
                            "blue".to_string(),
                            false,
                        )
                    } else {
                        (
                            localized_task_state(t.state, vi).to_string(),
                            t.state.tone().to_string(),
                            false,
                        )
                    }
                } else {
                    (
                        localized_task_state(t.state, vi).to_string(),
                        t.state.tone().to_string(),
                        t.user_accepted,
                    )
                };
                (done_cnt, tot, l, tn, acc)
            };
            MobileTaskDto {
                task_id: t.task_id.clone(),
                project_id: t.project_id.clone(),
                workspace_path: t.workspace_path.clone(),
                title: t.title.clone(),
                objective: t.objective.clone(),
                state: format!("{:?}", t.state).to_ascii_lowercase(),
                state_label: st_lbl,
                state_tone: st_tone,
                executor_slot: t.executor_slot.id_str().to_string(),
                verifier_slot: t.verifier_slot.id_str().to_string(),
                target_paths: t.target_paths.clone(),
                depends_on_tasks: t.depends_on.clone(),
                technical_accepted: t.technical_accepted,
                user_accepted: card_user_accepted,
                reassessment_required: t.reassessment_required,
                reassessment_completed: t.reassessment_completed,
                consecutive_revision_failures: t.consecutive_revision_failures,
                blocker_reason: t.blocker_reason.clone(),
                completed_steps: completed_s,
                total_steps: total_s,
                updated_at: t.updated_at.clone(),
                created_at_label: format_task_created_short_label(&t.created_at),
                created_at_full_label: format_task_created_full_label(&t.created_at),
                display_title: {
                    let short_dt = format_task_created_short_label(&t.created_at);
                    let clean_t = humanize_original_step_title(&t.title);
                    if short_dt.is_empty() {
                        clean_t
                    } else {
                        format!("{} · {}", short_dt, clean_t)
                    }
                },
            }
        })
        .collect();

    let completed_steps = shared_wf_group.completed_steps;
    let total_steps = shared_wf_group.total_steps;
    let mut active_task_steps: Vec<MobileStepDto> = Vec::new();
    let mut banner_kind = String::new();
    let mut banner_text = String::new();
    let mut banner: Option<MobileBannerDto> = None;
    let mut can_accept_existing_targets = false;
    let mut can_fast_accept_verified = false;
    let mut fast_accept_has_unpassed_cases = false;
    let mut fast_accept_warning_note = String::new();
    let mut can_vcp_commit = false;
    let mut vcp_commit_summary = String::new();
    let mut has_recoverable_head = false;

    if let Some(task) = active_task {
        let mut task_ops: Vec<&RuntimeOperation> = snap
            .orchestration
            .operations
            .iter()
            .filter(|o| o.task_id == task.task_id)
            .collect();
        task_ops.sort_by_key(|o| o.sequence_order);

        let needs_reassessment = task.reassessment_required && !task.reassessment_completed;
        let gates_eval = snap.orchestration.last_handover_eval.as_ref();

        let total_task_ops = task_ops.len();
        for (op_idx, op) in task_ops.iter().enumerate() {
            let is_recent_op = op_idx + 4 >= total_task_ops;
            let deps_done = op.depends_on_ops.iter().all(|dep| {
                task_ops
                    .iter()
                    .find(|p| p.operation_id == *dep)
                    .is_some_and(|p| p.state == OperationState::Completed)
            });
            let can_retry_op = !is_running
                && !action_busy
                && !needs_reassessment
                && op.stop_confirmed
                && deps_done
                && matches!(
                    op.state,
                    OperationState::Failed
                        | OperationState::Blocked
                        | OperationState::Interrupted
                        | OperationState::Cancelled
                );
            if can_retry_op {
                has_recoverable_head = true;
            }
            let has_outcome = op.state == OperationState::Completed
                || !op.evidence_summary.trim().is_empty()
                || !op.blocker_reason.trim().is_empty();
            let raw_ev_text = if !op.evidence_summary.trim().is_empty() {
                op.evidence_summary.clone()
            } else if !op.blocker_reason.trim().is_empty() {
                op.blocker_reason.clone()
            } else {
                String::new()
            };
            let ev_key = if !raw_ev_text.is_empty() {
                format!("ev:{}", op.operation_id)
            } else {
                String::new()
            };
            let ev_hash = translation_source_hash(&raw_ev_text);
            let raw_translated_ev = if !ev_key.is_empty() {
                snap.translations
                    .get(&ev_key)
                    .filter(|r| r.source_hash == ev_hash && !r.translated_vi.trim().is_empty())
                    .map(|r| r.translated_vi.clone())
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let ev_cap = if is_recent_op {
                INLINE_STEP_EVIDENCE_MAX_BYTES
            } else {
                INLINE_OLDER_STEP_EVIDENCE_MAX_BYTES
            };
            let ev_text = truncate_utf8_preview(&raw_ev_text, ev_cap).0;
            let translated_ev = truncate_utf8_preview(&raw_translated_ev, ev_cap).0;
            let (gates_passed, gates_total, gate_blocker) = match gates_eval
                .filter(|ge| ge.operation_id == op.operation_id)
            {
                Some(ge) => {
                    let passed = ge.gates.iter().filter(|g| g.passed).count();
                    let tot = ge.gates.len();
                    let blk = ge
                        .gates
                        .iter()
                        .find(|g| !g.passed)
                        .map(|g| format!("{}: {}", g.gate_id, g.detail))
                        .unwrap_or_default();
                    (passed, tot, blk)
                }
                None => (if op.state == OperationState::Completed { 7 } else { 0 }, 7, op.blocker_reason.clone()),
            };

            let obj_summary = if !op.step_objective.trim().is_empty() {
                op.step_objective.clone()
            } else {
                task.objective.clone()
            };
            let ev_tr_err = if !ev_key.is_empty() {
                snap.translation_errors
                    .get(&ev_key)
                    .cloned()
                    .unwrap_or_default()
            } else {
                String::new()
            };
            let prompt_cap = if is_recent_op {
                INLINE_PROMPT_PREVIEW_MAX_BYTES
            } else {
                INLINE_OLDER_PROMPT_PREVIEW_MAX_BYTES
            };
            let (prompt_preview, prompt_truncated) =
                truncate_utf8_preview(&op.dispatched_prompt, prompt_cap);

            active_task_steps.push(MobileStepDto {
                operation_id: op.operation_id.clone(),
                task_id: op.task_id.clone(),
                sequence_order: op.sequence_order,
                kind: format!("{:?}", op.kind).to_ascii_lowercase(),
                kind_label: localized_op_kind(op.kind, vi).to_string(),
                slot_id: op.slot_id.id_str().to_string(),
                slot_name: op.slot_id.display_name().to_string(),
                state: format!("{:?}", op.state).to_ascii_lowercase(),
                state_label: localized_op_state(op.state, vi).to_string(),
                state_tone: op.state.tone().to_string(),
                complexity: op.complexity_level.clone(),
                model_tier: if op.target_model.is_empty() {
                    "native".to_string()
                } else {
                    op.target_model.clone()
                },
                effort: if op.target_effort.is_empty() {
                    "auto".to_string()
                } else {
                    op.target_effort.clone()
                },
                routing_rationale: op.routing_rationale.clone(),
                objective_summary: obj_summary,
                target_paths: task.target_paths.clone(),
                gate_summary: format!("{}/{} HG", gates_passed, gates_total),
                gates_passed,
                gates_total,
                gate_blocker,
                has_outcome,
                evidence_text: ev_text,
                evidence_key: ev_key.clone(),
                translated_evidence_vi: translated_ev,
                is_translating: !ev_key.is_empty() && snap.translating_keys.contains(&ev_key),
                translation_error: ev_tr_err,
                prompt_text: prompt_preview,
                prompt_truncated,
                assembly_mode: op.assembly_mode.clone(),
                is_blind_review: op.kind == OperationKind::IndependentVerification,
                can_retry: can_retry_op,
            });
        }

        can_fast_accept_verified = can_fast_accept_verified_task(snap, &task.task_id);
        if let Some(warn) = fast_accept_unpassed_cases_warning(snap, &task.task_id) {
            fast_accept_has_unpassed_cases = true;
            fast_accept_warning_note = warn;
        }
        let ready_targets = snap.cached_fs.ready_target_task_ids.contains(&task.task_id);
        can_accept_existing_targets = !is_running
            && !action_busy
            && ready_targets
            && task_ops.iter().any(|o| {
                o.kind.is_write_capable()
                    && matches!(o.state, OperationState::Blocked | OperationState::Failed)
            });

        // VCP local commit summary & readiness (pure cached_fs check, zero disk I/O!)
        for vr in &snap.governance.verification_refs {
            let tid = vr.candidate_id.strip_prefix("vcp-").unwrap_or(&vr.candidate_id);
            if tid == task.task_id && vr.summary.contains("VCP Local Commit ") {
                vcp_commit_summary = vr.summary.clone();
            }
        }
        let ws_norm = crate::governance::normalize_workspace_path(&task.workspace_path);
        let ws_is_git = snap.cached_fs.git_workspaces.contains(&ws_norm);
        can_vcp_commit = snap.app_settings.vcp_local_commit_enabled
            && ws_is_git
            && task.state == TaskState::Completed
            && task.technical_accepted
            && task.user_accepted
            && !task.target_paths.is_empty()
            && vcp_commit_summary.is_empty()
            && !action_busy;

        let has_pending_write_op = task_ops.iter().any(|o| {
            o.kind.is_write_capable()
                && !matches!(o.state, OperationState::Completed | OperationState::Cancelled)
        });
        let has_active_task_write_grant = snap.governance.approvals.iter().any(|ap| {
            ap.is_active_grant()
                && ap.action_kind == "write_workspace_source"
                && ap.target_slot_id == task.executor_slot.id_str()
                && (ap.task_id.is_empty() || ap.task_id == task.task_id)
        });
        let hg07_missing_approval = gates_eval.is_some_and(|ev| {
            ev.gates.iter().any(|g| {
                g.gate_id == "HG-07"
                    && !g.passed
                    && (g.detail.contains("Waiting for Approval")
                        || g.detail.contains("ApprovalRequired")
                        || g.detail.contains("No active scoped approval")
                        || g.detail.contains("Request approval"))
            })
        });
        let next_pending_op = task_ops
            .iter()
            .copied()
            .find(|o| !matches!(o.state, OperationState::Completed | OperationState::Cancelled));
        let next_op_needs_write_grant = next_pending_op
            .is_some_and(|o| o.kind.is_write_capable() && !has_active_task_write_grant);

        let unknown_op = task_ops
            .iter()
            .copied()
            .find(|o| o.state == OperationState::Unknown);
        let unknown_slot = SlotId::ALL
            .iter()
            .copied()
            .find(|&sid| snap.slot(sid).operation_state == SlotOperationState::Unknown)
            .or_else(|| unknown_op.map(|o| o.slot_id));
        let suspended_ownership = snap.governance.ownerships.iter().find(|o| {
            matches!(
                o.state,
                OwnershipState::Suspended | OwnershipState::UncertainReconciliationRequired
            ) && (o.task_id.is_empty() || o.task_id == task.task_id)
        });
        let exhausted_budget = snap.budgets.iter().find(|b| {
            b.used >= clamp_shared_budget_limit(b.limit) && clamp_shared_budget_limit(b.limit) > 0
        });
        let has_reserved_budget_now = snap
            .orchestration
            .budget_reservations
            .iter()
            .any(|r| r.state == BudgetReservationState::Reserved);
        let can_reset_budget_now = !is_running
            && !action_busy
            && !has_reserved_budget_now
            && snap.active_operations() == 0;
        let codex_ready_for_da2 =
            snap.slot(SlotId::Codex).connection_state == SlotConnectionState::Connected && !action_busy;

        let mk_action = |id: &str,
                         label_vi: &str,
                         label_en: &str,
                         busy_vi: &str,
                         busy_en: &str,
                         style: &str,
                         command: &str,
                         payload: serde_json::Value,
                         confirm_prompt: Option<String>,
                         navigate_tab: Option<i32>,
                         enabled: bool| MobileBannerActionDto {
            id: id.to_string(),
            label: if vi { label_vi.to_string() } else { label_en.to_string() },
            busy_label: if vi { busy_vi.to_string() } else { busy_en.to_string() },
            style: style.to_string(),
            command: command.to_string(),
            payload,
            confirm_prompt,
            navigate_tab,
            enabled,
        };

        // Contextual Server-Driven Banner resolution (all 12 stop/status conditions)
        if snap.codex_mediating_permission {
            banner_kind = "codex-mediating".to_string();
            banner_text = action_busy_label.clone();
            banner = Some(MobileBannerDto {
                kind: banner_kind.clone(),
                tone: "blue".to_string(),
                icon: "sparkles".to_string(),
                title: if vi {
                    "Codex (DA2) đang thẩm định quyền kỹ thuật".to_string()
                } else {
                    "Codex (DA2) is mediating permission".to_string()
                },
                body: banner_text.clone(),
                actions: vec![mk_action(
                    "cancel_mediation",
                    "⏹ Hủy thẩm định",
                    "⏹ Cancel Mediation",
                    "Đang hủy...",
                    "Cancelling...",
                    "danger",
                    "cancel_orchestration",
                    json!({}),
                    None,
                    None,
                    !is_cancelling,
                )],
            });
        } else if unknown_op.is_some() || unknown_slot.is_some() || suspended_ownership.is_some() {
            banner_kind = "reconcile".to_string();
            let mut actions = Vec::new();
            if let Some(sid) = unknown_slot {
                banner_text = if vi {
                    format!(
                        "Thao tác trên {} bị gián đoạn trước khi xác nhận — cần bấm Đối soát trạng thái trước khi chạy tiếp.",
                        sid.display_name()
                    )
                } else {
                    format!(
                        "An operation on {} was interrupted before confirmation — reconcile slot state before continuing.",
                        sid.display_name()
                    )
                };
                actions.push(mk_action(
                    "ack_unknown",
                    &format!("🔍 Đối soát {}", sid.display_name()),
                    &format!("🔍 Reconcile {}", sid.display_name()),
                    "Đang đối soát...",
                    "Reconciling...",
                    "primary",
                    "acknowledge_unknown",
                    json!({ "slot_id": sid.id_str() }),
                    None,
                    None,
                    !action_busy,
                ));
            } else if let Some(own) = suspended_ownership {
                let holder_name = SlotId::from_id_str(&own.holder_slot)
                    .map(|s| s.display_name().to_string())
                    .unwrap_or_else(|| own.holder_slot.clone());
                banner_text = if vi {
                    format!(
                        "Khóa ghi thư mục của {} đang treo ({}) — cần Đối soát khóa ghi để mở lại quy trình.",
                        holder_name,
                        own.path_scope.join(", ")
                    )
                } else {
                    format!(
                        "Workspace write lock held by {} is suspended ({}) — reconcile ownership to continue.",
                        holder_name,
                        own.path_scope.join(", ")
                    )
                };
                actions.push(mk_action(
                    "reconcile_own",
                    &format!("🔓 Đối soát khóa ghi ({})", holder_name),
                    &format!("🔓 Reconcile Lock ({})", holder_name),
                    "Đang đối soát...",
                    "Reconciling...",
                    "primary",
                    "reconcile_ownership",
                    json!({ "slot_id": own.holder_slot }),
                    None,
                    None,
                    !action_busy,
                ));
            } else {
                banner_text = if vi {
                    "Có thao tác bị gián đoạn cần Đối soát trạng thái trước khi tiếp tục.".to_string()
                } else {
                    "An interrupted operation requires reconciliation before continuing.".to_string()
                };
            }
            banner = Some(MobileBannerDto {
                kind: banner_kind.clone(),
                tone: "red".to_string(),
                icon: "exclamationmark.triangle.fill".to_string(),
                title: if vi {
                    "Cần đối soát trạng thái trước khi tiếp tục".to_string()
                } else {
                    "State Reconciliation Required".to_string()
                },
                body: banner_text.clone(),
                actions,
            });
        } else if needs_reassessment {
            banner_kind = "reassessment".to_string();
            let approved_scope_len = shared_wf_group
                .steps
                .iter()
                .find(|s| s.task_id == task.task_id)
                .and_then(|s| s.scope_expansion.as_ref())
                .filter(|se| se.status == "approved")
                .map(|se| se.current_paths.len());
            banner_text = if let Some(path_count) = approved_scope_len {
                if vi {
                    format!(
                        "Đã lưu phạm vi · {} tệp, nhưng {} đang tạm dừng sau {} lần sửa chưa đạt. Hãy để Codex phân tích nguyên nhân gốc và đề xuất hướng xử lý trước khi chạy tiếp.",
                        path_count,
                        task.task_id,
                        task.consecutive_revision_failures.max(1)
                    )
                } else {
                    format!(
                        "Scope saved · {} file(s), but {} paused after {} unsuccessful turns. Run Codex root-cause diagnosis & proposal before continuing.",
                        path_count,
                        task.task_id,
                        task.consecutive_revision_failures.max(1)
                    )
                }
            } else if !task.blocker_reason.trim().is_empty() {
                task.blocker_reason.clone()
            } else if vi {
                format!(
                    "{} đã tạm dừng sau {} lần sửa chưa đạt — hãy bấm 'Codex phân tích & đề xuất xử lý' để xác định nguyên nhân gốc.",
                    task.task_id, task.consecutive_revision_failures
                )
            } else {
                format!(
                    "{} paused after {} consecutive unsuccessful turns — run Codex Diagnosis & Proposal to identify the root cause.",
                    task.task_id, task.consecutive_revision_failures
                )
            };
            let mut actions = vec![mk_action(
                "reassess",
                "Codex phân tích & đề xuất xử lý",
                "Codex Diagnose & Propose",
                "Codex đang phân tích...",
                "Codex analyzing...",
                "primary",
                "v31_diagnose_propose",
                json!({ "workflow_id": task.task_id, "step_id": "" }),
                None,
                None,
                !action_busy,
            )];
            if can_fast_accept_verified {
                let (fa_vi, fa_en, fa_style, fa_confirm) = if fast_accept_has_unpassed_cases {
                    (
                        "⚠️ Chốt Đạt dù còn ca chưa đạt (DA3)",
                        "⚠️ DA3 Accept With Remaining Failures",
                        "warning",
                        fast_accept_warning_note.clone(),
                    )
                } else {
                    (
                        "⚡ Chốt Đạt & Bỏ qua sửa đổi thừa (DA3)",
                        "⚡ DA3 Fast-Accept Verified Work",
                        "success",
                        if vi {
                            "Chốt nghiệm thu nhanh (DA3) dựa trên bằng chứng kiểm chứng đã đạt và bỏ qua bước sửa đổi thừa?".to_string()
                        } else {
                            "Fast-accept verified work (DA3) and skip redundant revision?".to_string()
                        },
                    )
                };
                actions.push(mk_action(
                    "fast_accept",
                    fa_vi,
                    fa_en,
                    "Đang chốt đạt...",
                    "Accepting...",
                    fa_style,
                    "fast_accept_verified",
                    json!({ "task_id": task.task_id }),
                    Some(fa_confirm),
                    None,
                    !action_busy,
                ));
            }
            banner = Some(MobileBannerDto {
                kind: banner_kind.clone(),
                tone: "amber".to_string(),
                icon: "arrow.triangle.2.circlepath.circle.fill".to_string(),
                title: if vi {
                    format!("Cần Tái đánh giá sau {} lần sửa đổi", task.consecutive_revision_failures)
                } else {
                    format!("Reassessment Required ({} revisions)", task.consecutive_revision_failures)
                },
                body: banner_text.clone(),
                actions,
            });
        } else if let Some(blocked_op) = task_ops
            .iter()
            .copied()
            .find(|o| o.state == OperationState::Blocked)
        {
            banner_kind = "blocked-step".to_string();
            let raw_reason = if !blocked_op.blocker_reason.trim().is_empty() {
                blocked_op.blocker_reason.clone()
            } else if !task.blocker_reason.trim().is_empty() {
                task.blocker_reason.clone()
            } else if vi {
                "Bước này bị dừng do cổng bàn giao hoặc thiếu quyền thực thi.".to_string()
            } else {
                "Step halted by handover gate or missing execution permission.".to_string()
            };
            banner_text = raw_reason.clone();
            let step_title = if vi {
                format!(
                    "Bước {} bị chặn ({} · {})",
                    blocked_op.sequence_order,
                    localized_op_kind(blocked_op.kind, true),
                    blocked_op.slot_id.display_name()
                )
            } else {
                format!(
                    "Step {} Blocked ({} · {})",
                    blocked_op.sequence_order,
                    blocked_op.kind.short_label(),
                    blocked_op.slot_id.display_name()
                )
            };
            let slot_online = snap.slot(blocked_op.slot_id).connection_state == SlotConnectionState::Connected;
            let mut actions = Vec::new();
            if !slot_online {
                actions.push(mk_action(
                    "connect_blocked_slot",
                    &format!("🔌 Kết nối lại {}", blocked_op.slot_id.display_name()),
                    &format!("🔌 Reconnect {}", blocked_op.slot_id.display_name()),
                    "Đang kết nối...",
                    "Reconnecting...",
                    "primary",
                    "connect_slot",
                    json!({ "slot_id": blocked_op.slot_id.id_str() }),
                    None,
                    None,
                    !action_busy,
                ));
            }
            if exhausted_budget.is_some() && (raw_reason.contains("HG-06") || raw_reason.to_ascii_lowercase().contains("budget") || raw_reason.contains("ngân sách")) {
                actions.push(mk_action(
                    "reset_budget_blocked",
                    "🔄 Đặt lại bộ đếm ngân sách về 0",
                    "🔄 Reset Shared Budget Counters",
                    "Đang đặt lại...",
                    "Resetting...",
                    "primary",
                    "reset_budgets_used",
                    json!({}),
                    Some(if vi {
                        "Đặt lại toàn bộ bộ đếm ngân sách dùng chung đã dùng về 0 để tiếp tục chạy quy trình?".to_string()
                    } else {
                        "Reset all shared budget used counters to 0 to continue?".to_string()
                    }),
                    None,
                    can_reset_budget_now,
                ));
            }
            actions.push(mk_action(
                "resolve_codex",
                if codex_ready_for_da2 {
                    "🤖 Nhờ Codex Đánh giá & Chạy lại"
                } else {
                    "🤖 Nhờ Codex Đánh giá (Cần kết nối Codex)"
                },
                if codex_ready_for_da2 {
                    "🤖 Ask Codex (DA2) & Rerun"
                } else {
                    "🤖 Ask Codex (Connect Codex first)"
                },
                "Đang gửi Codex...",
                "Asking Codex...",
                "primary",
                "resolve_via_codex",
                json!({ "task_id": task.task_id }),
                None,
                None,
                codex_ready_for_da2,
            ));
            actions.push(mk_action(
                "user_grant",
                "✅ Tôi Cấp quyền Phạm vi & Chạy lại",
                "✅ Grant Scope (DA3) & Rerun",
                "Đang cấp quyền...",
                "Granting...",
                "secondary",
                "user_grant_and_rerun",
                json!({ "task_id": task.task_id }),
                Some(if vi {
                    format!(
                        "Cấp quyền phạm vi tác vụ (DA3) cho {} và chạy lại Bước {}?",
                        blocked_op.slot_id.display_name(),
                        blocked_op.sequence_order
                    )
                } else {
                    format!(
                        "Grant DA3 task-scoped permission to {} and rerun Step {}?",
                        blocked_op.slot_id.display_name(),
                        blocked_op.sequence_order
                    )
                }),
                None,
                !action_busy,
            ));
            if can_accept_existing_targets {
                actions.push(mk_action(
                    "accept_existing",
                    "📦 Tệp đích đã sẵn sàng -> Sang Kiểm chứng",
                    "📦 Accept Existing Targets -> Verify",
                    "Đang kiểm tra SHA-256...",
                    "Verifying SHA-256...",
                    "success",
                    "accept_existing_targets",
                    json!({ "task_id": task.task_id }),
                    None,
                    None,
                    !action_busy,
                ));
            }
            actions.push(mk_action(
                "retry_blocked",
                "↻ Thử chạy lại Bước này",
                "↻ Retry Step",
                "Đang chạy lại...",
                "Retrying...",
                "secondary",
                "retry_step",
                json!({ "task_id": task.task_id, "operation_id": blocked_op.operation_id }),
                None,
                None,
                !action_busy,
            ));
            banner = Some(MobileBannerDto {
                kind: banner_kind.clone(),
                tone: "amber".to_string(),
                icon: "hand.raised.fill".to_string(),
                title: step_title,
                body: raw_reason,
                actions,
            });
        } else if let Some(failed_op) = task_ops
            .iter()
            .copied()
            .find(|o| o.state == OperationState::Failed)
        {
            banner_kind = "failed-step".to_string();
            let raw_reason = if !failed_op.blocker_reason.trim().is_empty() {
                failed_op.blocker_reason.clone()
            } else if !task.blocker_reason.trim().is_empty() {
                task.blocker_reason.clone()
            } else if vi {
                "Bước thực thi gặp lỗi kết nối hoặc tiến trình Agent dừng đột ngột.".to_string()
            } else {
                "Step execution failed due to adapter error or unexpected turn termination.".to_string()
            };
            banner_text = raw_reason.clone();
            let step_title = if vi {
                format!(
                    "Bước {} thất bại ({} · {})",
                    failed_op.sequence_order,
                    localized_op_kind(failed_op.kind, true),
                    failed_op.slot_id.display_name()
                )
            } else {
                format!(
                    "Step {} Failed ({} · {})",
                    failed_op.sequence_order,
                    failed_op.kind.short_label(),
                    failed_op.slot_id.display_name()
                )
            };
            let slot_online = snap.slot(failed_op.slot_id).connection_state == SlotConnectionState::Connected;
            let mut actions = Vec::new();
            if !slot_online {
                actions.push(mk_action(
                    "reconnect_failed_slot",
                    &format!("🔌 Kết nối lại {}", failed_op.slot_id.display_name()),
                    &format!("🔌 Reconnect {}", failed_op.slot_id.display_name()),
                    "Đang kết nối...",
                    "Reconnecting...",
                    "primary",
                    "reconnect_slot",
                    json!({ "slot_id": failed_op.slot_id.id_str() }),
                    None,
                    None,
                    !action_busy,
                ));
            }
            actions.push(mk_action(
                "retry_failed",
                "↻ Chạy lại Bước bị lỗi",
                "↻ Retry Failed Step",
                "Đang chạy lại...",
                "Retrying...",
                "primary",
                "retry_step",
                json!({ "task_id": task.task_id, "operation_id": failed_op.operation_id }),
                None,
                None,
                !action_busy,
            ));
            if can_accept_existing_targets {
                actions.push(mk_action(
                    "accept_existing_failed",
                    "📦 Tệp đích đã sẵn sàng -> Sang Kiểm chứng",
                    "📦 Accept Existing Targets -> Verify",
                    "Đang kiểm tra SHA-256...",
                    "Verifying SHA-256...",
                    "success",
                    "accept_existing_targets",
                    json!({ "task_id": task.task_id }),
                    None,
                    None,
                    !action_busy,
                ));
            }
            if codex_ready_for_da2 {
                actions.push(mk_action(
                    "resolve_codex_failed",
                    "🤖 Nhờ Codex Phân tích & Chạy lại",
                    "🤖 Ask Codex (DA2) & Rerun",
                    "Đang gửi Codex...",
                    "Asking Codex...",
                    "secondary",
                    "resolve_via_codex",
                    json!({ "task_id": task.task_id }),
                    None,
                    None,
                    !action_busy,
                ));
            }
            banner = Some(MobileBannerDto {
                kind: banner_kind.clone(),
                tone: "red".to_string(),
                icon: "xmark.octagon.fill".to_string(),
                title: step_title,
                body: raw_reason,
                actions,
            });
        } else if let Some(int_op) = task_ops
            .iter()
            .copied()
            .find(|o| o.state == OperationState::Interrupted)
        {
            banner_kind = "interrupted".to_string();
            banner_text = if !int_op.blocker_reason.trim().is_empty() {
                int_op.blocker_reason.clone()
            } else if vi {
                format!(
                    "Bước {} ({} · {}) đã tạm dừng giữa chừng — bạn có thể chạy lại bước này.",
                    int_op.sequence_order,
                    localized_op_kind(int_op.kind, true),
                    int_op.slot_id.display_name()
                )
            } else {
                format!(
                    "Step {} ({} · {}) was interrupted — ready to retry.",
                    int_op.sequence_order,
                    int_op.kind.short_label(),
                    int_op.slot_id.display_name()
                )
            };
            banner = Some(MobileBannerDto {
                kind: banner_kind.clone(),
                tone: "amber".to_string(),
                icon: "pause.circle.fill".to_string(),
                title: if vi {
                    format!("Bước {} đang tạm dừng", int_op.sequence_order)
                } else {
                    format!("Step {} Interrupted", int_op.sequence_order)
                },
                body: banner_text.clone(),
                actions: vec![mk_action(
                    "retry_interrupted",
                    "↻ Tiếp tục chạy Bước này",
                    "↻ Resume Interrupted Step",
                    "Đang khởi chạy...",
                    "Dispatching...",
                    "primary",
                    "retry_step",
                    json!({ "task_id": task.task_id, "operation_id": int_op.operation_id }),
                    None,
                    None,
                    !action_busy,
                )],
            });
        } else if has_pending_write_op
            && !has_active_task_write_grant
            && (hg07_missing_approval || next_op_needs_write_grant)
        {
            banner_kind = "write-approval".to_string();
            banner_text = if vi {
                format!(
                    "Cần phê duyệt: {} cần Cấp quyền ghi trên '{}' để thực thi Bước Thực thi.",
                    task.executor_slot.display_name(),
                    task.target_paths.join(", ")
                )
            } else {
                format!(
                    "Action Required: {} needs Write Approval on '{}' to proceed with Implement.",
                    task.executor_slot.display_name(),
                    task.target_paths.join(", ")
                )
            };
            banner = Some(MobileBannerDto {
                kind: banner_kind.clone(),
                tone: "amber".to_string(),
                icon: "lock.open.fill".to_string(),
                title: if vi {
                    format!("Cần cấp quyền ghi cho {}", task.executor_slot.display_name())
                } else {
                    format!("Write Approval Needed for {}", task.executor_slot.display_name())
                },
                body: banner_text.clone(),
                actions: vec![mk_action(
                    "approve_write",
                    "✅ Cấp quyền Ghi cho Tác vụ này",
                    "✅ Grant Task Write Approval",
                    "Đang cấp quyền...",
                    "Granting...",
                    "primary",
                    "approve_task_write",
                    json!({ "task_id": task.task_id }),
                    None,
                    None,
                    !action_busy,
                )],
            });
        } else if !is_running
            && !matches!(task.state, TaskState::Completed | TaskState::Cancelled)
            && next_pending_op.is_some_and(|op| {
                snap.slot(op.slot_id).connection_state != SlotConnectionState::Connected
            })
        {
            let op = next_pending_op.unwrap();
            let sid = op.slot_id;
            let connecting = matches!(
                snap.slot(sid).connection_state,
                SlotConnectionState::Connecting | SlotConnectionState::Reconnecting
            );
            banner_kind = "slot-disconnected".to_string();
            banner_text = if vi {
                format!(
                    "Bước tiếp theo (Bước {} · {}) cần Đặc vụ {} đang Kết nối để bắt đầu.",
                    op.sequence_order,
                    localized_op_kind(op.kind, true),
                    sid.display_name()
                )
            } else {
                format!(
                    "Next step (Step {} · {}) requires {} to be Connected.",
                    op.sequence_order,
                    op.kind.short_label(),
                    sid.display_name()
                )
            };
            banner = Some(MobileBannerDto {
                kind: banner_kind.clone(),
                tone: "amber".to_string(),
                icon: "bolt.horizontal.circle.fill".to_string(),
                title: if vi {
                    format!("Đặc vụ {} chưa kết nối", sid.display_name())
                } else {
                    format!("{} is Disconnected", sid.display_name())
                },
                body: banner_text.clone(),
                actions: vec![
                    mk_action(
                        "connect_next_slot",
                        &format!("🔌 Kết nối {} ngay", sid.display_name()),
                        &format!("🔌 Connect {}", sid.display_name()),
                        "Đang kết nối...",
                        "Connecting...",
                        "primary",
                        "connect_slot",
                        json!({ "slot_id": sid.id_str() }),
                        None,
                        None,
                        !connecting && !action_busy,
                    ),
                    mk_action(
                        "open_agents_tab",
                        "⚙️ Mở trang Đặc vụ",
                        "⚙️ Open Agents Tab",
                        "",
                        "",
                        "secondary",
                        "",
                        json!({}),
                        None,
                        Some(2),
                        true,
                    ),
                ],
            });
        } else if !is_running
            && !matches!(task.state, TaskState::Completed | TaskState::Cancelled)
            && is_paused
        {
            banner_kind = "paused".to_string();
            banner_text = if vi {
                "Điều phối đang ở trạng thái Tạm dừng thủ công — bấm Tiếp tục để mở khóa nút Chạy.".to_string()
            } else {
                "Orchestration is manually paused — tap Resume to unlock execution.".to_string()
            };
            banner = Some(MobileBannerDto {
                kind: banner_kind.clone(),
                tone: "amber".to_string(),
                icon: "pause.fill".to_string(),
                title: if vi {
                    "Quy trình đang Tạm dừng".to_string()
                } else {
                    "Workflow Paused".to_string()
                },
                body: banner_text.clone(),
                actions: vec![mk_action(
                    "resume_wf",
                    "▶ Tiếp tục Điều phối",
                    "▶ Resume Orchestration",
                    "Đang mở lại...",
                    "Resuming...",
                    "primary",
                    "resume_orchestration",
                    json!({}),
                    None,
                    None,
                    !action_busy,
                )],
            });
        } else if !is_running
            && !matches!(task.state, TaskState::Completed | TaskState::Cancelled)
            && ctrl.execution_mode == ExecutionMode::ReviewOnly
        {
            banner_kind = "review-only".to_string();
            banner_text = if vi {
                "Chế độ hiện tại là 'Chỉ xem xét (Không sửa mã)' nên nút Chạy đang khóa. Hãy chuyển sang Tự động theo Tác vụ hoặc Thủ công từng bước.".to_string()
            } else {
                "Execution mode is set to 'Review Only'. Switch to Selected Task Auto or Manual Step-by-Step to run.".to_string()
            };
            banner = Some(MobileBannerDto {
                kind: banner_kind.clone(),
                tone: "amber".to_string(),
                icon: "eye.fill".to_string(),
                title: if vi {
                    "Đang khóa chạy ở chế độ Chỉ xem xét".to_string()
                } else {
                    "Locked in Review-Only Mode".to_string()
                },
                body: banner_text.clone(),
                actions: vec![
                    mk_action(
                        "switch_selected_auto",
                        "⚡ Chuyển sang Tự động Tác vụ",
                        "⚡ Switch to Selected Task Auto",
                        "Đang chuyển...",
                        "Switching...",
                        "primary",
                        "set_execution_mode",
                        json!({ "mode": "selected_task" }),
                        None,
                        None,
                        !action_busy,
                    ),
                    mk_action(
                        "switch_manual",
                        "👆 Chuyển sang Thủ công từng bước",
                        "👆 Switch to Manual Step",
                        "Đang chuyển...",
                        "Switching...",
                        "secondary",
                        "set_execution_mode",
                        json!({ "mode": "manual" }),
                        None,
                        None,
                        !action_busy,
                    ),
                ],
            });
        } else if !is_running
            && !matches!(task.state, TaskState::Completed | TaskState::Cancelled)
            && (task.state == TaskState::SuspendedQuota || exhausted_budget.is_some())
        {
            banner_kind = "budget-exhausted".to_string();
            banner_text = if let Some(b) = exhausted_budget {
                if vi {
                    format!(
                        "Ngân sách dùng chung '{}' đã chạm trần ({}/{}). Bộ đếm không tự đặt lại khi chưa có xác nhận của bạn.",
                        b.label,
                        b.used,
                        clamp_shared_budget_limit(b.limit)
                    )
                } else {
                    format!(
                        "Shared budget '{}' reached its cap ({}/{}). Reset counters or adjust limits to continue.",
                        b.label,
                        b.used,
                        clamp_shared_budget_limit(b.limit)
                    )
                }
            } else if !task.blocker_reason.trim().is_empty() {
                task.blocker_reason.clone()
            } else if vi {
                "Quy trình đang tạm hoãn do chạm trần hạn mức hoặc ngân sách dùng chung.".to_string()
            } else {
                "Workflow is suspended due to quota or shared budget cap.".to_string()
            };
            let mut actions = Vec::new();
            if exhausted_budget.is_some() {
                actions.push(mk_action(
                    "reset_budgets",
                    "🔄 Đặt lại bộ đếm ngân sách về 0",
                    "🔄 Reset Used Budgets to 0",
                    "Đang đặt lại...",
                    "Resetting...",
                    "primary",
                    "reset_budgets_used",
                    json!({}),
                    Some(if vi {
                        "Đặt lại toàn bộ bộ đếm ngân sách dùng chung đã dùng về 0?".to_string()
                    } else {
                        "Reset all shared budget used counters to 0?".to_string()
                    }),
                    None,
                    can_reset_budget_now,
                ));
            }
            actions.push(mk_action(
                "refresh_quotas_btn",
                "📊 Làm mới hạn mức 5h/Tuần",
                "📊 Refresh 5h/Weekly Quotas",
                "Đang làm mới...",
                "Refreshing...",
                "secondary",
                "refresh_quotas",
                json!({}),
                None,
                None,
                true,
            ));
            banner = Some(MobileBannerDto {
                kind: banner_kind.clone(),
                tone: "amber".to_string(),
                icon: "gauge.with.dots.needle.67percent".to_string(),
                title: if vi {
                    "Chạm trần Ngân sách / Hạn mức".to_string()
                } else {
                    "Budget or Quota Limit Reached".to_string()
                },
                body: banner_text.clone(),
                actions,
            });
        } else if task.state == TaskState::WaitingTechnicalAcceptance {
            banner_kind = "accept-tech".to_string();
            banner_text = if vi {
                "Đã hoàn tất kiểm chứng — chờ Phê duyệt Kỹ thuật (Codex / DA3).".to_string()
            } else {
                "Verification complete — awaiting Technical Acceptance.".to_string()
            };
            banner = Some(MobileBannerDto {
                kind: banner_kind.clone(),
                tone: "blue".to_string(),
                icon: "checkmark.shield.fill".to_string(),
                title: if vi {
                    "Chờ Phê duyệt Kỹ thuật".to_string()
                } else {
                    "Awaiting Technical Acceptance".to_string()
                },
                body: banner_text.clone(),
                actions: vec![mk_action(
                    "accept_tech",
                    "✓ Phê duyệt Kỹ thuật (DA3)",
                    "✓ Approve Technically (DA3)",
                    "Đang phê duyệt...",
                    "Approving...",
                    "primary",
                    "accept_task_tech",
                    json!({ "task_id": task.task_id }),
                    None,
                    None,
                    !action_busy,
                )],
            });
        } else if task.state == TaskState::Accepted && !task.user_accepted {
            banner_kind = "accept-user".to_string();
            banner_text = if vi {
                "Codex đã phê duyệt kỹ thuật — sẵn sàng để bạn bấm Nghiệm thu Cuối!".to_string()
            } else {
                "Codex approved technically — ready for your Final User Acceptance!".to_string()
            };
            banner = Some(MobileBannerDto {
                kind: banner_kind.clone(),
                tone: "green".to_string(),
                icon: "checkmark.seal.fill".to_string(),
                title: if vi {
                    "Sẵn sàng Nghiệm thu Cuối".to_string()
                } else {
                    "Ready for Final Acceptance".to_string()
                },
                body: banner_text.clone(),
                actions: vec![mk_action(
                    "accept_user",
                    "🎉 Nghiệm thu Hoàn tất",
                    "🎉 Complete Final Acceptance",
                    "Đang nghiệm thu...",
                    "Completing...",
                    "success",
                    "accept_task_user",
                    json!({ "task_id": task.task_id }),
                    None,
                    None,
                    !action_busy,
                )],
            });
        } else if task.state == TaskState::Completed {
            banner_kind = "completed".to_string();
            banner_text = if !vcp_commit_summary.is_empty() {
                vcp_commit_summary.clone()
            } else if vi {
                format!("Quy trình {} đã hoàn thành và nghiệm thu đầy đủ.", task.task_id)
            } else {
                format!("Workflow {} is completed and accepted.", task.task_id)
            };
            // P1-8: Commit is triggered exclusively from the single Workflow-level Luna-Low Commit Bar
            // (`v31_workflow_commit_eligible`) — never duplicate a second legacy VCP button on the Completed banner!
            let actions: Vec<MobileBannerActionDto> = Vec::new();
            banner = Some(MobileBannerDto {
                kind: banner_kind.clone(),
                tone: "green".to_string(),
                icon: "checkmark.circle.fill".to_string(),
                title: if vi {
                    format!("Hoàn thành {}", task.task_id)
                } else {
                    format!("{} Completed", task.task_id)
                },
                body: banner_text.clone(),
                actions,
            });
        } else if !ctrl.last_feedback.trim().is_empty() {
            banner_kind = "info".to_string();
            banner_text = ctrl.last_feedback.clone();
            banner = Some(MobileBannerDto {
                kind: banner_kind.clone(),
                tone: "blue".to_string(),
                icon: "info.circle.fill".to_string(),
                title: if vi {
                    "Trạng thái điều phối".to_string()
                } else {
                    "Orchestration Status".to_string()
                },
                body: banner_text.clone(),
                actions: Vec::new(),
            });
        }
    }

    let next_startable_step = shared_wf_group.steps.iter().find(|s| s.can_start_step);
    let active_is_finished = active_task
        .is_some_and(|t| matches!(t.state, TaskState::Completed | TaskState::Accepted));
    let can_run_primary = active_task.is_some_and(|t| {
        if is_running
            || is_cancelling
            || is_paused
            || action_busy
            || ctrl.execution_mode == ExecutionMode::ReviewOnly
        {
            return false;
        }
        if !matches!(t.state, TaskState::Completed | TaskState::Cancelled)
            && !(t.reassessment_required && !t.reassessment_completed)
        {
            return true;
        }
        next_startable_step.is_some()
    });

    let run_button_label = if action_busy {
        if vi { "Đang xử lý...".to_string() } else { "Working...".to_string() }
    } else if is_running {
        if vi { "Đang chạy...".to_string() } else { "Running...".to_string() }
    } else if active_is_finished {
        if let Some(ns) = next_startable_step {
            if vi {
                format!("▶ Chạy Bước {}", ns.step_number)
            } else {
                format!("▶ Run Step {}", ns.step_number)
            }
        } else if vi {
            "▶ Chạy Bước".to_string()
        } else {
            "▶ Run Step".to_string()
        }
    } else if has_recoverable_head {
        if vi { "↻ Chạy lại Bước".to_string() } else { "↻ Retry Step".to_string() }
    } else if matches!(
        ctrl.execution_mode,
        ExecutionMode::SelectedTaskExecution | ExecutionMode::BoundedAutonomousExecution
    ) {
        if vi { "▶ Chạy Tự động".to_string() } else { "▶ Run Auto".to_string() }
    } else if vi {
        "▶ Chạy Bước".to_string()
    } else {
        "▶ Run Step".to_string()
    };

    let (control_label, control_tone) = if snap.codex_mediating_permission {
        (
            if vi { "CODEX ĐANG DUYỆT" } else { "CODEX MEDIATING" },
            "blue",
        )
    } else if is_cancelling {
        (
            if vi { "ĐANG HỦY" } else { "CANCELLING" },
            "red",
        )
    } else if is_paused {
        (
            if vi { "TẠM DỪNG" } else { "PAUSED" },
            "amber",
        )
    } else if is_running || action_busy {
        (
            if vi { "ĐANG CHẠY" } else { "RUNNING" },
            "blue",
        )
    } else {
        (
            if vi { "SẴN SÀNG" } else { "READY" },
            "green",
        )
    };

    let active_step_projection = active_task.and_then(|at| {
        shared_wf_group
            .steps
            .iter()
            .find(|s| s.task_id == at.task_id)
    });
    let all_group_user_accepted = !shared_wf_group.steps.is_empty()
        && shared_wf_group.completed_steps >= shared_wf_group.total_steps
        && shared_wf_group
            .steps
            .iter()
            .all(|s| s.status_kind == "user_accepted");
    let (active_task_state_label, active_task_state_tone, user_accepted) =
        if shared_wf_group.total_steps > 1 {
            compute_workflow_group_header_status(
                &shared_wf_group,
                is_running,
                is_paused,
                is_cancelling,
                all_group_user_accepted,
                vi,
            )
        } else {
            let lbl = active_step_projection
                .map(|s| s.status_label.clone())
                .or_else(|| active_task.map(|t| localized_task_state(t.state, vi).to_string()))
                .unwrap_or_else(|| {
                    if vi {
                        "Sẵn sàng".to_string()
                    } else {
                        "Ready".to_string()
                    }
                });
            let tone = active_step_projection
                .map(|s| s.status_tone.clone())
                .or_else(|| active_task.map(|t| t.state.tone().to_string()))
                .unwrap_or_else(|| "gray".to_string());
            let ua = active_task.is_some_and(|t| t.user_accepted);
            (lbl, tone, ua)
        };
    let tech_accepted = active_task.is_some_and(|t| t.technical_accepted);
    let active_wf_id = active_task.map(|t| t.task_id.as_str()).unwrap_or("");
    let (v31_business_status_label, v31_business_status_tone) = if let Some(t) = active_task {
        let (lbl, tone) = snap.v31.status_badge(&t.task_id, t.state);
        (lbl.to_string(), tone.to_string())
    } else {
        ("Chưa chạy".to_string(), "gray".to_string())
    };
    let v31_code_preservation_label = if !active_wf_id.is_empty() {
        snap.v31.code_preservation_label(active_wf_id).to_string()
    } else {
        "Chưa commit".to_string()
    };
    let v31_plan_version = if !active_wf_id.is_empty() {
        snap.v31.current_plan_version(active_wf_id)
    } else {
        1
    };
    let v31_acceptance_count = if !active_wf_id.is_empty() {
        snap.v31
            .acceptance_history
            .get(active_wf_id)
            .map(|v| v.len())
            .unwrap_or(0)
    } else {
        0
    };
    let now_proj_ms = Utc::now().timestamp_millis();
    let v31_grants: Vec<V31GrantDto> = snap
        .v31
        .grants
        .iter()
        .filter(|g| active_wf_id.is_empty() || g.workflow_id == active_wf_id)
        .take(20)
        .map(|g| {
            let eff_status = match g.status {
                crate::orchestration::v31_hardening::GrantStatus::Revoked => "revoked",
                crate::orchestration::v31_hardening::GrantStatus::Expired => "expired",
                crate::orchestration::v31_hardening::GrantStatus::Active
                    if now_proj_ms >= g.expires_at_ms =>
                {
                    "expired"
                }
                crate::orchestration::v31_hardening::GrantStatus::Active => "active",
            };
            V31GrantDto {
                grant_id: g.grant_id.clone(),
                workflow_id: g.workflow_id.clone(),
                step_id: g.step_id.clone(),
                grantee_agent: g.grantee_agent.clone(),
                grant_kind: match g.grant_kind {
                    crate::orchestration::v31_hardening::GrantKind::OrchestratorTempRescue => {
                        "orchestrator_temp_rescue".into()
                    }
                    crate::orchestration::v31_hardening::GrantKind::StepNormalScope => {
                        "step_normal_scope".into()
                    }
                },
                allowed_operations: g.allowed_operations.clone(),
                file_scope: g.file_scope.clone(),
                command_spec: g.command_spec.clone().unwrap_or_default(),
                expires_at_ms: g.expires_at_ms,
                status: eff_status.into(),
            }
        })
        .collect();
    let v31_permission_requests: Vec<V31PermissionRequestDto> = snap
        .v31
        .permission_requests
        .iter()
        .filter(|p| active_wf_id.is_empty() || p.workflow_id == active_wf_id)
        .take(20)
        .map(|p| V31PermissionRequestDto {
            request_id: p.request_id.clone(),
            workflow_id: p.workflow_id.clone(),
            stage_id: p.stage_id.clone(),
            step_id: p.step_id.clone(),
            orchestrator_slot_id: p.orchestrator_slot_id.clone(),
            orchestrator_agent: p.orchestrator_agent.clone(),
            required_op: p.required_op.clone(),
            file_scope: p.file_scope.clone(),
            command_spec: p.command_spec.clone(),
            gui_required: p.gui_required,
            ttl_minutes: p.ttl_minutes,
            reason: p.reason.clone(),
            status: p.status.clone(),
            grant_id: p.grant_id.clone(),
            created_at_ms: p.created_at_ms,
            decided_at_ms: p.decided_at_ms,
            work_description: p.work_description.clone(),
            machine_name: p.machine_name.clone(),
            workspace_root: p.workspace_root.clone(),
            file_reasons: p.file_reasons.clone(),
            approved_files: p.approved_files.clone(),
            scope_limits: p.scope_limits.clone(),
            impact_if_denied: p.impact_if_denied.clone(),
            more_info_note: p.more_info_note.clone(),
        })
        .collect();
    let v31_recovery_sessions: Vec<V31RecoverySessionDto> = snap
        .v31
        .recovery_sessions
        .iter()
        .filter(|r| active_wf_id.is_empty() || r.workflow_id == active_wf_id)
        .take(20)
        .map(|r| {
            let slot_id = if !r.slot_id.is_empty() {
                r.slot_id.clone()
            } else {
                crate::runtime::v31_ops::resolve_orchestrator_slot(&r.orchestrator_agent)
                    .id_str()
                    .to_string()
            };
            V31RecoverySessionDto {
                recovery_session_id: r.recovery_session_id.clone(),
                workflow_id: r.workflow_id.clone(),
                step_id: r.step_id.clone(),
                slot_id,
                orchestrator_agent: r.orchestrator_agent.clone(),
                required_op: r.required_op.clone(),
                reason: r.reason.clone(),
                grant_id: r.grant_id.clone(),
                native_session_id: r.native_session_id.clone(),
                progress_summary: r.progress_summary.clone(),
                artifact_paths: r.artifact_paths.clone(),
                status: r.status.clone(),
                returned_summary: r.returned_summary.clone(),
                returned_evidence_id: r.returned_evidence_id.clone(),
                started_at_ms: r.started_at_ms,
                finished_at_ms: r.finished_at_ms,
            }
        })
        .collect();
    let v31_evidence: Vec<V31EvidenceDto> = snap
        .v31
        .evidence_ledger
        .iter()
        .filter(|e| active_wf_id.is_empty() || e.workflow_id == active_wf_id)
        .rev()
        .take(30)
        .map(|e| V31EvidenceDto {
            evidence_id: e.evidence_id.clone(),
            workflow_id: e.workflow_id.clone(),
            step_id: e.step_id.clone(),
            agent: e.agent.clone(),
            plan_version: e.plan_version,
            kind: e.kind.clone(),
            title: e.title.clone(),
            source_digests_count: e.source_digests.len(),
            content_ref: e.content_ref.clone(),
            created_at_ms: e.created_at_ms,
        })
        .collect();
    let v31_open_defects: Vec<V31DefectDto> = snap
        .v31
        .open_defects
        .iter()
        .filter(|d| active_wf_id.is_empty() || d.workflow_id == active_wf_id)
        .take(30)
        .map(|d| V31DefectDto {
            workflow_id: d.workflow_id.clone(),
            step_id: d.step_id.clone(),
            defect_code: d.defect.defect_code.clone(),
            path: d.defect.path.clone(),
            detected_at_sha: d.defect.detected_at_sha.clone(),
            message: d.defect.message.clone(),
        })
        .collect();
    let v31_commit_candidate: Option<V31CommitCandidateDto> = if !active_wf_id.is_empty() {
        snap.v31.commit_candidates.get(active_wf_id).map(|ent| {
            V31CommitCandidateDto {
                candidate_id: ent.candidate.candidate_id.clone(),
                workflow_id: ent.candidate.workflow_id.clone(),
                plan_version: ent.candidate.plan_version,
                acceptance_id: ent.candidate.acceptance_id.clone(),
                base_head_sha: ent.candidate.base_head_sha.clone(),
                commit_message: ent.candidate.commit_message.clone(),
                model_id: ent.candidate.model_id.clone(),
                effort: ent.candidate.effort.clone(),
                candidate_digest: ent.candidate.candidate_digest.clone(),
                status: ent.status.clone(),
                last_commit_hash: ent.last_commit_hash.clone(),
                user_staged_paths: ent.user_staged_paths.clone(),
                hunks: ent
                    .available_hunks
                    .iter()
                    .map(|h| V31DiffHunkDto {
                        hunk_id: h.hunk_id.clone(),
                        path: h.path.clone(),
                        owner_workflow_id: h.owner_workflow_id.clone(),
                        owned_by_task: h.owner_workflow_id == active_wf_id,
                        selected: h.selected,
                        overlapping: h.overlapping,
                        preview: h.patch_body.lines().take(6).collect::<Vec<_>>().join("\n"),
                    })
                    .collect(),
            }
        })
    } else {
        None
    };
    let v31_flowcard_answer = snap
        .v31
        .last_flowcard_answer
        .as_ref()
        .filter(|a| active_wf_id.is_empty() || a.workflow_id == active_wf_id)
        .map(|a| V31FlowcardAnswerDto {
            workflow_id: a.workflow_id.clone(),
            step_id: a.step_id.clone(),
            kind: a.kind.clone(),
            verdict: a.verdict.clone(),
            text: a.text.clone(),
            created_at_ms: a.created_at_ms,
        });
    let proj_raw = if !active_wf_id.is_empty() {
        Some(crate::runtime::v31_ops::project_flowcard_view(
            snap,
            active_wf_id,
            "",
        ))
    } else {
        None
    };
    let v31_workflow_commit_eligible = proj_raw
        .as_ref()
        .is_some_and(|p| p.workflow_commit_eligible);
    let v31_flowcard_projection = proj_raw.map(|p| V31FlowcardProjectionDto {
        workflow_id: p.workflow_id,
        stage_id: p.stage_id,
        stage_title: p.stage_title,
        step_id: p.step_id,
        step_title: p.step_title,
        turn_count: p.turn_count,
        state_key: p.state_key,
        state_label: p.state_label,
        state_tone: p.state_tone,
        primary_action_key: p.primary_action_key,
        primary_action_label: p.primary_action_label,
        doing_summary: p.doing_summary,
        achieved_summary: p.achieved_summary,
        missing_summary: p.missing_summary,
        problem_summary: p.problem_summary,
        impact_summary: p.impact_summary,
        codex_proposal_summary: p.codex_proposal_summary,
        next_user_action: p.next_user_action,
        technical_details: p.technical_details,
        workflow_commit_eligible: p.workflow_commit_eligible,
    });
    let v31_codex_proposals: Vec<V31CodexProposalDto> = snap
        .v31
        .codex_proposals
        .iter()
        .filter(|p| active_wf_id.is_empty() || p.workflow_id == active_wf_id)
        .take(12)
        .map(|p| V31CodexProposalDto {
            proposal_id: p.proposal_id.clone(),
            workflow_id: p.workflow_id.clone(),
            stage_id: p.stage_id.clone(),
            step_id: p.step_id.clone(),
            category_key: p.category.as_key().to_string(),
            category_label: p.category.label_vi().to_string(),
            is_hypothesis: p.is_hypothesis,
            root_cause_or_hypothesis: p.root_cause_or_hypothesis.clone(),
            recommended_option: p.recommended_option.clone(),
            rationale: p.rationale.clone(),
            recommended_agent: p.recommended_agent.clone(),
            required_permissions: p.required_permissions.clone(),
            proposed_files: p.proposed_files.clone(),
            impact: p.impact.clone(),
            expected_outcome: p.expected_outcome.clone(),
            resume_condition: p.resume_condition.clone(),
            product_options: p
                .product_options
                .iter()
                .map(|o| V31ProductOptionDto {
                    option_id: o.option_id.clone(),
                    title: o.title.clone(),
                    description: o.description.clone(),
                    impact: o.impact.clone(),
                    recommended: o.recommended,
                })
                .collect(),
            selected_option_id: p.selected_option_id.clone(),
            status: p.status.clone(),
            created_at_ms: p.created_at_ms,
        })
        .collect();
    let v31_quality_reports: Vec<V31QualityReportDto> = snap
        .v31
        .quality_reports
        .iter()
        .filter(|r| active_wf_id.is_empty() || r.workflow_id.is_empty() || r.workflow_id == active_wf_id)
        .take(15)
        .map(|r| V31QualityReportDto {
            report_id: r.report_id.clone(),
            workflow_id: r.workflow_id.clone(),
            stage_id: r.stage_id.clone(),
            step_id: r.step_id.clone(),
            scope_key: r.scope.as_key().to_string(),
            scope_label: r.scope.label_vi().to_string(),
            scope_target: r.scope_target.clone(),
            category_labels: r
                .categories
                .iter()
                .map(|c| c.label_vi().to_string())
                .collect(),
            verdict_key: r.verdict.as_key().to_string(),
            verdict_label: r.verdict.label_vi().to_string(),
            verdict_tone: r.verdict.tone().to_string(),
            summary: r.summary.clone(),
            findings: r
                .findings
                .iter()
                .map(|f| V31QualityFindingDto {
                    finding_id: f.finding_id.clone(),
                    category_key: f.category.as_key().to_string(),
                    category_label: f.category.label_vi().to_string(),
                    severity: f.severity.clone(),
                    title: f.title.clone(),
                    evidence: f.evidence.clone(),
                    file_path: f.file_path.clone(),
                    impact: f.impact.clone(),
                    proposed_fix: f.proposed_fix.clone(),
                    confirmed: f.confirmed,
                })
                .collect(),
            needs_reverify: r.needs_reverify,
            proposed_plan_summary: r.proposed_plan_summary.clone(),
            source_digests_count: r.source_digests.len(),
            created_at_ms: r.created_at_ms,
        })
        .collect();
    let v31_luna_runtime_available = snap
        .codex_env
        .availability
        .as_ref()
        .is_some_and(|a| {
            a.available
                && a.available_models.iter().any(|m| {
                    let id_low = m.id.to_ascii_lowercase();
                    let name_low = m.display_name.to_ascii_lowercase();
                    (id_low == crate::orchestration::v31_hardening::LUNA_MODEL_ID
                        || id_low.contains("luna")
                        || name_low.contains("luna"))
                        && (m.supported_efforts.is_empty()
                            || m.supported_efforts.iter().any(|e| {
                                e.eq_ignore_ascii_case(crate::orchestration::v31_hardening::LUNA_EFFORT)
                            }))
                })
        });

    let workflow_acceptance: Option<MobileWorkflowAcceptanceDto> =
        if !shared_wf_group.steps.is_empty() {
            let root_tid = shared_wf_group.steps[0].task_id.clone();
            let last_step_tid = shared_wf_group
                .steps
                .last()
                .map(|s| s.task_id.clone())
                .unwrap_or_else(|| root_tid.clone());
            let group_tasks_ref: Vec<&OrchestratedTask> = shared_wf_group
                .steps
                .iter()
                .filter_map(|s| snap.orchestration.tasks.iter().find(|t| t.task_id == s.task_id))
                .collect();
            let base = snap
                .streamlined
                .workflow_acceptances
                .get(&root_tid)
                .cloned()
                .unwrap_or_else(|| {
                    crate::runtime::streamlined_wf::build_default_acceptance_state(
                        "",
                        "",
                        &group_tasks_ref,
                    )
                });
            let all_terminal_accepted = !group_tasks_ref.is_empty()
                && group_tasks_ref
                    .iter()
                    .all(|t| matches!(t.state, TaskState::Accepted | TaskState::Completed));
            let has_started_acceptance = !base.status.is_empty() && base.status != "idle";
            let visible = shared_wf_group.total_steps > 0
                && shared_wf_group.attention_steps_count == 0
                && shared_wf_group.reverify_steps_count == 0
                && (shared_wf_group.passed_steps_count >= shared_wf_group.total_steps
                    || all_terminal_accepted
                    || has_started_acceptance);
            let active_slot_label = match base.active_slot_id.as_str() {
                "carbon_orchestrator" => "Carbon Orchestrator".to_string(),
                "carbon" => "Carbon".to_string(),
                _ => "Carbon".to_string(),
            };
            Some(MobileWorkflowAcceptanceDto {
                visible,
                root_task_id: root_tid,
                last_step_task_id: last_step_tid,
                acceptance_mode: if base.acceptance_mode.is_empty() {
                    "no_dev".to_string()
                } else {
                    base.acceptance_mode
                },
                scenario_vi: base.scenario_vi,
                selected_video_id: if base.selected_video_id.is_empty() {
                    crate::runtime::streamlined_wf::ACCEPTANCE_VIDEO_0_ID.to_string()
                } else {
                    base.selected_video_id
                },
                video_options: vec![
                    MobileAcceptanceVideoOptionDto {
                        video_id: crate::runtime::streamlined_wf::ACCEPTANCE_VIDEO_0_ID.to_string(),
                        label: crate::runtime::streamlined_wf::ACCEPTANCE_VIDEO_0_LABEL.to_string(),
                        path_hint: "0000.mp4".to_string(),
                    },
                    MobileAcceptanceVideoOptionDto {
                        video_id: crate::runtime::streamlined_wf::ACCEPTANCE_VIDEO_1_ID.to_string(),
                        label: crate::runtime::streamlined_wf::ACCEPTANCE_VIDEO_1_LABEL.to_string(),
                        path_hint: "春日走廊 1.21.1.mp4".to_string(),
                    },
                ],
                status: if base.status.is_empty() {
                    "idle".to_string()
                } else {
                    base.status
                },
                active_slot_label,
                progress_line: base.progress_line,
                report_markdown: base.report_markdown,
                verdict_summary_vi: base.verdict_summary_vi,
                evidence_files_count: base.evidence_files_count,
                tested_video_label: base.tested_video_label,
                updated_at_label: base.updated_at_label,
                user_accepted: all_group_user_accepted,
            })
        } else {
            None
        };

    let workflows = MobileWorkflowsDto {
        control_state: format!("{:?}", ctrl.control_state).to_ascii_lowercase(),
        control_label: control_label.to_string(),
        control_tone: control_tone.to_string(),
        execution_mode: execution_mode_wire_key(ctrl.execution_mode).to_string(),
        execution_mode_label: execution_mode_human_label(ctrl.execution_mode, vi).to_string(),
        is_paused,
        is_running,
        is_cancelling,
        action_busy,
        action_busy_label,
        can_run_primary,
        run_button_label,
        active_task_id: active_task.map(|t| t.task_id.clone()).unwrap_or_default(),
        active_task_title: active_task.map(|t| t.title.clone()).unwrap_or_default(),
        active_task_state_label,
        active_task_state_tone,
        tech_accepted,
        user_accepted,
        completed_steps,
        total_steps,
        workflow_group_title: shared_wf_group.workflow_group_title.clone(),
        created_at_label: active_task
            .map(|t| format_task_created_short_label(&t.created_at))
            .unwrap_or_default(),
        created_at_full_label: active_task
            .map(|t| format_task_created_full_label(&t.created_at))
            .unwrap_or_default(),
        passed_steps_count: shared_wf_group.passed_steps_count,
        attention_steps_count: shared_wf_group.attention_steps_count,
        reverify_steps_count: shared_wf_group.reverify_steps_count,
        pending_steps_count: shared_wf_group.pending_steps_count,
        attention_step_number: shared_wf_group.attention_step_number,
        attention_task_id: shared_wf_group.attention_task_id.clone(),
        attention_callout: shared_wf_group.attention_callout.clone(),
        original_steps: shared_wf_group.steps.clone(),
        banner_kind,
        banner_text,
        banner,
        codex_connected_for_mediation: snap.slot(SlotId::Codex).connection_state
            == SlotConnectionState::Connected,
        can_accept_existing_targets,
        can_fast_accept_verified,
        fast_accept_has_unpassed_cases,
        fast_accept_warning_note,
        can_vcp_commit,
        vcp_commit_summary,
        tasks: tasks_dto,
        active_task_steps,
        v31_business_status_label,
        v31_business_status_tone,
        v31_code_preservation_label,
        v31_plan_version,
        v31_acceptance_count,
        v31_grants,
        v31_permission_requests,
        v31_recovery_sessions,
        v31_evidence,
        v31_open_defects,
        v31_commit_candidate,
        v31_flowcard_answer,
        v31_flowcard_projection,
        v31_codex_proposals,
        v31_quality_reports,
        v31_luna_runtime_available,
        v31_workflow_commit_eligible,
        workflow_acceptance,
    };

    // Governance rules, approvals & ownerships
    let rules: Vec<MobileGovRuleDto> = snap
        .governance
        .rules
        .iter()
        .map(|r| {
            let layer_lbl = r.layer.label().to_string();
            MobileGovRuleDto {
                rule_id: r.rule_id.clone(),
                version: r.version.clone(),
                tier: layer_lbl.clone(),
                layer: layer_lbl,
                effect: r.effect.label().to_string(),
                source_decisions: r.source_decisions.clone(),
                summary: r.summary.clone(),
                active: r.active,
            }
        })
        .collect();
    let approvals: Vec<MobileGovApprovalDto> = snap
        .governance
        .approvals
        .iter()
        .take(30)
        .map(|a| {
            let slot_name = SlotId::from_id_str(&a.target_slot_id)
                .map(|s| s.display_name().to_string())
                .unwrap_or_else(|| a.target_slot_id.clone());
            let updated_at = if !a.decided_at.is_empty() {
                a.decided_at.clone()
            } else {
                a.created_at.clone()
            };
            let created_at = if !a.created_at.is_empty() {
                a.created_at.clone()
            } else {
                updated_at.clone()
            };
            MobileGovApprovalDto {
                approval_id: a.approval_id.clone(),
                action_kind: a.action_kind.clone(),
                target_slot_id: a.target_slot_id.clone(),
                slot_id: a.target_slot_id.clone(),
                slot_name,
                project_id: a.project_id.clone(),
                workspace_path: a.workspace_path.clone(),
                task_id: a.task_id.clone(),
                scope: a.scope.label().to_string(),
                status: a.status.as_str().to_string(),
                status_label: a.status.label().to_string(),
                granted_by: a.granted_by.clone(),
                requested_reason: a.requested_reason.clone(),
                rationale: a.requested_reason.clone(),
                decision_note: a.decision_note.clone(),
                conditions_summary: a.conditions_summary(),
                can_decide: a.status == ApprovalStatus::Pending,
                can_revoke: a.is_active_grant() || a.status == ApprovalStatus::Pending,
                created_at,
                updated_at,
            }
        })
        .collect();
    let ownerships: Vec<MobileGovOwnershipDto> = snap
        .governance
        .ownerships
        .iter()
        .filter(|o| o.state != OwnershipState::Released)
        .map(|o| MobileGovOwnershipDto {
            ownership_id: o.ownership_id.clone(),
            workspace_path: o.workspace_path.clone(),
            path_scope: o.path_scope.clone(),
            holder_slot: o.holder_slot.clone(),
            mode: o.mode.as_str().to_string(),
            state: o.state.label().to_string(),
            task_id: o.task_id.clone(),
            needs_reconcile: matches!(
                o.state,
                OwnershipState::Suspended | OwnershipState::UncertainReconciliationRequired
            ),
            updated_at: o.updated_at.clone(),
        })
        .collect();
    let governance = MobileGovernanceDto {
        rules,
        approvals,
        ownerships,
    };

    // Shared 5/5/3/3/2 Budgets
    let has_reserved_budget = snap
        .orchestration
        .budget_reservations
        .iter()
        .any(|r| r.state == BudgetReservationState::Reserved);
    let any_used = snap.budgets.iter().any(|b| b.used > 0);
    let can_reset_used = any_used
        && !is_running
        && !action_busy
        && !has_reserved_budget
        && snap.active_operations() == 0;
    let budgets: Vec<MobileBudgetDto> = snap
        .budgets
        .iter()
        .map(|b| MobileBudgetDto {
            key: b.key.clone(),
            label: b.label.clone(),
            used: b.used,
            limit: clamp_shared_budget_limit(b.limit),
            default_limit: default_shared_budget_limit(&b.key).unwrap_or(5),
            can_reset_used,
        })
        .collect();

    // Durable Artifacts Registry
    let artifacts: Vec<MobileArtifactDto> = snap
        .artifacts_registry
        .iter()
        .filter(|a| {
            a.project_id.trim().is_empty()
                || a.project_id.eq_ignore_ascii_case(&selected_proj.name)
                || a.project_id.eq_ignore_ascii_case(&selected_proj.project_id)
                || crate::governance::normalize_workspace_path(&a.workspace_path)
                    == crate::governance::normalize_workspace_path(&selected_proj.workspace_path)
        })
        .take(MAX_MOBILE_ARTIFACTS_LIST)
        .map(|a| {
            let tr_key = format!("art:{}", a.artifact_id);
            let sum_hash = translation_source_hash(&a.summary_md);
            let raw_translated_vi = snap
                .translations
                .get(&tr_key)
                .filter(|r| !r.translated_vi.trim().is_empty() && (r.source_hash == sum_hash || !r.source_hash.is_empty()))
                .map(|r| r.translated_vi.clone())
                .unwrap_or_default();
            let summary_md =
                truncate_utf8_preview(&a.summary_md, INLINE_ARTIFACT_LIST_SUMMARY_MAX_BYTES).0;
            let translated_vi =
                truncate_utf8_preview(&raw_translated_vi, INLINE_ARTIFACT_LIST_SUMMARY_MAX_BYTES).0;
            let is_translating = snap.translating_keys.contains(&tr_key);
            let translation_error = snap
                .translation_errors
                .get(&tr_key)
                .cloned()
                .unwrap_or_default();
            MobileArtifactDto {
                artifact_id: a.artifact_id.clone(),
                project_id: a.project_id.clone(),
                task_id: a.task_id.clone(),
                operation_id: a.operation_id.clone(),
                category: a.category.clone(),
                artifact_type: a.artifact_type.clone(),
                title: a.title.clone(),
                producer_slot: a.producer_slot.clone(),
                validity_status: a.validity_status.clone(),
                location_ref: a.location_ref.clone(),
                summary_md,
                translation_key: tr_key,
                translated_vi,
                is_translating,
                translation_error,
                updated_at: a.updated_at.clone(),
            }
        })
        .collect();

    // Settings + CLI + Mobile status
    let cfg = &snap.app_settings;
    let (gitignore_status_label, gitignore_status_tone) = match (snap.cached_fs.gitignore_status, vi) {
        (GitignoreBridgeStatus::Ignored, true) => ("Đã ẩn trong .gitignore".to_string(), "green".to_string()),
        (GitignoreBridgeStatus::Ignored, false) => ("Ignored in .gitignore".to_string(), "green".to_string()),
        (GitignoreBridgeStatus::NotIgnored, true) => ("Chưa có trong .gitignore".to_string(), "amber".to_string()),
        (GitignoreBridgeStatus::NotIgnored, false) => ("Not in .gitignore".to_string(), "amber".to_string()),
        (GitignoreBridgeStatus::NotGitRepo, true) => ("Thư mục chưa khởi tạo Git".to_string(), "gray".to_string()),
        (GitignoreBridgeStatus::NotGitRepo, false) => ("Not a Git repository".to_string(), "gray".to_string()),
        (GitignoreBridgeStatus::MissingWorkspace, true) => ("Thư mục không tồn tại".to_string(), "gray".to_string()),
        (GitignoreBridgeStatus::MissingWorkspace, false) => ("Workspace missing".to_string(), "gray".to_string()),
    };
    let codex_cli_version = snap
        .codex_env
        .availability
        .as_ref()
        .and_then(|a| a.version.clone())
        .unwrap_or_default();
    let agy_cli_version = snap
        .agy_env
        .availability
        .as_ref()
        .and_then(|a| a.version.clone())
        .unwrap_or_default();
    let codex_cli_status = snap
        .codex_env
        .availability
        .as_ref()
        .map(|a| {
            if a.available {
                a.version
                    .clone()
                    .unwrap_or_else(|| "Available".to_string())
            } else {
                "Unavailable".to_string()
            }
        })
        .unwrap_or_else(|| "Detecting".to_string());
    let agy_cli_status = snap
        .agy_env
        .availability
        .as_ref()
        .map(|a| {
            if a.available {
                a.version
                    .clone()
                    .unwrap_or_else(|| "Available".to_string())
            } else {
                "Unavailable".to_string()
            }
        })
        .unwrap_or_else(|| "Detecting".to_string());

    let paired_summaries: Vec<MobilePairedDeviceSummaryDto> = paired_devices
        .iter()
        .map(|d| MobilePairedDeviceSummaryDto {
            device_id: d.device_id.clone(),
            device_name: d.device_name.clone(),
            paired_at: d.paired_at.clone(),
            last_seen_at: d.last_seen_at.clone(),
        })
        .collect();

    let settings = MobileSettingsDto {
        language: cfg.language.clone(),
        startup_behavior: cfg.startup_behavior.clone(),
        last_active_page: cfg.last_active_page,
        auto_save_layout: cfg.auto_save_layout,
        inspector_collapsed: cfg.inspector_collapsed,
        notifications_enabled: cfg.notifications_enabled,
        sound_notifications_enabled: cfg.sound_notifications_enabled,
        default_workspace_path: cfg.default_workspace_path.clone(),
        keep_logs_days: cfg.keep_logs_days.clone(),
        workflow_layout_style: cfg.workflow_layout_style.clone(),
        auto_sequence_highlight: cfg.auto_sequence_highlight,
        notify_on_handoff: cfg.notify_on_handoff,
        confirm_external_commands: cfg.confirm_external_commands,
        confirm_dependency_changes: cfg.confirm_dependency_changes,
        vcp_local_commit_enabled: cfg.vcp_local_commit_enabled,
        diagnostics_level: cfg.diagnostics_level.clone(),
        bridge_docs_enabled: cfg.bridge_docs_enabled,
        bridge_docs_folder: cfg.bridge_docs_folder.clone(),
        bridge_docs_auto_gitignore: cfg.bridge_docs_auto_gitignore,
        evidence_handover_max_bytes: cfg.evidence_handover_max_bytes,
        reassessment_failure_threshold: cfg.reassessment_failure_threshold,
        translator_idle_timeout_secs: cfg.translator_idle_timeout_secs,
        toast_duration_secs: cfg.toast_duration_secs,
        max_retained_journal_rows: cfg.max_retained_journal_rows,
        mobile_sync_enabled: cfg.mobile_sync_enabled,
        mobile_sync_port: cfg.mobile_sync_port,
        mobile_ntfy_enabled: cfg.mobile_ntfy_enabled,
        mobile_ntfy_server: cfg.mobile_ntfy_server.clone(),
        mobile_ntfy_topic: cfg.mobile_ntfy_topic.clone(),
        gitignore_status_label,
        gitignore_status_tone,
        exported_plans_count: snap.cached_fs.exported_plan_folders_count,
        state_db_path: state_db_path.to_string(),
        warning_text: build_settings_warning(snap, vi),
        tailscale_ip: tailscale_ip.to_string(),
        mobile_paired_count: paired_devices.len(),
        paired_devices: paired_summaries,
        codex_cli_status,
        codex_cli_version,
        agy_cli_status,
        agy_cli_version,
        coordinator_agent: crate::storage::normalize_coordinator_agent(&cfg.coordinator_agent)
            .to_string(),
        codex_quota_exhausted: snap.codex_quota_exhausted(),
    };

    MobileSyncStateDto {
        server_boot_id: server_boot_id.to_string(),
        seq_id,
        server_time_ms: Utc::now().timestamp_millis(),
        pc_name: pc_name.to_string(),
        language: cfg.language.clone(),
        active_project_id: selected_proj.project_id,
        active_project_name: selected_proj.name,
        active_workspace_path: selected_proj.workspace_path,
        projects,
        quotas,
        group_messages,
        slots,
        discovered_sessions,
        workflows,
        governance,
        budgets,
        artifacts,
        settings,
        default_chat_mode: default_v31_chat_mode(),
        max_no_progress_attempts: default_v31_max_no_progress(),
        luna_model_id: default_v31_luna_model(),
        luna_effort: default_v31_luna_effort(),
        allow_subagent_direct_call: false,
        domain_revisions: {
            let mut revs = std::collections::BTreeMap::new();
            for d in ["workflow", "chat", "grants", "artifacts", "commit", "quality"] {
                revs.insert(d.to_string(), 1);
            }
            revs
        },
        v31_mode_suggestion: snap
            .v31
            .last_mode_suggestion
            .filter(|m| {
                !matches!(
                    m,
                    crate::orchestration::v31_hardening::GeneralChatMode::AdjustPlan
                        | crate::orchestration::v31_hardening::GeneralChatMode::QualityCheck
                )
            })
            .map(|m| m.as_str().to_string())
            .unwrap_or_default(),
        v31_survey_target: if snap.v31.survey_target.trim().is_empty() {
            default_v31_survey_target()
        } else {
            snap.v31.survey_target.clone()
        },
        group_history_has_more,
        v4_capabilities: snap.v4_capabilities.clone(),
        v4_agent_messages: snap.v4_agent_messages.iter().take(60).cloned().collect(),
        v4_delegations: snap.v4_delegations.iter().take(30).cloned().collect(),
    }
}

#[cfg(test)]
mod item2a_disk_sha_tests {
    use super::*;

    #[test]
    fn item2a_streaming_sha256_matches_and_discards_changed_file() {
        let tmp = std::env::temp_dir().join(format!(
            "bridge_item2a_sha_{}",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&tmp);
        let file_path = tmp.join("chunked_sample.bin");
        // 160 KiB (> 2 chunks of 64 KiB)
        let payload: Vec<u8> = (0..163_840u32).map(|i| (i % 251) as u8).collect();
        std::fs::write(&file_path, &payload).unwrap();

        let expected_sha = crate::orchestration::workspace::sha256_bytes(&payload);
        let (len, mtime_ns) = file_len_and_mtime_ns(&file_path).unwrap();
        let streamed = stream_file_sha256_checked(&file_path, len, mtime_ns);
        assert_eq!(streamed, StreamShaOutcome::Computed(expected_sha.clone()));

        // Simulate file changed during hashing (expected_len mismatch -> must discard!)
        let discarded = stream_file_sha256_checked(&file_path, len + 1, mtime_ns);
        assert_eq!(
            discarded,
            StreamShaOutcome::ChangedDuringHash,
            "Stale hash must be discarded when file changes during hashing"
        );

        // Missing file -> MissingDuringHash (must wake idle UI without hanging or looping)
        let missing_err = stream_file_sha256_checked(&tmp.join("missing_file.bin"), 10, 1);
        assert_eq!(missing_err, StreamShaOutcome::MissingDuringHash);

        // Exercise async background pool: first lookup returns Pending, then Ready after worker completes,
        // and coalesced completion listener fires automatically without manual polling!
        let notified = Arc::new(AtomicU64::new(0));
        let notified_c = Arc::clone(&notified);
        set_disk_sha_completed_listener(Arc::new(move || {
            notified_c.fetch_add(1, Ordering::Relaxed);
        }));
        let epoch_before = disk_sha_completed_epoch();
        DISK_SHA_FORCE_ASYNC_IN_TEST.with(|c| c.set(true));
        let first = memoized_disk_file_sha256(&file_path);
        assert_eq!(first, DiskShaLookup::Pending);
        // Second call while in-flight deduplicates without panic
        let _ = memoized_disk_file_sha256(&file_path);

        let mut ready_sha = None;
        for _ in 0..100 {
            if let DiskShaLookup::Ready(s) = memoized_disk_file_sha256(&file_path) {
                ready_sha = Some(s);
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        for _ in 0..40 {
            if notified.load(Ordering::Relaxed) > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        DISK_SHA_FORCE_ASYNC_IN_TEST.with(|c| c.set(false));
        assert_eq!(ready_sha.as_deref(), Some(expected_sha.as_str()));
        assert!(disk_sha_completed_epoch() > epoch_before);
        assert!(
            notified.load(Ordering::Relaxed) >= 1,
            "Coalesced completion listener must fire automatically when background hashing finishes"
        );

        // M2A-F1-R1: Last pending file changes mid-hash -> stale key discarded, new version auto-requeued
        // and idle completion listener fires without any user click or tab switch!
        let changed_path = tmp.join("mid_hash_changed.bin");
        let new_payload = b"updated-content-version-2-for-idle-reverify";
        std::fs::write(&changed_path, new_payload).unwrap();
        let expected_new_sha = crate::orchestration::workspace::sha256_bytes(new_payload);
        let (actual_len, actual_mtime) = file_len_and_mtime_ns(&changed_path).unwrap();

        let idle_notified = Arc::new(AtomicU64::new(0));
        let idle_notified_c = Arc::clone(&idle_notified);
        set_disk_sha_completed_listener(Arc::new(move || {
            idle_notified_c.fetch_add(1, Ordering::Relaxed);
        }));
        // Enqueue with stale expected_len (simulating file changed during hashing as the last pending file!)
        DiskShaWorkerPool::global().enqueue((changed_path.clone(), actual_len + 99, actual_mtime));

        let mut requeued_sha = None;
        for _ in 0..100 {
            if let Ok(guard) = disk_sha_cache().lock() {
                if let Some(DiskShaCacheEntry::Digest(s)) =
                    guard.get(&(changed_path.clone(), actual_len, actual_mtime))
                {
                    requeued_sha = Some(s.clone());
                    break;
                }
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        for _ in 0..40 {
            if idle_notified.load(Ordering::Relaxed) > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert_eq!(
            requeued_sha.as_deref(),
            Some(expected_new_sha.as_str()),
            "Changed-during-hash file must automatically re-hash and cache its new version"
        );
        assert!(
            idle_notified.load(Ordering::Relaxed) >= 1,
            "Idle UI/sync listener must be notified automatically after re-hashing changed last file"
        );

        // M2A-F1-R1 (Point 2): Last pending file deleted before open -> MissingDuringHash wakes idle listener!
        let deleted_path = tmp.join("deleted_before_open.bin");
        let del_notified = Arc::new(AtomicU64::new(0));
        let del_notified_c = Arc::clone(&del_notified);
        set_disk_sha_completed_listener(Arc::new(move || {
            del_notified_c.fetch_add(1, Ordering::Relaxed);
        }));
        DiskShaWorkerPool::global().enqueue((deleted_path.clone(), 42, 123456));
        for _ in 0..40 {
            if del_notified.load(Ordering::Relaxed) > 0 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        assert!(
            del_notified.load(Ordering::Relaxed) >= 1,
            "Deleted last pending file must wake idle UI/sync listener immediately"
        );

        // ReadError cooldown cache prevents infinite retry loop while locked, and clear_disk_sha_read_errors()
        // provides a clear re-verification path once readable again.
        let locked_key = (changed_path.clone(), actual_len, actual_mtime);
        if let Ok(mut guard) = disk_sha_cache().lock() {
            guard.insert(
                locked_key.clone(),
                DiskShaCacheEntry::ReadError(std::time::Instant::now()),
            );
        }
        assert_eq!(memoized_disk_file_sha256(&changed_path), DiskShaLookup::ReadError);
        clear_disk_sha_read_errors();
        assert_eq!(
            memoized_disk_file_sha256(&changed_path),
            DiskShaLookup::Ready(expected_new_sha)
        );

        let _ = std::fs::remove_dir_all(&tmp);
    }

    #[test]
    fn item2b_chat_timestamps_flowcard_multi_attempt_and_long_report_summary() {
        // 1. Real timestamp (`dd/MM/yyyy · HH:mm`) vs synthetic history-load timestamp ("Không rõ ngày giờ")
        let real_dt = DateTime::parse_from_rfc3339("2026-12-15T11:48:00+00:00").unwrap();
        let real_ms = real_dt.timestamp_millis();
        let expected_local = real_dt.with_timezone(&Local).format("%d/%m/%Y · %H:%M").to_string();
        let real_lbl = format_chat_message_time(real_ms, "bridge_local", "OP-VER-1 · Completed", true);
        assert_ne!(real_lbl, "Không rõ ngày giờ");
        assert_eq!(real_lbl, expected_local);
        assert_eq!(real_lbl.chars().count(), 18); // dd/MM/yyyy · HH:mm
        assert_eq!(
            format_chat_message_time(real_ms, "native", "Native History", true),
            "Không rõ ngày giờ"
        );
        assert_eq!(
            format_chat_message_time(0, "bridge_local", "", true),
            "Không rõ ngày giờ"
        );

        // 2. Two turns sharing the SAME `operation_id` -> each message resolves to its exact attempt & times
        let tmp_db = std::env::temp_dir().join(format!(
            "bridge_item2b_chat_dto_{}.sqlite",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&tmp_db);
        let store = crate::storage::StateStore::open_at(tmp_db.clone()).expect("open tmp store");
        let rt_mgr =
            crate::runtime::RuntimeManager::new(store, std::sync::Arc::new(|_| {}))
                .expect("init tmp runtime");
        let mut snap = rt_mgr.snapshot();
        let _ = std::fs::remove_file(&tmp_db);
        snap.orchestration.tasks.push(OrchestratedTask {
            task_id: "TASK-FC04".into(),
            title: "Kiểm chứng màu khi xuất video".into(),
            objective: "So màu 1080p".into(),
            project_id: "VidiSub".into(),
            workspace_path: "C:\\ws".into(),
            target_paths: vec!["src/video.ts".into()],
            depends_on: vec![],
            supervisor_slot: SlotId::Codex,
            executor_slot: SlotId::Neon,
            verifier_slot: SlotId::Carbon,
            state: TaskState::InProgress,
            technical_accepted: false,
            user_accepted: false,
            consecutive_revision_failures: 0,
            reassessment_required: false,
            reassessment_completed: false,
            blocker_reason: String::new(),
            created_at: "2026-12-15T11:40:00Z".into(),
            updated_at: "2026-12-15T11:50:00Z".into(),
            verified_digest_json: String::new(),
        });
        snap.orchestration.operations.push(RuntimeOperation {
            operation_id: "OP-VER-SHARED".into(),
            task_id: "TASK-FC04".into(),
            assignment_id: "ASN-1".into(),
            kind: OperationKind::IndependentVerification,
            slot_id: SlotId::Carbon,
            role: crate::governance::AgentRole::IndependentReviewer,
            state: OperationState::Completed,
            waiting_reason: None,
            depends_on_ops: vec![],
            sequence_order: 1,
            transport_retries_used: 0,
            transport_retry_limit: 2,
            quota_reset_at: String::new(),
            blocker_reason: String::new(),
            evidence_summary: "VERDICT: PASS".into(),
            pre_snapshot_json: String::new(),
            post_snapshot_json: String::new(),
            stop_confirmed: false,
            complexity_level: String::new(),
            target_model: String::new(),
            target_effort: String::new(),
            routing_rationale: String::new(),
            assembly_mode: String::new(),
            dispatched_prompt: String::new(),
            candidate_fingerprint_json: String::new(),
            step_objective: String::new(),
            created_at: "2026-12-15T11:45:00Z".into(),
            updated_at: "2026-12-15T11:49:00Z".into(),
        });
        snap.orchestration.attempts.push(ExecutionAttempt {
            attempt_id: "ATT-1".into(),
            operation_id: "OP-VER-SHARED".into(),
            attempt_index: 1,
            slot_id: SlotId::Carbon,
            native_session_id: "s1".into(),
            session_generation: 1,
            native_turn_id: "t1".into(),
            state: OperationState::Completed,
            prompt_digest: String::new(),
            outcome_summary: String::new(),
            error_detail: String::new(),
            stop_confirmed: false,
            started_at: "2026-12-15T11:45:00Z".into(),
            ended_at: "2026-12-15T11:46:00Z".into(),
        });
        snap.orchestration.attempts.push(ExecutionAttempt {
            attempt_id: "ATT-2".into(),
            operation_id: "OP-VER-SHARED".into(),
            attempt_index: 2,
            slot_id: SlotId::Carbon,
            native_session_id: "s1".into(),
            session_generation: 1,
            native_turn_id: "t2".into(),
            state: OperationState::Completed,
            prompt_digest: String::new(),
            outcome_summary: String::new(),
            error_detail: String::new(),
            stop_confirmed: false,
            started_at: "2026-12-15T11:48:00Z".into(),
            ended_at: "2026-12-15T11:49:00Z".into(),
        });

        let msg_turn1 = LiveMessage {
            id: 10,
            message_uid: "m10".into(),
            native_turn_id: "t1".into(),
            native_item_id: String::new(),
            slot_id: "carbon".into(),
            sender_kind: "agent".into(),
            author: "Carbon".into(),
            model_badge: String::new(),
            meta: "OP-VER-SHARED · Completed".into(),
            body: "VERDICT: FAIL — màu đỏ lệch 8%".into(),
            provenance: "bridge_local".into(),
            status: "completed".into(),
            status_text: String::new(),
            streaming: false,
            seq_order: 10,
            created_at_ms: parse_rfc3339_ms("2026-12-15T11:46:02Z").unwrap(),
        };
        let msg_turn2 = LiveMessage {
            id: 11,
            message_uid: "m11".into(),
            native_turn_id: "t2".into(),
            native_item_id: String::new(),
            slot_id: "carbon".into(),
            sender_kind: "agent".into(),
            author: "Carbon".into(),
            model_badge: String::new(),
            meta: "OP-VER-SHARED · Completed".into(),
            body: "VERDICT: PASS — màu khớp preview".into(),
            provenance: "bridge_local".into(),
            status: "completed".into(),
            status_text: String::new(),
            streaming: false,
            seq_order: 11,
            created_at_ms: parse_rfc3339_ms("2026-12-15T11:49:02Z").unwrap(),
        };
        let link1 = resolve_message_flowcard_link(&msg_turn1, &snap, true);
        let link2 = resolve_message_flowcard_link(&msg_turn2, &snap, true);
        // Must use authoritative Mục 1 turn IDs (`att:<attempt_id>`) so clicking opens exact turn & report!
        assert_eq!(link1.turn_id, "att:ATT-1");
        assert_eq!(link1.turn_label, "Lượt 1/2");
        assert_eq!(link2.turn_id, "att:ATT-2");
        assert_eq!(link2.turn_label, "Lượt 2/2");
        assert_ne!(link1.executed_at, link2.executed_at);
        assert!(link1.executed_at.starts_with("Thực thi lúc:"));
        assert!(link2.result_at.starts_with("Có kết quả lúc:"));

        // Embedded `attempt_id` in `message_uid` (`orch-a:<op_id>:<attempt_id>:<seq>`) resolves uniquely even if `native_turn_id` is synthetic!
        let mut msg_uid_att = msg_turn2.clone();
        msg_uid_att.message_uid = "orch-a:OP-VER-SHARED:ATT-2:40".into();
        msg_uid_att.native_turn_id = "agy-load:1".into();
        let link_uid = resolve_message_flowcard_link(&msg_uid_att, &snap, true);
        assert_eq!(link_uid.turn_id, "att:ATT-2");
        assert_eq!(link_uid.turn_label, "Lượt 2/2");

        // Missing `native_turn_id` + timestamp lying BETWEEN turns -> refuses to guess by time;
        // keeps `task_id` for `"Mở bước"`, hides turn_id / turn_label / executed_at / result_at!
        let mut msg_between = msg_turn1.clone();
        msg_between.native_turn_id.clear();
        msg_between.created_at_ms = parse_rfc3339_ms("2026-12-15T11:47:00Z").unwrap();
        let link_between = resolve_message_flowcard_link(&msg_between, &snap, true);
        assert_eq!(link_between.task_id, "TASK-FC04");
        assert!(link_between.turn_id.is_empty());
        assert!(link_between.turn_label.is_empty());
        assert!(link_between.executed_at.is_empty());
        assert!(link_between.result_at.is_empty());
        assert!(!link_between.missing_note.is_empty());

        // 3. Summary card rules:
        // (a) Dispatch prompt (`sender_kind = "bridge"`) mentioning VERDICT: FAIL/REVISE -> displays verbatim!
        let dispatch_prompt = format!(
            "### Lệnh giao việc `OP-VER-SHARED`\n- Nếu lỗi trả về `VERDICT: FAIL` hoặc `VERDICT: REVISE`, nếu đạt trả về `VERDICT: PASS`.\n{}\nVERDICT: FAIL",
            "Chi tiết phạm vi tệp và hướng dẫn thực thi.\n".repeat(12)
        );
        let sum_dispatch = summarize_long_chat_report(
            "bridge",
            "Bridge Orchestrator",
            "Orchestrated OP-VER-SHARED (Verify)",
            &dispatch_prompt,
            false,
            true,
        );
        assert!(!sum_dispatch.is_long_report, "Dispatch prompt must display verbatim");

        // (b) Agent report quoting `VERDICT: REVISE` in body but concluding with `VERDICT: PASS` -> Đạt kiểm tra!
        let pass_after_revise = format!(
            "### Báo cáo tái kiểm chứng\n- Đã xử lý toàn bộ finding từ lượt trước (`VERDICT: REVISE`).\n- SHA-256 khớp.\n{}\nVERDICT: PASS",
            "Chi tiết log kỹ thuật bổ sung.\n".repeat(14)
        );
        let sum_pass = summarize_long_chat_report(
            "agent",
            "Carbon",
            "OP-VER-SHARED · Completed",
            &pass_after_revise,
            false,
            true,
        );
        assert!(sum_pass.is_long_report);
        assert_eq!(sum_pass.verdict_label, "Đạt kiểm tra");
        assert_eq!(sum_pass.verdict_tone, "green");

        // (c) Agent report concluding with `VERDICT: FAIL` / `VERDICT: REJECT` -> Cần sửa lại!
        let long_report = format!(
            "### Báo cáo kiểm chứng độc lập\n- Đối chiếu SHA-256: `358c3a7894959e8914dc824f1d1a23d8ab313c4ee90c47e6e34c6eea5a283fe6`\n{}\nVERDICT: FAIL — Video xuất thử vẫn bị lệch màu đỏ.",
            "Chi tiết log kỹ thuật bổ sung.\n".repeat(16)
        );
        let sum_fail = summarize_long_chat_report(
            "agent",
            "Carbon",
            "OP-VER-SHARED · Completed",
            &long_report,
            false,
            true,
        );
        assert!(sum_fail.is_long_report);
        assert_eq!(sum_fail.verdict_label, "Cần sửa lại");
        assert_eq!(sum_fail.verdict_tone, "red");

        // (d) Ambiguous long Agent report without clear final VERDICT line -> displays verbatim!
        let ambiguous_report = format!(
            "### Ghi chú kỹ thuật\n- Đối chiếu SHA-256 và log thử nghiệm.\n{}\nTạm dừng để thảo luận thêm.",
            "Chi tiết log kỹ thuật bổ sung.\n".repeat(16)
        );
        let sum_ambig = summarize_long_chat_report(
            "agent",
            "Carbon",
            "OP-VER-SHARED · Completed",
            &ambiguous_report,
            false,
            true,
        );
        assert!(!sum_ambig.is_long_report, "Ambiguous report without clear final verdict must display verbatim");
    }

    #[test]
    fn part5_chat_message_date_time_local_timezone_unknown_history_and_flowcard_turn_times() {
        use chrono::TimeZone;

        // 1. New & historical messages with real origin time -> local `dd/MM/yyyy · HH:mm`
        let base_local = chrono::NaiveDate::from_ymd_opt(2026, 12, 16)
            .unwrap()
            .and_hms_opt(14, 47, 0)
            .unwrap();
        let base_ms = Local
            .from_local_datetime(&base_local)
            .single()
            .expect("valid local datetime")
            .timestamp_millis();
        assert_eq!(
            format_chat_message_time(base_ms, "bridge_local", "", true),
            "16/12/2026 · 14:47"
        );
        assert_eq!(
            format_chat_message_time(base_ms, "orchestration", "OP-1 · Completed", false),
            "16/12/2026 · 14:47"
        );

        // 2. Near-midnight rollover in local timezone (`23:59` -> `00:01` next day)
        let before_mid = Local
            .from_local_datetime(
                &chrono::NaiveDate::from_ymd_opt(2026, 12, 16)
                    .unwrap()
                    .and_hms_opt(23, 59, 0)
                    .unwrap(),
            )
            .single()
            .unwrap()
            .timestamp_millis();
        let after_mid = Local
            .from_local_datetime(
                &chrono::NaiveDate::from_ymd_opt(2026, 12, 17)
                    .unwrap()
                    .and_hms_opt(0, 1, 0)
                    .unwrap(),
            )
            .single()
            .unwrap()
            .timestamp_millis();
        assert_eq!(
            format_chat_message_time(before_mid, "bridge_local", "", true),
            "16/12/2026 · 23:59"
        );
        assert_eq!(
            format_chat_message_time(after_mid, "bridge_local", "", true),
            "17/12/2026 · 00:01"
        );

        // 3. History-load-only / missing origin timestamp -> `Không rõ ngày giờ` / `Unknown date/time`
        assert_eq!(
            format_chat_message_time(base_ms, "native", "Native History", true),
            "Không rõ ngày giờ"
        );
        assert_eq!(
            format_chat_message_time(base_ms, "provider_history", "", true),
            "Không rõ ngày giờ"
        );
        assert_eq!(
            format_chat_message_time(base_ms, "history_replay", "", false),
            "Unknown date/time"
        );
        assert_eq!(
            format_chat_message_time(0, "bridge_local", "", true),
            "Không rõ ngày giờ"
        );

        // 4. End-to-end projection with two Flowcard messages from two different attempts:
        //    chat `sent_time_label` carries date+time, while Flowcard `executed_at` / `result_at` preserve exact turn times!
        let tmp_db = std::env::temp_dir().join(format!(
            "bridge_part5_dto_{}.sqlite",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&tmp_db);
        let store = crate::storage::StateStore::open_at(tmp_db.clone()).expect("open tmp store");
        let rt_mgr =
            crate::runtime::RuntimeManager::new(store, std::sync::Arc::new(|_| {}))
                .expect("init tmp runtime");
        let mut snap = rt_mgr.snapshot();
        snap.app_settings.language = "Vietnamese".to_string();
        let _ = std::fs::remove_file(&tmp_db);

        snap.orchestration.tasks.push(OrchestratedTask {
            task_id: "TASK-P5-FC".into(),
            title: "Kiểm tra Flowcard Lượt 1 & Lượt 2".into(),
            objective: "Test".into(),
            project_id: "VidiSub".into(),
            workspace_path: ".".into(),
            target_paths: vec![],
            depends_on: vec![],
            supervisor_slot: SlotId::Codex,
            executor_slot: SlotId::Neon,
            verifier_slot: SlotId::Carbon,
            state: TaskState::InProgress,
            technical_accepted: false,
            user_accepted: false,
            consecutive_revision_failures: 0,
            reassessment_required: false,
            reassessment_completed: false,
            blocker_reason: String::new(),
            created_at: "2026-12-16T07:00:00Z".into(),
            updated_at: "2026-12-16T07:50:00Z".into(),
            verified_digest_json: String::new(),
        });
        snap.orchestration.operations.push(RuntimeOperation {
            operation_id: "OP-P5-FC".into(),
            task_id: "TASK-P5-FC".into(),
            assignment_id: "ASN-P5".into(),
            kind: OperationKind::IndependentVerification,
            slot_id: SlotId::Carbon,
            role: crate::governance::AgentRole::IndependentReviewer,
            state: OperationState::Completed,
            waiting_reason: None,
            depends_on_ops: vec![],
            sequence_order: 1,
            transport_retries_used: 0,
            transport_retry_limit: 2,
            quota_reset_at: String::new(),
            blocker_reason: String::new(),
            evidence_summary: "VERDICT: PASS".into(),
            pre_snapshot_json: String::new(),
            post_snapshot_json: String::new(),
            stop_confirmed: true,
            complexity_level: String::new(),
            target_model: String::new(),
            target_effort: String::new(),
            routing_rationale: String::new(),
            assembly_mode: String::new(),
            dispatched_prompt: String::new(),
            candidate_fingerprint_json: String::new(),
            step_objective: String::new(),
            created_at: "2026-12-16T07:10:00Z".into(),
            updated_at: "2026-12-16T07:40:00Z".into(),
        });
        let a1_start = "2026-12-16T07:10:00Z";
        let a1_end = "2026-12-16T07:15:00Z";
        let a2_start = "2026-12-16T07:30:00Z";
        let a2_end = "2026-12-16T07:40:00Z";
        snap.orchestration.attempts.push(ExecutionAttempt {
            attempt_id: "ATT-P5-1".into(),
            operation_id: "OP-P5-FC".into(),
            attempt_index: 1,
            slot_id: SlotId::Carbon,
            native_session_id: "sess-1".into(),
            session_generation: 1,
            native_turn_id: "turn-p5-1".into(),
            state: OperationState::Completed,
            prompt_digest: String::new(),
            outcome_summary: "Lượt 1 hoàn tất".into(),
            error_detail: String::new(),
            stop_confirmed: true,
            started_at: a1_start.into(),
            ended_at: a1_end.into(),
        });
        snap.orchestration.attempts.push(ExecutionAttempt {
            attempt_id: "ATT-P5-2".into(),
            operation_id: "OP-P5-FC".into(),
            attempt_index: 2,
            slot_id: SlotId::Carbon,
            native_session_id: "sess-1".into(),
            session_generation: 1,
            native_turn_id: "turn-p5-2".into(),
            state: OperationState::Completed,
            prompt_digest: String::new(),
            outcome_summary: "Lượt 2 hoàn tất".into(),
            error_detail: String::new(),
            stop_confirmed: true,
            started_at: a2_start.into(),
            ended_at: a2_end.into(),
        });

        let md_cache = Mutex::new(crate::markdown::MarkdownRenderCache::default());
        let msg1 = LiveMessage {
            id: 1,
            message_uid: "m-p5-1".into(),
            native_turn_id: "turn-p5-1".into(),
            native_item_id: String::new(),
            slot_id: "carbon".into(),
            sender_kind: "agent".into(),
            author: "Carbon".into(),
            model_badge: "gemini".into(),
            meta: "OP-P5-FC · Completed".into(),
            body: "Kết quả lượt 1".into(),
            provenance: "bridge_local".into(),
            status: "completed".into(),
            status_text: String::new(),
            streaming: false,
            seq_order: 1,
            created_at_ms: before_mid,
        };
        let msg2 = LiveMessage {
            id: 2,
            message_uid: "m-p5-2".into(),
            native_turn_id: "turn-p5-2".into(),
            native_item_id: String::new(),
            slot_id: "carbon".into(),
            sender_kind: "agent".into(),
            author: "Carbon".into(),
            model_badge: "gemini".into(),
            meta: "OP-P5-FC · Completed".into(),
            body: "Kết quả lượt 2".into(),
            provenance: "bridge_local".into(),
            status: "completed".into(),
            status_text: String::new(),
            streaming: false,
            seq_order: 2,
            created_at_ms: after_mid,
        };
        let msg_hist = LiveMessage {
            id: 3,
            message_uid: "m-p5-hist".into(),
            native_turn_id: String::new(),
            native_item_id: String::new(),
            slot_id: "codex".into(),
            sender_kind: "agent".into(),
            author: "Codex".into(),
            model_badge: "gpt-5.4".into(),
            meta: "Native History".into(),
            body: "Tin lịch sử cũ".into(),
            provenance: "native".into(),
            status: "completed".into(),
            status_text: String::new(),
            streaming: false,
            seq_order: 3,
            created_at_ms: base_ms,
        };

        let dto1 = project_message_dto(&msg1, SlotId::Carbon, ".", &snap, &md_cache, INLINE_RECENT_CHAT_MSG_MAX_BYTES);
        let dto2 = project_message_dto(&msg2, SlotId::Carbon, ".", &snap, &md_cache, INLINE_RECENT_CHAT_MSG_MAX_BYTES);
        let dto_hist = project_message_dto(&msg_hist, SlotId::Codex, ".", &snap, &md_cache, INLINE_RECENT_CHAT_MSG_MAX_BYTES);

        assert_eq!(dto1.sent_time_label, "16/12/2026 · 23:59");
        assert_eq!(dto2.sent_time_label, "17/12/2026 · 00:01");
        assert_eq!(dto_hist.sent_time_label, "Không rõ ngày giờ");

        // Flowcard `executed_at` / `result_at` keep exact per-turn times distinct!
        assert!(dto1.flowcard_executed_at.contains(&format_rfc3339_hhmm(a1_start, true)));
        assert!(dto1.flowcard_result_at.contains(&format_rfc3339_hhmm(a1_end, true)));
        assert!(dto2.flowcard_executed_at.contains(&format_rfc3339_hhmm(a2_start, true)));
        assert!(dto2.flowcard_result_at.contains(&format_rfc3339_hhmm(a2_end, true)));
        assert_ne!(dto1.flowcard_executed_at, dto2.flowcard_executed_at);
        assert_ne!(dto1.flowcard_result_at, dto2.flowcard_result_at);
    }
}
