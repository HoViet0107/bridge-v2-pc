pub mod plan;
pub mod v31_hardening;
pub mod v4_department;
pub mod workspace;

#[cfg(test)]
mod tests;

use crate::adapters::SlotOperationState;
use crate::governance::{
    paths_within_workspace, AgentRole, AuthorityTier, GovernanceAction, GovernanceEngine,
    OwnershipMode, OwnershipState, PermissionOutcome,
};
use crate::runtime::SlotId;
use crate::storage::PersistedBudgetRecord;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use uuid::Uuid;
use workspace::{
    compare_workspace_snapshots, format_digest_manifest_summary, WorkspaceObservationSnapshot,
};

/// Context Assembly Mode (`CAP-P03..P04`, `VI.8`, `PAM01` / `PAM02`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PromptAssemblyMode {
    Full,  // PAM01 — complete context pack for first task step on this slot/session
    Delta, // PAM02 — compact delta pack when slot/session already holds active task context
}

impl PromptAssemblyMode {
    pub fn as_str(self) -> &'static str {
        match self {
            PromptAssemblyMode::Full => "full",
            PromptAssemblyMode::Delta => "delta",
        }
    }

    #[allow(dead_code)]
    pub fn from_str(s: &str) -> Option<Self> {
        match s.trim().to_ascii_lowercase().as_str() {
            "full" | "pam01" => Some(PromptAssemblyMode::Full),
            "delta" | "pam02" => Some(PromptAssemblyMode::Delta),
            _ => None,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            PromptAssemblyMode::Full => "PAM01",
            PromptAssemblyMode::Delta => "PAM02",
        }
    }
}

/// Execution Modes (`VIII.2`, `APM01`–`APM04`).
/// Persisted across restarts; NEVER auto-escalates autonomy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExecutionMode {
    ReviewOnly,                 // APM01 — blocks write dispatch
    ManualTaskExecution,        // APM02 — dispatches one operation at a time on explicit user step
    SelectedTaskExecution,      // APM03 — runs the active selected task through its role chain
    BoundedAutonomousExecution, // APM04 — progresses eligible queued ops sequentially until gate/pause/quota/done
}

impl ExecutionMode {
    pub fn as_str(self) -> &'static str {
        match self {
            ExecutionMode::ReviewOnly => "review_only",
            ExecutionMode::ManualTaskExecution => "manual_task",
            ExecutionMode::SelectedTaskExecution => "selected_task",
            ExecutionMode::BoundedAutonomousExecution => "bounded_autonomous",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "review_only" => ExecutionMode::ReviewOnly,
            "selected_task" => ExecutionMode::SelectedTaskExecution,
            "bounded_autonomous" => ExecutionMode::BoundedAutonomousExecution,
            _ => ExecutionMode::ManualTaskExecution,
        }
    }

    pub fn code(self) -> &'static str {
        match self {
            ExecutionMode::ReviewOnly => "APM01",
            ExecutionMode::ManualTaskExecution => "APM02",
            ExecutionMode::SelectedTaskExecution => "APM03",
            ExecutionMode::BoundedAutonomousExecution => "APM04",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ExecutionMode::ReviewOnly => "APM01 · Review Only",
            ExecutionMode::ManualTaskExecution => "APM02 · Manual Task",
            ExecutionMode::SelectedTaskExecution => "APM03 · Selected Task",
            ExecutionMode::BoundedAutonomousExecution => "APM04 · Bounded Autonomous",
        }
    }

    #[allow(dead_code)]
    pub fn next(self) -> Self {
        match self {
            ExecutionMode::ReviewOnly => ExecutionMode::ManualTaskExecution,
            ExecutionMode::ManualTaskExecution => ExecutionMode::SelectedTaskExecution,
            ExecutionMode::SelectedTaskExecution => ExecutionMode::BoundedAutonomousExecution,
            ExecutionMode::BoundedAutonomousExecution => ExecutionMode::ReviewOnly,
        }
    }

    #[allow(dead_code)]
    pub fn from_index(idx: i32) -> Self {
        match idx {
            0 => ExecutionMode::ReviewOnly,
            1 => ExecutionMode::ManualTaskExecution,
            2 => ExecutionMode::SelectedTaskExecution,
            3 => ExecutionMode::BoundedAutonomousExecution,
            _ => ExecutionMode::ManualTaskExecution,
        }
    }

    pub fn as_index(self) -> i32 {
        match self {
            ExecutionMode::ReviewOnly => 0,
            ExecutionMode::ManualTaskExecution => 1,
            ExecutionMode::SelectedTaskExecution => 2,
            ExecutionMode::BoundedAutonomousExecution => 3,
        }
    }

    pub fn allows_write_dispatch(self) -> bool {
        !matches!(self, ExecutionMode::ReviewOnly)
    }

    #[allow(dead_code)]
    pub fn auto_continues_after_operation(self) -> bool {
        matches!(
            self,
            ExecutionMode::SelectedTaskExecution | ExecutionMode::BoundedAutonomousExecution
        )
    }
}

/// Durable User Execution Control State (`X.13`).
/// Distinct from `ConnectionState`, `SlotOperationState`, `ActiveExecutionOwner`, and `WriteOwnershipState`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OrchestrationControlState {
    Idle,
    Running,
    PauseRequested, // Truthful intermediate state while active turn finishes
    Paused,         // Durable manual pause — NEVER auto-resumes on restart/reconnect/project switch
    CancelRequested,
    Cancelled,
}

impl OrchestrationControlState {
    pub fn as_str(self) -> &'static str {
        match self {
            OrchestrationControlState::Idle => "idle",
            OrchestrationControlState::Running => "running",
            OrchestrationControlState::PauseRequested => "pause_requested",
            OrchestrationControlState::Paused => "paused",
            OrchestrationControlState::CancelRequested => "cancel_requested",
            OrchestrationControlState::Cancelled => "cancelled",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "running" => OrchestrationControlState::Running,
            "pause_requested" => OrchestrationControlState::PauseRequested,
            "paused" => OrchestrationControlState::Paused,
            "cancel_requested" => OrchestrationControlState::CancelRequested,
            "cancelled" => OrchestrationControlState::Cancelled,
            _ => OrchestrationControlState::Idle,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            OrchestrationControlState::Idle => "Idle",
            OrchestrationControlState::Running => "Running",
            OrchestrationControlState::PauseRequested => "Pause Requested (finishing active turn)",
            OrchestrationControlState::Paused => "Paused (Manual)",
            OrchestrationControlState::CancelRequested => "Cancel Requested (awaiting stop)",
            OrchestrationControlState::Cancelled => "Cancelled",
        }
    }

    pub fn tone(self) -> &'static str {
        match self {
            OrchestrationControlState::Running => "green",
            OrchestrationControlState::PauseRequested
            | OrchestrationControlState::Paused
            | OrchestrationControlState::CancelRequested => "amber",
            OrchestrationControlState::Cancelled => "red",
            OrchestrationControlState::Idle => "gray",
        }
    }

    pub fn blocks_new_dispatch(self) -> bool {
        matches!(
            self,
            OrchestrationControlState::PauseRequested
                | OrchestrationControlState::Paused
                | OrchestrationControlState::CancelRequested
                | OrchestrationControlState::Cancelled
        )
    }
}

/// Mandatory Flexible Slot (`Slot 5`) Post-Assignment Context State (`X.5`, `II.8`, `C05`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum FlexibleSlotContextState {
    Clean,
    DirtyAssigned,
    PendingClearAfterCompletion,
}

impl FlexibleSlotContextState {
    pub fn as_str(self) -> &'static str {
        match self {
            FlexibleSlotContextState::Clean => "clean",
            FlexibleSlotContextState::DirtyAssigned => "dirty_assigned",
            FlexibleSlotContextState::PendingClearAfterCompletion => {
                "pending_clear_after_completion"
            }
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "dirty_assigned" => FlexibleSlotContextState::DirtyAssigned,
            "pending_clear_after_completion" => {
                FlexibleSlotContextState::PendingClearAfterCompletion
            }
            _ => FlexibleSlotContextState::Clean,
        }
    }

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            FlexibleSlotContextState::Clean => "Clean (Eligible)",
            FlexibleSlotContextState::DirtyAssigned => "Assigned (Active Task Context)",
            FlexibleSlotContextState::PendingClearAfterCompletion => {
                "Clear Required Before New Task"
            }
        }
    }
}

/// Logical Orchestrated Task State (`IV.1–2`, `IV.9–10`).
/// Preserves `Technical Acceptance (Codex)` != `User Acceptance` and `Accepted` != `Completed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskState {
    Draft,
    Ready,
    InProgress,
    WaitingVerification,
    WaitingTechnicalAcceptance,
    Accepted,
    Completed,
    Paused,
    Blocked,
    SuspendedQuota,
    Failed,
    Cancelled,
}

impl TaskState {
    pub fn as_str(self) -> &'static str {
        match self {
            TaskState::Draft => "draft",
            TaskState::Ready => "ready",
            TaskState::InProgress => "in_progress",
            TaskState::WaitingVerification => "waiting_verification",
            TaskState::WaitingTechnicalAcceptance => "waiting_technical_acceptance",
            TaskState::Accepted => "accepted",
            TaskState::Completed => "completed",
            TaskState::Paused => "paused",
            TaskState::Blocked => "blocked",
            TaskState::SuspendedQuota => "suspended_quota",
            TaskState::Failed => "failed",
            TaskState::Cancelled => "cancelled",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "draft" => TaskState::Draft,
            "ready" => TaskState::Ready,
            "in_progress" => TaskState::InProgress,
            "waiting_verification" => TaskState::WaitingVerification,
            "waiting_technical_acceptance" => TaskState::WaitingTechnicalAcceptance,
            "accepted" => TaskState::Accepted,
            "completed" => TaskState::Completed,
            "paused" => TaskState::Paused,
            "blocked" => TaskState::Blocked,
            "suspended_quota" => TaskState::SuspendedQuota,
            "failed" => TaskState::Failed,
            "cancelled" => TaskState::Cancelled,
            _ => TaskState::Draft,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            TaskState::Draft => "Draft",
            TaskState::Ready => "Ready",
            TaskState::InProgress => "In Progress",
            TaskState::WaitingVerification => "Waiting Verification",
            TaskState::WaitingTechnicalAcceptance => "Waiting Technical Acceptance",
            TaskState::Accepted => "Accepted (Pending Finalization)",
            TaskState::Completed => "Completed",
            TaskState::Paused => "Paused",
            TaskState::Blocked => "Blocked",
            TaskState::SuspendedQuota => "Suspended (Waiting Quota)",
            TaskState::Failed => "Failed",
            TaskState::Cancelled => "Cancelled",
        }
    }

    pub fn tone(self) -> &'static str {
        match self {
            TaskState::Completed | TaskState::Accepted => "green",
            TaskState::InProgress | TaskState::Ready => "blue",
            TaskState::WaitingVerification
            | TaskState::WaitingTechnicalAcceptance
            | TaskState::Paused
            | TaskState::SuspendedQuota => "amber",
            TaskState::Blocked | TaskState::Failed | TaskState::Cancelled => "red",
            TaskState::Draft => "gray",
        }
    }
}

/// Orchestrated Operation Kind (`5.1.3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OperationKind {
    FrameTaskPrompt,
    SurveyOrResearch,
    ImplementChange,
    IndependentVerification,
    TechnicalReview,
    ReviseImplementation,
}

impl OperationKind {
    pub fn as_str(self) -> &'static str {
        match self {
            OperationKind::FrameTaskPrompt => "frame_task_prompt",
            OperationKind::SurveyOrResearch => "survey_or_research",
            OperationKind::ImplementChange => "implement_change",
            OperationKind::IndependentVerification => "independent_verification",
            OperationKind::TechnicalReview => "technical_review",
            OperationKind::ReviseImplementation => "revise_implementation",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "frame_task_prompt" => OperationKind::FrameTaskPrompt,
            "survey_or_research" => OperationKind::SurveyOrResearch,
            "implement_change" => OperationKind::ImplementChange,
            "independent_verification" => OperationKind::IndependentVerification,
            "technical_review" => OperationKind::TechnicalReview,
            "revise_implementation" => OperationKind::ReviseImplementation,
            _ => OperationKind::SurveyOrResearch,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            OperationKind::FrameTaskPrompt => "Frame Task Prompt",
            OperationKind::SurveyOrResearch => "Survey / Research",
            OperationKind::ImplementChange => "Implement Change",
            OperationKind::IndependentVerification => "Independent Verification",
            OperationKind::TechnicalReview => "Codex Technical Review",
            OperationKind::ReviseImplementation => "Revise Implementation",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            OperationKind::FrameTaskPrompt => "Frame",
            OperationKind::SurveyOrResearch => "Survey",
            OperationKind::ImplementChange => "Implement",
            OperationKind::IndependentVerification => "Verify",
            OperationKind::TechnicalReview => "Tech Review",
            OperationKind::ReviseImplementation => "Revise",
        }
    }

    /// Only `ImplementChange` and `ReviseImplementation` are write-capable (`ExclusiveWriter`).
    /// `FrameTaskPrompt`, `SurveyOrResearch`, `IndependentVerification`, and `TechnicalReview`
    /// hold execution ownership WITHOUT acquiring source write ownership (`X.6 §9.1`).
    pub fn is_write_capable(self) -> bool {
        matches!(
            self,
            OperationKind::ImplementChange | OperationKind::ReviseImplementation
        )
    }

    pub fn participation_role(self) -> ParticipationRole {
        match self {
            OperationKind::FrameTaskPrompt | OperationKind::TechnicalReview => {
                ParticipationRole::Supervisor
            }
            OperationKind::ImplementChange => ParticipationRole::Author,
            OperationKind::ReviseImplementation => ParticipationRole::Modifier,
            OperationKind::IndependentVerification => ParticipationRole::Reviewer,
            OperationKind::SurveyOrResearch => ParticipationRole::Reviewer,
        }
    }

    pub fn default_role_for_slot(self, slot_id: SlotId) -> AgentRole {
        match self {
            OperationKind::FrameTaskPrompt | OperationKind::TechnicalReview => {
                if slot_id == SlotId::Codex {
                    AgentRole::ChiefSupervisor
                } else {
                    AgentRole::Planner
                }
            }
            OperationKind::SurveyOrResearch => AgentRole::Researcher,
            OperationKind::ImplementChange | OperationKind::ReviseImplementation => match slot_id {
                SlotId::Hydrogen => AgentRole::JuniorExecutor,
                _ => AgentRole::SeniorExecutor,
            },
            OperationKind::IndependentVerification => AgentRole::IndependentReviewer,
        }
    }

    pub fn required_gate_label(self) -> &'static str {
        match self {
            OperationKind::FrameTaskPrompt => "Codex DA2 Scope Framing",
            OperationKind::SurveyOrResearch => "Read-Only Survey (No Source Edits)",
            OperationKind::ImplementChange => "Single-Writer + Scoped Write Approval",
            OperationKind::IndependentVerification => "Separation of Duties (Non-Author)",
            OperationKind::TechnicalReview => "Codex DA2 Technical Acceptance",
            OperationKind::ReviseImplementation => "Shared Revision Budget + Reassessment Gate",
        }
    }
}

/// Complete 15-state Operation Lifecycle (`X.6 §7.3`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OperationState {
    Created,
    Queued,
    Blocked,
    Ready,
    Dispatching,
    Running,
    Waiting,
    Verifying,
    Interrupting,
    Interrupted,
    Recovering,
    Completed,
    Failed,
    Cancelled,
    Unknown,
}

impl OperationState {
    pub fn as_str(self) -> &'static str {
        match self {
            OperationState::Created => "created",
            OperationState::Queued => "queued",
            OperationState::Blocked => "blocked",
            OperationState::Ready => "ready",
            OperationState::Dispatching => "dispatching",
            OperationState::Running => "running",
            OperationState::Waiting => "waiting",
            OperationState::Verifying => "verifying",
            OperationState::Interrupting => "interrupting",
            OperationState::Interrupted => "interrupted",
            OperationState::Recovering => "recovering",
            OperationState::Completed => "completed",
            OperationState::Failed => "failed",
            OperationState::Cancelled => "cancelled",
            OperationState::Unknown => "unknown",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "created" => OperationState::Created,
            "queued" => OperationState::Queued,
            "blocked" => OperationState::Blocked,
            "ready" => OperationState::Ready,
            "dispatching" => OperationState::Dispatching,
            "running" => OperationState::Running,
            "waiting" => OperationState::Waiting,
            "verifying" => OperationState::Verifying,
            "interrupting" => OperationState::Interrupting,
            "interrupted" => OperationState::Interrupted,
            "recovering" => OperationState::Recovering,
            "completed" => OperationState::Completed,
            "failed" => OperationState::Failed,
            "cancelled" => OperationState::Cancelled,
            "unknown" => OperationState::Unknown,
            _ => OperationState::Created,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            OperationState::Created => "Created",
            OperationState::Queued => "Queued",
            OperationState::Blocked => "Blocked",
            OperationState::Ready => "Ready",
            OperationState::Dispatching => "Dispatching",
            OperationState::Running => "Running",
            OperationState::Waiting => "Waiting",
            OperationState::Verifying => "Verifying",
            OperationState::Interrupting => "Interrupting",
            OperationState::Interrupted => "Interrupted",
            OperationState::Recovering => "Recovering",
            OperationState::Completed => "Completed",
            OperationState::Failed => "Failed",
            OperationState::Cancelled => "Cancelled",
            OperationState::Unknown => "Unknown",
        }
    }

    #[allow(dead_code)]
    #[cfg(test)]
    pub fn canvas_state_kind(self) -> &'static str {
        match self {
            OperationState::Completed => "done",
            OperationState::Dispatching
            | OperationState::Running
            | OperationState::Verifying
            | OperationState::Interrupting
            | OperationState::Recovering => "active",
            _ => "pending",
        }
    }

    #[allow(dead_code)]
    pub fn tone(self) -> &'static str {
        match self {
            OperationState::Completed => "green",
            OperationState::Dispatching
            | OperationState::Running
            | OperationState::Ready
            | OperationState::Verifying => "blue",
            OperationState::Waiting
            | OperationState::Interrupting
            | OperationState::Interrupted
            | OperationState::Recovering
            | OperationState::Queued => "amber",
            OperationState::Blocked
            | OperationState::Failed
            | OperationState::Cancelled
            | OperationState::Unknown => "red",
            OperationState::Created => "gray",
        }
    }

    pub fn is_in_flight(self) -> bool {
        matches!(
            self,
            OperationState::Dispatching
                | OperationState::Running
                | OperationState::Verifying
                | OperationState::Interrupting
                | OperationState::Recovering
        )
    }

    pub fn locks_slot_role(self) -> bool {
        matches!(
            self,
            OperationState::Dispatching
                | OperationState::Running
                | OperationState::Waiting
                | OperationState::Verifying
                | OperationState::Interrupting
                | OperationState::Recovering
        )
    }

    #[allow(dead_code)]
    pub fn is_terminal(self) -> bool {
        matches!(
            self,
            OperationState::Completed | OperationState::Failed | OperationState::Cancelled
        )
    }

    pub fn is_queue_dispatchable(self) -> bool {
        matches!(
            self,
            OperationState::Created
                | OperationState::Queued
                | OperationState::Blocked
                | OperationState::Ready
        )
    }
}

/// Structured sub-reason when `OperationState == Waiting`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum WaitingReason {
    WaitingApproval,
    WaitingQuota,
    WaitingReassessment,
    WaitingReconciliation,
}

impl WaitingReason {
    pub fn as_str(self) -> &'static str {
        match self {
            WaitingReason::WaitingApproval => "waiting_approval",
            WaitingReason::WaitingQuota => "waiting_quota",
            WaitingReason::WaitingReassessment => "waiting_reassessment",
            WaitingReason::WaitingReconciliation => "waiting_reconciliation",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "waiting_approval" => Some(WaitingReason::WaitingApproval),
            "waiting_quota" => Some(WaitingReason::WaitingQuota),
            "waiting_reassessment" => Some(WaitingReason::WaitingReassessment),
            "waiting_reconciliation" => Some(WaitingReason::WaitingReconciliation),
            _ => None,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            WaitingReason::WaitingApproval => "Waiting Approval",
            WaitingReason::WaitingQuota => "Waiting Quota",
            WaitingReason::WaitingReassessment => "Waiting Reassessment",
            WaitingReason::WaitingReconciliation => "Waiting Reconciliation",
        }
    }
}

/// Immutable participation role recorded in `ParticipationRecord` (`II.10`, `DEC-024`, `CSR-R59`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ParticipationRole {
    Author,
    Modifier,
    Reviewer,
    Supervisor,
}

impl ParticipationRole {
    pub fn as_str(self) -> &'static str {
        match self {
            ParticipationRole::Author => "author",
            ParticipationRole::Modifier => "modifier",
            ParticipationRole::Reviewer => "reviewer",
            ParticipationRole::Supervisor => "supervisor",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "author" => ParticipationRole::Author,
            "modifier" => ParticipationRole::Modifier,
            "reviewer" => ParticipationRole::Reviewer,
            _ => ParticipationRole::Supervisor,
        }
    }

    pub fn is_write_participant(self) -> bool {
        matches!(self, ParticipationRole::Author | ParticipationRole::Modifier)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BudgetReservationState {
    Reserved,
    Consumed,
    Released,
}

impl BudgetReservationState {
    pub fn as_str(self) -> &'static str {
        match self {
            BudgetReservationState::Reserved => "reserved",
            BudgetReservationState::Consumed => "consumed",
            BudgetReservationState::Released => "released",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "consumed" => BudgetReservationState::Consumed,
            "released" => BudgetReservationState::Released,
            _ => BudgetReservationState::Reserved,
        }
    }
}

/// Durable singleton orchestration control state (`orchestration_control` table).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrchestrationControlRecord {
    pub control_state: OrchestrationControlState,
    pub manual_pause_active: bool,
    pub execution_mode: ExecutionMode,
    pub active_task_id: String,
    pub active_execution_owner_slot: Option<SlotId>,
    pub active_execution_op_id: Option<String>,
    pub flexible_context_state: FlexibleSlotContextState,
    pub flexible_last_task_id: String,
    pub last_feedback: String,
    pub updated_at: String,
}

impl Default for OrchestrationControlRecord {
    fn default() -> Self {
        Self {
            control_state: OrchestrationControlState::Idle,
            manual_pause_active: false,
            execution_mode: ExecutionMode::ManualTaskExecution,
            active_task_id: String::new(),
            active_execution_owner_slot: None,
            active_execution_op_id: None,
            flexible_context_state: FlexibleSlotContextState::Clean,
            flexible_last_task_id: String::new(),
            last_feedback: "Orchestration idle — ready for bounded task execution.".into(),
            updated_at: Utc::now().to_rfc3339(),
        }
    }
}

/// Logical Orchestrated Task entity (`IV.1–2`, `5.1.1`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OrchestratedTask {
    pub task_id: String,
    pub title: String,
    pub objective: String,
    pub project_id: String,
    pub workspace_path: String,
    pub target_paths: Vec<String>,
    pub depends_on: Vec<String>,
    pub supervisor_slot: SlotId,
    pub executor_slot: SlotId,
    pub verifier_slot: SlotId,
    pub state: TaskState,
    pub technical_accepted: bool,
    pub user_accepted: bool,
    pub consecutive_revision_failures: u32,
    pub reassessment_required: bool,
    pub reassessment_completed: bool,
    pub blocker_reason: String,
    pub verified_digest_json: String,
    pub created_at: String,
    pub updated_at: String,
}

/// Task Assignment entity binding `(task_id, role, slot_id, native_session_id, scope_paths, authority_tier)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskAssignment {
    pub assignment_id: String,
    pub task_id: String,
    pub role: AgentRole,
    pub slot_id: SlotId,
    pub native_session_id: String,
    pub session_generation: i64,
    pub scope_paths: Vec<String>,
    pub authority_tier: AuthorityTier,
    pub active: bool,
    pub created_at: String,
    pub updated_at: String,
}

/// Immutable participation history record for Conflict-Aware Separation of Duties (`II.10`, `DEC-024`, `CSR-R59`).
/// Retained across Flexible context clears so a cleared Flexible slot still cannot verify its own prior edits!
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParticipationRecord {
    pub record_id: String,
    pub task_id: String,
    pub slot_id: SlotId,
    pub native_session_id: String,
    pub session_generation: i64,
    pub participation_role: ParticipationRole,
    pub operation_id: String,
    pub recorded_at: String,
}

/// Concrete Runtime Operation entity (`X.6 §§4 & 7.3`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RuntimeOperation {
    pub operation_id: String,
    pub task_id: String,
    pub assignment_id: String,
    pub kind: OperationKind,
    pub slot_id: SlotId,
    pub role: AgentRole,
    pub state: OperationState,
    pub waiting_reason: Option<WaitingReason>,
    pub depends_on_ops: Vec<String>,
    pub sequence_order: i32,
    pub transport_retries_used: i32,
    pub transport_retry_limit: i32,
    pub quota_reset_at: String,
    pub blocker_reason: String,
    pub evidence_summary: String,
    pub pre_snapshot_json: String,
    pub post_snapshot_json: String,
    pub stop_confirmed: bool,
    pub complexity_level: String,
    pub target_model: String,
    pub target_effort: String,
    pub routing_rationale: String,
    pub assembly_mode: String,
    pub dispatched_prompt: String,
    pub candidate_fingerprint_json: String,
    pub step_objective: String,
    pub created_at: String,
    pub updated_at: String,
}

impl RuntimeOperation {
    /// Extracts preserved step mode (`"diagnostic"` / `"package"`) encoded in `assembly_mode`
    /// so dispatch updates (`"full"` / `"delta"`) never erase the step's completion semantics.
    pub fn effective_step_mode(&self) -> Option<&str> {
        for part in self.assembly_mode.split(';') {
            let trimmed = part.trim();
            if let Some(mode) = trimmed.strip_prefix("step_mode:") {
                let m = mode.trim();
                if !m.is_empty() {
                    return Some(m);
                }
            }
        }
        None
    }

    pub fn has_step_mode(&self, expected: &str) -> bool {
        self.effective_step_mode() == Some(expected)
    }

    /// Returns the base prompt-assembly mode (`"full"`, `"delta"`, or `""`) without any `;step_mode:` tag.
    pub fn base_assembly_mode(&self) -> &str {
        for part in self.assembly_mode.split(';') {
            let trimmed = part.trim();
            if !trimmed.is_empty() && !trimmed.starts_with("step_mode:") {
                return trimmed;
            }
        }
        ""
    }
}

/// Concrete Execution Attempt entity (`X.6 §4.1`, `5.1.3`).
/// Retrying a failed transport on the same logical operation keeps `operation_id` and creates a new `ExecutionAttempt`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionAttempt {
    pub attempt_id: String,
    pub operation_id: String,
    pub attempt_index: i32,
    pub slot_id: SlotId,
    pub native_session_id: String,
    pub session_generation: i64,
    pub native_turn_id: String,
    pub state: OperationState,
    pub prompt_digest: String,
    pub outcome_summary: String,
    pub error_detail: String,
    pub stop_confirmed: bool,
    pub started_at: String,
    pub ended_at: String,
}

/// Durable budget reservation (`reserve -> consume -> release (only if confirmed never executed)`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BudgetReservation {
    pub reservation_id: String,
    pub budget_key: String,
    pub operation_id: String,
    pub attempt_id: String,
    pub state: BudgetReservationState,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandoverGateResult {
    pub gate_id: &'static str,
    pub title: &'static str,
    pub passed: bool,
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HandoverEvaluation {
    pub operation_id: String,
    pub all_passed: bool,
    pub gates: Vec<HandoverGateResult>,
    pub first_blocker: Option<String>,
}

/// Snapshot projected to `RuntimeSnapshot` and Slint UI.
#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct OrchestrationSnapshot {
    pub control: OrchestrationControlRecord,
    pub tasks: Vec<OrchestratedTask>,
    #[allow(dead_code)]
    pub assignments: Vec<TaskAssignment>,
    pub participations: Vec<ParticipationRecord>,
    pub operations: Vec<RuntimeOperation>,
    pub attempts: Vec<ExecutionAttempt>,
    #[allow(dead_code)]
    pub budget_reservations: Vec<BudgetReservation>,
    pub last_handover_eval: Option<HandoverEvaluation>,
}

/// Deterministic Rust Runtime Orchestration Engine (`X.6`, `IV.1–12`, `VIII.1–8`, `X.13`).
#[derive(Debug, Clone)]
pub struct OrchestrationEngine {
    pub control: OrchestrationControlRecord,
    pub tasks: Vec<OrchestratedTask>,
    pub assignments: Vec<TaskAssignment>,
    pub participations: Vec<ParticipationRecord>,
    pub operations: Vec<RuntimeOperation>,
    pub attempts: Vec<ExecutionAttempt>,
    pub budget_reservations: Vec<BudgetReservation>,
    pub last_handover_eval: Option<HandoverEvaluation>,
}

/// Shared cycle-safe transitive dependency check usable on both `OrchestrationEngine` and
/// read-only `OrchestrationSnapshot`.
pub fn task_unsatisfied_ancestor_in_slice(
    tasks: &[OrchestratedTask],
    task_id: &str,
) -> Option<(String, Option<TaskState>)> {
    let mut visited = std::collections::HashSet::new();
    let mut stack: Vec<String> = tasks
        .iter()
        .find(|t| t.task_id == task_id)
        .map(|t| t.depends_on.clone())
        .unwrap_or_default();
    while let Some(dep_id) = stack.pop() {
        if dep_id == task_id || !visited.insert(dep_id.clone()) {
            continue;
        }
        match tasks.iter().find(|t| t.task_id == dep_id) {
            None => return Some((dep_id, None)),
            Some(dt) if !matches!(dt.state, TaskState::Accepted | TaskState::Completed) => {
                return Some((dep_id, Some(dt.state)));
            }
            Some(dt) => {
                for next in &dt.depends_on {
                    if !visited.contains(next) {
                        stack.push(next.clone());
                    }
                }
            }
        }
    }
    None
}

impl OrchestrationEngine {
    pub fn new(
        control: OrchestrationControlRecord,
        tasks: Vec<OrchestratedTask>,
        assignments: Vec<TaskAssignment>,
        participations: Vec<ParticipationRecord>,
        operations: Vec<RuntimeOperation>,
        attempts: Vec<ExecutionAttempt>,
        budget_reservations: Vec<BudgetReservation>,
    ) -> Self {
        Self {
            control,
            tasks,
            assignments,
            participations,
            operations,
            attempts,
            budget_reservations,
            last_handover_eval: None,
        }
    }

    pub fn snapshot(&self) -> OrchestrationSnapshot {
        OrchestrationSnapshot {
            control: self.control.clone(),
            tasks: self.tasks.clone(),
            assignments: self.assignments.clone(),
            participations: self.participations.clone(),
            operations: self.operations.clone(),
            attempts: self.attempts.clone(),
            budget_reservations: self.budget_reservations.clone(),
            last_handover_eval: self.last_handover_eval.clone(),
        }
    }

    #[allow(dead_code)]
    pub fn active_task(&self) -> Option<&OrchestratedTask> {
        if !self.control.active_task_id.is_empty() {
            if let Some(t) = self
                .tasks
                .iter()
                .find(|t| t.task_id == self.control.active_task_id)
            {
                return Some(t);
            }
        }
        self.tasks.first()
    }

    pub fn task(&self, task_id: &str) -> Option<&OrchestratedTask> {
        self.tasks.iter().find(|t| t.task_id == task_id)
    }

    pub fn task_mut(&mut self, task_id: &str) -> Option<&mut OrchestratedTask> {
        self.tasks.iter_mut().find(|t| t.task_id == task_id)
    }

    pub fn operation(&self, op_id: &str) -> Option<&RuntimeOperation> {
        self.operations.iter().find(|o| o.operation_id == op_id)
    }

    pub fn operation_mut(&mut self, op_id: &str) -> Option<&mut RuntimeOperation> {
        self.operations.iter_mut().find(|o| o.operation_id == op_id)
    }

    #[allow(dead_code)]
    pub fn operations_for_task(&self, task_id: &str) -> Vec<&RuntimeOperation> {
        let mut ops: Vec<&RuntimeOperation> = self
            .operations
            .iter()
            .filter(|o| o.task_id == task_id)
            .collect();
        ops.sort_by_key(|o| o.sequence_order);
        ops
    }

    pub fn attempts_for_operation(&self, op_id: &str) -> Vec<&ExecutionAttempt> {
        let mut atts: Vec<&ExecutionAttempt> = self
            .attempts
            .iter()
            .filter(|a| a.operation_id == op_id)
            .collect();
        atts.sort_by_key(|a| a.attempt_index);
        atts
    }

    /// Cycle-safe transitive dependency check: returns the first missing or unsatisfied
    /// direct OR transitive `depends_on` ancestor of `task_id`.
    pub fn task_unsatisfied_ancestor(&self, task_id: &str) -> Option<(String, Option<TaskState>)> {
        task_unsatisfied_ancestor_in_slice(&self.tasks, task_id)
    }

    /// Returns true if `task_id` depends directly or transitively on `target_ancestor_id`.
    pub fn task_depends_transitively_on(&self, task_id: &str, target_ancestor_id: &str) -> bool {
        if task_id == target_ancestor_id {
            return false;
        }
        let mut visited = std::collections::HashSet::new();
        let mut stack: Vec<String> = self
            .task(task_id)
            .map(|t| t.depends_on.clone())
            .unwrap_or_default();
        while let Some(dep_id) = stack.pop() {
            if dep_id == target_ancestor_id {
                return true;
            }
            if !visited.insert(dep_id.clone()) {
                continue;
            }
            if let Some(dt) = self.task(&dep_id) {
                for next in &dt.depends_on {
                    if !visited.contains(next) {
                        stack.push(next.clone());
                    }
                }
            }
        }
        false
    }

    /// Selects an eligible independent sibling task in the same project/workflow when
    /// `current_blocked_tid` is parked `Blocked`.
    /// Strictly skips:
    /// - `current_blocked_tid` itself
    /// - any direct or transitive dependent of any `Blocked` / `Failed` task
    /// - any task whose direct or transitive `depends_on` ancestors are not all `Accepted | Completed`
    /// - any task without a queue-dispatchable operation
    pub fn select_independent_group_task_when_blocked(
        &self,
        current_blocked_tid: &str,
    ) -> Option<String> {
        let cur = self.task(current_blocked_tid)?;
        let proj_id = cur.project_id.as_str();
        let proj_refs: Vec<&OrchestratedTask> = self
            .tasks
            .iter()
            .filter(|t| {
                t.project_id == proj_id && !t.blocker_reason.starts_with("[SUPERSEDED_REPLAN]")
            })
            .collect();
        let group = crate::mobile_sync::dto::collect_viewed_plan_tasks(&proj_refs, cur, false);
        let group_ids: std::collections::HashSet<&str> =
            group.iter().map(|t| t.task_id.as_str()).collect();
        let blocked_ids: Vec<&str> = proj_refs
            .iter()
            .filter(|t| {
                group_ids.contains(t.task_id.as_str())
                    && matches!(t.state, TaskState::Blocked | TaskState::Failed | TaskState::SuspendedQuota)
            })
            .map(|t| t.task_id.as_str())
            .collect();

        // Only allow skipping ahead along an explicit DAG (`depends_on` present) unless running
        // in `BoundedAutonomousExecution`; keep legacy flat linear lists strictly sequential.
        let is_bounded_auto = self.control.execution_mode == ExecutionMode::BoundedAutonomousExecution;
        let has_explicit_dag = group.iter().any(|t| !t.depends_on.is_empty());
        if !has_explicit_dag && !is_bounded_auto {
            return None;
        }

        let pick_from = |pool: &[&OrchestratedTask]| -> Option<String> {
            for candidate in pool {
                if candidate.task_id == current_blocked_tid {
                    continue;
                }
                if !matches!(candidate.state, TaskState::Ready | TaskState::InProgress) {
                    continue;
                }
                if blocked_ids
                    .iter()
                    .any(|bid| self.task_depends_transitively_on(&candidate.task_id, bid))
                {
                    continue;
                }
                if self.task_unsatisfied_ancestor(&candidate.task_id).is_some() {
                    continue;
                }
                let has_dispatchable_op = self
                    .operations
                    .iter()
                    .any(|o| o.task_id == candidate.task_id && o.state.is_queue_dispatchable());
                if has_dispatchable_op {
                    return Some(candidate.task_id.clone());
                }
            }
            None
        };
        if let Some(tid) = pick_from(&group) {
            return Some(tid);
        }
        if is_bounded_auto {
            return pick_from(&proj_refs);
        }
        None
    }

    /// Returns true if `slot_id` currently holds an active orchestrated assignment or operation
    /// (`InProgress` / `Dispatching` / `Running` / `Waiting` / `Interrupting` / `Verifying` / `Recovering`),
    /// even between native turns (`KL-P4-04` active-assignment role-switch lock!).
    pub fn slot_has_active_assignment(&self, slot_id: SlotId) -> bool {
        if self.control.active_execution_owner_slot == Some(slot_id) {
            return true;
        }
        if self
            .operations
            .iter()
            .any(|o| o.slot_id == slot_id && o.state.locks_slot_role())
        {
            return true;
        }
        self.assignments.iter().any(|a| {
            a.slot_id == slot_id
                && a.active
                && self.tasks.iter().any(|t| {
                    t.task_id == a.task_id
                        && matches!(
                            t.state,
                            TaskState::InProgress
                                | TaskState::WaitingVerification
                                | TaskState::WaitingTechnicalAcceptance
                                | TaskState::SuspendedQuota
                        )
                })
        })
    }

    /// Creates a bounded orchestrated task and seeds its deterministic sequential operation chain:
    /// 1. `FrameTaskPrompt` (Codex `DA2`)
    /// 2. `ImplementChange` (executor slot)
    /// 3. `IndependentVerification` (independent verifier slot)
    /// 4. `TechnicalReview` (Codex `DA2`)
    /// Enforces initial separation-of-duties visibility (does not silently bypass verifier check!).
    #[allow(dead_code)]
    pub fn create_bounded_task(
        &mut self,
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
        self.create_task_internal(
            title,
            objective,
            project_id,
            workspace_path,
            target_paths,
            depends_on,
            executor_slot,
            verifier_slot,
            include_survey,
            false,
            "CX2",
            "RK2",
            "",
            "",
            "",
            "",
            "",
            "",
            &[],
        )
    }

    /// Creates a bounded orchestrated task directly from a Codex-authored Plan Card (`Batch B §3.3`):
    /// skips redundant `FrameTaskPrompt` so tokens are not wasted calling Codex a second time,
    /// starting directly at `[Optional SurveyOrResearch] -> ImplementChange -> IndependentVerification -> TechnicalReview`.
    #[allow(dead_code)]
    pub fn create_planned_task(
        &mut self,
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
        self.create_task_internal(
            title,
            objective,
            project_id,
            workspace_path,
            target_paths,
            depends_on,
            executor_slot,
            verifier_slot,
            include_survey,
            true,
            "CX2",
            "RK2",
            "",
            "",
            "",
            "",
            "",
            "",
            &[],
        )
    }

    /// Creates a bounded orchestrated task from a full `WorkflowPlanProposal` with adaptive
    /// `Model & Effort Resolver` metadata (`AAH-C04`, `II.6`, `II.7`, `II.11–12`).
    pub fn create_planned_task_with_routing(
        &mut self,
        proposal: &plan::WorkflowPlanProposal,
        project_id: String,
        workspace_path: String,
        depends_on: Vec<String>,
    ) -> Result<(OrchestratedTask, Vec<RuntimeOperation>), String> {
        self.create_task_internal(
            proposal.title.clone(),
            proposal.objective.clone(),
            project_id,
            workspace_path,
            proposal.target_paths.clone(),
            depends_on,
            proposal.executor_slot,
            proposal.verifier_slot,
            proposal.include_survey,
            true,
            &proposal.complexity,
            &proposal.risk_level,
            &proposal.survey_effort,
            &proposal.executor_effort,
            &proposal.verifier_effort,
            &proposal.executor_model_tier,
            &proposal.verifier_model_tier,
            &proposal.step_mode,
            &proposal.steps_summary,
        )
    }

    /// Creates a sequential `1..N` dependent `OrchestratedTask` chain from a validated
    /// `WorkflowPlanProposal` (`III.5`, `III.7`, `X.9`).
    /// - Single-task proposals (`proposal.tasks.is_empty()`) create 1 task cleanly.
    /// - Multi-task proposals (`2..=5` tasks in topological order) create each task with symbolic
    ///   `depends_on` (`"T01"`) translated to actual generated `TASK-XXXXXX` IDs, and set
    ///   `control.active_task_id` to the first root task (`T01`)!
    pub fn create_planned_task_chain(
        &mut self,
        proposal: &plan::WorkflowPlanProposal,
        project_id: String,
        workspace_path: String,
    ) -> Result<Vec<(OrchestratedTask, Vec<RuntimeOperation>)>, String> {
        if proposal.tasks.is_empty() {
            let single = self.create_planned_task_with_routing(
                proposal,
                project_id,
                workspace_path,
                vec![],
            )?;
            return Ok(vec![single]);
        }

        let mut sym_to_real: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        let mut created_chain = Vec::with_capacity(proposal.tasks.len());
        for (idx, sub) in proposal.tasks.iter().enumerate() {
            let mut real_deps = Vec::with_capacity(sub.depends_on.len());
            for sym_dep in &sub.depends_on {
                let Some(real_id) = sym_to_real.get(&sym_dep.to_ascii_lowercase()) else {
                    return Err(format!(
                        "Sub-task '{}' depends_on unresolved task '{}'.",
                        sub.symbolic_id, sym_dep
                    ));
                };
                real_deps.push(real_id.clone());
            }
            let prefixed_title = format!("[{}/{}] {}", idx + 1, proposal.tasks.len(), sub.title);
            let (task, ops) = self.create_task_internal(
                prefixed_title,
                sub.objective.clone(),
                project_id.clone(),
                workspace_path.clone(),
                sub.target_paths.clone(),
                real_deps,
                sub.executor_slot,
                sub.verifier_slot,
                sub.include_survey,
                true,
                &sub.complexity,
                &sub.risk_level,
                &sub.survey_effort,
                &sub.executor_effort,
                &sub.verifier_effort,
                &sub.executor_model_tier,
                &sub.verifier_model_tier,
                if sub.step_mode.trim().is_empty() {
                    &proposal.step_mode
                } else {
                    &sub.step_mode
                },
                &[],
            )?;
            sym_to_real.insert(sub.symbolic_id.to_ascii_lowercase(), task.task_id.clone());
            created_chain.push((task, ops));
        }

        // Focus `active_task_id` on the first root task (`T01`) so execution starts at the head of the DAG!
        if let Some((first_task, _)) = created_chain.first() {
            self.control.active_task_id = first_task.task_id.clone();
            self.control.updated_at = Utc::now().to_rfc3339();
        }
        Ok(created_chain)
    }

    /// Updates `target_paths` of a specific existing workflow task (only when idle / no op in-flight).
    pub fn modify_task_target_paths(
        &mut self,
        task_id: &str,
        add_paths: &[String],
        remove_paths: &[String],
    ) -> Result<OrchestratedTask, String> {
        let tid = task_id.trim();
        if tid.is_empty() {
            return Err("Task ID cannot be empty.".into());
        }
        if self.control.active_execution_op_id.is_some()
            || self.operations.iter().any(|o| o.state.is_in_flight())
        {
            return Err(format!(
                "Cannot modify target_paths for '{}' while an operation is currently running.",
                tid
            ));
        }
        let task_idx = self
            .tasks
            .iter()
            .position(|t| t.task_id == tid)
            .ok_or_else(|| format!("Task '{}' not found.", tid))?;
        let ws = self.tasks[task_idx].workspace_path.clone();

        let clean_add: Vec<String> = plan::sanitize_workspace_target_paths(add_paths);
        if !clean_add.is_empty() && !paths_within_workspace(&ws, &clean_add) {
            return Err(format!(
                "Added target paths {:?} failed canonical workspace containment under '{}'.",
                clean_add, ws
            ));
        }
        let norm_in_ws = |raw: &str| -> String {
            let trimmed = raw.trim();
            let p = std::path::Path::new(trimmed);
            let joined = if p.is_absolute() {
                p.to_path_buf()
            } else {
                std::path::Path::new(&ws).join(p)
            };
            crate::governance::normalize_workspace_path_canonical(&joined.to_string_lossy())
        };

        let remove_norms: Vec<String> = remove_paths.iter().map(|p| norm_in_ws(p)).collect();

        let task = &mut self.tasks[task_idx];
        task.target_paths.retain(|existing| {
            let norm = norm_in_ws(existing);
            !remove_norms.contains(&norm) && !remove_paths.iter().any(|r| r.trim() == existing.trim())
        });
        for p in clean_add {
            let norm_new = norm_in_ws(&p);
            let exists = task.target_paths.iter().any(|e| {
                e.trim() == p.trim() || (!norm_new.is_empty() && norm_in_ws(e) == norm_new)
            });
            if !exists {
                task.target_paths.push(p);
            }
        }
        if task.target_paths.is_empty() {
            return Err("Task must retain at least one target path.".into());
        }
        task.updated_at = Utc::now().to_rfc3339();
        Ok(task.clone())
    }

    #[allow(clippy::too_many_arguments)]
    fn create_task_internal(
        &mut self,
        title: String,
        objective: String,
        project_id: String,
        workspace_path: String,
        target_paths: Vec<String>,
        depends_on: Vec<String>,
        executor_slot: SlotId,
        verifier_slot: SlotId,
        include_survey: bool,
        skip_initial_frame: bool,
        raw_complexity: &str,
        raw_risk: &str,
        raw_survey_effort: &str,
        raw_exec_effort: &str,
        raw_ver_effort: &str,
        raw_exec_model: &str,
        raw_ver_model: &str,
        raw_step_mode: &str,
        steps_summary: &[String],
    ) -> Result<(OrchestratedTask, Vec<RuntimeOperation>), String> {
        if !executor_slot.is_workflow_slot() || !verifier_slot.is_workflow_slot() {
            return Err("Agent 6 does not participate in workflow slots and cannot be assigned as executor or verifier.".into());
        }
        let clean_title = title.trim().to_string();
        if clean_title.is_empty() {
            return Err("Task title cannot be empty.".into());
        }
        let clean_ws = workspace_path.trim().to_string();
        if clean_ws.is_empty() {
            return Err("Workspace path cannot be empty.".into());
        }
        let clean_paths: Vec<String> = plan::sanitize_workspace_target_paths(&target_paths);
        if clean_paths.is_empty() {
            return Err("At least one target workspace path is required.".into());
        }

        let now = Utc::now().to_rfc3339();
        let task_id = format!(
            "TASK-{}-{}",
            chrono::Local::now().format("%Y%m%d-%H%M"),
            &Uuid::new_v4().simple().to_string()[..4].to_uppercase()
        );
        let task = OrchestratedTask {
            task_id: task_id.clone(),
            title: clean_title,
            objective: if objective.trim().is_empty() {
                "Execute bounded implementation, independent verification, and Codex technical review.".into()
            } else {
                objective.trim().to_string()
            },
            project_id,
            workspace_path: clean_ws,
            target_paths: clean_paths,
            depends_on,
            supervisor_slot: SlotId::Codex,
            executor_slot,
            verifier_slot,
            state: TaskState::Ready,
            technical_accepted: false,
            user_accepted: false,
            consecutive_revision_failures: 0,
            reassessment_required: false,
            reassessment_completed: false,
            blocker_reason: String::new(),
            verified_digest_json: String::new(),
            created_at: now.clone(),
            updated_at: now.clone(),
        };

        let cx = plan::normalize_complexity(raw_complexity).to_string();
        let rk = plan::normalize_risk_level(raw_risk).to_string();
        let survey_effort = plan::resolve_target_effort_for_operation(
            executor_slot,
            OperationKind::SurveyOrResearch,
            &cx,
            &rk,
            raw_survey_effort,
        );
        let survey_model = plan::default_target_model_tier(
            executor_slot,
            OperationKind::SurveyOrResearch,
            &cx,
            "",
        );
        let exec_effort = plan::resolve_target_effort_for_operation(
            executor_slot,
            OperationKind::ImplementChange,
            &cx,
            &rk,
            raw_exec_effort,
        );
        let exec_model = plan::default_target_model_tier(
            executor_slot,
            OperationKind::ImplementChange,
            &cx,
            raw_exec_model,
        );
        let ver_effort = plan::resolve_target_effort_for_operation(
            verifier_slot,
            OperationKind::IndependentVerification,
            &cx,
            &rk,
            raw_ver_effort,
        );
        let ver_model = plan::default_target_model_tier(
            verifier_slot,
            OperationKind::IndependentVerification,
            &cx,
            raw_ver_model,
        );

        let mut ops = Vec::new();
        let mut seq = 1;
        let mut step_hint_idx = 0usize;
        let mut prev_op_id: Option<String> = None;
        let target_list_short = task.target_paths.join(", ");

        let next_step_hint = |idx: &mut usize, default_sentence: String| -> String {
            if let Some(s) = steps_summary.get(*idx).map(|s| s.trim()).filter(|s| !s.is_empty()) {
                *idx += 1;
                s.to_string()
            } else {
                *idx += 1;
                default_sentence
            }
        };

        // Op 1: Codex FrameTaskPrompt (skipped when plan was already authored directly by Codex!)
        if !skip_initial_frame {
            let op1_id = format!("OP-{}-01", &task_id[5..]);
            ops.push(RuntimeOperation {
                operation_id: op1_id.clone(),
                task_id: task_id.clone(),
                assignment_id: String::new(),
                kind: OperationKind::FrameTaskPrompt,
                slot_id: SlotId::Codex,
                role: AgentRole::ChiefSupervisor,
                state: OperationState::Queued,
                waiting_reason: None,
                depends_on_ops: vec![],
                sequence_order: seq,
                transport_retries_used: 0,
                transport_retry_limit: 3,
                quota_reset_at: String::new(),
                blocker_reason: String::new(),
                evidence_summary: String::new(),
                pre_snapshot_json: String::new(),
                post_snapshot_json: String::new(),
                stop_confirmed: true,
                complexity_level: cx.clone(),
                target_model: String::new(),
                target_effort: String::new(),
                routing_rationale: format!(
                    "Codex Chief Supervisor ({cx}/{rk}) — fixed native thread configuration (AAH-R10)."
                ),
                assembly_mode: String::new(),
                dispatched_prompt: String::new(),
                candidate_fingerprint_json: String::new(),
                step_objective: format!(
                    "Codex định khung mục tiêu và danh sách kiểm tra kỹ thuật trong phạm vi [{}].",
                    target_list_short
                ),
                created_at: now.clone(),
                updated_at: now.clone(),
            });
            prev_op_id = Some(op1_id);
            seq += 1;
        }

        let eff_step_mode =
            plan::resolve_effective_step_mode(raw_step_mode, &task.title, &task.objective);

        // Optional Op: SurveyOrResearch (read-only) — V4.0 §3 routes surveys to Helium (`Agent6`) when available.
        if include_survey && eff_step_mode != "diagnostic" {
            let op_s_id = format!("OP-{}-0{}", &task_id[5..], seq);
            let survey_slot = if !executor_slot.is_orchestrator_slot() {
                SlotId::Agent6
            } else {
                executor_slot
            };
            let step_obj = next_step_hint(
                &mut step_hint_idx,
                format!(
                    "{} khảo sát chỉ-đọc các tệp [{}] để xác định chính xác vị trí và ràng buộc trước khi sửa.",
                    survey_slot.display_name(),
                    target_list_short
                ),
            );
            let actual_survey_model = survey_slot
                .expected_fixed_model()
                .unwrap_or(survey_model.as_str())
                .to_string();
            ops.push(RuntimeOperation {
                operation_id: op_s_id.clone(),
                task_id: task_id.clone(),
                assignment_id: String::new(),
                kind: OperationKind::SurveyOrResearch,
                slot_id: survey_slot,
                role: AgentRole::Researcher,
                state: OperationState::Queued,
                waiting_reason: None,
                depends_on_ops: prev_op_id.into_iter().collect(),
                sequence_order: seq,
                transport_retries_used: 0,
                transport_retry_limit: 3,
                quota_reset_at: String::new(),
                blocker_reason: String::new(),
                evidence_summary: String::new(),
                pre_snapshot_json: String::new(),
                post_snapshot_json: String::new(),
                stop_confirmed: true,
                complexity_level: cx.clone(),
                target_model: actual_survey_model.clone(),
                target_effort: survey_effort.clone(),
                routing_rationale: format!(
                    "Minimum Sufficient Effort ({cx}/{rk}): read-only survey on {} -> model '{}', effort '{}' (II.7).",
                    survey_slot.display_name(),
                    if actual_survey_model.is_empty() { "native" } else { &actual_survey_model },
                    if survey_effort.is_empty() { "native" } else { &survey_effort }
                ),
                assembly_mode: String::new(),
                dispatched_prompt: String::new(),
                candidate_fingerprint_json: String::new(),
                step_objective: step_obj,
                created_at: now.clone(),
                updated_at: now.clone(),
            });
            prev_op_id = Some(op_s_id);
            seq += 1;
        }

        // Op: Primary execution step (`SurveyOrResearch` for read-only diagnostic mode,
        // `ImplementChange` with `step_mode:package` for installer/packaging mode, else `ImplementChange`)
        let op_impl_id = format!("OP-{}-0{}", &task_id[5..], seq);
        let (primary_kind, exec_role, primary_model, primary_effort, primary_assembly_mode, primary_rationale) =
            if eff_step_mode == "diagnostic" {
                (
                    OperationKind::SurveyOrResearch,
                    AgentRole::Researcher,
                    survey_model.clone(),
                    survey_effort.clone(),
                    "step_mode:diagnostic".to_string(),
                    format!(
                        "Read-only diagnostic step ({cx}/{rk}): {} ({}) completes via current-turn evidence report (zero source diff required).",
                        executor_slot.display_name(),
                        AgentRole::Researcher.label()
                    ),
                )
            } else {
                let role = if executor_slot == SlotId::Codex {
                    AgentRole::SeniorExecutor
                } else {
                    plan::resolve_executor_role(&cx, &rk, 0)
                };
                let mode_tag = if eff_step_mode == "package" {
                    "step_mode:package".to_string()
                } else {
                    String::new()
                };
                let rationale = format!(
                    "Minimum Sufficient Effort ({cx}/{rk}): {} on {} ({}) -> tier '{}', effort '{}' (AAH-C04).",
                    if eff_step_mode == "package" {
                        "packaging/artifact build"
                    } else {
                        "implementation"
                    },
                    executor_slot.display_name(),
                    role.label(),
                    if exec_model.is_empty() { "native" } else { &exec_model },
                    if exec_effort.is_empty() { "native" } else { &exec_effort }
                );
                (
                    OperationKind::ImplementChange,
                    role,
                    exec_model.clone(),
                    exec_effort.clone(),
                    mode_tag,
                    rationale,
                )
            };
        let impl_step_obj = next_step_hint(
            &mut step_hint_idx,
            format!(
                "{} thực hiện mục tiêu trên phạm vi tệp được cấp quyền [{}]: {}",
                executor_slot.display_name(),
                target_list_short,
                task.objective
            ),
        );
        ops.push(RuntimeOperation {
            operation_id: op_impl_id.clone(),
            task_id: task_id.clone(),
            assignment_id: String::new(),
            kind: primary_kind,
            slot_id: executor_slot,
            role: exec_role,
            state: OperationState::Queued,
            waiting_reason: None,
            depends_on_ops: prev_op_id.into_iter().collect(),
            sequence_order: seq,
            transport_retries_used: 0,
            transport_retry_limit: 3,
            quota_reset_at: String::new(),
            blocker_reason: String::new(),
            evidence_summary: String::new(),
            pre_snapshot_json: String::new(),
            post_snapshot_json: String::new(),
            stop_confirmed: true,
            complexity_level: cx.clone(),
            target_model: primary_model,
            target_effort: primary_effort,
            routing_rationale: primary_rationale,
            assembly_mode: primary_assembly_mode,
            dispatched_prompt: String::new(),
            candidate_fingerprint_json: String::new(),
            step_objective: impl_step_obj,
            created_at: now.clone(),
            updated_at: now.clone(),
        });
        prev_op_id = Some(op_impl_id);
        seq += 1;

        // Op: IndependentVerification (read-only independent slot)
        let op_ver_id = format!("OP-{}-0{}", &task_id[5..], seq);
        let ver_step_obj = next_step_hint(
            &mut step_hint_idx,
            format!(
                "{} kiểm chứng độc lập trên đĩa các tệp [{}] theo yêu cầu gốc (Blind-First, chỉ đọc, không sửa tệp).",
                verifier_slot.display_name(),
                target_list_short
            ),
        );
        ops.push(RuntimeOperation {
            operation_id: op_ver_id.clone(),
            task_id: task_id.clone(),
            assignment_id: String::new(),
            kind: OperationKind::IndependentVerification,
            slot_id: verifier_slot,
            role: AgentRole::IndependentReviewer,
            state: OperationState::Queued,
            waiting_reason: None,
            depends_on_ops: prev_op_id.into_iter().collect(),
            sequence_order: seq,
            transport_retries_used: 0,
            transport_retry_limit: 3,
            quota_reset_at: String::new(),
            blocker_reason: String::new(),
            evidence_summary: String::new(),
            pre_snapshot_json: String::new(),
            post_snapshot_json: String::new(),
            stop_confirmed: true,
            complexity_level: cx.clone(),
            target_model: ver_model.clone(),
            target_effort: ver_effort.clone(),
            routing_rationale: format!(
                "Separation of Duties ({cx}/{rk}): independent verification on {} -> tier '{}', effort '{}' (DEC-024).",
                verifier_slot.display_name(),
                if ver_model.is_empty() { "native" } else { &ver_model },
                if ver_effort.is_empty() { "native" } else { &ver_effort }
            ),
            assembly_mode: String::new(),
            dispatched_prompt: String::new(),
            candidate_fingerprint_json: String::new(),
            step_objective: ver_step_obj,
            created_at: now.clone(),
            updated_at: now.clone(),
        });
        prev_op_id = Some(op_ver_id);
        seq += 1;

        // Op: TechnicalReview (Codex DA2)
        let op_rev_id = format!("OP-{}-0{}", &task_id[5..], seq);
        let tr_step_obj = next_step_hint(
            &mut step_hint_idx,
            format!(
                "Codex đánh giá kỹ thuật cuối cùng đối với diff thực tế trên [{}] và kết luận kiểm chứng độc lập.",
                target_list_short
            ),
        );
        ops.push(RuntimeOperation {
            operation_id: op_rev_id,
            task_id: task_id.clone(),
            assignment_id: String::new(),
            kind: OperationKind::TechnicalReview,
            slot_id: SlotId::Codex,
            role: AgentRole::ChiefSupervisor,
            state: OperationState::Queued,
            waiting_reason: None,
            depends_on_ops: prev_op_id.into_iter().collect(),
            sequence_order: seq,
            transport_retries_used: 0,
            transport_retry_limit: 3,
            quota_reset_at: String::new(),
            blocker_reason: String::new(),
            evidence_summary: String::new(),
            pre_snapshot_json: String::new(),
            post_snapshot_json: String::new(),
            stop_confirmed: true,
            complexity_level: cx,
            target_model: String::new(),
            target_effort: String::new(),
            routing_rationale: "Codex DA2 Final Technical Review — fixed native thread configuration (AAH-R10).".into(),
            assembly_mode: String::new(),
            dispatched_prompt: String::new(),
            candidate_fingerprint_json: String::new(),
            step_objective: tr_step_obj,
            created_at: now.clone(),
            updated_at: now,
        });

        self.tasks.insert(0, task.clone());
        self.operations.extend(ops.clone());
        self.control.active_task_id = task_id;
        // DEF-P5-03: Creating a new Ready task resets terminal Cancelled control state back to Idle
        // (while preserving manual Paused and active CancelRequested awaiting stop confirmation).
        let has_unconfirmed_interrupt = self
            .operations
            .iter()
            .any(|o| o.state == OperationState::Interrupting && !o.stop_confirmed);
        if self.control.control_state == OrchestrationControlState::Cancelled
            && !self.control.manual_pause_active
            && !has_unconfirmed_interrupt
        {
            self.control.control_state = OrchestrationControlState::Idle;
            self.control.last_feedback = format!(
                "Created new bounded task {} (control reset from Cancelled -> Idle; ready).",
                self.control.active_task_id
            );
        }
        self.control.updated_at = Utc::now().to_rfc3339();
        Ok((task, ops))
    }

    /// Appends a standalone read-only survey/check operation (e.g., to test dependency-aware queue
    /// where a blocked head operation does NOT hide an eligible independent read-only operation).
    #[allow(dead_code)]
    pub fn enqueue_independent_readonly_operation(
        &mut self,
        task_id: &str,
        slot_id: SlotId,
        kind: OperationKind,
    ) -> Result<RuntimeOperation, String> {
        if kind.is_write_capable() {
            return Err("Only read-only operations may be enqueued as independent checks.".into());
        }
        if self.task(task_id).is_none() {
            return Err(format!("Task '{}' not found.", task_id));
        }
        let max_seq = self
            .operations
            .iter()
            .filter(|o| o.task_id == task_id)
            .map(|o| o.sequence_order)
            .max()
            .unwrap_or(0);
        let now = Utc::now().to_rfc3339();
        let target_effort = plan::minimum_sufficient_effort("CX2", kind).to_string();
        let target_model = plan::default_target_model_tier(slot_id, kind, "CX2", "");
        let op = RuntimeOperation {
            operation_id: format!("OP-IND-{}", &Uuid::new_v4().to_string()[..6].to_uppercase()),
            task_id: task_id.to_string(),
            assignment_id: String::new(),
            kind,
            slot_id,
            role: kind.default_role_for_slot(slot_id),
            state: OperationState::Queued,
            waiting_reason: None,
            depends_on_ops: vec![],
            sequence_order: max_seq + 1,
            transport_retries_used: 0,
            transport_retry_limit: 3,
            quota_reset_at: String::new(),
            blocker_reason: String::new(),
            evidence_summary: String::new(),
            pre_snapshot_json: String::new(),
            post_snapshot_json: String::new(),
            stop_confirmed: true,
            complexity_level: "CX2".into(),
            target_model,
            target_effort: if slot_id == SlotId::Codex {
                String::new()
            } else {
                target_effort
            },
            routing_rationale: "Independent read-only check (Minimum Sufficient Effort).".into(),
            assembly_mode: String::new(),
            dispatched_prompt: String::new(),
            candidate_fingerprint_json: String::new(),
            step_objective: format!(
                "{} thực hiện kiểm tra chỉ-đọc bổ sung cho tác vụ {}.",
                slot_id.display_name(),
                task_id
            ),
            created_at: now.clone(),
            updated_at: now,
        };
        self.operations.push(op.clone());
        Ok(op)
    }

    /// Enqueues a bounded `ReviseImplementation -> IndependentVerification -> TechnicalReview` cycle
    /// when `IndependentVerification` or `TechnicalReview` emits an explicit `VERDICT: REVISE` / `FAIL` / `REJECT`.
    /// Also cancels any still-queued downstream `TechnicalReview` that depended on the rejected verification
    /// so the pipeline cleanly runs the new revision -> verification -> review chain!
    pub fn enqueue_bounded_revision_cycle(
        &mut self,
        task_id: &str,
        trigger_op_id: &str,
    ) -> Result<Vec<RuntimeOperation>, String> {
        let (executor_slot, verifier_slot, consecutive_failures) = {
            let task = self
                .task(task_id)
                .ok_or_else(|| format!("Task '{}' not found.", task_id))?;
            (
                task.executor_slot,
                task.verifier_slot,
                task.consecutive_revision_failures,
            )
        };
        let now = Utc::now().to_rfc3339();
        let mut changed_ops = Vec::new();

        // Inspect previous write-capable operation + verification operation to apply cause-driven progressive escalation (`II.7`, `II.11`)
        let (base_cx, prev_exec_role, prev_exec_model, prev_exec_effort) = self
            .operations
            .iter()
            .filter(|o| o.task_id == task_id && o.kind.is_write_capable())
            .max_by_key(|o| o.sequence_order)
            .map(|o| {
                (
                    if o.complexity_level.trim().is_empty() {
                        "CX2".to_string()
                    } else {
                        o.complexity_level.clone()
                    },
                    o.role,
                    o.target_model.clone(),
                    if o.target_effort.trim().is_empty() {
                        plan::minimum_sufficient_effort("CX2", OperationKind::ImplementChange)
                            .to_string()
                    } else {
                        o.target_effort.clone()
                    },
                )
            })
            .unwrap_or_else(|| {
                (
                    "CX2".to_string(),
                    AgentRole::JuniorExecutor,
                    "standard".to_string(),
                    "medium".to_string(),
                )
            });
        let base_rk = if prev_exec_role == AgentRole::SeniorExecutor {
            "RK3"
        } else {
            "RK2"
        };
        let rev_exec_role = if executor_slot == SlotId::Codex {
            AgentRole::SeniorExecutor
        } else {
            plan::resolve_executor_role(&base_cx, base_rk, consecutive_failures as i32)
        };

        let (prev_ver_model, prev_ver_effort) = self
            .operations
            .iter()
            .filter(|o| o.task_id == task_id && o.kind == OperationKind::IndependentVerification)
            .max_by_key(|o| o.sequence_order)
            .map(|o| {
                (
                    if o.target_model.trim().is_empty() {
                        "strong".to_string()
                    } else {
                        o.target_model.clone()
                    },
                    if o.target_effort.trim().is_empty() {
                        plan::minimum_sufficient_effort(&base_cx, OperationKind::IndependentVerification)
                            .to_string()
                    } else {
                        o.target_effort.clone()
                    },
                )
            })
            .unwrap_or_else(|| ("strong".to_string(), "medium".to_string()));

        let canonical_slot_model = |slot: SlotId| -> String {
            match slot {
                SlotId::Codex => crate::orchestration::v4_department::SOL_MODEL_ID.to_string(),
                SlotId::Neon | SlotId::NeonOrchestrator => {
                    crate::orchestration::v4_department::NEON_MODEL_ID.to_string()
                }
                SlotId::Hydrogen => {
                    crate::orchestration::v4_department::HYDRAGON_MODEL_ID.to_string()
                }
                SlotId::Carbon | SlotId::CarbonOrchestrator => {
                    crate::orchestration::v4_department::CARBON_MODEL_ID.to_string()
                }
                SlotId::Agent6 => crate::orchestration::v4_department::HELIUM_MODEL_ID.to_string(),
                SlotId::Flexible => crate::orchestration::v4_department::NEON_MODEL_ID.to_string(),
            }
        };
        let normalize_model_id = |raw: &str, slot: SlotId| -> String {
            let t = raw.trim();
            if t.is_empty()
                || t.eq_ignore_ascii_case("standard")
                || t.eq_ignore_ascii_case("strong")
                || t.eq_ignore_ascii_case("fast")
            {
                canonical_slot_model(slot)
            } else {
                t.to_string()
            }
        };

        // Cause-driven retry escalation (`II.7`):
        // - 1st revision (`consecutive_failures <= 1`): preserve effort + supply concrete failure evidence.
        // - 2nd+ revision (`consecutive_failures >= 2`): escalate effort +1 bounded step (`low -> medium -> high`)!
        let (next_exec_effort, next_exec_model, rev_rationale) = if executor_slot == SlotId::Codex {
            (
                String::new(),
                canonical_slot_model(SlotId::Codex),
                "Codex revision — fixed native thread configuration (AAH-R10).".to_string(),
            )
        } else if consecutive_failures >= 2 {
            let escalated = plan::escalate_effort_step(&prev_exec_effort).to_string();
            let model = normalize_model_id(&prev_exec_model, executor_slot);
            (
                escalated.clone(),
                model,
                format!(
                    "Cause-driven escalation (failure #{consecutive_failures}): escalated reasoning effort '{}' -> '{}' (II.7 / II.11).",
                    prev_exec_effort, escalated
                ),
            )
        } else {
            (
                prev_exec_effort.clone(),
                normalize_model_id(&prev_exec_model, executor_slot),
                format!(
                    "Cause-driven revision #1: kept Minimum Sufficient Effort '{}' and attached failure evidence (II.7).",
                    prev_exec_effort
                ),
            )
        };
        let prev_ver_model = normalize_model_id(&prev_ver_model, verifier_slot);

        let next_ver_effort = if verifier_slot == SlotId::Codex {
            String::new()
        } else if consecutive_failures >= 2 {
            plan::escalate_effort_step(&prev_ver_effort).to_string()
        } else {
            prev_ver_effort
        };

        // Cancel any unstarted downstream operations (e.g., queued TechnicalReview after a failed IndependentVerification)
        if !trigger_op_id.trim().is_empty() {
            for existing in &mut self.operations {
                if existing.task_id == task_id
                    && existing.operation_id != trigger_op_id
                    && existing.state.is_queue_dispatchable()
                    && existing
                        .depends_on_ops
                        .iter()
                        .any(|d| d == trigger_op_id)
                {
                    existing.state = OperationState::Cancelled;
                    existing.waiting_reason = None;
                    existing.stop_confirmed = true;
                    existing.blocker_reason = format!(
                        "Superseded by revision cycle after {} requested changes.",
                        trigger_op_id
                    );
                    existing.updated_at = now.clone();
                    changed_ops.push(existing.clone());
                }
            }
        }

        let max_seq = self
            .operations
            .iter()
            .filter(|o| o.task_id == task_id)
            .map(|o| o.sequence_order)
            .max()
            .unwrap_or(0);

        let has_write_op = self
            .operations
            .iter()
            .any(|o| o.task_id == task_id && o.kind.is_write_capable());
        let is_diagnostic_only_task = !has_write_op
            && self
                .operations
                .iter()
                .any(|o| o.task_id == task_id && o.has_step_mode("diagnostic"));
        let rev_id = format!("OP-REV-{}", &Uuid::new_v4().to_string()[..6].to_uppercase());
        let rev_op = RuntimeOperation {
            operation_id: rev_id.clone(),
            task_id: task_id.to_string(),
            assignment_id: String::new(),
            kind: if is_diagnostic_only_task {
                OperationKind::SurveyOrResearch
            } else {
                OperationKind::ReviseImplementation
            },
            slot_id: executor_slot,
            role: if is_diagnostic_only_task {
                AgentRole::Researcher
            } else {
                rev_exec_role
            },
            state: OperationState::Queued,
            waiting_reason: None,
            depends_on_ops: if trigger_op_id.trim().is_empty() {
                Vec::new()
            } else {
                vec![trigger_op_id.to_string()]
            },
            sequence_order: max_seq + 1,
            transport_retries_used: 0,
            transport_retry_limit: 3,
            quota_reset_at: String::new(),
            blocker_reason: String::new(),
            evidence_summary: String::new(),
            pre_snapshot_json: String::new(),
            post_snapshot_json: String::new(),
            stop_confirmed: true,
            complexity_level: base_cx.clone(),
            target_model: next_exec_model,
            target_effort: next_exec_effort,
            routing_rationale: rev_rationale,
            assembly_mode: if is_diagnostic_only_task {
                "step_mode:diagnostic".into()
            } else {
                String::new()
            },
            dispatched_prompt: String::new(),
            candidate_fingerprint_json: String::new(),
            step_objective: format!(
                "{} khắc phục các điểm lỗi mà bước kiểm chứng/review vừa chỉ ra trong phạm vi tệp mục tiêu.",
                executor_slot.display_name()
            ),
            created_at: now.clone(),
            updated_at: now.clone(),
        };

        let ver_id = format!("OP-VER-{}", &Uuid::new_v4().to_string()[..6].to_uppercase());
        let ver_op = RuntimeOperation {
            operation_id: ver_id.clone(),
            task_id: task_id.to_string(),
            assignment_id: String::new(),
            kind: OperationKind::IndependentVerification,
            slot_id: verifier_slot,
            role: AgentRole::IndependentReviewer,
            state: OperationState::Queued,
            waiting_reason: None,
            depends_on_ops: vec![rev_id],
            sequence_order: max_seq + 2,
            transport_retries_used: 0,
            transport_retry_limit: 3,
            quota_reset_at: String::new(),
            blocker_reason: String::new(),
            evidence_summary: String::new(),
            pre_snapshot_json: String::new(),
            post_snapshot_json: String::new(),
            stop_confirmed: true,
            complexity_level: base_cx.clone(),
            target_model: prev_ver_model,
            target_effort: next_ver_effort.clone(),
            routing_rationale: format!(
                "Re-verification on {} with effort '{}' (Separation of Duties DEC-024).",
                verifier_slot.display_name(),
                if next_ver_effort.is_empty() { "native" } else { &next_ver_effort }
            ),
            assembly_mode: String::new(),
            dispatched_prompt: String::new(),
            candidate_fingerprint_json: String::new(),
            step_objective: format!(
                "{} tái kiểm chứng độc lập trên đĩa sau lượt sửa đổi (Blind-First, không sửa tệp).",
                verifier_slot.display_name()
            ),
            created_at: now.clone(),
            updated_at: now.clone(),
        };

        let tr_id = format!("OP-TRV-{}", &Uuid::new_v4().to_string()[..6].to_uppercase());
        let tr_op = RuntimeOperation {
            operation_id: tr_id,
            task_id: task_id.to_string(),
            assignment_id: String::new(),
            kind: OperationKind::TechnicalReview,
            slot_id: SlotId::Codex,
            role: AgentRole::ChiefSupervisor,
            state: OperationState::Queued,
            waiting_reason: None,
            depends_on_ops: vec![ver_id],
            sequence_order: max_seq + 3,
            transport_retries_used: 0,
            transport_retry_limit: 3,
            quota_reset_at: String::new(),
            blocker_reason: String::new(),
            evidence_summary: String::new(),
            pre_snapshot_json: String::new(),
            post_snapshot_json: String::new(),
            stop_confirmed: true,
            complexity_level: base_cx,
            target_model: String::new(),
            target_effort: String::new(),
            routing_rationale: "Codex DA2 Final Technical Review — fixed native thread configuration (AAH-R10).".into(),
            assembly_mode: String::new(),
            dispatched_prompt: String::new(),
            candidate_fingerprint_json: String::new(),
            step_objective: "Codex đánh giá kỹ thuật cuối cùng đối với bản sửa đổi và báo cáo tái kiểm chứng.".into(),
            created_at: now.clone(),
            updated_at: now,
        };

        self.operations.push(rev_op.clone());
        self.operations.push(ver_op.clone());
        self.operations.push(tr_op.clone());
        changed_ops.push(rev_op);
        changed_ops.push(ver_op);
        changed_ops.push(tr_op);
        Ok(changed_ops)
    }

    /// Appends a `ReviseImplementation` operation to a task when verification/review rejects an edit.
    #[allow(dead_code)]
    pub fn enqueue_revision_operation(
        &mut self,
        task_id: &str,
        slot_id: SlotId,
        depends_on_op: Option<String>,
    ) -> Result<RuntimeOperation, String> {
        if self.task(task_id).is_none() {
            return Err(format!("Task '{}' not found.", task_id));
        }
        let max_seq = self
            .operations
            .iter()
            .filter(|o| o.task_id == task_id)
            .map(|o| o.sequence_order)
            .max()
            .unwrap_or(0);
        let now = Utc::now().to_rfc3339();
        let op = RuntimeOperation {
            operation_id: format!("OP-REV-{}", &Uuid::new_v4().to_string()[..6].to_uppercase()),
            task_id: task_id.to_string(),
            assignment_id: String::new(),
            kind: OperationKind::ReviseImplementation,
            slot_id,
            role: OperationKind::ReviseImplementation.default_role_for_slot(slot_id),
            state: OperationState::Queued,
            waiting_reason: None,
            depends_on_ops: depends_on_op.into_iter().collect(),
            sequence_order: max_seq + 1,
            transport_retries_used: 0,
            transport_retry_limit: 3,
            quota_reset_at: String::new(),
            blocker_reason: String::new(),
            evidence_summary: String::new(),
            pre_snapshot_json: String::new(),
            post_snapshot_json: String::new(),
            stop_confirmed: true,
            complexity_level: "CX2".into(),
            target_model: match slot_id {
                SlotId::Codex => crate::orchestration::v4_department::SOL_MODEL_ID.to_string(),
                SlotId::Hydrogen => crate::orchestration::v4_department::HYDRAGON_MODEL_ID.to_string(),
                SlotId::Carbon | SlotId::CarbonOrchestrator => {
                    crate::orchestration::v4_department::CARBON_MODEL_ID.to_string()
                }
                SlotId::Agent6 => crate::orchestration::v4_department::HELIUM_MODEL_ID.to_string(),
                SlotId::Neon | SlotId::NeonOrchestrator | SlotId::Flexible => {
                    crate::orchestration::v4_department::NEON_MODEL_ID.to_string()
                }
            },
            target_effort: if slot_id == SlotId::Codex {
                String::new()
            } else {
                "medium".into()
            },
            routing_rationale: "Explicit revision operation queued.".into(),
            assembly_mode: String::new(),
            dispatched_prompt: String::new(),
            candidate_fingerprint_json: String::new(),
            step_objective: format!(
                "{} thực hiện chỉnh sửa bổ sung theo yêu cầu trên phạm vi tệp mục tiêu.",
                slot_id.display_name()
            ),
            created_at: now.clone(),
            updated_at: now,
        };
        self.operations.push(op.clone());
        Ok(op)
    }

    /// Records an immutable participation event (`Author` / `Modifier` / `Reviewer` / `Supervisor`).
    /// Retained even when `Flexible` (`Slot 5`) clears its context!
    pub fn record_participation(
        &mut self,
        task_id: &str,
        slot_id: SlotId,
        native_session_id: &str,
        session_generation: i64,
        participation_role: ParticipationRole,
        operation_id: &str,
    ) -> ParticipationRecord {
        let rec = ParticipationRecord {
            record_id: format!("part-{}", &Uuid::new_v4().to_string()[..8]),
            task_id: task_id.to_string(),
            slot_id,
            native_session_id: native_session_id.to_string(),
            session_generation,
            participation_role,
            operation_id: operation_id.to_string(),
            recorded_at: Utc::now().to_rfc3339(),
        };
        self.participations.insert(0, rec.clone());
        rec
    }

    /// Conflict-Aware Separation of Duties (`II.10`, `DEC-024`, `CSR-R59`):
    /// Deterministically blocks assigning any slot OR native session that participated as
    /// `Author` or `Modifier` on `task_id` (including `Codex` under CSG10 and `Flexible`
    /// even after context clear!) as `IndependentVerification` reviewer.
    pub fn check_reviewer_conflict(
        &self,
        task_id: &str,
        candidate_slot: SlotId,
        candidate_session_id: &str,
    ) -> Result<(), String> {
        for rec in &self.participations {
            if rec.task_id != task_id || !rec.participation_role.is_write_participant() {
                continue;
            }
            if rec.slot_id == candidate_slot {
                return Err(format!(
                    "Conflict of interest (DEC-024 / II.10 / CSR-R59): slot '{}' already participated as '{}' on '{}' (op '{}', gen {}). Context clear or role switch does NOT erase authorship conflict.",
                    candidate_slot.display_name(),
                    rec.participation_role.as_str(),
                    task_id,
                    rec.operation_id,
                    rec.session_generation
                ));
            }
            if !candidate_session_id.trim().is_empty()
                && !rec.native_session_id.trim().is_empty()
                && rec.native_session_id == candidate_session_id
            {
                return Err(format!(
                    "Conflict of interest (DEC-024 / II.10): native session '{}' already participated as '{}' on '{}' via slot '{}'.",
                    candidate_session_id,
                    rec.participation_role.as_str(),
                    task_id,
                    rec.slot_id.display_name()
                ));
            }
        }
        // Also prevent self-review if the task's configured executor_slot matches verifier_slot
        // and any implementation operation on this task belongs to that same slot.
        if let Some(task) = self.task(task_id) {
            if task.executor_slot == candidate_slot
                && self.operations.iter().any(|o| {
                    o.task_id == task_id
                        && o.kind.is_write_capable()
                        && o.slot_id == candidate_slot
                })
            {
                return Err(format!(
                    "Conflict of interest (DEC-024 / CSR-R59): slot '{}' is the assigned implementation author for '{}' and cannot perform IndependentVerification on its own work.",
                    candidate_slot.display_name(),
                    task_id
                ));
            }
        }
        Ok(())
    }

    /// Evaluates all 7 deterministic handover gates (`HG-01`..`HG-07`, `X.6 §10`) for `op_id`.
    #[allow(clippy::too_many_arguments)]
    pub fn evaluate_handover_gates(
        &self,
        op_id: &str,
        governance: &GovernanceEngine,
        slot_op_state: SlotOperationState,
        slot_connected: bool,
        slot_assigned_role: AgentRole,
        slot_session_id: &str,
        slot_session_generation: i64,
        budgets: &[PersistedBudgetRecord],
        require_live_connection: bool,
        any_slot_turn_active: Option<SlotId>,
    ) -> HandoverEvaluation {
        let Some(op) = self.operation(op_id) else {
            return HandoverEvaluation {
                operation_id: op_id.to_string(),
                all_passed: false,
                gates: vec![HandoverGateResult {
                    gate_id: "HG-01",
                    title: "Operation exists",
                    passed: false,
                    detail: format!("Operation '{}' not found.", op_id),
                }],
                first_blocker: Some(format!("Operation '{}' not found.", op_id)),
            };
        };
        let Some(task) = self.task(&op.task_id) else {
            return HandoverEvaluation {
                operation_id: op_id.to_string(),
                all_passed: false,
                gates: vec![HandoverGateResult {
                    gate_id: "HG-01",
                    title: "Parent task exists",
                    passed: false,
                    detail: format!("Task '{}' not found.", op.task_id),
                }],
                first_blocker: Some(format!("Task '{}' not found.", op.task_id)),
            };
        };

        let mut gates = Vec::with_capacity(7);

        // HG-01: Prior operations & direct + transitive task dependencies in safe terminal state
        let mut hg01_err: Option<String> = None;
        for dep_task_id in &task.depends_on {
            match self.task(dep_task_id) {
                None => {
                    hg01_err = Some(format!("Missing dependency task '{}'.", dep_task_id));
                    break;
                }
                Some(dt) if !matches!(dt.state, TaskState::Accepted | TaskState::Completed) => {
                    hg01_err = Some(format!(
                        "Dependency task '{}' is '{}' (must reach Technical Acceptance / Completed first).",
                        dep_task_id,
                        dt.state.label()
                    ));
                    break;
                }
                _ => {}
            }
        }
        if hg01_err.is_none() {
            if let Some((anc_id, anc_state)) = self.task_unsatisfied_ancestor(&task.task_id) {
                hg01_err = Some(match anc_state {
                    None => format!("Missing transitive dependency task '{}'.", anc_id),
                    Some(st) => format!(
                        "Transitive dependency task '{}' is '{}' (held until upstream blocker clears).",
                        anc_id,
                        st.label()
                    ),
                });
            }
        }
        if hg01_err.is_none() {
            for dep_op_id in &op.depends_on_ops {
                match self.operation(dep_op_id) {
                    None => {
                        hg01_err = Some(format!("Predecessor operation '{}' missing.", dep_op_id));
                        break;
                    }
                    Some(prev) if prev.state != OperationState::Completed => {
                        let reason_note = if prev.blocker_reason.trim().is_empty() {
                            String::new()
                        } else {
                            format!(" — {}", prev.blocker_reason.trim())
                        };
                        hg01_err = Some(format!(
                            "Predecessor '{}' is '{}'{} (must be Completed before handover).",
                            dep_op_id,
                            prev.state.label(),
                            reason_note
                        ));
                        break;
                    }
                    _ => {}
                }
            }
        }
        gates.push(HandoverGateResult {
            gate_id: "HG-01",
            title: "Prior Operation Safe State",
            passed: hg01_err.is_none(),
            detail: hg01_err
                .unwrap_or_else(|| "All task & operation predecessors completed safely.".into()),
        });

        // HG-02: No uncontrolled source-writing activity or unresolved safety hold remains
        let mut hg02_err: Option<String> = None;
        let norm_ws = crate::governance::normalize_workspace_path_canonical(&task.workspace_path);
        for own in &governance.snapshot().ownerships {
            if crate::governance::normalize_workspace_path_canonical(&own.workspace_path) != norm_ws
            {
                continue;
            }
            if own.state == OwnershipState::Suspended {
                hg02_err = Some(format!(
                    "Workspace '{}' has Suspended safety hold '{}' (reconcile first).",
                    task.workspace_path, own.ownership_id
                ));
                break;
            }
            if own.mode == OwnershipMode::ExclusiveWriter
                && own.state == OwnershipState::UncertainReconciliationRequired
            {
                hg02_err = Some(format!(
                    "Workspace '{}' has Uncertain writer hold '{}' by '{}' (reconcile first).",
                    task.workspace_path, own.ownership_id, own.holder_slot
                ));
                break;
            }
            if own.mode == OwnershipMode::ExclusiveWriter
                && own.state == OwnershipState::Active
                && (op.kind.is_write_capable() || own.holder_slot != op.slot_id.id_str())
            {
                hg02_err = Some(format!(
                    "Uncontrolled or active ExclusiveWriter '{}' held by '{}' on '{}'.",
                    own.ownership_id, own.holder_slot, task.workspace_path
                ));
                break;
            }
        }
        if hg02_err.is_none() {
            if let Some(unconfirmed) = self.operations.iter().find(|o| {
                o.operation_id != op.operation_id
                    && o.kind.is_write_capable()
                    && (o.state == OperationState::Unknown || !o.stop_confirmed)
            }) {
                hg02_err = Some(format!(
                    "Prior write operation '{}' has unconfirmed stop or Unknown state.",
                    unconfirmed.operation_id
                ));
            }
        }
        gates.push(HandoverGateResult {
            gate_id: "HG-02",
            title: "No Uncontrolled Writer / Hold",
            passed: hg02_err.is_none(),
            detail: hg02_err
                .unwrap_or_else(|| "Workspace free of conflicting/uncertain writer holds.".into()),
        });

        // HG-03: V4.0 Canonical-Worktree Single-Writer & Parallel Read-Only/Disjoint Worktree Support
        let op_is_read_only = !op.kind.is_write_capable();
        let op_ws_norm = crate::orchestration::v4_department::normalize_canonical_key(&task.workspace_path);
        let hg03_err = if let Some(owner) = self.control.active_execution_owner_slot {
            let active_id = self
                .control
                .active_execution_op_id
                .as_deref()
                .unwrap_or("unknown");
            let active_op = self.operations.iter().find(|o| o.operation_id == active_id);
            let same_ws_writer_conflict = active_op.map_or(true, |ao| {
                let active_ws = self
                    .task(&ao.task_id)
                    .map(|t| crate::orchestration::v4_department::normalize_canonical_key(&t.workspace_path))
                    .unwrap_or_default();
                let same_ws = active_ws.is_empty() || op_ws_norm.is_empty() || active_ws == op_ws_norm;
                let either_writes = ao.kind.is_write_capable() || !op_is_read_only;
                same_ws && either_writes
            });
            if same_ws_writer_conflict {
                Some(format!(
                    "Single-Writer lock: '{}' đang giữ quyền trên cùng workspace ('{}').",
                    owner.display_name(),
                    active_id
                ))
            } else {
                None
            }
        } else if let Some(inflight) = self.operations.iter().find(|o| {
            if o.operation_id == op.operation_id || !o.state.is_in_flight() {
                return false;
            }
            let inf_ws = self
                .task(&o.task_id)
                .map(|t| crate::orchestration::v4_department::normalize_canonical_key(&t.workspace_path))
                .unwrap_or_default();
            let same_ws = inf_ws.is_empty() || op_ws_norm.is_empty() || inf_ws == op_ws_norm;
            same_ws && (o.kind.is_write_capable() || !op_is_read_only)
        }) {
            Some(format!(
                "Operation '{}' on '{}' is still '{}'.",
                inflight.operation_id,
                inflight.slot_id.display_name(),
                inflight.state.label()
            ))
        } else if let Some(busy_slot) = any_slot_turn_active {
            // Allow read-only Helium/Sol surveys on non-conflicting slots, while keeping write turns exclusive
            if !op_is_read_only || busy_slot == op.slot_id {
                Some(format!(
                    "Single-Writer guard: Slot '{}' currently has an active turn in progress.",
                    busy_slot.display_name()
                ))
            } else {
                None
            }
        } else {
            None
        };
        gates.push(HandoverGateResult {
            gate_id: "HG-03",
            title: "Execution Ownership Released",
            passed: hg03_err.is_none(),
            detail: hg03_err
                .unwrap_or_else(|| "ActiveExecutionOwner clear (sequential invariant satisfied).".into()),
        });

        // HG-04: Prior results, structured evidence summary & write snapshot persisted
        let mut hg04_err: Option<String> = None;
        for dep_op_id in &op.depends_on_ops {
            if let Some(prev) = self.operation(dep_op_id) {
                if prev.evidence_summary.trim().is_empty() {
                    hg04_err = Some(format!(
                        "Predecessor '{}' has no persisted evidence summary.",
                        dep_op_id
                    ));
                    break;
                }
                if prev.kind.is_write_capable() && prev.post_snapshot_json.trim().is_empty() {
                    hg04_err = Some(format!(
                        "Predecessor write '{}' is missing post-operation workspace snapshot.",
                        dep_op_id
                    ));
                    break;
                }
            }
        }
        gates.push(HandoverGateResult {
            gate_id: "HG-04",
            title: "Prior Evidence & Snapshot Persisted",
            passed: hg04_err.is_none(),
            detail: hg04_err
                .unwrap_or_else(|| "Predecessor evidence summaries & workspace snapshots persisted.".into()),
        });

        // HG-05: Next agent eligibility + Separation of Duties + Flexible clear gate + Reassessment & Budget gates
        // V4.0 §3: Helium (`SlotId::Agent6`) IS eligible for read-only `SurveyOrResearch`, NEVER write/verify!
        let mut hg05_err: Option<String> = None;
        if !op.slot_id.is_workflow_slot()
            && !(op.slot_id == SlotId::Agent6 && op.kind == OperationKind::SurveyOrResearch)
        {
            hg05_err = Some("Helium (Agent 6) chỉ được phép khảo sát chỉ-đọc (SurveyOrResearch), không được ghi mã hoặc nghiệm thu độc lập.".into());
        } else if slot_op_state == SlotOperationState::Unknown {
            hg05_err = Some(format!(
                "Target slot '{}' is in UnknownOperation state; reconcile before dispatch.",
                op.slot_id.display_name()
            ));
        } else if slot_op_state.blocks_mutation() {
            hg05_err = Some(format!(
                "Target slot '{}' is busy ({}).",
                op.slot_id.display_name(),
                slot_op_state.as_label()
            ));
        } else if require_live_connection && !slot_connected {
            hg05_err = Some(format!(
                "Target slot '{}' is not connected; connect its persistent session in Agents first.",
                op.slot_id.display_name()
            ));
        } else if op.slot_id == SlotId::Flexible
            && self.control.flexible_context_state
                == FlexibleSlotContextState::PendingClearAfterCompletion
            && self.control.flexible_last_task_id != op.task_id
        {
            hg05_err = Some(format!(
                "Flexible (Slot 5) completed prior task '{}' and MUST clear working context before dispatch to new task '{}' (X.5 / II.8 / C05).",
                self.control.flexible_last_task_id, op.task_id
            ));
        } else if op.kind == OperationKind::IndependentVerification {
            if let Err(conflict) =
                self.check_reviewer_conflict(&op.task_id, op.slot_id, slot_session_id)
            {
                hg05_err = Some(conflict);
            }
        } else if op.kind == OperationKind::TechnicalReview {
            // If the reviewing coordinator slot (Codex or Carbon) acted as Author/Modifier,
            // independent verification by a different slot must complete BEFORE TechnicalReview!
            let reviewer_was_author = self.participations.iter().any(|p| {
                p.task_id == op.task_id
                    && p.slot_id == op.slot_id
                    && p.participation_role.is_write_participant()
            });
            if reviewer_was_author {
                let has_other_verification = self.operations.iter().any(|o| {
                    o.task_id == op.task_id
                        && o.kind == OperationKind::IndependentVerification
                        && o.slot_id != op.slot_id
                        && o.state == OperationState::Completed
                });
                if !has_other_verification {
                    hg05_err = Some(format!(
                        "{} authored changes; independent verification by another slot must complete before TechnicalReview (CSR-R59).",
                        op.slot_id.display_name()
                    ));
                }
            }
        }

        // Mandatory reassessment gate after 2 consecutive failed revisions (`IV.8`, `5.4.2`)
        if hg05_err.is_none()
            && op.kind == OperationKind::ReviseImplementation
            && task.reassessment_required
            && !task.reassessment_completed
        {
            hg05_err = Some(format!(
                "Mandatory Reassessment Gate: '{}' has {} consecutive failed revisions; blind revision #3 is blocked until explicit reassessment (Reassessment budget 2).",
                task.task_id, task.consecutive_revision_failures
            ));
        }

        // Per-logical-operation transport retry check (`3` per logical operation)
        if hg05_err.is_none() && op.transport_retries_used > op.transport_retry_limit {
            hg05_err = Some(format!(
                "Per-operation transport retry limit exhausted ({}/{}) for '{}'.",
                op.transport_retries_used, op.transport_retry_limit, op.operation_id
            ));
        }

        // Shared Implementation Revision budget check (`5`)
        if hg05_err.is_none() && op.kind == OperationKind::ReviseImplementation {
            if let Some(err) = self.check_budget_available("implementation_revision", budgets) {
                hg05_err = Some(err);
            }
        }

        gates.push(HandoverGateResult {
            gate_id: "HG-05",
            title: "Next Agent Eligible & Conflict-Free",
            passed: hg05_err.is_none(),
            detail: hg05_err.unwrap_or_else(|| {
                format!(
                    "{} eligible (no SoD conflict, Flexible clear & budgets satisfied).",
                    op.slot_id.display_name()
                )
            }),
        });

        // HG-06: Execution scope, control state & execution mode defined
        let mut hg06_err: Option<String> = None;
        if self.control.manual_pause_active || self.control.control_state.blocks_new_dispatch() {
            hg06_err = Some(format!(
                "Orchestration control is '{}' (new dispatch blocked; manual pause requires explicit Resume).",
                self.control.control_state.label()
            ));
        } else if Self::has_pending_scope_expansion_approval(governance, &task.task_id) {
            hg06_err = Some(format!(
                "Task '{}' đang chờ người dùng (DA3) duyệt yêu cầu mở rộng phạm vi (modify_task_target_scope).",
                task.task_id
            ));
        } else if Self::has_approved_unconsumed_scope_expansion(governance, &task.task_id) {
            hg06_err = Some(format!(
                "Phạm vi mở rộng của '{}' đã được lưu — đang chờ người dùng chủ động bấm 'Chạy bước sửa'.",
                task.task_id
            ));
        } else if op.kind.is_write_capable() && !self.control.execution_mode.allows_write_dispatch() {
            hg06_err = Some(format!(
                "Execution mode '{}' blocks write-capable operation '{}' (APM01).",
                self.control.execution_mode.label(),
                op.kind.label()
            ));
        } else if !paths_within_workspace(&task.workspace_path, &task.target_paths) {
            hg06_err = Some(format!(
                "Target scope {:?} failed canonical workspace containment under '{}' (KL-P4-05).",
                task.target_paths, task.workspace_path
            ));
        }
        gates.push(HandoverGateResult {
            gate_id: "HG-06",
            title: "Scope, Mode & Control Valid",
            passed: hg06_err.is_none(),
            detail: hg06_err.unwrap_or_else(|| {
                format!(
                    "Mode {} & canonical workspace scope valid ({} target path(s)).",
                    self.control.execution_mode.code(),
                    task.target_paths.len()
                )
            }),
        });

        // HG-07: Deterministic Governance & VCP compliance
        let gov_action = if op.kind.is_write_capable() {
            GovernanceAction::WriteWorkspaceSource {
                target_paths: task.target_paths.clone(),
            }
        } else {
            GovernanceAction::ReadWorkspace {
                target_paths: task.target_paths.clone(),
            }
        };
        // Fix 2 (`IX`, `X.5`, `X.6`): Evaluate operation-scoped governance role (`op.role`),
        // except for `SlotId::Codex` under `CSG10` where explicit operator slot-role assignment is honored.
        let eval_role = if op.kind.is_write_capable() {
            if op.slot_id == SlotId::Codex {
                slot_assigned_role
            } else if op.role.is_allowed_for_slot(op.slot_id) {
                op.role
            } else {
                slot_assigned_role
            }
        } else {
            op.role
        };
        let gov_req = crate::governance::EvaluationRequest {
            acting_slot: op.slot_id,
            assigned_role: eval_role,
            action: gov_action,
            project_id: task.project_id.clone(),
            workspace_path: task.workspace_path.clone(),
            task_id: task.task_id.clone(),
            session_id: slot_session_id.to_string(),
            session_generation: slot_session_generation,
            slot_operation_state: slot_op_state,
            is_slot_connected: slot_connected,
            vcp_evidence: None,
            has_independent_verification_evidence: false,
            has_active_orchestrated_assignment: false,
        };
        let gov_eval = governance.evaluate_readonly(&gov_req, &Utc::now().to_rfc3339());
        let hg07_err = if gov_eval.outcome == PermissionOutcome::Allowed {
            None
        } else {
            Some(format!(
                "Governance {} ({}): {}",
                gov_eval.outcome.label(),
                gov_eval.rule_refs.join(", "),
                gov_eval.explanation
            ))
        };
        gates.push(HandoverGateResult {
            gate_id: "HG-07",
            title: "Governance & VCP Compliance",
            passed: hg07_err.is_none(),
            detail: hg07_err.unwrap_or_else(|| {
                format!(
                    "Governance Allowed ({}).",
                    gov_eval.rule_refs.join(", ")
                )
            }),
        });

        let first_blocker = gates
            .iter()
            .find(|g| !g.passed)
            .map(|g| format!("{}: {}", g.gate_id, g.detail));
        let all_passed = first_blocker.is_none();

        HandoverEvaluation {
            operation_id: op_id.to_string(),
            all_passed,
            gates,
            first_blocker,
        }
    }

    /// Dependency-aware central logical queue selector (`X.6 §8.2`):
    /// Not pure blind FIFO — if an earlier operation is blocked on unmet dependencies or approval,
    /// an independent eligible operation (e.g. a read-only survey/check) can still be selected
    /// without violating any task or operation dependencies!
    pub fn select_next_eligible_operation(
        &self,
        governance: &GovernanceEngine,
        slot_states: &[(SlotId, SlotOperationState, bool, AgentRole, String, i64)],
        budgets: &[PersistedBudgetRecord],
        scope_task_id: Option<&str>,
        require_live_connection: bool,
    ) -> Result<String, HandoverEvaluation> {
        let mut candidates: Vec<&RuntimeOperation> = self
            .operations
            .iter()
            .filter(|op| {
                op.state.is_queue_dispatchable()
                    && match scope_task_id {
                        Some(tid) if !tid.is_empty() => op.task_id == tid,
                        _ => true,
                    }
            })
            .collect();
        candidates.sort_by(|a, b| {
            a.sequence_order
                .cmp(&b.sequence_order)
                .then_with(|| a.created_at.cmp(&b.created_at))
                .then_with(|| a.operation_id.cmp(&b.operation_id))
        });

        let any_slot_busy = slot_states
            .iter()
            .find(|(_, st, ..)| {
                matches!(st, SlotOperationState::Sending | SlotOperationState::Cancelling)
            })
            .map(|(s, ..)| *s);

        let mut first_eval: Option<HandoverEvaluation> = None;
        for op in candidates {
            let Some((_, op_state, connected, role, sid, gen)) =
                slot_states.iter().find(|(s, ..)| *s == op.slot_id)
            else {
                continue;
            };
            let eval = self.evaluate_handover_gates(
                &op.operation_id,
                governance,
                *op_state,
                *connected,
                *role,
                sid,
                *gen,
                budgets,
                require_live_connection,
                any_slot_busy,
            );
            if eval.all_passed {
                return Ok(op.operation_id.clone());
            }
            if first_eval.is_none() {
                first_eval = Some(eval);
            }
        }

        Err(first_eval.unwrap_or(HandoverEvaluation {
            operation_id: String::new(),
            all_passed: false,
            gates: vec![],
            first_blocker: Some("No queued or eligible operations remaining.".into()),
        }))
    }

    /// Checks whether a shared budget (`5/5/3/3/2`) has remaining capacity taking active reservations into account.
    pub fn check_budget_available(
        &self,
        budget_key: &str,
        budgets: &[PersistedBudgetRecord],
    ) -> Option<String> {
        let rec = budgets.iter().find(|b| b.key == budget_key)?;
        let active_reserved = self
            .budget_reservations
            .iter()
            .filter(|r| r.budget_key == budget_key && r.state == BudgetReservationState::Reserved)
            .count() as i32;
        if rec.used + active_reserved >= rec.limit {
            Some(format!(
                "Shared budget '{}' exhausted ({} used + {} reserved / {} limit).",
                rec.label, rec.used, active_reserved, rec.limit
            ))
        } else {
            None
        }
    }

    pub fn reserve_budget(
        &mut self,
        budget_key: &str,
        operation_id: &str,
        attempt_id: &str,
        budgets: &[PersistedBudgetRecord],
    ) -> Result<BudgetReservation, String> {
        if let Some(err) = self.check_budget_available(budget_key, budgets) {
            return Err(err);
        }
        let now = Utc::now().to_rfc3339();
        let res = BudgetReservation {
            reservation_id: format!("bres-{}", &Uuid::new_v4().to_string()[..8]),
            budget_key: budget_key.to_string(),
            operation_id: operation_id.to_string(),
            attempt_id: attempt_id.to_string(),
            state: BudgetReservationState::Reserved,
            created_at: now.clone(),
            updated_at: now,
        };
        self.budget_reservations.insert(0, res.clone());
        Ok(res)
    }

    pub fn consume_budget_reservation(
        &mut self,
        reservation_id: &str,
        budgets: &mut [PersistedBudgetRecord],
    ) -> Result<(BudgetReservation, PersistedBudgetRecord), String> {
        let res = self
            .budget_reservations
            .iter_mut()
            .find(|r| r.reservation_id == reservation_id)
            .ok_or_else(|| format!("Budget reservation '{}' not found.", reservation_id))?;
        if res.state != BudgetReservationState::Reserved {
            return Err(format!(
                "Budget reservation '{}' is already '{}'.",
                reservation_id,
                res.state.as_str()
            ));
        }
        let budget = budgets
            .iter_mut()
            .find(|b| b.key == res.budget_key)
            .ok_or_else(|| format!("Shared budget '{}' not found.", res.budget_key))?;
        if budget.used >= budget.limit {
            return Err(format!(
                "Shared budget '{}' already at limit ({}/{}).",
                budget.label, budget.used, budget.limit
            ));
        }
        budget.used += 1;
        res.state = BudgetReservationState::Consumed;
        res.updated_at = Utc::now().to_rfc3339();
        Ok((res.clone(), budget.clone()))
    }

    /// Releases a budget reservation ONLY when confirmed never executed (never on `Unknown`).
    pub fn release_budget_reservation(
        &mut self,
        reservation_id: &str,
    ) -> Result<BudgetReservation, String> {
        let res = self
            .budget_reservations
            .iter_mut()
            .find(|r| r.reservation_id == reservation_id)
            .ok_or_else(|| format!("Budget reservation '{}' not found.", reservation_id))?;
        if res.state != BudgetReservationState::Reserved {
            return Err(format!(
                "Budget reservation '{}' cannot be released from state '{}'.",
                reservation_id,
                res.state.as_str()
            ));
        }
        res.state = BudgetReservationState::Released;
        res.updated_at = Utc::now().to_rfc3339();
        Ok(res.clone())
    }

    /// Triggers explicit reassessment after 2 consecutive failed revisions (`IV.8`, `5.4.2`).
    /// Consumes 1 unit from the `reassessment` (`2`) shared budget and unlocks the reassessment gate.
    pub fn perform_task_reassessment(
        &mut self,
        task_id: &str,
        note: &str,
        budgets: &mut [PersistedBudgetRecord],
    ) -> Result<(OrchestratedTask, BudgetReservation, PersistedBudgetRecord), String> {
        let clean_note = note.trim();
        if clean_note.len() < 8 {
            return Err(
                "Explicit reassessment rationale (at least 8 characters) is required.".into(),
            );
        }
        if self.task(task_id).is_none() {
            return Err(format!("Task '{}' not found.", task_id));
        }
        let res = self.reserve_budget("reassessment", task_id, "reassess", budgets)?;
        let (consumed, updated_budget) =
            self.consume_budget_reservation(&res.reservation_id, budgets)?;
        let task = self.task_mut(task_id).unwrap();
        task.reassessment_required = false;
        task.reassessment_completed = true;
        task.consecutive_revision_failures = 0;
        task.blocker_reason = format!("Reassessed: {}", clean_note);
        if task.state == TaskState::Blocked {
            task.state = TaskState::Ready;
        }
        task.updated_at = Utc::now().to_rfc3339();
        Ok((task.clone(), consumed, updated_budget))
    }

    /// Records a failed revision/verification outcome on `task_id` and enforces the
    /// mandatory reassessment trigger after `2` consecutive failed revisions!
    #[allow(dead_code)]
    pub fn record_revision_failure(&mut self, task_id: &str, reason: &str) -> Option<OrchestratedTask> {
        self.record_revision_failure_with_threshold(
            task_id,
            reason,
            crate::storage::DEFAULT_REASSESSMENT_FAILURE_THRESHOLD,
        )
    }

    /// Records a failed revision/verification outcome on `task_id` and enforces the
    /// mandatory reassessment trigger once `consecutive_revision_failures >= threshold` (`1..=6`; `Stage 3.10 §3.2`).
    pub fn record_revision_failure_with_threshold(
        &mut self,
        task_id: &str,
        reason: &str,
        threshold: u32,
    ) -> Option<OrchestratedTask> {
        let clamped_threshold = crate::storage::clamp_reassessment_threshold(threshold);
        let task = self.task_mut(task_id)?;
        task.consecutive_revision_failures += 1;
        if task.consecutive_revision_failures >= clamped_threshold {
            task.reassessment_required = true;
            task.reassessment_completed = false;
            task.state = TaskState::Blocked;
            task.blocker_reason = format!(
                "Mandatory reassessment required after {} consecutive revision failures ({}).",
                task.consecutive_revision_failures, reason
            );
        }
        task.updated_at = Utc::now().to_rfc3339();
        Some(task.clone())
    }

    /// Explicitly marks Codex Technical Acceptance (`DA2`) — distinct from User Acceptance & `Completed`!
    pub fn record_technical_acceptance(&mut self, task_id: &str) -> Result<OrchestratedTask, String> {
        let latest_ver = self
            .operations
            .iter()
            .filter(|o| {
                o.task_id == task_id
                    && o.kind == OperationKind::IndependentVerification
                    && o.state != OperationState::Cancelled
            })
            .max_by_key(|o| o.sequence_order);
        let has_verified = latest_ver.is_some_and(|o| o.state == OperationState::Completed);
        if !has_verified {
            return Err(
                "Cannot grant Codex Technical Acceptance before the latest IndependentVerification has Completed.".into(),
            );
        }
        let task = self
            .task_mut(task_id)
            .ok_or_else(|| format!("Task '{}' not found.", task_id))?;
        task.technical_accepted = true;
        task.state = TaskState::Accepted; // Accepted != Completed!
        task.blocker_reason.clear();
        task.updated_at = Utc::now().to_rfc3339();
        Ok(task.clone())
    }

    /// Explicitly marks Product Authority User Acceptance (`DA3`) and finalizes `Accepted -> Completed`
    /// only after Technical Acceptance + clean completion gates (`IV.9`).
    pub fn record_user_acceptance_and_complete(
        &mut self,
        task_id: &str,
    ) -> Result<OrchestratedTask, String> {
        let has_unresolved = self.operations.iter().any(|o| {
            o.task_id == task_id
                && (o.state.is_in_flight() || o.state == OperationState::Unknown || !o.stop_confirmed)
        });
        if has_unresolved {
            return Err(
                "Cannot complete task while an operation is still in-flight, Unknown, or unconfirmed.".into(),
            );
        }
        let task = self
            .task_mut(task_id)
            .ok_or_else(|| format!("Task '{}' not found.", task_id))?;
        if !task.technical_accepted {
            return Err(
                "User Acceptance cannot bypass mandatory Codex Technical Acceptance (IV.9 / DDS-P25)."
                    .into(),
            );
        }
        task.user_accepted = true;
        task.state = TaskState::Completed;
        task.blocker_reason.clear();
        task.updated_at = Utc::now().to_rfc3339();
        Ok(task.clone())
    }

    /// Determines whether `slot_id` already completed an earlier operation on the exact same
    /// `task_id`, `native_session_id` (non-empty), and `session_generation` (`PAM02` Delta eligibility).
    pub fn find_last_completed_op_for_slot_session(
        &self,
        task_id: &str,
        slot_id: SlotId,
        native_session_id: &str,
        session_generation: i64,
        current_op_id: &str,
    ) -> Option<i32> {
        let sid_clean = native_session_id.trim();
        if sid_clean.is_empty() {
            return None;
        }
        let mut last_seq: Option<i32> = None;
        for prev in &self.operations {
            if prev.task_id != task_id
                || prev.operation_id == current_op_id
                || prev.slot_id != slot_id
                || prev.state != OperationState::Completed
            {
                continue;
            }
            let same_session = self.participations.iter().any(|p| {
                p.operation_id == prev.operation_id
                    && p.task_id == task_id
                    && p.slot_id == slot_id
                    && p.native_session_id == sid_clean
                    && p.session_generation == session_generation
            }) || self.attempts.iter().any(|a| {
                a.operation_id == prev.operation_id
                    && a.slot_id == slot_id
                    && a.native_session_id == sid_clean
                    && a.session_generation == session_generation
                    && a.state == OperationState::Completed
            });
            if same_session {
                last_seq = Some(last_seq.map_or(prev.sequence_order, |cur| cur.max(prev.sequence_order)));
            }
        }
        last_seq
    }

    /// Stage 2 Context Assembly (`PAM01` Full vs. `PAM02` Delta) + Blind-First Independent Review (`CAP-P15`, `CAP-R37`, `VI.8`).
    /// - `IndependentVerification` is strictly **Blind-First**: Executor's self-reported `evidence_summary` prose
    ///   from `ImplementChange` / `ReviseImplementation` is WITHHELD! Only Task Objective, Target Scope, Governance Rules,
    ///   machine-observed workspace snapshot diff, and candidate SHA-256 file fingerprints (plus prior *reviewer* findings
    ///   if re-verifying) are supplied.
    /// - `TechnicalReview` (`Codex DA2`) receives BOTH Independent Verifier findings AND Executor implementation summary/diff.
    /// - `Delta` (`PAM02`) is selected iff `slot_id` already completed an earlier operation on the exact same
    ///   `(task_id, native_session_id, session_generation)`.
    #[allow(clippy::too_many_arguments)]
    pub fn assemble_operation_dispatch_prompt(
        &self,
        op_id: &str,
        governance: &GovernanceEngine,
        slot_assigned_role: AgentRole,
        native_session_id: &str,
        session_generation: i64,
        candidate_digests: &std::collections::BTreeMap<String, String>,
        language: &str,
    ) -> Result<(PromptAssemblyMode, String), String> {
        let op = self
            .operation(op_id)
            .ok_or_else(|| format!("Operation '{}' not found.", op_id))?;
        let task = self
            .task(&op.task_id)
            .ok_or_else(|| format!("Task '{}' not found.", op.task_id))?;

        let last_slot_seq = self.find_last_completed_op_for_slot_session(
            &task.task_id,
            op.slot_id,
            native_session_id,
            session_generation,
            &op.operation_id,
        );
        let mode = if last_slot_seq.is_some() {
            PromptAssemblyMode::Delta
        } else {
            PromptAssemblyMode::Full
        };

        let is_blind_verification = op.kind == OperationKind::IndependentVerification;

        let mut completed_task_ops: Vec<&RuntimeOperation> = self
            .operations
            .iter()
            .filter(|o| {
                o.task_id == task.task_id
                    && o.operation_id != op.operation_id
                    && o.state == OperationState::Completed
                    && match last_slot_seq {
                        Some(cutoff) => o.sequence_order > cutoff,
                        None => true,
                    }
            })
            .collect();
        completed_task_ops.sort_by_key(|o| o.sequence_order);
        if completed_task_ops.len() > 4 {
            completed_task_ops = completed_task_ops[completed_task_ops.len() - 4..].to_vec();
        }

        // Latest machine-observed diff across completed write operations on this task
        let latest_write_diff = self
            .operations
            .iter()
            .filter(|o| {
                o.task_id == task.task_id
                    && o.kind.is_write_capable()
                    && o.state == OperationState::Completed
            })
            .max_by_key(|o| o.sequence_order)
            .and_then(|wop| {
                let pre = serde_json::from_str::<WorkspaceObservationSnapshot>(&wop.pre_snapshot_json).ok()?;
                let post = serde_json::from_str::<WorkspaceObservationSnapshot>(&wop.post_snapshot_json).ok()?;
                let diff = compare_workspace_snapshots(&pre, &post);
                Some(format!(
                    "{} (changed_targets=[{}], new_dirty=[{}])",
                    diff.summary,
                    diff.changed_targets.join(", "),
                    diff.added_dirty_files.join(", ")
                ))
            })
            .unwrap_or_else(|| "No prior workspace write snapshot recorded yet.".to_string());

        let mut prior_evidence = Vec::new();
        for prev in completed_task_ops {
            let diff_note = match (
                serde_json::from_str::<WorkspaceObservationSnapshot>(&prev.pre_snapshot_json),
                serde_json::from_str::<WorkspaceObservationSnapshot>(&prev.post_snapshot_json),
            ) {
                (Ok(pre), Ok(post)) => {
                    format!(" | {}", compare_workspace_snapshots(&pre, &post).summary)
                }
                _ => String::new(),
            };

            if is_blind_verification && prev.kind.is_write_capable() {
                // CAP-P15 / CAP-R37 Blind-First Independent Review:
                // NEVER pass Executor's self-reported prose assessment into IndependentVerification!
                prior_evidence.push(format!(
                    "- {} ({} by {}): [Executor self-report withheld for Blind-First Independent Review]{}",
                    prev.operation_id,
                    prev.kind.label(),
                    prev.slot_id.display_name(),
                    diff_note
                ));
            } else if prev.evidence_summary.contains('\n') {
                prior_evidence.push(format!(
                    "### Prior Step {} ({} by {}){}\n{}",
                    prev.operation_id,
                    prev.kind.label(),
                    prev.slot_id.display_name(),
                    diff_note,
                    prev.evidence_summary.trim()
                ));
            } else {
                prior_evidence.push(format!(
                    "- {} ({} by {}): {}{}",
                    prev.operation_id,
                    prev.kind.label(),
                    prev.slot_id.display_name(),
                    prev.evidence_summary,
                    diff_note
                ));
            }
        }

        // Cross-task completed upstream dependency context (concise verified summary when T02 depends on T01)
        if mode == PromptAssemblyMode::Full && !task.depends_on.is_empty() {
            for dep_tid in &task.depends_on {
                if let Some(dt) = self.task(dep_tid) {
                    prior_evidence.insert(
                        0,
                        format!(
                            "- Upstream Dependency {} ('{}'): {} [State: {}]",
                            dt.task_id,
                            dt.title,
                            dt.objective,
                            dt.state.label()
                        ),
                    );
                }
            }
        }

        let prior_block = if prior_evidence.is_empty() {
            if mode == PromptAssemblyMode::Delta {
                "No additional external operations since your last step on this task.".to_string()
            } else {
                "None (initial operation in task chain).".to_string()
            }
        } else {
            prior_evidence.join("\n")
        };

        let candidate_block = if matches!(
            op.kind,
            OperationKind::IndependentVerification | OperationKind::TechnicalReview
        ) {
            format!(
                "\n\n[Machine-Observed Workspace Diff & Candidate SHA-256 Fingerprints]\nObserved Diff: {}\nTarget File SHA-256 Manifest:\n{}",
                latest_write_diff,
                format_digest_manifest_summary(candidate_digests)
            )
        } else {
            String::new()
        };

        let effective_op_role = if op.role.is_allowed_for_slot(op.slot_id) {
            op.role
        } else {
            slot_assigned_role
        };
        let role_directive = match op.kind {
            OperationKind::FrameTaskPrompt => {
                "- Frame the bounded implementation & verification checklist concisely in read-only mode."
            }
            OperationKind::SurveyOrResearch => {
                "- Read-only survey across Workspace to answer Step Objective accurately; do NOT edit files. Prefer direct file reads (avoid recursive shell scans)."
            }
            OperationKind::ImplementChange => {
                if effective_op_role == AgentRole::JuniorExecutor {
                    "- Role: Junior Executor (`CAP-R03` — Focused Local Execution). Apply concrete, minimal changes strictly matching the requested deliverables inside Target Scope without unrequested refactoring."
                } else {
                    "- Role: Senior Executor (`CAP-R03` — Architectural & Invariant Execution). Implement the objective cleanly within Target Scope, verify cross-component invariants/edge cases, and validate compilation/tests."
                }
            }
            OperationKind::ReviseImplementation => {
                if effective_op_role == AgentRole::JuniorExecutor {
                    "- Role: Junior Executor (`CAP-R03`). Apply focused local fixes addressing the exact revision findings within Target Scope."
                } else {
                    "- Role: Senior Executor (`CAP-R03`). Resolve the root-cause revision findings in Delta/Prior Evidence within Target Scope, verify invariants, and re-test."
                }
            }
            OperationKind::IndependentVerification => {
                "- BLIND-FIRST READ-ONLY VERIFICATION (`CAP-P15` / `CAP-R37`): Executor prose self-assessment is intentionally withheld. Inspect the actual files on disk within Target Scope, verify against Objective & Candidate SHA-256 Manifest, and run non-destructive checks (do NOT edit source files).\n- REAL RUNTIME & MEDIA EVIDENCE (`npm run dev` / app runner): When verifying UI, audio/TTS, video, export, or runtime features, launch or probe the real project dev/test runner (e.g. `npm run dev` / automated runner, strictly without modifying source files), capture real output evidence (screenshots `.png`/`.jpg`, audio `.wav`/`.mp3`, video `.mp4`, or output logs/files) into `.bridge/evidence/<TASK_ID>/` and list the exact relative file paths in your report so Bridge delivers those files directly to the user on PC and iPhone.\n- End your response with an explicit final line: `VERDICT: PASS` or `VERDICT: FAIL — <concise reason>`."
            }
            OperationKind::TechnicalReview => {
                "- Mandatory Codex DA2 final technical review (read-only). Cross-check machine-observed diff + Candidate SHA-256 Manifest, Independent Verifier findings, and Executor summary against Target Scope.\n- End your response with an explicit final line: `VERDICT: APPROVE` or `VERDICT: REVISE — <concise findings>`."
            }
        };

        let lang_constraint = if language.trim().eq_ignore_ascii_case("vi") {
            "\n- YÊU CẦU NGÔN NGỮ: Viết toàn bộ câu trả lời, giải thích kỹ thuật và tóm tắt bằng chứng bằng Tiếng Việt tự nhiên, rõ ràng (giữ nguyên tên file/hàm/lệnh code và dòng kết luận máy chấm `VERDICT: PASS | FAIL | APPROVE | REVISE` ở cuối nếu được yêu cầu)."
        } else {
            ""
        };

        let prompt = match mode {
            PromptAssemblyMode::Full => {
                let tags: Vec<&str> = if op.kind.is_write_capable() {
                    vec!["write_workspace_source", "vcp_local_stage_commit"]
                } else {
                    vec!["read_workspace", "self_certify_own_work"]
                };
                let digest = governance.retrieve_rules_for_dispatch(
                    op.slot_id,
                    effective_op_role,
                    Some(&task.project_id),
                    Some(&task.task_id),
                    &tags,
                );
                let step_obj_block = if op.step_objective.trim().is_empty() {
                    String::new()
                } else {
                    format!("\nStep Objective (Priority): {}", op.step_objective.trim())
                };
                let scope_constraint = if op.kind == OperationKind::SurveyOrResearch {
                    "- Read-only access across Workspace to locate and read files needed for Step Objective; do NOT edit any files."
                } else {
                    "- Stay strictly inside Target Scope."
                };
                format!(
                    "{}\n\n[Bridge V2 Orchestrated Operation — {} Full]\nOperation: {} ({})\nTask: {} — {}\nComplexity & Adaptive Routing: {}{}\nWorkspace: {}\nTarget Scope: {}\nObjective: {}{}{}\n\n[Prior Operation Evidence]\n{}\n\n[Execution Constraints]\n{}\n- Do NOT run git add/commit/push/pull/reset/clean.\n{}\n- Return a concise, factual summary of verified observations.{}",
                    digest.concise_prompt_block,
                    mode.code(),
                    op.operation_id,
                    op.kind.label(),
                    task.task_id,
                    task.title,
                    if op.complexity_level.is_empty() { "CX2" } else { &op.complexity_level },
                    if op.target_effort.is_empty() {
                        String::new()
                    } else {
                        format!(" · Effort: {}", op.target_effort)
                    },
                    task.workspace_path,
                    task.target_paths.join(", "),
                    task.objective,
                    step_obj_block,
                    candidate_block,
                    prior_block,
                    scope_constraint,
                    role_directive,
                    lang_constraint
                )
            }
            PromptAssemblyMode::Delta => {
                let step_obj_block = if op.step_objective.trim().is_empty() {
                    String::new()
                } else {
                    format!("\nStep Objective (Priority): {}", op.step_objective.trim())
                };
                let scope_constraint = if op.kind == OperationKind::SurveyOrResearch {
                    "- Preserve prior task rules: read-only access across Workspace to answer Step Objective; do NOT edit files; NO git add/commit/push/reset/clean."
                } else {
                    "- Preserve prior task rules: stay strictly inside Target Scope; NO git add/commit/push/reset/clean."
                };
                format!(
                    "[Bridge V2 Delta Continuation — {}]\nOperation: {} ({}) on active Task {} ({})\nTarget Scope: {}\nObjective: {}{}\nRouting Update: {}{} ({}){}\n\n[Delta Updates Since Last Step]\n{}\n\n[Constraints]\n{}\n{}{}",
                    mode.code(),
                    op.operation_id,
                    op.kind.label(),
                    task.task_id,
                    task.title,
                    task.target_paths.join(", "),
                    task.objective,
                    step_obj_block,
                    if op.complexity_level.is_empty() { "CX2" } else { &op.complexity_level },
                    if op.target_effort.is_empty() {
                        String::new()
                    } else {
                        format!(" · Effort: {}", op.target_effort)
                    },
                    op.routing_rationale,
                    candidate_block,
                    prior_block,
                    scope_constraint,
                    role_directive,
                    lang_constraint
                )
            }
        };

        Ok((mode, prompt))
    }

    /// Returns true if `task_id` currently has a `Pending` `modify_task_target_scope` DA3 approval.
    pub fn has_pending_scope_expansion_approval(
        governance: &GovernanceEngine,
        task_id: &str,
    ) -> bool {
        governance.snapshot().approvals.iter().any(|a| {
            a.action_kind == "modify_task_target_scope"
                && a.status == crate::governance::ApprovalStatus::Pending
                && a.task_id == task_id
        })
    }

    /// Returns true if `task_id` has a user DA3-`Approved` `modify_task_target_scope` record that has
    /// NOT yet been explicitly consumed by the user clicking `"Chạy bước sửa"`.
    /// Host-verified `ApprovalActor::SolDelegatedPolicy` records never stall `HG-06`.
    pub fn has_approved_unconsumed_scope_expansion(
        governance: &GovernanceEngine,
        task_id: &str,
    ) -> bool {
        governance.snapshot().approvals.iter().any(|a| {
            a.action_kind == "modify_task_target_scope"
                && a.status == crate::governance::ApprovalStatus::Approved
                && a.task_id == task_id
                && !crate::governance::ApprovalActor::from_str(&a.granted_by).is_sol_delegated()
        })
    }

    /// Inspects whether `task_id` already has a `Queued` `ReviseImplementation` op that can be
    /// safely reused after scope expansion, or whether an existing queued op holds stale
    /// prompt/snapshot/attempt artifacts and must be replaced while preserving history.
    pub fn inspect_queued_repair_op_for_scope(&self, task_id: &str) -> QueuedRepairReuseStatus {
        let queued_revise = self.operations.iter().find(|op| {
            op.task_id == task_id
                && op.kind == OperationKind::ReviseImplementation
                && op.state == OperationState::Queued
        });
        let Some(op) = queued_revise else {
            return QueuedRepairReuseStatus::NeedsNewCycle;
        };
        let mut stale_reasons: Vec<&'static str> = Vec::new();
        if !op.dispatched_prompt.trim().is_empty() {
            stale_reasons.push("đã có dispatched_prompt cũ");
        }
        if !op.pre_snapshot_json.trim().is_empty() {
            stale_reasons.push("đã có pre_snapshot_json cũ");
        }
        if !op.candidate_fingerprint_json.trim().is_empty() {
            stale_reasons.push("đã có candidate_fingerprint_json cũ");
        }
        if !op.assignment_id.trim().is_empty() {
            stale_reasons.push("đã gắn assignment_id cũ");
        }
        if !self.attempts_for_operation(&op.operation_id).is_empty() {
            stale_reasons.push("đã phát sinh execution attempt cũ");
        }
        if stale_reasons.is_empty() {
            QueuedRepairReuseStatus::ReuseClean(op.operation_id.clone())
        } else {
            QueuedRepairReuseStatus::ReplaceStale {
                op_id: op.operation_id.clone(),
                reason: format!(
                    "Thay thế lượt sửa hàng đợi '{}' vì còn dữ liệu cũ trước khi mở rộng phạm vi: {}.",
                    op.operation_id,
                    stale_reasons.join(", ")
                ),
            }
        }
    }

    /// Cancels a stale `Queued` `ReviseImplementation` op and any queued downstream verification/review
    /// ops in that same cycle, preserving all historical records and returning the updated ops for persistence.
    pub fn cancel_stale_queued_repair_chain(
        &mut self,
        task_id: &str,
        stale_op_id: &str,
        reason: &str,
    ) -> Vec<RuntimeOperation> {
        let mut to_cancel: Vec<String> = vec![stale_op_id.to_string()];
        loop {
            let mut added = false;
            for op in &self.operations {
                if op.task_id == task_id
                    && op.state == OperationState::Queued
                    && !to_cancel.iter().any(|id| id == &op.operation_id)
                    && op
                        .depends_on_ops
                        .iter()
                        .any(|dep| to_cancel.iter().any(|id| id == dep))
                {
                    to_cancel.push(op.operation_id.clone());
                    added = true;
                }
            }
            if !added {
                break;
            }
        }
        let now = Utc::now().to_rfc3339();
        let mut changed = Vec::new();
        for op in &mut self.operations {
            if to_cancel.iter().any(|id| id == &op.operation_id) {
                op.state = OperationState::Cancelled;
                op.blocker_reason = reason.to_string();
                op.updated_at = now.clone();
                changed.push(op.clone());
            }
        }
        changed
    }

    /// Verifies that the assembled dispatch prompt's `Target Scope:` header exactly matches
    /// every path in `task.target_paths` so stale prompts can never slip through.
    pub fn verify_dispatch_packet_matches_target_scope(
        task: &OrchestratedTask,
        prompt: &str,
    ) -> Result<(), String> {
        let scope_line = prompt
            .lines()
            .find_map(|l| l.trim().strip_prefix("Target Scope:"))
            .map(|s| s.trim())
            .ok_or_else(|| "Dispatch packet is missing 'Target Scope:' header".to_string())?;
        let prompt_paths: Vec<String> = scope_line
            .split(',')
            .map(|s| s.trim().replace('\\', "/"))
            .filter(|s| !s.is_empty())
            .collect();
        let expected_paths: Vec<String> = task
            .target_paths
            .iter()
            .map(|s| s.trim().replace('\\', "/"))
            .filter(|s| !s.is_empty())
            .collect();
        if prompt_paths.len() != expected_paths.len()
            || !expected_paths
                .iter()
                .all(|ep| prompt_paths.iter().any(|pp| pp == ep))
        {
            return Err(format!(
                "Dispatch packet Target Scope {:?} does not match saved task.target_paths {:?}",
                prompt_paths, expected_paths
            ));
        }
        Ok(())
    }

    /// Builds a concise, structured, bounded dispatch prompt (`PAM01` Full convenience wrapper):
    #[allow(dead_code)]
    pub fn build_bounded_dispatch_prompt(
        &self,
        op_id: &str,
        governance: &GovernanceEngine,
        slot_assigned_role: AgentRole,
    ) -> Result<String, String> {
        self.build_bounded_dispatch_prompt_localized(op_id, governance, slot_assigned_role, "en")
    }

    pub fn build_bounded_dispatch_prompt_localized(
        &self,
        op_id: &str,
        governance: &GovernanceEngine,
        slot_assigned_role: AgentRole,
        language: &str,
    ) -> Result<String, String> {
        let (_, prompt) = self.assemble_operation_dispatch_prompt(
            op_id,
            governance,
            slot_assigned_role,
            "",
            0,
            &std::collections::BTreeMap::new(),
            language,
        )?;
        Ok(prompt)
    }
}

/// Builds the scoped host permission unlock directive (`Stage 3.8 §1.1`) appended ONLY on
/// authorized retries (`attempt_index >= 2`) so an existing native CLI session (`agy --acp`)
/// recognizes that any prior `"user denied permission"` / `"permission check failed"` tool notice
/// from earlier turns has been superseded by a fresh `DA3` / `DA2` host permission grant — without
/// forcing `+ Tạo phiên mới` or adding a single extra token to normal `attempt #1` turns.
pub fn build_rerun_permission_unlock_directive(
    attempt_index: i32,
    op_kind: OperationKind,
    target_paths: &[String],
    extra_approved_write_paths: &[String],
    approved_commands: &[String],
    language: &str,
) -> Option<String> {
    if attempt_index < 2 {
        return None;
    }
    let is_write = op_kind.is_write_capable();
    if !is_write && approved_commands.is_empty() {
        return None;
    }

    let vi = language.trim().eq_ignore_ascii_case("vi");
    if is_write {
        let mut all_write_scope: Vec<String> = Vec::new();
        for p in target_paths.iter().chain(extra_approved_write_paths.iter()) {
            let trimmed = p.trim();
            if !trimmed.is_empty() && !all_write_scope.iter().any(|e| e == trimmed) {
                all_write_scope.push(trimmed.to_string());
            }
        }
        let scope_display = if all_write_scope.is_empty() {
            "(Target Scope)".to_string()
        } else {
            all_write_scope.join(", ")
        };

        let mut lines = Vec::new();
        lines.push(format!(
            "[AUTHORITATIVE HOST PERMISSION UPDATE — RERUN ATTEMPT #{}]",
            attempt_index
        ));
        lines.push(format!(
            "- Host / Product Authority (DA3) & Supervisor (DA2) have NEWLY GRANTED active `allow_once` write authorization (`write_workspace_source`, ExclusiveWriter lock held) for Target Scope: {}.",
            scope_display
        ));
        if !extra_approved_write_paths.is_empty() {
            lines.push(format!(
                "- Newly unlocked auxiliary write path(s) in DynamicTurnGrants: {}.",
                extra_approved_write_paths.join(", ")
            ));
        }
        if !approved_commands.is_empty() {
            lines.push(format!(
                "- Newly unlocked technical command(s) (`allow_once`, SHA-256 pinned): {}.",
                approved_commands
                    .iter()
                    .map(|c| format!("`{}`", c))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
        lines.push(
            "- Any prior `\"user denied permission\"` / `\"permission check failed\"` tool message from earlier turns in this session is SUPERSEDED and NO LONGER APPLIES to this turn."
                .to_string(),
        );
        lines.push(
            "- Making a direct `edit_file` / `write_file` tool call on the approved Target Scope in this new turn is explicitly authorized by the user (NOT circumvention). Invoke `edit_file` / `write_file` directly now to apply the required changes on disk if modifications are needed; only leave files unchanged if every target file on disk is already 100% accurate with zero remaining discrepancies."
                .to_string(),
        );
        if vi {
            lines.push(
                "- XÁC NHẬN TỪ HOST BRIDGE V2: Người dùng (DA3) / Codex (DA2) đã CẤP QUYỀN GHI MỚI (`allow_once`) cho lượt chạy lại này ngay trên phiên hiện tại — mọi thông báo từ chối quyền ở lượt cũ đã hết hiệu lực; hãy gọi trực tiếp `edit_file` / `write_file` trong phạm vi mục tiêu nếu cần cập nhật tệp."
                    .to_string(),
            );
        }
        Some(lines.join("\n"))
    } else {
        // Read-only operation (`!op_kind.is_write_capable()`) retried WITH newly approved dynamic technical commands:
        // NEVER claim write authorization on a read-only step!
        let cmd_list = approved_commands
            .iter()
            .map(|c| format!("`{}`", c))
            .collect::<Vec<_>>()
            .join(", ");
        let mut lines = Vec::new();
        lines.push(format!(
            "[AUTHORITATIVE HOST PERMISSION UPDATE — READ-ONLY COMMAND UNLOCK · RERUN ATTEMPT #{}]",
            attempt_index
        ));
        lines.push(format!(
            "- Host / Product Authority (DA3) & Supervisor (DA2) have NEWLY GRANTED `allow_once` execution authorization for bounded read-only/verification command(s): {}.",
            cmd_list
        ));
        lines.push(
            "- Any prior `\"user denied permission\"` / `\"permission check failed\"` tool message for the above command(s) in earlier turns is SUPERSEDED for this turn (this step remains strictly READ-ONLY for workspace source files: do NOT call `edit_file` or `write_file`)."
                .to_string(),
        );
        if vi {
            lines.push(
                "- XÁC NHẬN TỪ HOST BRIDGE V2: Lệnh kiểm tra kỹ thuật nêu trên đã được cấp quyền `allow_once` cho lượt chạy lại này (vẫn giữ nguyên chế độ CHỈ ĐỌC tệp nguồn)."
                    .to_string(),
            );
        }
        Some(lines.join("\n"))
    }
}

/// Result of inspecting an existing `Queued` `ReviseImplementation` operation before running a
/// repair turn after DA3 scope expansion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QueuedRepairReuseStatus {
    /// The existing `Queued` repair operation has no stale prompt/snapshot/assignment/attempt and
    /// will pick up the updated `task.target_paths` dynamically at dispatch time.
    ReuseClean(String),
    /// The existing `Queued` repair operation holds stale pre-expansion artifacts and must be
    /// cancelled (preserving history) and replaced with a clean revision cycle.
    ReplaceStale { op_id: String, reason: String },
    /// No `Queued` repair operation exists; enqueue a fresh bounded revision cycle.
    NeedsNewCycle,
}
