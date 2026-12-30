use crate::adapters::SlotOperationState;
use crate::runtime::SlotId;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::path::Path;
use uuid::Uuid;

pub const GOVERNANCE_RULESET_VERSION: &str = "4.0.1";

/// Approved rule precedence layers (`PH01-08`, `DEC-134`, `C01-R04`).
/// Lower-precedence layers MUST NEVER override higher-precedence restrictions,
/// and `Deny` always takes precedence (`C01-R06`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum RuleLayer {
    GlobalBridge = 1,
    ProjectSpecific = 2,
    AgentRole = 3,
    TaskConstraint = 4,
    ApprovedTemporaryPermission = 5,
}

impl RuleLayer {
    pub fn as_str(self) -> &'static str {
        match self {
            RuleLayer::GlobalBridge => "global",
            RuleLayer::ProjectSpecific => "project",
            RuleLayer::AgentRole => "role",
            RuleLayer::TaskConstraint => "task",
            RuleLayer::ApprovedTemporaryPermission => "temp_permission",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            RuleLayer::GlobalBridge => "L1 Global Bridge",
            RuleLayer::ProjectSpecific => "L2 Project",
            RuleLayer::AgentRole => "L3 Agent Role",
            RuleLayer::TaskConstraint => "L4 Task Scope",
            RuleLayer::ApprovedTemporaryPermission => "L5 Temp Approval",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RuleEffect {
    Deny,
    RequireApproval,
    AllowWithinScope,
    Advisory,
}

impl RuleEffect {
    pub fn as_str(self) -> &'static str {
        match self {
            RuleEffect::Deny => "deny",
            RuleEffect::RequireApproval => "require_approval",
            RuleEffect::AllowWithinScope => "allow_scoped",
            RuleEffect::Advisory => "advisory",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            RuleEffect::Deny => "Restrict / Deny",
            RuleEffect::RequireApproval => "Approval Gate",
            RuleEffect::AllowWithinScope => "Scoped Allow",
            RuleEffect::Advisory => "Policy",
        }
    }
}

/// Stable deterministic governance rule record (`DEC-133`, `DEC-134`, `RVS01-08`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GovernanceRule {
    pub rule_id: String,
    pub version: String,
    pub layer: RuleLayer,
    pub effect: RuleEffect,
    pub applies_to_slots: Vec<String>,
    pub applies_to_roles: Vec<AgentRole>,
    pub project_id: Option<String>,
    pub task_id: Option<String>,
    pub action_tag: String,
    pub source_decisions: String,
    pub summary: String,
    pub active: bool,
}

/// Concise, token-efficient rule digest prepared for selective future Agent dispatch (`CRL-P01-36`).
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DispatchRuleDigest {
    pub ruleset_version: String,
    pub slot_id: SlotId,
    pub role: AgentRole,
    pub rules: Vec<GovernanceRule>,
    pub concise_prompt_block: String,
}

/// Logical agent roles distinct from SlotId, native session, model, and granted authority (`DEC-001..016`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AgentRole {
    ChiefSupervisor,
    Planner,
    Architect,
    SeniorExecutor,
    JuniorExecutor,
    Researcher,
    Debugger,
    Tester,
    IndependentReviewer,
    ManualChat,
}

impl AgentRole {
    pub fn as_str(self) -> &'static str {
        match self {
            AgentRole::ChiefSupervisor => "chief_supervisor",
            AgentRole::Planner => "planner",
            AgentRole::Architect => "architect",
            AgentRole::SeniorExecutor => "senior_executor",
            AgentRole::JuniorExecutor => "junior_executor",
            AgentRole::Researcher => "researcher",
            AgentRole::Debugger => "debugger",
            AgentRole::Tester => "tester",
            AgentRole::IndependentReviewer => "independent_reviewer",
            AgentRole::ManualChat => "manual_chat",
        }
    }

    #[allow(dead_code)]
    pub fn from_str(s: &str) -> Self {
        match s {
            "chief_supervisor" => AgentRole::ChiefSupervisor,
            "planner" => AgentRole::Planner,
            "architect" => AgentRole::Architect,
            "senior_executor" => AgentRole::SeniorExecutor,
            "junior_executor" => AgentRole::JuniorExecutor,
            "researcher" => AgentRole::Researcher,
            "debugger" => AgentRole::Debugger,
            "tester" => AgentRole::Tester,
            "independent_reviewer" => AgentRole::IndependentReviewer,
            _ => AgentRole::ManualChat,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AgentRole::ChiefSupervisor => "Chief Supervisor (Technical Authority)",
            AgentRole::Planner => "Planner",
            AgentRole::Architect => "Architect",
            AgentRole::SeniorExecutor => "Senior Executor",
            AgentRole::JuniorExecutor => "Junior Executor",
            AgentRole::Researcher => "Researcher",
            AgentRole::Debugger => "Debugger",
            AgentRole::Tester => "Independent Tester",
            AgentRole::IndependentReviewer => "Independent Reviewer",
            AgentRole::ManualChat => "Direct Manual Chat (Read/Advisory Only)",
        }
    }

    pub fn is_read_only_role(self) -> bool {
        matches!(
            self,
            AgentRole::ChiefSupervisor
                | AgentRole::Planner
                | AgentRole::Architect
                | AgentRole::Researcher
                | AgentRole::Debugger
                | AgentRole::Tester
                | AgentRole::IndependentReviewer
                | AgentRole::ManualChat
        )
    }

    pub fn default_for_slot(slot_id: SlotId) -> Self {
        match slot_id {
            SlotId::Codex => AgentRole::ChiefSupervisor,
            SlotId::Hydrogen => AgentRole::JuniorExecutor,
            SlotId::Neon => AgentRole::SeniorExecutor,
            SlotId::Carbon => AgentRole::IndependentReviewer,
            SlotId::Flexible => AgentRole::ManualChat,
            SlotId::Agent6 => AgentRole::Researcher,
            SlotId::NeonOrchestrator => AgentRole::SeniorExecutor,
            SlotId::CarbonOrchestrator => AgentRole::IndependentReviewer,
        }
    }

    pub fn is_allowed_for_slot(self, slot_id: SlotId) -> bool {
        match slot_id {
            // Codex defaults to ChiefSupervisor (non-writing). SeniorExecutor/JuniorExecutor are
            // permitted strictly for the bounded 09.04 CSG10 (CSR-R56) exception, which still
            // requires explicit DA3 Product Authority approval before any write or ExclusiveWriter lock.
            SlotId::Codex => matches!(
                self,
                AgentRole::ChiefSupervisor
                    | AgentRole::Planner
                    | AgentRole::Architect
                    | AgentRole::IndependentReviewer
                    | AgentRole::ManualChat
                    | AgentRole::SeniorExecutor
                    | AgentRole::JuniorExecutor
            ),
            // AGY workflow slots can NEVER hold ChiefSupervisor authority (DEC-023, C01-R02)
            SlotId::Hydrogen | SlotId::Neon | SlotId::Flexible => {
                self != AgentRole::ChiefSupervisor
            }
            // V4.0 R04 + P1: Helium (`Agent6`), Carbon, AND CarbonOrchestrator are strictly read-only for product source.
            SlotId::Agent6 | SlotId::Carbon | SlotId::CarbonOrchestrator => {
                self.is_read_only_role() && self != AgentRole::ChiefSupervisor
            }
            // V3.1 NeonOrchestrator holds scoped write/recovery roles only (never ChiefSupervisor).
            SlotId::NeonOrchestrator => {
                self != AgentRole::ChiefSupervisor
            }
        }
    }

    pub fn selectable_roles_for_slot(slot_id: SlotId) -> &'static [AgentRole] {
        match slot_id {
            SlotId::Codex => &[
                AgentRole::ChiefSupervisor,
                AgentRole::Planner,
                AgentRole::Architect,
                AgentRole::IndependentReviewer,
                AgentRole::SeniorExecutor,
            ],
            SlotId::Hydrogen => &[
                AgentRole::JuniorExecutor,
                AgentRole::SeniorExecutor,
                AgentRole::Researcher,
                AgentRole::Debugger,
            ],
            SlotId::Neon => &[
                AgentRole::SeniorExecutor,
                AgentRole::JuniorExecutor,
                AgentRole::Architect,
                AgentRole::Debugger,
                AgentRole::Researcher,
            ],
            SlotId::Carbon => &[
                AgentRole::IndependentReviewer,
                AgentRole::Tester,
                AgentRole::Debugger,
                AgentRole::Researcher,
            ],
            SlotId::Flexible => &[
                AgentRole::ManualChat,
                AgentRole::JuniorExecutor,
                AgentRole::SeniorExecutor,
                AgentRole::IndependentReviewer,
                AgentRole::Tester,
                AgentRole::Debugger,
                AgentRole::Researcher,
            ],
            SlotId::Agent6 => &[
                AgentRole::Researcher,
                AgentRole::ManualChat,
                AgentRole::Debugger,
                AgentRole::Tester,
                AgentRole::IndependentReviewer,
            ],
            SlotId::NeonOrchestrator => &[
                AgentRole::SeniorExecutor,
                AgentRole::Debugger,
                AgentRole::Researcher,
            ],
            SlotId::CarbonOrchestrator => &[
                AgentRole::IndependentReviewer,
                AgentRole::Tester,
                AgentRole::Debugger,
            ],
        }
    }

    #[allow(dead_code)]
    pub fn next_role_for_slot(self, slot_id: SlotId) -> AgentRole {
        let roles = Self::selectable_roles_for_slot(slot_id);
        match roles.iter().position(|r| *r == self) {
            Some(idx) => roles[(idx + 1) % roles.len()],
            None => Self::default_for_slot(slot_id),
        }
    }
}

/// Bounded dynamic task classification (`DEC-027` — never hardcoded 1:1 to a single model).
#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TaskCategory {
    Planning,
    Architecture,
    Implementation,
    Research,
    Debugging,
    Testing,
    IndependentReview,
    ManualChat,
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum RiskLevel {
    Low,
    Medium,
    High,
    Critical,
}

#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TaskClassification {
    pub category: TaskCategory,
    pub risk: RiskLevel,
    pub requires_write: bool,
    pub requires_independent_verification: bool,
}

#[allow(dead_code)]
impl TaskClassification {
    pub fn classify(category: TaskCategory, risk: RiskLevel) -> Self {
        let requires_write = matches!(category, TaskCategory::Implementation | TaskCategory::Debugging);
        let requires_independent_verification =
            requires_write || matches!(risk, RiskLevel::High | RiskLevel::Critical);
        Self {
            category,
            risk,
            requires_write,
            requires_independent_verification,
        }
    }

    /// Returns eligible logical roles without hardcoding a single model.
    pub fn eligible_roles(&self) -> Vec<AgentRole> {
        match self.category {
            TaskCategory::Planning => vec![AgentRole::ChiefSupervisor, AgentRole::Planner],
            TaskCategory::Architecture => vec![AgentRole::ChiefSupervisor, AgentRole::Architect],
            TaskCategory::Implementation => {
                vec![AgentRole::SeniorExecutor, AgentRole::JuniorExecutor]
            }
            TaskCategory::Research => vec![AgentRole::Researcher],
            TaskCategory::Debugging => {
                vec![AgentRole::Debugger, AgentRole::SeniorExecutor, AgentRole::JuniorExecutor]
            }
            TaskCategory::Testing => vec![AgentRole::Tester],
            TaskCategory::IndependentReview => {
                vec![AgentRole::IndependentReviewer, AgentRole::ChiefSupervisor]
            }
            TaskCategory::ManualChat => vec![AgentRole::ManualChat],
        }
    }
}

/// Approved Decision Authority tiers (`DA0-DA4`, `DEC-140`, `C05-R02`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuthorityTier {
    Da0BridgeDeterministic,
    Da1DelegatedAgent,
    Da2CodexSupervisor,
    Da3ProductAuthority,
    Da4Prohibited,
}

impl AuthorityTier {
    pub fn as_str(self) -> &'static str {
        match self {
            AuthorityTier::Da0BridgeDeterministic => "DA0",
            AuthorityTier::Da1DelegatedAgent => "DA1",
            AuthorityTier::Da2CodexSupervisor => "DA2",
            AuthorityTier::Da3ProductAuthority => "DA3",
            AuthorityTier::Da4Prohibited => "DA4",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AuthorityTier::Da0BridgeDeterministic => "DA0 · Bridge Deterministic",
            AuthorityTier::Da1DelegatedAgent => "DA1 · Delegated Agent",
            AuthorityTier::Da2CodexSupervisor => "DA2 · Codex Technical Authority",
            AuthorityTier::Da3ProductAuthority => "DA3 · Product Authority (User)",
            AuthorityTier::Da4Prohibited => "DA4 · Prohibited",
        }
    }

    pub fn default_for_slot(slot_id: SlotId) -> Self {
        match slot_id {
            SlotId::Codex => AuthorityTier::Da2CodexSupervisor,
            SlotId::Hydrogen
            | SlotId::Neon
            | SlotId::Carbon
            | SlotId::Flexible
            | SlotId::Agent6
            | SlotId::NeonOrchestrator
            | SlotId::CarbonOrchestrator => {
                AuthorityTier::Da1DelegatedAgent
            }
        }
    }
}

/// Bounded Dependency Approval tiers (`DP0-DP4`, `DEC-022`, `DEC-140`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum DependencyTier {
    Dp0ExistingLocal,
    Dp1ProjectScopedMinor,
    Dp2NewExternalPackage,
    Dp3SystemOrToolchain,
    Dp4PrivilegeOrNetworkSensitive,
}

/// Bounded Agent Autonomy decision classification (`BAA-P27`, `DEC-102`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AutonomyDecisionClass {
    BridgeDeterministic,
    DelegatedToAgent,
    CodexSupervisorRequired,
    ProductAuthorityRequired,
    BlockedByPolicy,
}

impl AutonomyDecisionClass {
    pub fn as_str(self) -> &'static str {
        match self {
            AutonomyDecisionClass::BridgeDeterministic => "bridge_deterministic",
            AutonomyDecisionClass::DelegatedToAgent => "delegated_agent",
            AutonomyDecisionClass::CodexSupervisorRequired => "codex_required",
            AutonomyDecisionClass::ProductAuthorityRequired => "product_authority_required",
            AutonomyDecisionClass::BlockedByPolicy => "blocked_by_policy",
        }
    }
}

/// Explicit governance evaluation outcomes (Section 7 & Section 14).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PermissionOutcome {
    Allowed,
    Denied,
    ApprovalRequired,
    Blocked,
    Uncertain,
}

impl PermissionOutcome {
    pub fn as_str(self) -> &'static str {
        match self {
            PermissionOutcome::Allowed => "allowed",
            PermissionOutcome::Denied => "denied",
            PermissionOutcome::ApprovalRequired => "approval_required",
            PermissionOutcome::Blocked => "blocked",
            PermissionOutcome::Uncertain => "uncertain",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            PermissionOutcome::Allowed => "Allowed",
            PermissionOutcome::Denied => "Denied",
            PermissionOutcome::ApprovalRequired => "Waiting for Approval",
            PermissionOutcome::Blocked => "Blocked",
            PermissionOutcome::Uncertain => "Uncertain",
        }
    }

    #[allow(dead_code)]
    pub fn tone(self) -> &'static str {
        match self {
            PermissionOutcome::Allowed => "green",
            PermissionOutcome::Denied => "red",
            PermissionOutcome::ApprovalRequired => "amber",
            PermissionOutcome::Blocked => "red",
            PermissionOutcome::Uncertain => "amber",
        }
    }
}

/// Honest distinction between Bridge preventive enforcement vs native runtime limitations (`C05-R05`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum EnforcementBoundary {
    PreventiveBridgeEnforced,
    DispatchGatedNativeAdvisory,
    DetectiveOnlyUnrestrictedRuntime,
}

impl EnforcementBoundary {
    pub fn as_str(self) -> &'static str {
        match self {
            EnforcementBoundary::PreventiveBridgeEnforced => "preventive_bridge_enforced",
            EnforcementBoundary::DispatchGatedNativeAdvisory => "dispatch_gated_native_advisory",
            EnforcementBoundary::DetectiveOnlyUnrestrictedRuntime => "detective_only_unrestricted_runtime",
        }
    }

    #[allow(dead_code)]
    pub fn label(self) -> &'static str {
        match self {
            EnforcementBoundary::PreventiveBridgeEnforced => "Preventive (Bridge Enforced)",
            EnforcementBoundary::DispatchGatedNativeAdvisory => {
                "Dispatch-Gated (Native Runtime Not OS-Sandboxed)"
            }
            EnforcementBoundary::DetectiveOnlyUnrestrictedRuntime => {
                "Detective Only (Unrestricted Native Runtime)"
            }
        }
    }
}

/// Explicit typed operations evaluated by the deterministic governance engine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum GovernanceAction {
    DirectManualChat,
    ReadWorkspace {
        target_paths: Vec<String>,
    },
    WriteWorkspaceSource {
        target_paths: Vec<String>,
    },
    ModifyVerifiedCode {
        target_paths: Vec<String>,
        verification_ref: String,
    },
    ModifyTaskTargetScope {
        task_id: String,
        target_paths: Vec<String>,
    },
    ScopedCrossWorkspaceWrite {
        target_workspace: String,
        target_paths: Vec<String>,
    },
    CrossTaskModification {
        affected_tasks: Vec<String>,
        target_paths: Vec<String>,
        outside_delegated_scope: bool,
    },
    SwitchSlotProvider,
    ChangeSlotModel {
        requested_model: String,
        user_initiated: bool,
    },
    ChangeSlotEffort {
        requested_effort: String,
        user_initiated: bool,
    },
    BindSession {
        session_id: String,
        already_owned_by_other_slot: bool,
    },
    ClearFlexibleContext,
    InstallDependency {
        package_name: String,
        tier: DependencyTier,
    },
    VcpLocalStageAndCommit {
        candidate_id: String,
        target_paths: Vec<String>,
        actor_is_bridge_handler: bool,
    },
    GitPushOrPull,
    GitResetOrClean,
    GitRewriteHistory,
    ExpandSharedBudget,
    OverrideUserScope,
    ReplaceCoordinatorWithAgy,
    SelfCertifyOwnWork,
    ReconcileUnknownOperation,
    AssignSlotRole {
        target_role: AgentRole,
    },
}

impl GovernanceAction {
    pub fn action_kind(&self) -> &'static str {
        match self {
            GovernanceAction::DirectManualChat => "direct_manual_chat",
            GovernanceAction::ReadWorkspace { .. } => "read_workspace",
            GovernanceAction::WriteWorkspaceSource { .. } => "write_workspace_source",
            GovernanceAction::ModifyVerifiedCode { .. } => "modify_verified_code",
            GovernanceAction::ModifyTaskTargetScope { .. } => "modify_task_target_scope",
            GovernanceAction::ScopedCrossWorkspaceWrite { .. } => "scoped_cross_workspace_write",
            GovernanceAction::CrossTaskModification { .. } => "cross_task_modification",
            GovernanceAction::SwitchSlotProvider => "switch_slot_provider",
            GovernanceAction::ChangeSlotModel { .. } => "change_slot_model",
            GovernanceAction::ChangeSlotEffort { .. } => "change_slot_effort",
            GovernanceAction::BindSession { .. } => "bind_session",
            GovernanceAction::ClearFlexibleContext => "clear_flexible_context",
            GovernanceAction::InstallDependency { .. } => "install_dependency",
            GovernanceAction::VcpLocalStageAndCommit { .. } => "vcp_local_stage_commit",
            GovernanceAction::GitPushOrPull => "git_push_or_pull",
            GovernanceAction::GitResetOrClean => "git_reset_or_clean",
            GovernanceAction::GitRewriteHistory => "git_rewrite_history",
            GovernanceAction::ExpandSharedBudget => "expand_shared_budget",
            GovernanceAction::OverrideUserScope => "override_user_scope",
            GovernanceAction::ReplaceCoordinatorWithAgy => "replace_coordinator_with_agy",
            GovernanceAction::SelfCertifyOwnWork => "self_certify_own_work",
            GovernanceAction::ReconcileUnknownOperation => "reconcile_unknown_operation",
            GovernanceAction::AssignSlotRole { .. } => "assign_slot_role",
        }
    }

    #[allow(dead_code)]
    pub fn target_paths(&self) -> &[String] {
        match self {
            GovernanceAction::ReadWorkspace { target_paths }
            | GovernanceAction::WriteWorkspaceSource { target_paths }
            | GovernanceAction::ModifyVerifiedCode { target_paths, .. }
            | GovernanceAction::ModifyTaskTargetScope { target_paths, .. }
            | GovernanceAction::ScopedCrossWorkspaceWrite { target_paths, .. }
            | GovernanceAction::CrossTaskModification { target_paths, .. }
            | GovernanceAction::VcpLocalStageAndCommit { target_paths, .. } => {
                target_paths.as_slice()
            }
            _ => &[],
        }
    }
}

/// Bounded approval grant scopes (`C05-R04`, `UAM-R24` — NO unlimited `Always`!).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApprovalScope {
    Once,
    Assignment,
    Task,
    Workflow,
}

impl ApprovalScope {
    pub fn as_str(self) -> &'static str {
        match self {
            ApprovalScope::Once => "once",
            ApprovalScope::Assignment => "assignment",
            ApprovalScope::Task => "task",
            ApprovalScope::Workflow => "workflow",
        }
    }

    pub fn from_str(s: &str) -> Option<Self> {
        match s {
            "once" => Some(ApprovalScope::Once),
            "assignment" => Some(ApprovalScope::Assignment),
            "task" => Some(ApprovalScope::Task),
            "workflow" => Some(ApprovalScope::Workflow),
            _ => None, // Rejects "always" or unknown unbounded scopes!
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ApprovalScope::Once => "Once",
            ApprovalScope::Assignment => "Assignment",
            ApprovalScope::Task => "Task",
            ApprovalScope::Workflow => "Workflow",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApprovalStatus {
    Pending,
    Approved,
    ConditionallyApproved,
    Rejected,
    Revoked,
    Consumed,
}

impl ApprovalStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            ApprovalStatus::Pending => "pending",
            ApprovalStatus::Approved => "approved",
            ApprovalStatus::ConditionallyApproved => "conditionally_approved",
            ApprovalStatus::Rejected => "rejected",
            ApprovalStatus::Revoked => "revoked",
            ApprovalStatus::Consumed => "consumed",
        }
    }

    #[allow(dead_code)]
    pub fn from_str(s: &str) -> Self {
        match s {
            "approved" => ApprovalStatus::Approved,
            "conditionally_approved" => ApprovalStatus::ConditionallyApproved,
            "rejected" => ApprovalStatus::Rejected,
            "revoked" => ApprovalStatus::Revoked,
            "consumed" => ApprovalStatus::Consumed,
            _ => ApprovalStatus::Pending,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            ApprovalStatus::Pending => "Waiting for Approval",
            ApprovalStatus::Approved => "Approved",
            ApprovalStatus::ConditionallyApproved => "Conditionally Approved",
            ApprovalStatus::Rejected => "Rejected",
            ApprovalStatus::Revoked => "Revoked",
            ApprovalStatus::Consumed => "Consumed",
        }
    }

    pub fn tone(self) -> &'static str {
        match self {
            ApprovalStatus::Pending => "amber",
            ApprovalStatus::Approved | ApprovalStatus::ConditionallyApproved => "green",
            ApprovalStatus::Rejected | ApprovalStatus::Revoked => "red",
            ApprovalStatus::Consumed => "gray",
        }
    }
}

/// Distinguishes authoritative approval sources from unverified AI text (`UAM-P01-29`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ApprovalActor {
    ProductAuthorityUi,
    ProductAuthorityChatTrusted,
    CodexBoundedMediation,
    /// Host-verified Sol delegation broker (V4.0 §4.2) — persisted in `granted_by` column,
    /// NEVER inferred from caller-supplied `decision_note` text!
    SolDelegatedPolicy,
    AiModelProseUnverified,
}

impl ApprovalActor {
    pub fn as_str(self) -> &'static str {
        match self {
            ApprovalActor::ProductAuthorityUi => "product_authority_ui",
            ApprovalActor::ProductAuthorityChatTrusted => "product_authority_chat",
            ApprovalActor::CodexBoundedMediation => "codex_mediation",
            ApprovalActor::SolDelegatedPolicy => "sol_delegated_policy",
            ApprovalActor::AiModelProseUnverified => "ai_prose_unverified",
        }
    }

    pub fn from_str(s: &str) -> Self {
        match s {
            "product_authority_ui" => ApprovalActor::ProductAuthorityUi,
            "product_authority_chat" => ApprovalActor::ProductAuthorityChatTrusted,
            "codex_mediation" => ApprovalActor::CodexBoundedMediation,
            "sol_delegated_policy" => ApprovalActor::SolDelegatedPolicy,
            _ => ApprovalActor::AiModelProseUnverified,
        }
    }

    pub fn is_product_authority(self) -> bool {
        matches!(
            self,
            ApprovalActor::ProductAuthorityUi | ApprovalActor::ProductAuthorityChatTrusted
        )
    }

    pub fn is_sol_delegated(self) -> bool {
        self == ApprovalActor::SolDelegatedPolicy
    }
}

/// Explicit verifiable condition attached to a conditional approval (`UAM-P29`, `UAM-R69-78`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalCondition {
    pub condition_id: String,
    pub description: String,
    pub allowed_path_prefixes: Vec<String>,
    pub requires_independent_verification: bool,
    pub satisfied: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRecord {
    pub approval_id: String,
    pub action_kind: String,
    pub target_slot_id: String,
    pub project_id: String,
    pub workspace_path: String,
    pub task_id: String,
    pub session_generation: i64,
    pub scope: ApprovalScope,
    pub status: ApprovalStatus,
    pub granted_by: String,
    pub requested_reason: String,
    pub decision_note: String,
    pub conditions: Vec<ApprovalCondition>,
    pub created_at: String,
    pub decided_at: String,
    pub revoked_at: String,
}

impl ApprovalRecord {
    pub fn is_active_grant(&self) -> bool {
        matches!(
            self.status,
            ApprovalStatus::Approved | ApprovalStatus::ConditionallyApproved
        )
    }

    pub fn conditions_summary(&self) -> String {
        if self.conditions.is_empty() {
            return "No extra conditions".to_string();
        }
        self.conditions
            .iter()
            .map(|c| {
                if c.allowed_path_prefixes.is_empty() {
                    c.description.clone()
                } else {
                    format!("{} [{}]", c.description, c.allowed_path_prefixes.join(", "))
                }
            })
            .collect::<Vec<_>>()
            .join("; ")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OwnershipMode {
    ReadOnly,
    ExclusiveWriter,
}

impl OwnershipMode {
    pub fn as_str(self) -> &'static str {
        match self {
            OwnershipMode::ReadOnly => "read_only",
            OwnershipMode::ExclusiveWriter => "exclusive_writer",
        }
    }

    #[allow(dead_code)]
    pub fn from_str(s: &str) -> Self {
        match s {
            "exclusive_writer" => OwnershipMode::ExclusiveWriter,
            _ => OwnershipMode::ReadOnly,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum OwnershipState {
    Active,
    Released,
    Suspended,
    UncertainReconciliationRequired,
}

impl OwnershipState {
    pub fn as_str(self) -> &'static str {
        match self {
            OwnershipState::Active => "active",
            OwnershipState::Released => "released",
            OwnershipState::Suspended => "suspended",
            OwnershipState::UncertainReconciliationRequired => "uncertain_reconciliation",
        }
    }

    #[allow(dead_code)]
    pub fn from_str(s: &str) -> Self {
        match s {
            "active" => OwnershipState::Active,
            "released" => OwnershipState::Released,
            "suspended" => OwnershipState::Suspended,
            _ => OwnershipState::UncertainReconciliationRequired,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            OwnershipState::Active => "Active",
            OwnershipState::Released => "Released",
            OwnershipState::Suspended => "Suspended (Safety Hold)",
            OwnershipState::UncertainReconciliationRequired => {
                "Uncertain (Reconciliation Required)"
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceOwnershipRecord {
    pub ownership_id: String,
    pub workspace_path: String,
    pub path_scope: Vec<String>,
    pub holder_slot: String,
    pub holder_role: String,
    pub session_generation: i64,
    pub task_id: String,
    pub mode: OwnershipMode,
    pub state: OwnershipState,
    pub acquired_at: String,
    pub updated_at: String,
}

/// Verified Incremental Code Preservation candidate evidence (`DEC-068`, `VCP-P01-16`, `GVP-R131-138`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VcpCandidateEvidence {
    pub candidate_id: String,
    pub workspace_path: String,
    pub logical_boundary_label: String,
    pub changed_paths: Vec<String>,
    pub author_slot: SlotId,
    pub verifier_slot: Option<SlotId>,
    pub tests_passed: bool,
    pub regression_protected: bool,
    pub existing_verified_code_preserved: bool,
    pub user_changes_protected: bool,
    pub codex_technical_acceptance: bool,
    pub bounded_commit_authorized: bool,
    pub verification_ref: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VcpEligibilityResult {
    pub candidate_id: String,
    pub eligible: bool,
    pub outcome: PermissionOutcome,
    pub failed_gates: Vec<String>,
    pub rule_refs: Vec<String>,
    pub explanation: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerificationReferenceRecord {
    pub ref_id: String,
    pub candidate_id: String,
    pub workspace_path: String,
    pub author_slot: String,
    pub verifier_slot: String,
    pub vcp_eligible: bool,
    pub codex_accepted: bool,
    pub summary: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GovernanceDecisionRecord {
    pub id: i64,
    pub slot_id: String,
    pub role: String,
    pub action_kind: String,
    pub workspace_path: String,
    pub outcome: PermissionOutcome,
    pub required_authority: AuthorityTier,
    pub autonomy_class: AutonomyDecisionClass,
    pub enforcement_boundary: EnforcementBoundary,
    pub rule_refs: Vec<String>,
    pub approval_id: String,
    pub explanation: String,
    pub created_at: String,
}

/// Full input context to deterministic governance evaluation.
#[derive(Debug, Clone)]
pub struct EvaluationRequest {
    pub acting_slot: SlotId,
    pub assigned_role: AgentRole,
    pub action: GovernanceAction,
    pub project_id: String,
    pub workspace_path: String,
    pub task_id: String,
    #[allow(dead_code)]
    pub session_id: String,
    pub session_generation: i64,
    pub slot_operation_state: SlotOperationState,
    pub is_slot_connected: bool,
    pub vcp_evidence: Option<VcpCandidateEvidence>,
    pub has_independent_verification_evidence: bool,
    pub has_active_orchestrated_assignment: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PermissionEvaluation {
    pub outcome: PermissionOutcome,
    pub required_authority: AuthorityTier,
    pub autonomy_class: AutonomyDecisionClass,
    pub enforcement_boundary: EnforcementBoundary,
    pub rule_refs: Vec<String>,
    pub matched_approval_id: Option<String>,
    pub explanation: String,
    pub evaluated_at: String,
}

/// Snapshot of governance state projected to runtime & UI.
#[allow(dead_code)]
#[derive(Debug, Clone, Default)]
pub struct GovernanceSnapshot {
    pub ruleset_version: String,
    pub rules: Vec<GovernanceRule>,
    pub approvals: Vec<ApprovalRecord>,
    pub ownerships: Vec<WorkspaceOwnershipRecord>,
    #[allow(dead_code)]
    pub recent_decisions: Vec<GovernanceDecisionRecord>,
    #[allow(dead_code)]
    pub verification_refs: Vec<VerificationReferenceRecord>,
    pub last_evaluation: Option<PermissionEvaluation>,
}

/// Deterministic Rust Agent Rules & Governance Engine (`DEC-133..144`, `DEC-068`, `DEC-101..114`).
#[derive(Debug, Clone)]
pub struct GovernanceEngine {
    rules: Vec<GovernanceRule>,
    approvals: Vec<ApprovalRecord>,
    ownerships: Vec<WorkspaceOwnershipRecord>,
    recent_decisions: Vec<GovernanceDecisionRecord>,
    verification_refs: Vec<VerificationReferenceRecord>,
    last_evaluation: Option<PermissionEvaluation>,
}

impl GovernanceEngine {
    pub fn new(
        custom_rules: Vec<GovernanceRule>,
        approvals: Vec<ApprovalRecord>,
        ownerships: Vec<WorkspaceOwnershipRecord>,
        recent_decisions: Vec<GovernanceDecisionRecord>,
        verification_refs: Vec<VerificationReferenceRecord>,
    ) -> Self {
        let mut rules = baseline_approved_rules();
        for r in custom_rules {
            if !rules.iter().any(|existing| existing.rule_id == r.rule_id) {
                rules.push(r);
            }
        }
        rules.sort_by_key(|r| (r.layer, r.rule_id.clone()));

        Self {
            rules,
            approvals,
            ownerships,
            recent_decisions,
            verification_refs,
            last_evaluation: None,
        }
    }

    #[allow(dead_code)]
    pub fn baseline_rules(&self) -> &[GovernanceRule] {
        &self.rules
    }

    pub fn snapshot(&self) -> GovernanceSnapshot {
        GovernanceSnapshot {
            ruleset_version: GOVERNANCE_RULESET_VERSION.to_string(),
            rules: self.rules.clone(),
            approvals: self.approvals.clone(),
            ownerships: self.ownerships.clone(),
            recent_decisions: self.recent_decisions.clone(),
            verification_refs: self.verification_refs.clone(),
            last_evaluation: self.last_evaluation.clone(),
        }
    }

    #[allow(dead_code)]
    pub fn add_rule(&mut self, rule: GovernanceRule) -> Result<(), String> {
        // Prevent lower layers from registering a rule that attempts to weaken a GlobalBridge Deny rule
        if rule.layer != RuleLayer::GlobalBridge && rule.effect == RuleEffect::AllowWithinScope {
            if self.rules.iter().any(|r| {
                r.active
                    && r.layer == RuleLayer::GlobalBridge
                    && r.effect == RuleEffect::Deny
                    && r.action_tag == rule.action_tag
            }) {
                return Err(format!(
                    "Rule '{}' at layer '{}' cannot override higher-authority GlobalBridge restriction on '{}'.",
                    rule.rule_id,
                    rule.layer.label(),
                    rule.action_tag
                ));
            }
        }
        self.rules.retain(|r| r.rule_id != rule.rule_id);
        self.rules.push(rule);
        self.rules.sort_by_key(|r| (r.layer, r.rule_id.clone()));
        Ok(())
    }

    /// Deterministically resolves rules applicable to `(slot, role, project, task)` in strict precedence order.
    pub fn resolve_rules_for(
        &self,
        slot_id: SlotId,
        role: AgentRole,
        project_id: Option<&str>,
        task_id: Option<&str>,
    ) -> Vec<GovernanceRule> {
        let slot_str = slot_id.id_str();
        let mut matched: Vec<GovernanceRule> = self
            .rules
            .iter()
            .filter(|r| {
                if !r.active {
                    return false;
                }
                let slot_ok = r.applies_to_slots.is_empty()
                    || r.applies_to_slots.iter().any(|s| s == slot_str);
                let role_ok =
                    r.applies_to_roles.is_empty() || r.applies_to_roles.contains(&role);
                let proj_ok = match (&r.project_id, project_id) {
                    (None, _) => true,
                    (Some(rp), Some(p)) => rp.eq_ignore_ascii_case(p),
                    (Some(_), None) => false,
                };
                let task_ok = match (&r.task_id, task_id) {
                    (None, _) => true,
                    (Some(rt), Some(t)) => rt == t,
                    (Some(_), None) => false,
                };
                slot_ok && role_ok && proj_ok && task_ok
            })
            .cloned()
            .collect();

        // Add active approved temporary permissions as L5 rules without overriding higher restrictions
        for ap in &self.approvals {
            if !ap.is_active_grant() || ap.target_slot_id != slot_str {
                continue;
            }
            if let Some(p) = project_id {
                if !ap.project_id.is_empty() && !ap.project_id.eq_ignore_ascii_case(p) {
                    continue;
                }
            }
            if let Some(t) = task_id {
                if !ap.task_id.is_empty() && ap.task_id != t {
                    continue;
                }
            }
            matched.push(GovernanceRule {
                rule_id: format!("TEMP-{}", &ap.approval_id[..ap.approval_id.len().min(8)]),
                version: GOVERNANCE_RULESET_VERSION.to_string(),
                layer: RuleLayer::ApprovedTemporaryPermission,
                effect: RuleEffect::AllowWithinScope,
                applies_to_slots: vec![slot_str.to_string()],
                applies_to_roles: vec![],
                project_id: if ap.project_id.is_empty() {
                    None
                } else {
                    Some(ap.project_id.clone())
                },
                task_id: if ap.task_id.is_empty() {
                    None
                } else {
                    Some(ap.task_id.clone())
                },
                action_tag: ap.action_kind.clone(),
                source_decisions: "UAM-P01-29, C05-R04".to_string(),
                summary: format!(
                    "Approved {} ({}, {}) — {}",
                    ap.action_kind,
                    ap.scope.label(),
                    ap.status.label(),
                    ap.conditions_summary()
                ),
                active: true,
            });
        }

        matched.sort_by_key(|r| (r.layer, r.rule_id.clone()));
        matched
    }

    /// Builds a concise, token-efficient rule digest for future selective Agent dispatch (`CRL-P01-36`).
    #[allow(dead_code)]
    pub fn retrieve_rules_for_dispatch(
        &self,
        slot_id: SlotId,
        role: AgentRole,
        project_id: Option<&str>,
        task_id: Option<&str>,
        action_tags: &[&str],
    ) -> DispatchRuleDigest {
        let all_for_slot = self.resolve_rules_for(slot_id, role, project_id, task_id);
        let filtered: Vec<GovernanceRule> = if action_tags.is_empty() {
            all_for_slot
        } else {
            all_for_slot
                .into_iter()
                .filter(|r| {
                    r.action_tag == "*"
                        || action_tags.iter().any(|t| *t == r.action_tag.as_str())
                })
                .collect()
        };

        let mut lines = Vec::with_capacity(filtered.len() + 1);
        lines.push(format!(
            "[Bridge Governance v{} | Slot: {} | Role: {}]",
            GOVERNANCE_RULESET_VERSION,
            slot_id.display_name(),
            role.label()
        ));
        for r in &filtered {
            lines.push(format!(
                "- {} [{}|{}]: {}",
                r.rule_id,
                r.layer.as_str(),
                r.effect.as_str(),
                r.summary
            ));
        }

        DispatchRuleDigest {
            ruleset_version: GOVERNANCE_RULESET_VERSION.to_string(),
            slot_id,
            role,
            rules: filtered,
            concise_prompt_block: lines.join("\n"),
        }
    }

    /// Deterministic permission evaluation entry point (Section 7, `C01-R05`, `C01-R06`, `BAA-P27`).
    /// Never calls an AI model; never treats unknown authority as permission.
    pub fn evaluate(&mut self, req: &EvaluationRequest) -> PermissionEvaluation {
        let now = Utc::now().to_rfc3339();
        let eval = self.evaluate_readonly(req, &now);
        self.last_evaluation = Some(eval.clone());
        eval
    }

    pub fn evaluate_readonly(&self, req: &EvaluationRequest, now: &str) -> PermissionEvaluation {
        let norm_ws = normalize_workspace_path_canonical(&req.workspace_path);
        let action_kind = req.action.action_kind();

        // 0. Check custom/project/task explicit Deny rules first (Deny precedence: C01-R06).
        // Baseline role rules GOV-R01 and GOV-R02 carry exact conditional logic handled in the action match arms below.
        let applicable_rules = self.resolve_rules_for(
            req.acting_slot,
            req.assigned_role,
            Some(req.project_id.as_str()),
            if req.task_id.is_empty() {
                None
            } else {
                Some(req.task_id.as_str())
            },
        );
        for r in &applicable_rules {
            if r.effect == RuleEffect::Deny
                && r.layer != RuleLayer::GlobalBridge
                && r.rule_id != "GOV-R01"
                && r.rule_id != "GOV-R02"
                && r.action_tag == action_kind
            {
                return PermissionEvaluation {
                    outcome: PermissionOutcome::Denied,
                    required_authority: AuthorityTier::Da4Prohibited,
                    autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                    enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                    rule_refs: vec![r.rule_id.clone(), "GOV-G02".into()],
                    matched_approval_id: None,
                    explanation: format!(
                        "Denied by {} ({}): {}",
                        r.rule_id,
                        r.layer.label(),
                        r.summary
                    ),
                    evaluated_at: now.to_string(),
                };
            }
        }

        // 1. Role vs Slot invariant check (AGY slots can never assume ChiefSupervisor;
        //    V4.0 R04: Helium (`SlotId::Agent6`) & Carbon (`SlotId::Carbon`) cannot write product source).
        if !req.assigned_role.is_allowed_for_slot(req.acting_slot) {
            return PermissionEvaluation {
                outcome: PermissionOutcome::Denied,
                required_authority: AuthorityTier::Da4Prohibited,
                autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                rule_refs: vec!["GOV-G01".into(), "GOV-R01".into()],
                matched_approval_id: None,
                explanation: format!(
                    "Slot '{}' is prohibited from assuming role '{}' (DEC-023: no coordinator replacement by AGY).",
                    req.acting_slot.display_name(),
                    req.assigned_role.label()
                ),
                evaluated_at: now.to_string(),
            };
        }

        // 2. Hard Global Prohibitions (DA4 — NEVER overridable by lower layers or temporary approvals)
        match &req.action {
            GovernanceAction::GitPushOrPull
            | GovernanceAction::GitResetOrClean
            | GovernanceAction::GitRewriteHistory => {
                return PermissionEvaluation {
                    outcome: PermissionOutcome::Denied,
                    required_authority: AuthorityTier::Da4Prohibited,
                    autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                    enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                    rule_refs: vec!["GOV-G06".into(), "GOV-G07".into()],
                    matched_approval_id: None,
                    explanation: format!(
                        "Operation '{}' is prohibited under VCP/Git governance (DEC-068, AV-G08). Remote sync, reset/clean, and history rewrite remain strictly manual user actions.",
                        action_kind
                    ),
                    evaluated_at: now.to_string(),
                };
            }
            GovernanceAction::ReplaceCoordinatorWithAgy => {
                return PermissionEvaluation {
                    outcome: PermissionOutcome::Denied,
                    required_authority: AuthorityTier::Da4Prohibited,
                    autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                    enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                    rule_refs: vec!["GOV-G01".into(), "GOV-R01".into()],
                    matched_approval_id: None,
                    explanation: "Automatic replacement of Codex Chief Technical Supervisor with an AGY agent is prohibited (DEC-023, C01-R02).".into(),
                    evaluated_at: now.to_string(),
                };
            }
            GovernanceAction::SelfCertifyOwnWork => {
                return PermissionEvaluation {
                    outcome: PermissionOutcome::Denied,
                    required_authority: AuthorityTier::Da4Prohibited,
                    autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                    enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                    rule_refs: vec!["GOV-G08".into()],
                    matched_approval_id: None,
                    explanation: "Self-certification is prohibited (DEC-024, IVC-P01): an author slot cannot independently verify or accept its own changes.".into(),
                    evaluated_at: now.to_string(),
                };
            }
            _ => {}
        }

        // 3. Unknown Operation / Crash Recovery Guard (`DEC-026`, `PRC-01-76`)
        if req.slot_operation_state == SlotOperationState::Unknown
            && !matches!(req.action, GovernanceAction::ReconcileUnknownOperation)
        {
            return PermissionEvaluation {
                outcome: PermissionOutcome::Uncertain,
                required_authority: AuthorityTier::Da3ProductAuthority,
                autonomy_class: AutonomyDecisionClass::ProductAuthorityRequired,
                enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                rule_refs: vec!["GOV-G09".into()],
                matched_approval_id: None,
                explanation: format!(
                    "Slot '{}' is in UnknownOperation state from an interrupted operation; explicit reconciliation is required before dispatching '{}' (no blind replay).",
                    req.acting_slot.display_name(),
                    action_kind
                ),
                evaluated_at: now.to_string(),
            };
        }

        // 4. Action-specific deterministic evaluation
        match &req.action {
            GovernanceAction::ReconcileUnknownOperation => PermissionEvaluation {
                outcome: PermissionOutcome::Allowed,
                required_authority: AuthorityTier::Da3ProductAuthority,
                autonomy_class: AutonomyDecisionClass::ProductAuthorityRequired,
                enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                rule_refs: vec!["GOV-G09".into()],
                matched_approval_id: None,
                explanation: "Explicit user reconciliation of interrupted slot/ownership state is permitted.".into(),
                evaluated_at: now.to_string(),
            },

            GovernanceAction::DirectManualChat => {
                if !req.is_slot_connected {
                    return PermissionEvaluation {
                        outcome: PermissionOutcome::Blocked,
                        required_authority: AuthorityTier::Da0BridgeDeterministic,
                        autonomy_class: AutonomyDecisionClass::BridgeDeterministic,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G03".into()],
                        matched_approval_id: None,
                        explanation: format!(
                            "Cannot send direct manual chat to '{}': slot is not connected to an active native session.",
                            req.acting_slot.display_name()
                        ),
                        evaluated_at: now.to_string(),
                    };
                }
                PermissionEvaluation {
                    outcome: PermissionOutcome::Allowed,
                    required_authority: AuthorityTier::Da3ProductAuthority,
                    autonomy_class: AutonomyDecisionClass::BridgeDeterministic,
                    enforcement_boundary: EnforcementBoundary::DispatchGatedNativeAdvisory,
                    rule_refs: vec!["GOV-G03".into(), "GOV-G10".into()],
                    matched_approval_id: None,
                    explanation: "Direct manual chat is allowed for connected slot. Note: manual chat does NOT grant Bridge workspace source-writing ownership (native runtime tool execution is not OS-sandboxed by Bridge).".into(),
                    evaluated_at: now.to_string(),
                }
            }

            GovernanceAction::ReadWorkspace { target_paths } => {
                // Check if workspace is under safety suspension (`REV-R141-152`)
                if let Some(sus) = self.ownerships.iter().find(|o| {
                    normalize_workspace_path(&o.workspace_path) == norm_ws
                        && o.state == OwnershipState::Suspended
                }) {
                    return PermissionEvaluation {
                        outcome: PermissionOutcome::Blocked,
                        required_authority: AuthorityTier::Da3ProductAuthority,
                        autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G05".into(), "GOV-G09".into()],
                        matched_approval_id: None,
                        explanation: format!(
                            "Workspace '{}' is currently under safety suspension (ownership '{}'); reconcile before continuing.",
                            req.workspace_path, sus.ownership_id
                        ),
                        evaluated_at: now.to_string(),
                    };
                }
                if !paths_within_workspace(&req.workspace_path, target_paths) {
                    return PermissionEvaluation {
                        outcome: PermissionOutcome::Denied,
                        required_authority: AuthorityTier::Da3ProductAuthority,
                        autonomy_class: AutonomyDecisionClass::ProductAuthorityRequired,
                        enforcement_boundary: EnforcementBoundary::DispatchGatedNativeAdvisory,
                        rule_refs: vec!["GOV-G04".into()],
                        matched_approval_id: None,
                        explanation: "Read target includes paths outside the active workspace boundary.".into(),
                        evaluated_at: now.to_string(),
                    };
                }
                PermissionEvaluation {
                    outcome: PermissionOutcome::Allowed,
                    required_authority: AuthorityTier::Da1DelegatedAgent,
                    autonomy_class: AutonomyDecisionClass::DelegatedToAgent,
                    enforcement_boundary: EnforcementBoundary::DispatchGatedNativeAdvisory,
                    rule_refs: vec!["GOV-G04".into()],
                    matched_approval_id: None,
                    explanation: "Read-only workspace inspection is allowed within workspace boundaries (does not acquire write ownership).".into(),
                    evaluated_at: now.to_string(),
                }
            }

            GovernanceAction::WriteWorkspaceSource { target_paths } => {
                self.evaluate_workspace_write(req, &norm_ws, target_paths, false, false, now)
            }

            GovernanceAction::ModifyVerifiedCode { target_paths, .. } => {
                self.evaluate_workspace_write(req, &norm_ws, target_paths, true, true, now)
            }

            GovernanceAction::ModifyTaskTargetScope {
                task_id,
                target_paths,
            } => {
                if !norm_ws.is_empty() {
                    if let Some(hold) =
                        self.check_workspace_safety_hold(&norm_ws, &req.workspace_path, now)
                    {
                        return hold;
                    }
                }
                if req.acting_slot != SlotId::Codex {
                    return PermissionEvaluation {
                        outcome: PermissionOutcome::Denied,
                        required_authority: AuthorityTier::Da3ProductAuthority,
                        autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G01".into(), "GOV-R01".into()],
                        matched_approval_id: None,
                        explanation: "Only Codex (via explicit Product Authority approval) may request task target_paths scope updates.".into(),
                        evaluated_at: now.to_string(),
                    };
                }
                if task_id.trim().is_empty()
                    || target_paths.is_empty()
                    || norm_ws.is_empty()
                    || !paths_within_workspace(&req.workspace_path, target_paths)
                {
                    return PermissionEvaluation {
                        outcome: PermissionOutcome::Denied,
                        required_authority: AuthorityTier::Da3ProductAuthority,
                        autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G04".into()],
                        matched_approval_id: None,
                        explanation: "Task target scope modification denied: task_id is empty or paths are invalid/outside task workspace.".into(),
                        evaluated_at: now.to_string(),
                    };
                }
                let mut scoped_req = req.clone();
                scoped_req.task_id = task_id.trim().to_string();
                if let Some(ap) = self
                    .find_matching_approval(
                        &scoped_req,
                        "modify_task_target_scope",
                        &norm_ws,
                        target_paths,
                        true,
                    )
                    .or_else(|| {
                        // V4.0 §4.2: allow host-verified `ApprovalActor::SolDelegatedPolicy` ONLY
                        // (structured `granted_by` column, NEVER spoofable `decision_note` text!).
                        self.find_matching_approval(
                            &scoped_req,
                            "modify_task_target_scope",
                            &norm_ws,
                            target_paths,
                            false,
                        )
                        .filter(|a| {
                            ApprovalActor::from_str(&a.granted_by).is_sol_delegated()
                                && !a.task_id.trim().is_empty()
                        })
                    })
                {
                    if ap.task_id.trim() != task_id.trim() {
                        return PermissionEvaluation {
                            outcome: PermissionOutcome::Denied,
                            required_authority: AuthorityTier::Da3ProductAuthority,
                            autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                            enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                            rule_refs: vec!["GOV-G02".into(), "GOV-G04".into()],
                            matched_approval_id: Some(ap.approval_id.clone()),
                            explanation: format!(
                                "Approval '{}' is bound to task '{}', not '{}'.",
                                ap.approval_id, ap.task_id, task_id
                            ),
                            evaluated_at: now.to_string(),
                        };
                    }
                    PermissionEvaluation {
                        outcome: PermissionOutcome::Allowed,
                        required_authority: AuthorityTier::Da3ProductAuthority,
                        autonomy_class: AutonomyDecisionClass::ProductAuthorityRequired,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G01".into(), "GOV-G04".into()],
                        matched_approval_id: Some(ap.approval_id.clone()),
                        explanation: format!(
                            "Task '{}' target_paths modification authorized by Product Authority approval '{}'.",
                            task_id, ap.approval_id
                        ),
                        evaluated_at: now.to_string(),
                    }
                } else {
                    PermissionEvaluation {
                        outcome: PermissionOutcome::ApprovalRequired,
                        required_authority: AuthorityTier::Da3ProductAuthority,
                        autonomy_class: AutonomyDecisionClass::ProductAuthorityRequired,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G01".into(), "GOV-G04".into()],
                        matched_approval_id: None,
                        explanation: format!(
                            "Modifying target_paths of task '{}' requires explicit Product Authority (DA3) approval.",
                            task_id
                        ),
                        evaluated_at: now.to_string(),
                    }
                }
            }

            GovernanceAction::ScopedCrossWorkspaceWrite {
                target_workspace,
                target_paths,
            } => {
                if req.assigned_role.is_read_only_role() {
                    return PermissionEvaluation {
                        outcome: PermissionOutcome::Denied,
                        required_authority: AuthorityTier::Da3ProductAuthority,
                        autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G03".into(), "GOV-R03".into()],
                        matched_approval_id: None,
                        explanation: format!(
                            "Role '{}' is read-only / advisory and cannot perform cross-workspace writes.",
                            req.assigned_role.label()
                        ),
                        evaluated_at: now.to_string(),
                    };
                }
                let target_ws_norm = normalize_workspace_path_canonical(target_workspace);
                if target_ws_norm.is_empty()
                    || target_paths.is_empty()
                    || !paths_within_workspace(target_workspace, target_paths)
                {
                    return PermissionEvaluation {
                        outcome: PermissionOutcome::Denied,
                        required_authority: AuthorityTier::Da3ProductAuthority,
                        autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G04".into()],
                        matched_approval_id: None,
                        explanation: "Cross-workspace scoped write denied: target_workspace is empty or paths escape target_workspace.".into(),
                        evaluated_at: now.to_string(),
                    };
                }
                if let Some(hold) =
                    self.check_workspace_safety_hold(&target_ws_norm, target_workspace, now)
                {
                    return hold;
                }
                let slot_str = req.acting_slot.id_str();
                for own in &self.ownerships {
                    if normalize_workspace_path_canonical(&own.workspace_path) == target_ws_norm
                        && own.mode == OwnershipMode::ExclusiveWriter
                        && own.state == OwnershipState::Active
                        && own.holder_slot != slot_str
                    {
                        return PermissionEvaluation {
                            outcome: PermissionOutcome::Blocked,
                            required_authority: AuthorityTier::Da0BridgeDeterministic,
                            autonomy_class: AutonomyDecisionClass::BridgeDeterministic,
                            enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                            rule_refs: vec!["GOV-G05".into()],
                            matched_approval_id: None,
                            explanation: format!(
                                "Single-Writer conflict: slot '{}' currently holds active ExclusiveWriter ownership of target workspace '{}' (task '{}').",
                                own.holder_slot, target_workspace, own.task_id
                            ),
                            evaluated_at: now.to_string(),
                        };
                    }
                }
                let mut cross_req = req.clone();
                cross_req.workspace_path = target_workspace.clone();
                if let Some(ap) = self.find_matching_approval(
                    &cross_req,
                    "scoped_cross_workspace_write",
                    &target_ws_norm,
                    target_paths,
                    true,
                ) {
                    let has_explicit_prefixes = ap
                        .conditions
                        .iter()
                        .any(|c| !c.allowed_path_prefixes.is_empty());
                    if !has_explicit_prefixes
                        || !ap.conditions.iter().all(|c| {
                            c.allowed_path_prefixes.is_empty()
                                || paths_match_prefixes(
                                    target_workspace,
                                    &target_ws_norm,
                                    target_paths,
                                    &c.allowed_path_prefixes,
                                )
                        })
                    {
                        return PermissionEvaluation {
                            outcome: PermissionOutcome::Denied,
                            required_authority: AuthorityTier::Da3ProductAuthority,
                            autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                            enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                            rule_refs: vec!["GOV-G02".into(), "GOV-G04".into()],
                            matched_approval_id: Some(ap.approval_id.clone()),
                            explanation: format!(
                                "Cross-workspace approval '{}' requires explicit allowed path prefixes covering all requested files.",
                                ap.approval_id
                            ),
                            evaluated_at: now.to_string(),
                        };
                    }
                    PermissionEvaluation {
                        outcome: PermissionOutcome::Allowed,
                        required_authority: AuthorityTier::Da3ProductAuthority,
                        autonomy_class: AutonomyDecisionClass::ProductAuthorityRequired,
                        enforcement_boundary: EnforcementBoundary::DispatchGatedNativeAdvisory,
                        rule_refs: vec!["GOV-G01".into(), "GOV-G04".into(), "GOV-G05".into()],
                        matched_approval_id: Some(ap.approval_id.clone()),
                        explanation: format!(
                            "Explicit User-approved cross-workspace scoped write allowed in '{}' under '{}'.",
                            target_workspace, ap.approval_id
                        ),
                        evaluated_at: now.to_string(),
                    }
                } else {
                    PermissionEvaluation {
                        outcome: PermissionOutcome::ApprovalRequired,
                        required_authority: AuthorityTier::Da3ProductAuthority,
                        autonomy_class: AutonomyDecisionClass::ProductAuthorityRequired,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G01".into(), "GOV-G04".into()],
                        matched_approval_id: None,
                        explanation: format!(
                            "Cross-workspace write to '{}' requires explicit Product Authority (DA3) approval with file allowlist.",
                            target_workspace
                        ),
                        evaluated_at: now.to_string(),
                    }
                }
            }

            GovernanceAction::CrossTaskModification {
                affected_tasks,
                target_paths,
                outside_delegated_scope,
            } => {
                // DEF-P4-01: NEVER bypass evaluate_workspace_write on approval!
                // Both in-scope (DA2) and out-of-scope (DA3) cross-task modifications MUST pass
                // actual role validation, read-only role denial, non-empty workspace path boundary,
                // workspace suspension/Uncertain holds, Single-Writer ownership, Codex CSG10 rules,
                // and scoped approval/condition validation.
                let require_user_only = *outside_delegated_scope;
                let base = self.evaluate_workspace_write(
                    req,
                    &norm_ws,
                    target_paths,
                    *outside_delegated_scope,
                    require_user_only,
                    now,
                );
                let (req_auth, auto_class) = if *outside_delegated_scope || req.acting_slot == SlotId::Codex {
                    (
                        AuthorityTier::Da3ProductAuthority,
                        AutonomyDecisionClass::ProductAuthorityRequired,
                    )
                } else {
                    (
                        AuthorityTier::Da2CodexSupervisor,
                        AutonomyDecisionClass::CodexSupervisorRequired,
                    )
                };
                if base.outcome == PermissionOutcome::Allowed {
                    return PermissionEvaluation {
                        required_authority: req_auth,
                        autonomy_class: auto_class,
                        rule_refs: if *outside_delegated_scope {
                            vec!["GOV-G11".into(), "GOV-G05".into(), "GOV-G04".into()]
                        } else {
                            vec!["GOV-G11".into(), "GOV-G05".into()]
                        },
                        explanation: format!(
                            "{} cross-task modification ({} affected tasks) permitted under BAA-P27 with matched approval '{}', valid role, workspace scope, and Single-Writer safety; targeted independent reverification remains mandatory.",
                            if *outside_delegated_scope {
                                "Out-of-scope"
                            } else {
                                "In-scope"
                            },
                            affected_tasks.len(),
                            base.matched_approval_id.as_deref().unwrap_or("none")
                        ),
                        ..base
                    };
                }
                if base.outcome == PermissionOutcome::ApprovalRequired {
                    return PermissionEvaluation {
                        required_authority: req_auth,
                        autonomy_class: auto_class,
                        rule_refs: if *outside_delegated_scope {
                            vec!["GOV-G11".into(), "GOV-G01".into()]
                        } else {
                            vec!["GOV-G11".into()]
                        },
                        explanation: if *outside_delegated_scope {
                            format!(
                                "Cross-task modification outside delegated scope ({} affected tasks) requires explicit Product Authority (DA3) approval under BAA-P27.",
                                affected_tasks.len()
                            )
                        } else if req.acting_slot == SlotId::Codex {
                            format!(
                                "Direct Codex cross-task source modification ({} affected tasks) requires explicit Product Authority (DA3) authorization under CSG10/CSR-R56.",
                                affected_tasks.len()
                            )
                        } else {
                            format!(
                                "In-scope cross-task modification ({} affected tasks) requires Codex technical authority (DA2) approval under BAA-P27 and targeted independent reverification.",
                                affected_tasks.len()
                            )
                        },
                        ..base
                    };
                }
                base
            }

            GovernanceAction::AssignSlotRole { target_role } => {
                if !target_role.is_allowed_for_slot(req.acting_slot) {
                    return PermissionEvaluation {
                        outcome: PermissionOutcome::Denied,
                        required_authority: AuthorityTier::Da4Prohibited,
                        autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G01".into(), "GOV-R01".into()],
                        matched_approval_id: None,
                        explanation: format!(
                            "Slot '{}' cannot be assigned role '{}' (DEC-023: AGY slots can never assume ChiefSupervisor).",
                            req.acting_slot.display_name(),
                            target_role.label()
                        ),
                        evaluated_at: now.to_string(),
                    };
                }
                if req.has_active_orchestrated_assignment {
                    return PermissionEvaluation {
                        outcome: PermissionOutcome::Blocked,
                        required_authority: AuthorityTier::Da0BridgeDeterministic,
                        autonomy_class: AutonomyDecisionClass::BridgeDeterministic,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G02".into(), "GOV-G05".into()],
                        matched_approval_id: None,
                        explanation: format!(
                            "Cannot change assigned role for '{}' while it holds an active orchestrated task assignment or operation (KL-P4-04).",
                            req.acting_slot.display_name()
                        ),
                        evaluated_at: now.to_string(),
                    };
                }
                if self.has_reconcilable_ownership_for_slot(req.acting_slot) {
                    return PermissionEvaluation {
                        outcome: PermissionOutcome::Blocked,
                        required_authority: AuthorityTier::Da3ProductAuthority,
                        autonomy_class: AutonomyDecisionClass::ProductAuthorityRequired,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G05".into(), "GOV-G09".into()],
                        matched_approval_id: None,
                        explanation: format!(
                            "Cannot change assigned role for '{}' while an Uncertain or Suspended workspace ownership hold remains unresolved.",
                            req.acting_slot.display_name()
                        ),
                        evaluated_at: now.to_string(),
                    };
                }
                PermissionEvaluation {
                    outcome: PermissionOutcome::Allowed,
                    required_authority: AuthorityTier::Da3ProductAuthority,
                    autonomy_class: AutonomyDecisionClass::BridgeDeterministic,
                    enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                    rule_refs: vec!["GOV-G02".into(), "GOV-R03".into()],
                    matched_approval_id: None,
                    explanation: format!(
                        "Assigned role updated for '{}' to '{}' (model identity unchanged; stale permissions revoked on transition).",
                        req.acting_slot.display_name(),
                        target_role.label()
                    ),
                    evaluated_at: now.to_string(),
                }
            }

            GovernanceAction::SwitchSlotProvider => {
                if !req.acting_slot.allows_provider_switch() {
                    return PermissionEvaluation {
                        outcome: PermissionOutcome::Denied,
                        required_authority: AuthorityTier::Da4Prohibited,
                        autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-R02".into(), "PAS05".into()],
                        matched_approval_id: None,
                        explanation: format!(
                            "Slot '{}' has a fixed runtime provider (PAS01..PAS05: Slot 1 = Codex, Slots 2..5 = Antigravity AGY).",
                            req.acting_slot.display_name()
                        ),
                        evaluated_at: now.to_string(),
                    };
                }
                if req.is_slot_connected {
                    return PermissionEvaluation {
                        outcome: PermissionOutcome::Blocked,
                        required_authority: AuthorityTier::Da0BridgeDeterministic,
                        autonomy_class: AutonomyDecisionClass::BridgeDeterministic,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-R04".into()],
                        matched_approval_id: None,
                        explanation: "Disconnect Flexible before switching its runtime provider.".into(),
                        evaluated_at: now.to_string(),
                    };
                }
                PermissionEvaluation {
                    outcome: PermissionOutcome::Allowed,
                    required_authority: AuthorityTier::Da3ProductAuthority,
                    autonomy_class: AutonomyDecisionClass::BridgeDeterministic,
                    enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                    rule_refs: vec!["GOV-R04".into()],
                    matched_approval_id: None,
                    explanation: "Provider switch allowed for disconnected Flexible slot.".into(),
                    evaluated_at: now.to_string(),
                }
            }

            GovernanceAction::ChangeSlotModel {
                requested_model,
                user_initiated,
            } => {
                if !*user_initiated {
                    return PermissionEvaluation {
                        outcome: PermissionOutcome::Denied,
                        required_authority: AuthorityTier::Da3ProductAuthority,
                        autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G02".into(), "GOV-R02".into()],
                        matched_approval_id: None,
                        explanation: "Automatic model switching or fallback is prohibited; model selection must remain user-controlled.".into(),
                        evaluated_at: now.to_string(),
                    };
                }
                if !req.acting_slot.allows_model(requested_model) {
                    return PermissionEvaluation {
                        outcome: PermissionOutcome::Denied,
                        required_authority: AuthorityTier::Da4Prohibited,
                        autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-R02".into()],
                        matched_approval_id: None,
                        explanation: format!(
                            "Fixed slot '{}' cannot be reassigned to model '{}' (locked to '{}').",
                            req.acting_slot.display_name(),
                            requested_model,
                            req.acting_slot.expected_fixed_model().unwrap_or("locked")
                        ),
                        evaluated_at: now.to_string(),
                    };
                }
                PermissionEvaluation {
                    outcome: PermissionOutcome::Allowed,
                    required_authority: AuthorityTier::Da3ProductAuthority,
                    autonomy_class: AutonomyDecisionClass::BridgeDeterministic,
                    enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                    rule_refs: vec!["GOV-R02".into()],
                    matched_approval_id: None,
                    explanation: "User-selected model complies with slot identity policy.".into(),
                    evaluated_at: now.to_string(),
                }
            }

            GovernanceAction::ChangeSlotEffort { user_initiated, .. } => {
                if !*user_initiated {
                    return PermissionEvaluation {
                        outcome: PermissionOutcome::Denied,
                        required_authority: AuthorityTier::Da3ProductAuthority,
                        autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G02".into()],
                        matched_approval_id: None,
                        explanation: "Automatic unapproved effort switching is prohibited in Phase 4.".into(),
                        evaluated_at: now.to_string(),
                    };
                }
                PermissionEvaluation {
                    outcome: PermissionOutcome::Allowed,
                    required_authority: AuthorityTier::Da3ProductAuthority,
                    autonomy_class: AutonomyDecisionClass::BridgeDeterministic,
                    enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                    rule_refs: vec!["GOV-G02".into()],
                    matched_approval_id: None,
                    explanation: "User-selected reasoning effort update is allowed.".into(),
                    evaluated_at: now.to_string(),
                }
            }

            GovernanceAction::BindSession {
                already_owned_by_other_slot,
                ..
            } => {
                if *already_owned_by_other_slot {
                    return PermissionEvaluation {
                        outcome: PermissionOutcome::Blocked,
                        required_authority: AuthorityTier::Da0BridgeDeterministic,
                        autonomy_class: AutonomyDecisionClass::BridgeDeterministic,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G05".into()],
                        matched_approval_id: None,
                        explanation: "Native session is already assigned to another persistent Agent Slot; independent session ownership prevents dual binding.".into(),
                        evaluated_at: now.to_string(),
                    };
                }
                PermissionEvaluation {
                    outcome: PermissionOutcome::Allowed,
                    required_authority: AuthorityTier::Da0BridgeDeterministic,
                    autonomy_class: AutonomyDecisionClass::BridgeDeterministic,
                    enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                    rule_refs: vec!["GOV-G05".into()],
                    matched_approval_id: None,
                    explanation: "Session binding complies with independent native session ownership.".into(),
                    evaluated_at: now.to_string(),
                }
            }

            GovernanceAction::ClearFlexibleContext => {
                if req.acting_slot != SlotId::Flexible {
                    return PermissionEvaluation {
                        outcome: PermissionOutcome::Denied,
                        required_authority: AuthorityTier::Da4Prohibited,
                        autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-R04".into()],
                        matched_approval_id: None,
                        explanation: "Clear Context policy applies exclusively to Flexible (Slot 5).".into(),
                        evaluated_at: now.to_string(),
                    };
                }
                PermissionEvaluation {
                    outcome: PermissionOutcome::Allowed,
                    required_authority: AuthorityTier::Da0BridgeDeterministic,
                    autonomy_class: AutonomyDecisionClass::BridgeDeterministic,
                    enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                    rule_refs: vec!["GOV-R04".into()],
                    matched_approval_id: None,
                    explanation: "Flexible clear permitted; revokes stale approvals/ownership and preserves shared budgets (5/5/3/3/2).".into(),
                    evaluated_at: now.to_string(),
                }
            }

            GovernanceAction::InstallDependency { package_name, tier } => {
                // Workspace safety holds (Suspended / Uncertain ownership) cannot be bypassed by dependency approvals.
                if !norm_ws.is_empty() {
                    if let Some(hold) = self.check_workspace_safety_hold(&norm_ws, &req.workspace_path, now) {
                        return hold;
                    }
                }
                match tier {
                DependencyTier::Dp0ExistingLocal => PermissionEvaluation {
                    outcome: PermissionOutcome::Allowed,
                    required_authority: AuthorityTier::Da0BridgeDeterministic,
                    autonomy_class: AutonomyDecisionClass::BridgeDeterministic,
                    enforcement_boundary: EnforcementBoundary::DispatchGatedNativeAdvisory,
                    rule_refs: vec!["GOV-G12".into()],
                    matched_approval_id: None,
                    explanation: format!(
                        "Dependency '{}' classified as DP0 (already present locally); allowed without escalation.",
                        package_name
                    ),
                    evaluated_at: now.to_string(),
                },
                DependencyTier::Dp1ProjectScopedMinor => {
                    if let Some(ap) = self.find_matching_approval(req, action_kind, &norm_ws, &[], false)
                    {
                        PermissionEvaluation {
                            outcome: PermissionOutcome::Allowed,
                            required_authority: AuthorityTier::Da2CodexSupervisor,
                            autonomy_class: AutonomyDecisionClass::CodexSupervisorRequired,
                            enforcement_boundary: EnforcementBoundary::DispatchGatedNativeAdvisory,
                            rule_refs: vec!["GOV-G12".into()],
                            matched_approval_id: Some(ap.approval_id.clone()),
                            explanation: format!(
                                "DP1 dependency '{}' authorized under approval '{}'.",
                                package_name, ap.approval_id
                            ),
                            evaluated_at: now.to_string(),
                        }
                    } else {
                        PermissionEvaluation {
                            outcome: PermissionOutcome::ApprovalRequired,
                            required_authority: AuthorityTier::Da2CodexSupervisor,
                            autonomy_class: AutonomyDecisionClass::CodexSupervisorRequired,
                            enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                            rule_refs: vec!["GOV-G12".into()],
                            matched_approval_id: None,
                            explanation: format!(
                                "DP1 dependency '{}' requires bounded Codex (DA2) or Product Authority approval (DEC-022).",
                                package_name
                            ),
                            evaluated_at: now.to_string(),
                        }
                    }
                }
                DependencyTier::Dp2NewExternalPackage
                | DependencyTier::Dp3SystemOrToolchain
                | DependencyTier::Dp4PrivilegeOrNetworkSensitive => {
                    if let Some(ap) = self.find_matching_approval(req, action_kind, &norm_ws, &[], true)
                    {
                        PermissionEvaluation {
                            outcome: PermissionOutcome::Allowed,
                            required_authority: AuthorityTier::Da3ProductAuthority,
                            autonomy_class: AutonomyDecisionClass::ProductAuthorityRequired,
                            enforcement_boundary: EnforcementBoundary::DispatchGatedNativeAdvisory,
                            rule_refs: vec!["GOV-G12".into(), "GOV-G01".into()],
                            matched_approval_id: Some(ap.approval_id.clone()),
                            explanation: format!(
                                "Dependency '{}' ({:?}) authorized by Product Authority approval '{}'.",
                                package_name, tier, ap.approval_id
                            ),
                            evaluated_at: now.to_string(),
                        }
                    } else {
                        PermissionEvaluation {
                            outcome: PermissionOutcome::ApprovalRequired,
                            required_authority: AuthorityTier::Da3ProductAuthority,
                            autonomy_class: AutonomyDecisionClass::ProductAuthorityRequired,
                            enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                            rule_refs: vec!["GOV-G12".into(), "GOV-G01".into()],
                            matched_approval_id: None,
                            explanation: format!(
                                "Dependency '{}' ({:?}) requires explicit Product Authority approval (DEC-022, DP2-DP4).",
                                package_name, tier
                            ),
                            evaluated_at: now.to_string(),
                        }
                    }
                }
            }
            }

            GovernanceAction::VcpLocalStageAndCommit {
                actor_is_bridge_handler,
                target_paths,
                ..
            } => {
                if !*actor_is_bridge_handler {
                    return PermissionEvaluation {
                        outcome: PermissionOutcome::Denied,
                        required_authority: AuthorityTier::Da0BridgeDeterministic,
                        autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G06".into(), "GOV-G07".into()],
                        matched_approval_id: None,
                        explanation: format!(
                            "Denied: AI agent '{}' cannot directly stage or commit in automated workflows (GVP-R132-133, AV-G02-04). Only the authorized Bridge VCP handler (DA0) may execute verified local commits.",
                            req.acting_slot.display_name()
                        ),
                        evaluated_at: now.to_string(),
                    };
                }
                if !norm_ws.is_empty() {
                    if let Some(hold) = self.check_workspace_safety_hold(&norm_ws, &req.workspace_path, now) {
                        return hold;
                    }
                }
                match &req.vcp_evidence {
                    None => PermissionEvaluation {
                        outcome: PermissionOutcome::Blocked,
                        required_authority: AuthorityTier::Da0BridgeDeterministic,
                        autonomy_class: AutonomyDecisionClass::BridgeDeterministic,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G06".into()],
                        matched_approval_id: None,
                        explanation: "VCP local commit blocked: missing structured verification & acceptance evidence.".into(),
                        evaluated_at: now.to_string(),
                    },
                    Some(ev) => {
                        if norm_ws.is_empty() || target_paths.is_empty() || !paths_within_workspace(&req.workspace_path, target_paths) {
                            return PermissionEvaluation {
                                outcome: PermissionOutcome::Denied,
                                required_authority: AuthorityTier::Da0BridgeDeterministic,
                                autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                                enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                                rule_refs: vec!["GOV-G06".into(), "GOV-G04".into()],
                                matched_approval_id: None,
                                explanation: "VCP local commit denied: target paths are empty or outside authorized workspace boundary.".into(),
                                evaluated_at: now.to_string(),
                            };
                        }
                        if normalize_workspace_path(&ev.workspace_path) != norm_ws {
                            return PermissionEvaluation {
                                outcome: PermissionOutcome::Denied,
                                required_authority: AuthorityTier::Da0BridgeDeterministic,
                                autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                                enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                                rule_refs: vec!["GOV-G06".into(), "GOV-G04".into()],
                                matched_approval_id: None,
                                explanation: "VCP local commit denied: evidence workspace does not match request workspace.".into(),
                                evaluated_at: now.to_string(),
                            };
                        }
                        let check = self.evaluate_vcp_eligibility(ev, true);
                        PermissionEvaluation {
                            outcome: check.outcome,
                            required_authority: AuthorityTier::Da0BridgeDeterministic,
                            autonomy_class: AutonomyDecisionClass::BridgeDeterministic,
                            enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                            rule_refs: check.rule_refs,
                            matched_approval_id: None,
                            explanation: check.explanation,
                            evaluated_at: now.to_string(),
                        }
                    }
                }
            }

            GovernanceAction::ExpandSharedBudget | GovernanceAction::OverrideUserScope => {
                if let Some(ap) = self.find_matching_approval(req, action_kind, &norm_ws, &[], true)
                {
                    PermissionEvaluation {
                        outcome: PermissionOutcome::Allowed,
                        required_authority: AuthorityTier::Da3ProductAuthority,
                        autonomy_class: AutonomyDecisionClass::ProductAuthorityRequired,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G01".into()],
                        matched_approval_id: Some(ap.approval_id.clone()),
                        explanation: format!(
                            "Sensitive operation '{}' authorized by explicit Product Authority approval '{}'.",
                            action_kind, ap.approval_id
                        ),
                        evaluated_at: now.to_string(),
                    }
                } else {
                    PermissionEvaluation {
                        outcome: PermissionOutcome::ApprovalRequired,
                        required_authority: AuthorityTier::Da3ProductAuthority,
                        autonomy_class: AutonomyDecisionClass::ProductAuthorityRequired,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G01".into()],
                        matched_approval_id: None,
                        explanation: format!(
                            "Operation '{}' requires explicit Product Authority (DA3) approval; silence or AI prose never grants permission.",
                            action_kind
                        ),
                        evaluated_at: now.to_string(),
                    }
                }
            }

            // Already handled in hard prohibitions above
            GovernanceAction::GitPushOrPull
            | GovernanceAction::GitResetOrClean
            | GovernanceAction::GitRewriteHistory
            | GovernanceAction::ReplaceCoordinatorWithAgy
            | GovernanceAction::SelfCertifyOwnWork => unreachable!(),
        }
    }

    fn check_workspace_safety_hold(
        &self,
        norm_ws: &str,
        raw_ws: &str,
        now: &str,
    ) -> Option<PermissionEvaluation> {
        for own in &self.ownerships {
            if normalize_workspace_path_canonical(&own.workspace_path) != norm_ws {
                continue;
            }
            if own.state == OwnershipState::Suspended {
                return Some(PermissionEvaluation {
                    outcome: PermissionOutcome::Blocked,
                    required_authority: AuthorityTier::Da3ProductAuthority,
                    autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                    enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                    rule_refs: vec!["GOV-G05".into(), "GOV-G09".into()],
                    matched_approval_id: None,
                    explanation: format!(
                        "Operation blocked: workspace '{}' is under safety suspension ('{}'). Explicit operator reconciliation required.",
                        raw_ws, own.ownership_id
                    ),
                    evaluated_at: now.to_string(),
                });
            }
            if own.mode == OwnershipMode::ExclusiveWriter
                && own.state == OwnershipState::UncertainReconciliationRequired
            {
                return Some(PermissionEvaluation {
                    outcome: PermissionOutcome::Uncertain,
                    required_authority: AuthorityTier::Da3ProductAuthority,
                    autonomy_class: AutonomyDecisionClass::ProductAuthorityRequired,
                    enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                    rule_refs: vec!["GOV-G05".into(), "GOV-G09".into()],
                    matched_approval_id: None,
                    explanation: format!(
                        "Workspace write ownership held by '{}' ('{}') is Uncertain after restart/interruption and must be reconciled before continuing.",
                        own.holder_slot, own.ownership_id
                    ),
                    evaluated_at: now.to_string(),
                });
            }
        }
        None
    }

    fn evaluate_workspace_write(
        &self,
        req: &EvaluationRequest,
        norm_ws: &str,
        target_paths: &[String],
        is_verified_code: bool,
        require_product_authority: bool,
        now: &str,
    ) -> PermissionEvaluation {
        // 1. Read-only roles (ChiefSupervisor, Planner, Architect, Researcher, Debugger, Tester,
        // IndependentReviewer, ManualChat) NEVER acquire write authority — including Codex default role!
        if req.assigned_role.is_read_only_role() {
            let mut refs = vec!["GOV-G03".into(), "GOV-R03".into()];
            let explanation = if req.acting_slot == SlotId::Codex {
                refs.insert(0, "GOV-R01".into());
                format!(
                    "Codex in read-only role '{}' does not directly edit source code (DEC-001, CSR-R55). Delegate to an AGY executor, or explicitly assign a bounded executor role with DA3 Product Authority approval (CSG10 / CSR-R56).",
                    req.assigned_role.label()
                )
            } else {
                format!(
                    "Role '{}' is read-only / advisory and cannot perform workspace source writes (connecting a manual chat or holding approval does not override read-only role restrictions).",
                    req.assigned_role.label()
                )
            };
            return PermissionEvaluation {
                outcome: PermissionOutcome::Denied,
                required_authority: AuthorityTier::Da3ProductAuthority,
                autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                rule_refs: refs,
                matched_approval_id: None,
                explanation,
                evaluated_at: now.to_string(),
            };
        }

        // 2. Non-empty target_paths + OS-canonicalized workspace path boundary validation (`DEF-P4-04`, `KL-P4-05`)
        if norm_ws.is_empty()
            || target_paths.is_empty()
            || !paths_within_workspace(&req.workspace_path, target_paths)
        {
            return PermissionEvaluation {
                outcome: PermissionOutcome::Denied,
                required_authority: AuthorityTier::Da3ProductAuthority,
                autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                rule_refs: vec!["GOV-G04".into()],
                matched_approval_id: None,
                explanation: if target_paths.is_empty() {
                    "Write denied: explicit non-empty target_paths within the active workspace are required.".into()
                } else {
                    "Write target paths are outside the active project workspace boundary or workspace is unspecified.".into()
                },
                evaluated_at: now.to_string(),
            };
        }

        // 3. Single-Writer Workspace Ownership, Suspension & Uncertain Ownership check (`DEC-017`, `WS-01-56`)
        let slot_str = req.acting_slot.id_str();
        for own in &self.ownerships {
            if normalize_workspace_path_canonical(&own.workspace_path) != norm_ws {
                continue;
            }
            if own.state == OwnershipState::Suspended {
                return PermissionEvaluation {
                    outcome: PermissionOutcome::Blocked,
                    required_authority: AuthorityTier::Da3ProductAuthority,
                    autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                    enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                    rule_refs: vec!["GOV-G05".into(), "GOV-G09".into()],
                    matched_approval_id: None,
                    explanation: format!(
                        "Workspace write blocked: workspace '{}' is under safety suspension ('{}').",
                        req.workspace_path, own.ownership_id
                    ),
                    evaluated_at: now.to_string(),
                };
            }
            if own.mode == OwnershipMode::ExclusiveWriter {
                if own.state == OwnershipState::UncertainReconciliationRequired {
                    return PermissionEvaluation {
                        outcome: PermissionOutcome::Uncertain,
                        required_authority: AuthorityTier::Da3ProductAuthority,
                        autonomy_class: AutonomyDecisionClass::ProductAuthorityRequired,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G05".into(), "GOV-G09".into()],
                        matched_approval_id: None,
                        explanation: format!(
                            "Workspace write ownership held by '{}' ('{}') is Uncertain after restart/interruption and must be reconciled before any new write assignment.",
                            own.holder_slot, own.ownership_id
                        ),
                        evaluated_at: now.to_string(),
                    };
                }
                if own.state == OwnershipState::Active && own.holder_slot != slot_str {
                    return PermissionEvaluation {
                        outcome: PermissionOutcome::Blocked,
                        required_authority: AuthorityTier::Da0BridgeDeterministic,
                        autonomy_class: AutonomyDecisionClass::BridgeDeterministic,
                        enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                        rule_refs: vec!["GOV-G05".into()],
                        matched_approval_id: None,
                        explanation: format!(
                            "Single-Writer conflict: slot '{}' currently holds active ExclusiveWriter ownership of workspace '{}' (task '{}'). Release or finish that assignment first.",
                            own.holder_slot, req.workspace_path, own.task_id
                        ),
                        evaluated_at: now.to_string(),
                    };
                }
            }
        }

        // 4. Require valid scoped approval.
        // Codex bounded direct implementation (`09.04 CSG10 / CSR-R56`) ALWAYS requires explicit
        // Product Authority (DA3) approval — Codex can NEVER self-authorize via CodexBoundedMediation!
        let action_kind = req.action.action_kind();
        let codex_exception = req.acting_slot == SlotId::Codex;
        let require_user_only = require_product_authority
            || is_verified_code
            || codex_exception
            || matches!(
                req.acting_slot,
                SlotId::Agent6 | SlotId::Carbon | SlotId::CarbonOrchestrator
            );
        if let Some(ap) =
            self.find_matching_approval(req, action_kind, norm_ws, target_paths, require_user_only)
        {
            // Check conditional approval requirements (e.g., independent verification requirement)
            if ap.status == ApprovalStatus::ConditionallyApproved {
                for cond in &ap.conditions {
                    if !cond.allowed_path_prefixes.is_empty()
                        && !paths_match_prefixes(
                            &req.workspace_path,
                            norm_ws,
                            target_paths,
                            &cond.allowed_path_prefixes,
                        )
                    {
                        return PermissionEvaluation {
                            outcome: PermissionOutcome::Denied,
                            required_authority: AuthorityTier::Da3ProductAuthority,
                            autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                            enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                            rule_refs: vec!["GOV-G02".into(), "GOV-G04".into()],
                            matched_approval_id: Some(ap.approval_id.clone()),
                            explanation: format!(
                                "Conditional approval '{}' scope violation: requested paths exceed allowed condition '{}' ({:?}).",
                                ap.approval_id, cond.description, cond.allowed_path_prefixes
                            ),
                            evaluated_at: now.to_string(),
                        };
                    }
                    if cond.requires_independent_verification
                        && !req.has_independent_verification_evidence
                    {
                        return PermissionEvaluation {
                            outcome: PermissionOutcome::Blocked,
                            required_authority: AuthorityTier::Da2CodexSupervisor,
                            autonomy_class: AutonomyDecisionClass::CodexSupervisorRequired,
                            enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                            rule_refs: vec!["GOV-G06".into(), "GOV-G08".into()],
                            matched_approval_id: Some(ap.approval_id.clone()),
                            explanation: format!(
                                "Conditional approval '{}' requires independent verification condition '{}' before proceeding.",
                                ap.approval_id, cond.description
                            ),
                            evaluated_at: now.to_string(),
                        };
                    }
                }
            }

            return PermissionEvaluation {
                outcome: PermissionOutcome::Allowed,
                required_authority: if require_user_only {
                    AuthorityTier::Da3ProductAuthority
                } else {
                    AuthorityTier::Da1DelegatedAgent
                },
                autonomy_class: if codex_exception {
                    AutonomyDecisionClass::ProductAuthorityRequired
                } else {
                    AutonomyDecisionClass::DelegatedToAgent
                },
                enforcement_boundary: EnforcementBoundary::DispatchGatedNativeAdvisory,
                rule_refs: if codex_exception {
                    vec!["GOV-R01".into(), "GOV-G05".into(), "GOV-G02".into()]
                } else if is_verified_code {
                    vec!["GOV-G05".into(), "GOV-G06".into(), "GOV-G02".into()]
                } else {
                    vec!["GOV-G05".into(), "GOV-G02".into()]
                },
                matched_approval_id: Some(ap.approval_id.clone()),
                explanation: if codex_exception {
                    format!(
                        "Bounded Codex direct implementation (09.04 CSG10 / CSR-R56) allowed in role '{}' under explicit Product Authority {} approval '{}'. Independent non-Codex verification required (CSR-R59); VCP Git restrictions remain enforced.",
                        req.assigned_role.label(),
                        ap.scope.label(),
                        ap.approval_id
                    )
                } else {
                    format!(
                        "Workspace source write allowed for '{}' ({}) under scoped {} approval '{}'. Bridge enforces dispatch ownership; native runtime filesystem access is not OS-sandboxed.",
                        req.acting_slot.display_name(),
                        req.assigned_role.label(),
                        ap.scope.label(),
                        ap.approval_id
                    )
                },
                evaluated_at: now.to_string(),
            };
        }

        // Check if there is an active approval that failed condition/scope/authority matching to give a precise reason
        if let Some(mismatched) = self.find_scope_violated_approval(req, action_kind, norm_ws) {
            return PermissionEvaluation {
                outcome: PermissionOutcome::Denied,
                required_authority: AuthorityTier::Da3ProductAuthority,
                autonomy_class: AutonomyDecisionClass::BlockedByPolicy,
                enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
                rule_refs: vec!["GOV-G02".into(), "GOV-G04".into()],
                matched_approval_id: Some(mismatched.approval_id.clone()),
                explanation: format!(
                    "Approval '{}' does not authorize the requested authority tier, path, task, workspace, or generation scope (no reuse outside intended conditions).",
                    mismatched.approval_id
                ),
                evaluated_at: now.to_string(),
            };
        }

        PermissionEvaluation {
            outcome: PermissionOutcome::ApprovalRequired,
            required_authority: if require_user_only {
                AuthorityTier::Da3ProductAuthority
            } else {
                AuthorityTier::Da2CodexSupervisor
            },
            autonomy_class: if require_user_only {
                AutonomyDecisionClass::ProductAuthorityRequired
            } else {
                AutonomyDecisionClass::CodexSupervisorRequired
            },
            enforcement_boundary: EnforcementBoundary::PreventiveBridgeEnforced,
            rule_refs: if codex_exception {
                vec!["GOV-R01".into(), "GOV-G01".into()]
            } else if is_verified_code {
                vec!["GOV-G01".into(), "GOV-G06".into()]
            } else {
                vec!["GOV-G01".into(), "GOV-G05".into()]
            },
            matched_approval_id: None,
            explanation: if codex_exception {
                "Codex direct source implementation (09.04 CSG10 / CSR-R56) requires explicit scoped Product Authority (DA3) approval; Codex cannot self-authorize.".into()
            } else if is_verified_code {
                "Modifying previously verified code requires explicit scoped Product Authority approval and targeted reverification.".into()
            } else {
                format!(
                    "No active scoped approval grants '{}' ({}) source-writing authority in workspace '{}'. Request approval first.",
                    req.acting_slot.display_name(),
                    req.assigned_role.label(),
                    req.workspace_path
                )
            },
            evaluated_at: now.to_string(),
        }
    }

    /// Evaluates VCP local commit eligibility (`DEC-068`, `VCP-P01-16`, `GVP-R131-138`, `VET-P01-26`).
    /// Never executes Git commands in Phase 4 — pure deterministic governance validation.
    pub fn evaluate_vcp_eligibility(
        &self,
        ev: &VcpCandidateEvidence,
        actor_is_bridge_handler: bool,
    ) -> VcpEligibilityResult {
        let mut failed_gates = Vec::new();
        let mut has_path_escape = false;
        let norm_ws = normalize_workspace_path_canonical(&ev.workspace_path);

        if !actor_is_bridge_handler {
            failed_gates.push("GVP-R132: Only authorized Bridge VCP handler (DA0) may stage/commit; AI agents prohibited.".into());
        }
        if norm_ws.is_empty() {
            failed_gates.push("VCP-G01 / GOV-G04: Workspace path is empty or unspecified.".into());
        } else if ev.changed_paths.is_empty() {
            failed_gates.push("VCP-G01: Scoped changed_paths must be non-empty.".into());
        } else if !paths_within_workspace(&ev.workspace_path, &ev.changed_paths) {
            has_path_escape = true;
            failed_gates.push(
                "VCP-G01 / GOV-G04: One or more changed_paths escape or lie outside the authorized workspace boundary.".into(),
            );
        }
        if ev.logical_boundary_label.trim().is_empty() {
            failed_gates.push("VCP-G02: Approved logical commit boundary label is missing.".into());
        }
        match ev.verifier_slot {
            None => failed_gates
                .push("VCP-G03: Independent verification evidence is missing.".into()),
            Some(vs) if vs == ev.author_slot => failed_gates.push(
                "VCP-G03 / DEC-024 / CSR-R59: Independent verifier cannot be the same slot as author (no self-certification).".into(),
            ),
            _ => {}
        }
        if !ev.tests_passed {
            failed_gates.push("VCP-G04: Functional & automated verification tests have not passed.".into());
        }
        if !ev.regression_protected {
            failed_gates.push("VCP-G05: Regression protection is not verified.".into());
        }
        if !ev.existing_verified_code_preserved {
            failed_gates.push("VCP-G06: Existing verified code preservation is not confirmed.".into());
        }
        if !ev.user_changes_protected {
            failed_gates.push("VCP-G07: User-owned changes protection is not confirmed.".into());
        }
        if !ev.codex_technical_acceptance {
            failed_gates.push("VCP-G08: Valid Codex technical acceptance is required before VCP commit.".into());
        }
        if !ev.bounded_commit_authorized {
            failed_gates.push("VCP-G09: Explicit bounded local commit authorization is missing.".into());
        }

        // DEF-P4-04: Candidate- and workspace-bound verification evidence (`VET-P01-26`).
        // An empty or arbitrary unrecorded string MUST NOT satisfy VCP verification binding.
        let vref_id = ev.verification_ref.trim();
        if vref_id.is_empty() {
            failed_gates.push("VCP-G10: verification_ref is empty; candidate-bound verification evidence is required.".into());
        } else {
            match self.verification_refs.iter().find(|r| r.ref_id == vref_id) {
                None => {
                    failed_gates.push(format!(
                        "VCP-G10: verification_ref '{}' is not bound to any recorded verification evidence.",
                        vref_id
                    ));
                }
                Some(rec) => {
                    if rec.candidate_id != ev.candidate_id {
                        failed_gates.push(format!(
                            "VCP-G10: verification_ref '{}' belongs to candidate '{}', not '{}'.",
                            vref_id, rec.candidate_id, ev.candidate_id
                        ));
                    }
                    if normalize_workspace_path_canonical(&rec.workspace_path) != norm_ws {
                        failed_gates.push(format!(
                            "VCP-G10: verification_ref '{}' workspace '{}' does not match candidate workspace '{}'.",
                            vref_id, rec.workspace_path, ev.workspace_path
                        ));
                    }
                    if rec.author_slot != ev.author_slot.id_str() {
                        failed_gates.push(format!(
                            "VCP-G10: verification_ref '{}' author '{}' does not match candidate author '{}'.",
                            vref_id, rec.author_slot, ev.author_slot.id_str()
                        ));
                    }
                    let expected_verifier = ev.verifier_slot.map(|s| s.id_str()).unwrap_or("");
                    if rec.verifier_slot.is_empty()
                        || rec.verifier_slot != expected_verifier
                        || rec.verifier_slot == rec.author_slot
                    {
                        failed_gates.push(format!(
                            "VCP-G10: verification_ref '{}' verifier '{}' is missing, self-certified, or does not match candidate verifier '{}'.",
                            vref_id, rec.verifier_slot, expected_verifier
                        ));
                    }
                    if !rec.codex_accepted {
                        failed_gates.push(format!(
                            "VCP-G10: verification_ref '{}' does not carry valid Codex technical acceptance.",
                            vref_id
                        ));
                    }
                }
            }
        }

        if failed_gates.is_empty() {
            VcpEligibilityResult {
                candidate_id: ev.candidate_id.clone(),
                eligible: true,
                outcome: PermissionOutcome::Allowed,
                failed_gates,
                rule_refs: vec!["GOV-G06".into(), "GOV-G08".into()],
                explanation: format!(
                    "VCP candidate '{}' ('{}') satisfies all preservation, workspace-boundary, and candidate-bound independent verification gates ('{}') for bounded local commit by Bridge DA0 (no push/pull/reset).",
                    ev.candidate_id, ev.logical_boundary_label, vref_id
                ),
            }
        } else {
            let outcome = if !actor_is_bridge_handler || has_path_escape {
                PermissionOutcome::Denied
            } else {
                PermissionOutcome::Blocked
            };
            let mut refs = vec!["GOV-G06".into(), "GOV-G08".into()];
            if has_path_escape {
                refs.push("GOV-G04".into());
            }
            VcpEligibilityResult {
                candidate_id: ev.candidate_id.clone(),
                eligible: false,
                outcome,
                rule_refs: refs,
                explanation: format!(
                    "VCP candidate '{}' is NOT eligible ({} gate(s) unmet): {}",
                    ev.candidate_id,
                    failed_gates.len(),
                    failed_gates.join(" | ")
                ),
                failed_gates,
            }
        }
    }

    // --- Approval Lifecycle Management ---

    pub fn create_approval_request(
        &mut self,
        action_kind: &str,
        target_slot: SlotId,
        project_id: &str,
        workspace_path: &str,
        task_id: &str,
        session_generation: i64,
        scope: ApprovalScope,
        requested_reason: &str,
        conditions: Vec<ApprovalCondition>,
    ) -> ApprovalRecord {
        let now = Utc::now().to_rfc3339();
        let rec = ApprovalRecord {
            approval_id: format!("apr-{}", &Uuid::new_v4().to_string()[..8]),
            action_kind: action_kind.to_string(),
            target_slot_id: target_slot.id_str().to_string(),
            project_id: project_id.to_string(),
            workspace_path: workspace_path.to_string(),
            task_id: task_id.to_string(),
            session_generation,
            scope,
            status: ApprovalStatus::Pending,
            granted_by: String::new(),
            requested_reason: requested_reason.to_string(),
            decision_note: String::new(),
            conditions,
            created_at: now,
            decided_at: String::new(),
            revoked_at: String::new(),
        };
        self.approvals.insert(0, rec.clone());
        rec
    }

    pub fn decide_approval(
        &mut self,
        approval_id: &str,
        actor: ApprovalActor,
        new_status: ApprovalStatus,
        conditions: Option<Vec<ApprovalCondition>>,
        decision_note: &str,
    ) -> Result<ApprovalRecord, String> {
        // AI prose is NEVER equivalent to Product Authority or Codex governance approval!
        if actor == ApprovalActor::AiModelProseUnverified {
            return Err("AI-generated approval-like text cannot authorize or modify governance approval records (UAM-P01).".into());
        }

        let rec = self
            .approvals
            .iter_mut()
            .find(|a| a.approval_id == approval_id)
            .ok_or_else(|| format!("Approval request '{}' not found.", approval_id))?;

        // Codex-mediated decisions are allowed ONLY for bounded non-DA3 actions,
        // and Codex can NEVER self-authorize its own target slot (09.04 CSR-R56).
        if actor == ApprovalActor::CodexBoundedMediation
            && matches!(
                new_status,
                ApprovalStatus::Approved | ApprovalStatus::ConditionallyApproved
            )
            && (rec.target_slot_id == "codex"
                || matches!(
                    rec.action_kind.as_str(),
                    "expand_shared_budget"
                        | "override_user_scope"
                        | "modify_verified_code"
                        | "modify_task_target_scope"
                        | "scoped_cross_workspace_write"
                        | "git_push_or_pull"
                        | "git_reset_or_clean"
                        | "git_rewrite_history"
                ))
        {
            return Err(format!(
                "Action '{}' for slot '{}' requires explicit Product Authority (DA3) approval and cannot be self-authorized or approved via Codex mediation alone.",
                rec.action_kind, rec.target_slot_id
            ));
        }

        // `SolDelegatedPolicy` is ONLY valid for host-brokered technical scope expansion or
        // in-workspace write grants tied to an active task delegation (`task_id` non-empty).
        if actor == ApprovalActor::SolDelegatedPolicy
            && matches!(
                new_status,
                ApprovalStatus::Approved | ApprovalStatus::ConditionallyApproved
            )
            && (rec.task_id.trim().is_empty()
                || !matches!(
                    rec.action_kind.as_str(),
                    "modify_task_target_scope" | "write_workspace_source" | "read_workspace"
                )
                || (matches!(
                    rec.target_slot_id.as_str(),
                    "agent6" | "carbon" | "carbon_orchestrator"
                ) && matches!(
                    rec.action_kind.as_str(),
                    "modify_task_target_scope" | "write_workspace_source"
                )))
        {
            return Err(format!(
                "SolDelegatedPolicy cannot approve action '{}' for slot '{}' without an executor task scope.",
                rec.action_kind, rec.target_slot_id
            ));
        }

        let now = Utc::now().to_rfc3339();
        match new_status {
            ApprovalStatus::Approved | ApprovalStatus::ConditionallyApproved => {
                if rec.status != ApprovalStatus::Pending {
                    return Err(format!(
                        "Approval '{}' is '{}' and cannot be approved again.",
                        approval_id,
                        rec.status.label()
                    ));
                }
                if new_status == ApprovalStatus::ConditionallyApproved {
                    if let Some(conds) = conditions {
                        if conds.is_empty() {
                            return Err("Conditional approval requires at least one explicit condition.".into());
                        }
                        rec.conditions = conds;
                    } else if rec.conditions.is_empty() {
                        return Err("Conditional approval requires at least one explicit condition.".into());
                    }
                }
                rec.status = new_status;
                rec.granted_by = actor.as_str().to_string();
                rec.decision_note = decision_note.to_string();
                rec.decided_at = now;
            }
            ApprovalStatus::Rejected => {
                rec.status = ApprovalStatus::Rejected;
                rec.granted_by = actor.as_str().to_string();
                rec.decision_note = decision_note.to_string();
                rec.decided_at = now;
            }
            ApprovalStatus::Revoked => {
                if !rec.is_active_grant() && rec.status != ApprovalStatus::Pending {
                    return Err(format!(
                        "Approval '{}' is already '{}' and cannot be revoked.",
                        approval_id,
                        rec.status.label()
                    ));
                }
                rec.status = ApprovalStatus::Revoked;
                rec.decision_note = decision_note.to_string();
                rec.revoked_at = now;
            }
            ApprovalStatus::Consumed => {
                if !rec.is_active_grant() {
                    return Err(format!("Approval '{}' is not active.", approval_id));
                }
                rec.status = ApprovalStatus::Consumed;
            }
            ApprovalStatus::Pending => {
                return Err("Cannot transition an approval record back to Pending.".into());
            }
        }

        Ok(rec.clone())
    }

    /// Consumes a `Once`-scoped approval after successful dispatch so it cannot be reused.
    /// Returns `(updated_record, previous_status)` so an aborted atomic dispatch can roll back cleanly.
    pub fn consume_if_once_with_prev(
        &mut self,
        approval_id: &str,
    ) -> Option<(ApprovalRecord, ApprovalStatus)> {
        if let Some(ap) = self
            .approvals
            .iter_mut()
            .find(|a| a.approval_id == approval_id && a.scope == ApprovalScope::Once && a.is_active_grant())
        {
            let prev = ap.status;
            ap.status = ApprovalStatus::Consumed;
            return Some((ap.clone(), prev));
        }
        None
    }

    #[allow(dead_code)]
    pub fn consume_if_once(&mut self, approval_id: &str) -> Option<ApprovalRecord> {
        self.consume_if_once_with_prev(approval_id).map(|(rec, _)| rec)
    }

    /// Rolls back an in-memory `Once` approval consumption if durable pre-dispatch intent persistence fails (`KL-P4-04`).
    pub fn rollback_once_consumption(&mut self, approval_id: &str, previous_status: ApprovalStatus) {
        if let Some(ap) = self
            .approvals
            .iter_mut()
            .find(|a| a.approval_id == approval_id && a.status == ApprovalStatus::Consumed)
        {
            ap.status = previous_status;
        }
    }

    /// Removes a newly created in-memory ownership record if durable pre-dispatch intent persistence fails (`KL-P4-04`).
    pub fn rollback_ownership(&mut self, ownership_id: &str) {
        self.ownerships.retain(|o| o.ownership_id != ownership_id);
    }

    /// Revokes all active/pending approvals for a slot (used when clearing Flexible assignment context: DEC-016).
    pub fn revoke_slot_approvals(&mut self, slot_id: SlotId, reason: &str) -> Vec<ApprovalRecord> {
        let slot_str = slot_id.id_str();
        let now = Utc::now().to_rfc3339();
        let mut changed = Vec::new();
        for ap in &mut self.approvals {
            if ap.target_slot_id == slot_str
                && (ap.is_active_grant() || ap.status == ApprovalStatus::Pending)
            {
                ap.status = ApprovalStatus::Revoked;
                ap.decision_note = reason.to_string();
                ap.revoked_at = now.clone();
                changed.push(ap.clone());
            }
        }
        changed
    }

    /// Atomically synchronizes Sol's delegated technical scope grant into `governance_approvals`
    /// using the structured `ApprovalActor::SolDelegatedPolicy` actor (never spoofable `decision_note`):
    /// 1) Auto-approves matching pending `modify_task_target_scope` records for `task_id`
    /// 2) Widens (or creates) an active `write_workspace_source` conditional grant for `executor_slot`
    ///    so `HG-07` immediately honors newly delegated workspace-relative paths.
    pub fn sync_sol_delegated_scope_and_write_grant(
        &mut self,
        project_id: &str,
        workspace_path: &str,
        task_id: &str,
        executor_slot: SlotId,
        session_generation: i64,
        all_task_paths: &[String],
        newly_granted_paths: &[String],
        delegation_id: &str,
        delegation_rev: u64,
    ) -> Vec<ApprovalRecord> {
        let now = Utc::now().to_rfc3339();
        let mut changed = Vec::new();
        let exec_str = executor_slot.id_str();
        let is_write_executor = !matches!(
            executor_slot,
            SlotId::Agent6 | SlotId::Carbon | SlotId::CarbonOrchestrator
        );

        // 1. Resolve matching pending `modify_task_target_scope` records for this task.
        if is_write_executor && !newly_granted_paths.is_empty() {
            for ap in &mut self.approvals {
                if ap.task_id == task_id
                    && ap.action_kind == "modify_task_target_scope"
                    && ap.status == ApprovalStatus::Pending
                {
                    let all_covered = ap.conditions.iter().all(|c| {
                        c.allowed_path_prefixes.iter().all(|p| {
                            newly_granted_paths
                                .iter()
                                .any(|g| normalize_workspace_path(g) == normalize_workspace_path(p))
                        })
                    });
                    if all_covered {
                        ap.status = ApprovalStatus::Approved;
                        ap.granted_by = ApprovalActor::SolDelegatedPolicy.as_str().to_string();
                        ap.decision_note = format!(
                            "Sol tự cấp theo ủy quyền {} (rev {})",
                            delegation_id, delegation_rev
                        );
                        ap.decided_at = now.clone();
                        changed.push(ap.clone());
                    }
                }
            }
        }

        // 2. Widen existing active `write_workspace_source` conditional grant OR create one.
        if is_write_executor && !all_task_paths.is_empty() {
            let mut found_existing = false;
            for ap in &mut self.approvals {
                if ap.task_id == task_id
                    && ap.action_kind == "write_workspace_source"
                    && ap.target_slot_id == exec_str
                    && ap.is_active_grant()
                {
                    found_existing = true;
                    if ap.status == ApprovalStatus::ConditionallyApproved {
                        let mut widened = false;
                        for c in &mut ap.conditions {
                            for p in all_task_paths {
                                if !c.allowed_path_prefixes.iter().any(|existing| {
                                    normalize_workspace_path(existing) == normalize_workspace_path(p)
                                }) {
                                    c.allowed_path_prefixes.push(p.clone());
                                    widened = true;
                                }
                            }
                        }
                        if widened {
                            ap.decision_note = format!(
                                "Sol mở rộng phạm vi theo ủy quyền {} (rev {})",
                                delegation_id, delegation_rev
                            );
                            ap.decided_at = now.clone();
                            changed.push(ap.clone());
                        }
                    }
                }
            }
            if !found_existing {
                let cond = ApprovalCondition {
                    condition_id: format!("sol-dlg-{}-r{}", delegation_id, delegation_rev),
                    description: format!(
                        "Sol delegated write grant ({}, rev {})",
                        delegation_id, delegation_rev
                    ),
                    allowed_path_prefixes: all_task_paths.to_vec(),
                    requires_independent_verification: true,
                    satisfied: true,
                };
                let rec = self.create_approval_request(
                    "write_workspace_source",
                    executor_slot,
                    project_id,
                    workspace_path,
                    task_id,
                    session_generation,
                    ApprovalScope::Task,
                    &format!(
                        "Ủy quyền mục tiêu {} (rev {}) cho {}",
                        delegation_id,
                        delegation_rev,
                        executor_slot.display_name()
                    ),
                    vec![cond.clone()],
                );
                if let Ok(approved) = self.decide_approval(
                    &rec.approval_id,
                    ApprovalActor::SolDelegatedPolicy,
                    ApprovalStatus::ConditionallyApproved,
                    Some(vec![cond]),
                    &format!(
                        "Sol tự cấp quyền ghi trong workspace theo ủy quyền {} (rev {})",
                        delegation_id, delegation_rev
                    ),
                ) {
                    changed.push(approved);
                }
            }
        }

        // 3. Always append an audit record for newly granted scope paths if no pending record matched.
        if is_write_executor && !newly_granted_paths.is_empty() && !changed.iter().any(|a| a.action_kind == "modify_task_target_scope") {
            let cond = ApprovalCondition {
                condition_id: format!("sol-scope-{}-r{}", delegation_id, delegation_rev),
                description: format!(
                    "Sol delegated scope expansion ({}, rev {}): {}",
                    delegation_id,
                    delegation_rev,
                    newly_granted_paths.join(", ")
                ),
                allowed_path_prefixes: newly_granted_paths.to_vec(),
                requires_independent_verification: true,
                satisfied: true,
            };
            let rec = self.create_approval_request(
                "modify_task_target_scope",
                SlotId::Codex,
                project_id,
                workspace_path,
                task_id,
                session_generation,
                ApprovalScope::Task,
                &format!(
                    "Mở rộng phạm vi kỹ thuật (+{} tệp) theo ủy quyền {}",
                    newly_granted_paths.len(),
                    delegation_id
                ),
                vec![cond.clone()],
            );
            if let Ok(approved) = self.decide_approval(
                &rec.approval_id,
                ApprovalActor::SolDelegatedPolicy,
                ApprovalStatus::Approved,
                Some(vec![cond]),
                &format!(
                    "Sol tự cấp mở rộng phạm vi (+{} tệp) theo ủy quyền {} (rev {})",
                    newly_granted_paths.len(),
                    delegation_id,
                    delegation_rev
                ),
            ) {
                changed.push(approved);
            }
        }
        changed
    }

    /// Revokes all active `SolDelegatedPolicy` approvals tied to `task_id` immediately on delegation revoke.
    pub fn revoke_sol_delegated_approvals_for_task(
        &mut self,
        task_id: &str,
        reason: &str,
    ) -> Vec<ApprovalRecord> {
        let now = Utc::now().to_rfc3339();
        let mut changed = Vec::new();
        for ap in &mut self.approvals {
            if ap.task_id == task_id
                && ApprovalActor::from_str(&ap.granted_by).is_sol_delegated()
                && ap.is_active_grant()
            {
                ap.status = ApprovalStatus::Revoked;
                ap.decision_note = reason.to_string();
                ap.revoked_at = now.clone();
                changed.push(ap.clone());
            }
        }
        changed
    }

    /// Transfers active `write_workspace_source` grant for `task_id` to a new executor slot on handoff (`Neon <-> Hydragon`).
    pub fn transfer_task_write_grant_slot(
        &mut self,
        project_id: &str,
        workspace_path: &str,
        task_id: &str,
        from_slot: SlotId,
        to_slot: SlotId,
        to_session_gen: i64,
        target_paths: &[String],
        delegation_id: &str,
    ) -> Vec<ApprovalRecord> {
        let now = Utc::now().to_rfc3339();
        let mut changed = Vec::new();
        let from_str = from_slot.id_str();
        for ap in &mut self.approvals {
            if ap.task_id == task_id
                && ap.action_kind == "write_workspace_source"
                && ap.target_slot_id == from_str
                && ap.is_active_grant()
            {
                ap.status = ApprovalStatus::Revoked;
                ap.decision_note = format!("Bàn giao nhiệm vụ sang {}", to_slot.display_name());
                ap.revoked_at = now.clone();
                changed.push(ap.clone());
            }
        }
        let cond = ApprovalCondition {
            condition_id: format!("handoff-{}-{}", task_id, to_slot.id_str()),
            description: format!("Handoff write scope to {}", to_slot.display_name()),
            allowed_path_prefixes: target_paths.to_vec(),
            requires_independent_verification: true,
            satisfied: true,
        };
        let rec = self.create_approval_request(
            "write_workspace_source",
            to_slot,
            project_id,
            workspace_path,
            task_id,
            to_session_gen,
            ApprovalScope::Task,
            &format!(
                "Bàn giao quyền ghi từ {} sang {}",
                from_slot.display_name(),
                to_slot.display_name()
            ),
            vec![cond.clone()],
        );
        let actor = if !delegation_id.is_empty() {
            ApprovalActor::SolDelegatedPolicy
        } else {
            ApprovalActor::ProductAuthorityUi
        };
        if let Ok(ap) = self.decide_approval(
            &rec.approval_id,
            actor,
            ApprovalStatus::ConditionallyApproved,
            Some(vec![cond]),
            &format!(
                "Chuyển quyền ghi hợp lệ sang {} ({})",
                to_slot.display_name(),
                delegation_id
            ),
        ) {
            changed.push(ap);
        }
        changed
    }

    // --- Single-Writer Workspace Ownership Management ---

    pub fn acquire_ownership(
        &mut self,
        workspace_path: &str,
        path_scope: Vec<String>,
        holder_slot: SlotId,
        holder_role: AgentRole,
        session_generation: i64,
        task_id: &str,
        mode: OwnershipMode,
    ) -> Result<WorkspaceOwnershipRecord, String> {
        let norm_ws = normalize_workspace_path_canonical(workspace_path);
        if norm_ws.is_empty() {
            return Err("Workspace path cannot be empty when acquiring ownership.".into());
        }
        if mode == OwnershipMode::ExclusiveWriter
            && !path_scope.is_empty()
            && !paths_within_workspace(workspace_path, &path_scope)
        {
            return Err(format!(
                "Workspace ownership denied (KL-P4-05): path scope {:?} escapes canonical workspace '{}'.",
                path_scope, workspace_path
            ));
        }
        if !holder_role.is_allowed_for_slot(holder_slot) {
            return Err(format!(
                "Role '{}' is not allowed for slot '{}'.",
                holder_role.label(),
                holder_slot.display_name()
            ));
        }
        let norm_req_scope = normalize_scope_list(&path_scope);
        let slot_str = holder_slot.id_str();

        if mode == OwnershipMode::ExclusiveWriter {
            if holder_role.is_read_only_role() {
                return Err(format!(
                    "Slot '{}' with read-only role '{}' cannot hold ExclusiveWriter ownership.",
                    holder_slot.display_name(),
                    holder_role.label()
                ));
            }
            if holder_slot == SlotId::Codex {
                // 09.04 CSG10 / CSR-R56: Codex may hold ExclusiveWriter ONLY with explicit active
                // Product Authority (DA3) approval matching workspace/task/scope.
                if !self.has_active_product_authority_write_approval(
                    SlotId::Codex,
                    workspace_path,
                    &norm_ws,
                    task_id,
                    &path_scope,
                ) {
                    return Err(
                        "Codex cannot hold ExclusiveWriter ownership without an active scoped Product Authority (DA3) write approval (09.04 CSG10 / CSR-R56).".into(),
                    );
                }
            }
            for existing in &self.ownerships {
                if normalize_workspace_path_canonical(&existing.workspace_path) != norm_ws {
                    continue;
                }
                if existing.state == OwnershipState::Suspended {
                    return Err(format!(
                        "Workspace '{}' is suspended ('{}'); reconcile before acquiring ownership.",
                        workspace_path, existing.ownership_id
                    ));
                }
                if existing.mode == OwnershipMode::ExclusiveWriter {
                    if existing.state == OwnershipState::UncertainReconciliationRequired {
                        return Err(format!(
                            "Workspace '{}' has Uncertain writer ownership ('{}' held by '{}'); explicit reconciliation required.",
                            workspace_path, existing.ownership_id, existing.holder_slot
                        ));
                    }
                    if existing.state == OwnershipState::Active {
                        if existing.holder_slot != slot_str {
                            return Err(format!(
                                "Single-Writer conflict: '{}' already holds ExclusiveWriter ownership of '{}'.",
                                existing.holder_slot, workspace_path
                            ));
                        }
                        // DEF-P4-06: Same slot already holds active ExclusiveWriter on this workspace.
                        // Idempotent ONLY for identical (role, task_id, path_scope, session_generation);
                        // NEVER silently merge distinct tasks, roles, or scopes!
                        let same_identity = existing.holder_role == holder_role.as_str()
                            && existing.task_id == task_id
                            && existing.session_generation == session_generation
                            && normalize_scope_list(&existing.path_scope) == norm_req_scope;
                        if same_identity {
                            return Ok(existing.clone());
                        }
                        return Err(format!(
                            "Slot '{}' already holds active ExclusiveWriter ownership '{}' on '{}' for task '{}' / role '{}'; release prior ownership explicitly instead of merging distinct tasks or scopes.",
                            slot_str,
                            existing.ownership_id,
                            workspace_path,
                            existing.task_id,
                            existing.holder_role
                        ));
                    }
                }
            }
        } else {
            // ReadOnly idempotency for identical active record
            for existing in &self.ownerships {
                if normalize_workspace_path_canonical(&existing.workspace_path) == norm_ws
                    && existing.state == OwnershipState::Active
                    && existing.mode == OwnershipMode::ReadOnly
                    && existing.holder_slot == slot_str
                    && existing.holder_role == holder_role.as_str()
                    && existing.task_id == task_id
                    && existing.session_generation == session_generation
                    && normalize_scope_list(&existing.path_scope) == norm_req_scope
                {
                    return Ok(existing.clone());
                }
            }
        }

        let now = Utc::now().to_rfc3339();
        let rec = WorkspaceOwnershipRecord {
            ownership_id: format!("own-{}", &Uuid::new_v4().to_string()[..8]),
            workspace_path: workspace_path.to_string(),
            path_scope,
            holder_slot: slot_str.to_string(),
            holder_role: holder_role.as_str().to_string(),
            session_generation,
            task_id: task_id.to_string(),
            mode,
            state: OwnershipState::Active,
            acquired_at: now.clone(),
            updated_at: now,
        };
        self.ownerships.insert(0, rec.clone());
        Ok(rec)
    }

    /// Releases normal `Active` ownership records held by `slot_id`.
    /// Does NOT silently release `UncertainReconciliationRequired` or `Suspended` holds —
    /// those require explicit operator reconciliation via `reconcile_slot_ownership` (`DEF-P4-05`).
    pub fn release_slot_ownerships(&mut self, slot_id: SlotId) -> Vec<WorkspaceOwnershipRecord> {
        let slot_str = slot_id.id_str();
        let now = Utc::now().to_rfc3339();
        let mut updated = Vec::new();
        for own in &mut self.ownerships {
            if own.holder_slot == slot_str && own.state == OwnershipState::Active {
                own.state = OwnershipState::Released;
                own.updated_at = now.clone();
                updated.push(own.clone());
            }
        }
        updated
    }

    /// Explicitly reconciles `UncertainReconciliationRequired` or `Suspended` ownership holds
    /// for `slot_id` — independent of whether `slot_operation_state` is `Idle` (`DEF-P4-05`).
    /// Requires Product Authority actor, non-active operation state, and explicit evidence note.
    /// Never auto-replays interrupted work or silently resumes suspended execution.
    pub fn reconcile_slot_ownership(
        &mut self,
        slot_id: SlotId,
        actor: ApprovalActor,
        evidence_note: &str,
        slot_operation_state: SlotOperationState,
    ) -> Result<Vec<WorkspaceOwnershipRecord>, String> {
        if !actor.is_product_authority() {
            return Err("Only Product Authority (DA3) may reconcile Uncertain or Suspended workspace ownership holds.".into());
        }
        if matches!(
            slot_operation_state,
            SlotOperationState::Sending | SlotOperationState::Cancelling
        ) {
            return Err(format!(
                "Cannot reconcile workspace ownership for '{}' while an active operation ({}) is still running.",
                slot_id.display_name(),
                slot_operation_state.as_label()
            ));
        }
        let note = evidence_note.trim();
        if note.len() < 8 {
            return Err(
                "Explicit operator reconciliation evidence/confirmation (at least 8 characters) is required before releasing an Uncertain or Suspended ownership hold.".into(),
            );
        }

        let slot_str = slot_id.id_str();
        let now = Utc::now().to_rfc3339();
        let mut updated = Vec::new();
        for own in &mut self.ownerships {
            if own.holder_slot == slot_str
                && matches!(
                    own.state,
                    OwnershipState::UncertainReconciliationRequired | OwnershipState::Suspended
                )
            {
                own.state = OwnershipState::Released;
                own.updated_at = now.clone();
                updated.push(own.clone());
            }
        }
        if updated.is_empty() {
            return Err(format!(
                "No Uncertain or Suspended workspace ownership hold exists for '{}'.",
                slot_id.display_name()
            ));
        }
        Ok(updated)
    }

    pub fn has_reconcilable_ownership_for_slot(&self, slot_id: SlotId) -> bool {
        let slot_str = slot_id.id_str();
        self.ownerships.iter().any(|o| {
            o.holder_slot == slot_str
                && matches!(
                    o.state,
                    OwnershipState::UncertainReconciliationRequired | OwnershipState::Suspended
                )
        })
    }

    #[allow(dead_code)]
    pub fn has_verified_evidence_for_slot(&self, workspace_path: &str, slot_id: SlotId) -> bool {
        let norm_ws = normalize_workspace_path(workspace_path);
        let slot_str = slot_id.id_str();
        self.verification_refs.iter().any(|r| {
            normalize_workspace_path(&r.workspace_path) == norm_ws
                && r.author_slot == slot_str
                && !r.verifier_slot.is_empty()
                && r.verifier_slot != r.author_slot
                && r.codex_accepted
        })
    }

    fn has_active_product_authority_write_approval(
        &self,
        slot_id: SlotId,
        workspace_path: &str,
        norm_ws: &str,
        task_id: &str,
        path_scope: &[String],
    ) -> bool {
        let slot_str = slot_id.id_str();
        self.approvals.iter().any(|ap| {
            if !ap.is_active_grant() || ap.target_slot_id != slot_str {
                return false;
            }
            if !matches!(
                ap.action_kind.as_str(),
                "write_workspace_source" | "modify_verified_code" | "cross_task_modification"
            ) {
                return false;
            }
            if !ApprovalActor::from_str(&ap.granted_by).is_product_authority() {
                return false;
            }
            if !ap.workspace_path.is_empty()
                && normalize_workspace_path_canonical(&ap.workspace_path) != norm_ws
            {
                return false;
            }
            if matches!(ap.scope, ApprovalScope::Task | ApprovalScope::Assignment)
                && !ap.task_id.is_empty()
                && !task_id.is_empty()
                && ap.task_id != task_id
            {
                return false;
            }
            if ap.status == ApprovalStatus::ConditionallyApproved && !path_scope.is_empty() {
                for c in &ap.conditions {
                    if !c.allowed_path_prefixes.is_empty()
                        && !paths_match_prefixes(
                            workspace_path,
                            norm_ws,
                            path_scope,
                            &c.allowed_path_prefixes,
                        )
                    {
                        return false;
                    }
                }
            }
            true
        })
    }

    #[allow(dead_code)]
    pub fn suspend_workspace_ownerships(
        &mut self,
        workspace_path: &str,
    ) -> Vec<WorkspaceOwnershipRecord> {
        let norm_ws = normalize_workspace_path_canonical(workspace_path);
        let now = Utc::now().to_rfc3339();
        let mut updated = Vec::new();
        for own in &mut self.ownerships {
            if normalize_workspace_path_canonical(&own.workspace_path) == norm_ws
                && own.state == OwnershipState::Active
            {
                own.state = OwnershipState::Suspended;
                own.updated_at = now.clone();
                updated.push(own.clone());
            }
        }
        updated
    }

    #[allow(dead_code)]
    pub fn active_ownership_for_slot(&self, slot_id: SlotId) -> Option<&WorkspaceOwnershipRecord> {
        let slot_str = slot_id.id_str();
        self.ownerships.iter().find(|o| {
            o.holder_slot == slot_str
                && matches!(
                    o.state,
                    OwnershipState::Active
                        | OwnershipState::Suspended
                        | OwnershipState::UncertainReconciliationRequired
                )
        })
    }

    pub fn record_decision(&mut self, rec: GovernanceDecisionRecord) {
        self.recent_decisions.insert(0, rec);
        if self.recent_decisions.len() > 60 {
            self.recent_decisions.truncate(60);
        }
    }

    pub fn record_verification_ref(&mut self, rec: VerificationReferenceRecord) {
        self.verification_refs
            .retain(|r| r.ref_id != rec.ref_id);
        self.verification_refs.insert(0, rec);
        if self.verification_refs.len() > 40 {
            self.verification_refs.truncate(40);
        }
    }

    // --- Internal approval matching helpers ---

    fn find_matching_approval(
        &self,
        req: &EvaluationRequest,
        action_kind: &str,
        norm_ws: &str,
        target_paths: &[String],
        require_product_authority: bool,
    ) -> Option<&ApprovalRecord> {
        let slot_str = req.acting_slot.id_str();
        self.approvals.iter().find(|ap| {
            if !ap.is_active_grant() {
                return false;
            }
            if ap.action_kind != action_kind || ap.target_slot_id != slot_str {
                return false;
            }
            let actor = ApprovalActor::from_str(&ap.granted_by);
            if actor == ApprovalActor::AiModelProseUnverified {
                return false;
            }
            if require_product_authority && !actor.is_product_authority() {
                return false;
            }
            if !ap.workspace_path.is_empty()
                && normalize_workspace_path_canonical(&ap.workspace_path) != norm_ws
            {
                return false;
            }
            if !ap.project_id.is_empty() && !ap.project_id.eq_ignore_ascii_case(&req.project_id) {
                return false;
            }
            // Prevent Flexible stale permission inheritance across session generations!
            if req.acting_slot == SlotId::Flexible && ap.session_generation != req.session_generation
            {
                return false;
            }
            // Task-scoped approvals must match the task_id
            if matches!(ap.scope, ApprovalScope::Task | ApprovalScope::Assignment)
                && !ap.task_id.is_empty()
                && ap.task_id != req.task_id
            {
                return false;
            }
            // Conditional path prefix check (`DEF-P5-05`: canonical workspace-relative resolution)
            if ap.status == ApprovalStatus::ConditionallyApproved {
                for c in &ap.conditions {
                    if !c.allowed_path_prefixes.is_empty()
                        && !paths_match_prefixes(
                            &req.workspace_path,
                            norm_ws,
                            target_paths,
                            &c.allowed_path_prefixes,
                        )
                    {
                        return false;
                    }
                }
            }
            true
        })
    }

    fn find_scope_violated_approval(
        &self,
        req: &EvaluationRequest,
        action_kind: &str,
        norm_ws: &str,
    ) -> Option<&ApprovalRecord> {
        let slot_str = req.acting_slot.id_str();
        self.approvals.iter().find(|ap| {
            if !ap.is_active_grant() || ap.action_kind != action_kind || ap.target_slot_id != slot_str
            {
                return false;
            }
            // Task-scoped (or explicitly task-tagged) approvals belong ONLY to `ap.task_id`.
            // A different task (`TASK-1E279E` vs `TASK-BC0C55`) is simply unapproved (`ApprovalRequired`),
            // NOT a scope violation (`Denied`)!
            let ap_tid = ap.task_id.trim();
            let req_tid = req.task_id.trim();
            if !ap_tid.is_empty() {
                if !req_tid.is_empty() && ap_tid != req_tid {
                    return false;
                }
                if req_tid.is_empty()
                    && matches!(ap.scope, ApprovalScope::Task | ApprovalScope::Assignment)
                {
                    return false;
                }
            }
            // Approvals from a different workspace/project only count as a scope violation if they
            // explicitly share the exact same non-empty `task_id` (e.g. `gov_06` cross-repo misuse of `TASK-A`).
            // Otherwise, an active grant in Project A must not cause Project B tasks to fail with `Denied`.
            let same_explicit_task = !ap_tid.is_empty() && ap_tid == req_tid;
            if !same_explicit_task {
                if !ap.workspace_path.trim().is_empty()
                    && normalize_workspace_path_canonical(&ap.workspace_path) != norm_ws
                {
                    return false;
                }
                if !ap.project_id.trim().is_empty()
                    && !req.project_id.trim().is_empty()
                    && !ap.project_id.eq_ignore_ascii_case(&req.project_id)
                {
                    return false;
                }
            }
            // Stale Flexible session generation requires fresh approval rather than permanent denial.
            if req.acting_slot == SlotId::Flexible && ap.session_generation != req.session_generation {
                return false;
            }
            true
        })
    }
}

/// Normalizes Windows/POSIX workspace paths for deterministic case-insensitive comparison.
/// Strips Windows verbatim prefixes (`\\?\`, `\\?\UNC\`), normalizes slashes, collapses redundant
/// separators, and trims trailing separators. (Lexical normalization only; does not resolve live
/// OS filesystem symlinks/NTFS junctions.)
pub fn normalize_workspace_path(p: &str) -> String {
    let mut s = p.trim().replace('/', "\\");
    if let Some(rest) = s.strip_prefix("\\\\?\\UNC\\").or_else(|| s.strip_prefix("\\\\?\\unc\\")) {
        s = format!("\\\\{}", rest);
    } else if let Some(rest) = s.strip_prefix("\\\\?\\") {
        s = rest.to_string();
    }
    let is_unc = s.starts_with("\\\\");
    let mut collapsed = String::with_capacity(s.len());
    let mut prev_sep = false;
    for (idx, ch) in s.chars().enumerate() {
        if ch == '\\' {
            if is_unc && idx < 2 {
                collapsed.push('\\');
                prev_sep = true;
            } else if !prev_sep {
                collapsed.push('\\');
                prev_sep = true;
            }
        } else {
            collapsed.push(ch);
            prev_sep = false;
        }
    }
    let trimmed = if collapsed.len() == 3 && collapsed.as_bytes()[1] == b':' && collapsed.ends_with('\\') {
        collapsed
    } else {
        collapsed.trim_end_matches('\\').to_string()
    };
    trimmed.to_ascii_lowercase()
}

fn normalize_scope_list(scope: &[String]) -> Vec<String> {
    let mut out: Vec<String> = scope
        .iter()
        .map(|s| normalize_workspace_path(s))
        .filter(|s| !s.is_empty())
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Strips Windows verbatim prefixes (`\\?\UNC\server\share` -> `\\server\share`, `\\?\C:\...` -> `C:\...`)
/// while preserving original casing for human display and CLI tool invocations.
pub fn normalize_workspace_path_display(p: &str) -> String {
    let trimmed = p.trim();
    if let Some(rest) = trimmed.strip_prefix(r"\\?\UNC\") {
        format!(r"\\{}", rest)
    } else if let Some(rest) = trimmed.strip_prefix(r"\\?\") {
        rest.to_string()
    } else {
        trimmed.to_string()
    }
}

/// Normalizes a workspace path using OS `std::fs::canonicalize` when the path exists on disk
/// (collapsing Windows 8.3 short paths, NTFS directory junctions, symlinks, and `\\?\` verbatim prefixes),
/// falling back to strict lexical normalization for synthetic/non-existent paths (`KL-P4-05`).
pub fn normalize_workspace_path_canonical(p: &str) -> String {
    let trimmed = p.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let path = Path::new(trimmed);
    if path.exists() {
        if let Ok(canon) = std::fs::canonicalize(path) {
            return normalize_workspace_path(&canon.to_string_lossy());
        }
    }
    normalize_workspace_path(trimmed)
}

/// Checks that `target_paths` is non-empty and that every target path stays inside `workspace_path`,
/// combining strict lexical guards (`..`, drive-relative, root-relative, sibling-prefix, empty entries)
/// with live OS `std::fs::canonicalize` resolution whenever the workspace root exists on disk
/// so in-workspace NTFS junctions (`mklink /J`), symlinks, and 8.3 aliases pointing outside
/// the workspace root deterministically fail closed (`KL-P4-05`).
pub fn paths_within_workspace(workspace_path: &str, target_paths: &[String]) -> bool {
    let norm_ws_lex = normalize_workspace_path(workspace_path);
    if norm_ws_lex.is_empty() || target_paths.is_empty() {
        return false;
    }
    let ws_lex_comps: Vec<std::path::Component<'_>> = Path::new(&norm_ws_lex)
        .components()
        .filter(|c| !matches!(c, std::path::Component::CurDir))
        .collect();
    if ws_lex_comps.is_empty() {
        return false;
    }

    // If workspace root exists on disk, canonicalize it via OS filesystem API (`KL-P4-05`).
    let ws_raw_path = Path::new(workspace_path.trim());
    let ws_disk_canonical: Option<(std::path::PathBuf, String)> = if ws_raw_path.exists() {
        match std::fs::canonicalize(ws_raw_path) {
            Ok(canon) => {
                let norm = normalize_workspace_path(&canon.to_string_lossy());
                Some((canon, norm))
            }
            Err(_) => {
                // Existing workspace root could not be canonicalized — fail closed!
                return false;
            }
        }
    } else {
        None
    };

    for raw in target_paths {
        let t = raw.trim();
        if t.is_empty() {
            return false;
        }
        let slash_norm = t.replace('/', "\\");
        // Reject explicit parent-directory traversal anywhere in raw or slash-normalized path
        if Path::new(t)
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
            || Path::new(&slash_norm)
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
        {
            return false;
        }
        let norm_t = normalize_workspace_path(t);
        if norm_t.is_empty() {
            return false;
        }

        // Reject Windows drive-relative paths like `c:foo.rs` (drive letter without root `\`)
        let has_drive = norm_t.len() >= 2
            && norm_t.as_bytes()[0].is_ascii_alphabetic()
            && norm_t.as_bytes()[1] == b':';
        if has_drive && (norm_t.len() == 2 || norm_t.as_bytes()[2] != b'\\') {
            return false;
        }
        // Reject root-relative paths like `\outside.rs` (leading single backslash, non-UNC)
        let is_unc = norm_t.starts_with("\\\\");
        if norm_t.starts_with('\\') && !is_unc {
            return false;
        }

        let is_abs = has_drive || is_unc;

        if let Some((ref ws_canon_buf, ref ws_canon_norm)) = ws_disk_canonical {
            // Live OS canonicalization check (`KL-P4-05`):
            // Build candidate path (if relative, join onto raw workspace path so in-workspace
            // junctions/symlinks are traversed and resolved by the OS!).
            let candidate = if is_abs {
                std::path::PathBuf::from(t)
            } else {
                ws_raw_path.join(t)
            };

            // Resolve either the target itself (if it exists) or its nearest existing ancestor
            // directory via `std::fs::canonicalize`, then re-attach remaining lexical segments.
            let mut probe = candidate.clone();
            let mut tail_segments: Vec<std::ffi::OsString> = Vec::new();
            let resolved_ancestor = loop {
                if probe.exists() || std::fs::symlink_metadata(&probe).is_ok() {
                    match std::fs::canonicalize(&probe) {
                        Ok(c) => break c,
                        // Broken/unresolvable symlink or junction -> FAIL CLOSED!
                        Err(_) => return false,
                    }
                }
                let Some(file_name) = probe.file_name() else {
                    // Could not find any existing ancestor on disk — fail closed if absolute outside ws
                    if is_abs {
                        let t_comps: Vec<std::path::Component<'_>> = Path::new(&norm_t)
                            .components()
                            .filter(|c| !matches!(c, std::path::Component::CurDir))
                            .collect();
                        if t_comps.len() < ws_lex_comps.len()
                            || t_comps[..ws_lex_comps.len()] != ws_lex_comps[..]
                        {
                            return false;
                        }
                    }
                    break ws_canon_buf.clone();
                };
                tail_segments.push(file_name.to_os_string());
                if !probe.pop() {
                    return false;
                }
            };

            let mut final_canon = resolved_ancestor;
            for seg in tail_segments.into_iter().rev() {
                final_canon.push(seg);
            }
            let final_canon_norm = normalize_workspace_path(&final_canon.to_string_lossy());
            let ws_canon_comps: Vec<std::path::Component<'_>> = Path::new(ws_canon_norm)
                .components()
                .filter(|c| !matches!(c, std::path::Component::CurDir))
                .collect();
            let target_canon_comps: Vec<std::path::Component<'_>> = Path::new(&final_canon_norm)
                .components()
                .filter(|c| !matches!(c, std::path::Component::CurDir))
                .collect();
            if target_canon_comps.len() < ws_canon_comps.len()
                || target_canon_comps[..ws_canon_comps.len()] != ws_canon_comps[..]
            {
                return false;
            }
        } else if is_abs {
            // Synthetic / non-existent workspace fallback (strict lexical prefix check)
            let t_comps: Vec<std::path::Component<'_>> = Path::new(&norm_t)
                .components()
                .filter(|c| !matches!(c, std::path::Component::CurDir))
                .collect();
            if t_comps.len() < ws_lex_comps.len()
                || t_comps[..ws_lex_comps.len()] != ws_lex_comps[..]
            {
                return false;
            }
        }
    }
    true
}

/// Resolves `raw_path` (relative to `ws_raw_path` or absolute) against the live OS filesystem
/// via `std::fs::canonicalize` on the target or its nearest existing ancestor + remaining lexical
/// tail segments, confirming it stays inside `ws_canon_norm` and returning its canonical
/// workspace-relative normalized path (`""` for workspace root, or `"dir\\file"`).
/// Returns `None` (fails closed) on parent traversal, malformed drive/root-relative paths,
/// broken symlinks/junctions, or escapes outside the canonical workspace root (`KL-P4-05`, `DEF-P5-05`).
fn resolve_canonical_relative_in_workspace(
    ws_raw_path: &Path,
    ws_canon_norm: &str,
    raw_path: &str,
) -> Option<String> {
    let t = raw_path.trim();
    if t.is_empty() {
        return None;
    }
    let slash_norm = t.replace('/', "\\");
    if Path::new(t)
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
        || Path::new(&slash_norm)
            .components()
            .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return None;
    }
    let norm_t = normalize_workspace_path(t);
    if norm_t.is_empty() {
        return None;
    }
    let has_drive = norm_t.len() >= 2
        && norm_t.as_bytes()[0].is_ascii_alphabetic()
        && norm_t.as_bytes()[1] == b':';
    if has_drive && (norm_t.len() == 2 || norm_t.as_bytes()[2] != b'\\') {
        return None;
    }
    let is_unc = norm_t.starts_with("\\\\");
    if norm_t.starts_with('\\') && !is_unc {
        return None;
    }
    let is_abs = has_drive || is_unc;

    let candidate = if is_abs {
        std::path::PathBuf::from(t)
    } else {
        ws_raw_path.join(t)
    };

    let mut probe = candidate;
    let mut tail_segments: Vec<std::ffi::OsString> = Vec::new();
    let resolved_ancestor = loop {
        if probe.exists() || std::fs::symlink_metadata(&probe).is_ok() {
            match std::fs::canonicalize(&probe) {
                Ok(c) => break c,
                Err(_) => return None,
            }
        }
        let file_name = probe.file_name()?;
        tail_segments.push(file_name.to_os_string());
        if !probe.pop() {
            return None;
        }
    };

    let mut final_canon = resolved_ancestor;
    for seg in tail_segments.into_iter().rev() {
        final_canon.push(seg);
    }
    let final_canon_norm = normalize_workspace_path(&final_canon.to_string_lossy());
    let ws_canon_comps: Vec<std::path::Component<'_>> = Path::new(ws_canon_norm)
        .components()
        .filter(|c| !matches!(c, std::path::Component::CurDir))
        .collect();
    let target_canon_comps: Vec<std::path::Component<'_>> = Path::new(&final_canon_norm)
        .components()
        .filter(|c| !matches!(c, std::path::Component::CurDir))
        .collect();
    if target_canon_comps.len() < ws_canon_comps.len()
        || target_canon_comps[..ws_canon_comps.len()] != ws_canon_comps[..]
    {
        return None;
    }

    let rel = if final_canon_norm == ws_canon_norm {
        String::new()
    } else if ws_canon_norm.ends_with('\\') {
        final_canon_norm
            .strip_prefix(&ws_canon_norm)
            .unwrap_or("")
            .trim_start_matches(".\\")
            .to_string()
    } else {
        final_canon_norm
            .strip_prefix(&format!("{}\\", ws_canon_norm))
            .unwrap_or("")
            .trim_start_matches(".\\")
            .to_string()
    };
    Some(rel)
}

pub fn paths_match_prefixes(
    ws_raw: &str,
    norm_ws: &str,
    target_paths: &[String],
    prefixes: &[String],
) -> bool {
    if target_paths.is_empty() {
        return false;
    }

    // DEF-P5-05: When the workspace exists on disk, resolve both target paths AND allowed prefixes
    // to canonical workspace-relative paths via `std::fs::canonicalize` so intra-workspace NTFS
    // junctions / symlinks (e.g. `ws\src\junc_docs -> ws\docs`) cannot bypass `allowed_path_prefixes`!
    let ws_raw_trimmed = ws_raw.trim();
    let ws_raw_path = Path::new(ws_raw_trimmed);
    let ws_disk_canon: Option<String> =
        if !ws_raw_trimmed.is_empty() && (ws_raw_path.exists() || std::fs::symlink_metadata(ws_raw_path).is_ok()) {
            match std::fs::canonicalize(ws_raw_path) {
                Ok(c) => Some(normalize_workspace_path(&c.to_string_lossy())),
                Err(_) => return false, // broken workspace symlink/junction -> fail closed
            }
        } else {
            None
        };

    if let Some(ref ws_canon_norm) = ws_disk_canon {
        let canon_prefixes: Vec<String> = prefixes
            .iter()
            .filter_map(|pref| {
                resolve_canonical_relative_in_workspace(ws_raw_path, ws_canon_norm, pref)
            })
            .collect();
        if canon_prefixes.is_empty() {
            return false;
        }
        for raw in target_paths {
            let Some(target_rel) =
                resolve_canonical_relative_in_workspace(ws_raw_path, ws_canon_norm, raw)
            else {
                return false;
            };
            let matched = canon_prefixes.iter().any(|pref_rel| {
                if pref_rel.is_empty() {
                    true
                } else {
                    target_rel == *pref_rel
                        || target_rel.starts_with(&format!("{}\\", pref_rel))
                }
            });
            if !matched {
                return false;
            }
        }
        return true;
    }

    // Synthetic / non-existent workspace fallback (strict lexical workspace-relative prefix match)
    for raw in target_paths {
        let norm_t = normalize_workspace_path(raw);
        let rel = norm_t
            .strip_prefix(&format!("{}\\", norm_ws))
            .unwrap_or(norm_t.as_str())
            .trim_start_matches(".\\");
        let matched = prefixes.iter().any(|pref| {
            let np = normalize_workspace_path(pref);
            let np_rel = np
                .strip_prefix(&format!("{}\\", norm_ws))
                .unwrap_or(np.as_str())
                .trim_start_matches(".\\");
            rel == np_rel || rel.starts_with(&format!("{}\\", np_rel))
        });
        if !matched {
            return false;
        }
    }
    true
}

/// Canonical minimum-sufficient approved ruleset grounded in `docs/v2/DECISION_LOG.md` & Module IX.
pub fn baseline_approved_rules() -> Vec<GovernanceRule> {
    let v = GOVERNANCE_RULESET_VERSION.to_string();
    vec![
        GovernanceRule {
            rule_id: "GOV-G01".into(),
            version: v.clone(),
            layer: RuleLayer::GlobalBridge,
            effect: RuleEffect::RequireApproval,
            applies_to_slots: vec![],
            applies_to_roles: vec![],
            project_id: None,
            task_id: None,
            action_tag: "*".into(),
            source_decisions: "DEC-023, DEC-101, DEC-110, C01-R01".into(),
            summary: "Product Authority (DA3) retains final product, scope, budget, sensitive approval, and repo control; silence or AI prose never equals approval.".into(),
            active: true,
        },
        GovernanceRule {
            rule_id: "GOV-G02".into(),
            version: v.clone(),
            layer: RuleLayer::GlobalBridge,
            effect: RuleEffect::Deny,
            applies_to_slots: vec![],
            applies_to_roles: vec![],
            project_id: None,
            task_id: None,
            action_tag: "*".into(),
            source_decisions: "DEC-134, C01-R04, C01-R06, C01-R07, C05-R04".into(),
            summary: "Strict 5-tier precedence with Deny precedence; no authority expansion via prompt/model/effort; approvals are bounded (Once/Assignment/Task/Workflow, never unlimited Always).".into(),
            active: true,
        },
        GovernanceRule {
            rule_id: "GOV-G03".into(),
            version: v.clone(),
            layer: RuleLayer::GlobalBridge,
            effect: RuleEffect::Advisory,
            applies_to_slots: vec![],
            applies_to_roles: vec![],
            project_id: None,
            task_id: None,
            action_tag: "direct_manual_chat".into(),
            source_decisions: "DEC-140, C05-R01, C05-R05".into(),
            summary: "Connecting a direct manual chat does NOT grant Bridge workspace source-writing authority (Capability != Assignment != Authorization != Enforcement).".into(),
            active: true,
        },
        GovernanceRule {
            rule_id: "GOV-G04".into(),
            version: v.clone(),
            layer: RuleLayer::GlobalBridge,
            effect: RuleEffect::Deny,
            applies_to_slots: vec![],
            applies_to_roles: vec![],
            project_id: None,
            task_id: None,
            action_tag: "write_workspace_source".into(),
            source_decisions: "DEC-128, WS-01-56, C05-R06".into(),
            summary: "All Bridge-managed reads/writes must remain within the active workspace and approved path scope; parent-directory traversal outside workspace is denied.".into(),
            active: true,
        },
        GovernanceRule {
            rule_id: "GOV-G05".into(),
            version: v.clone(),
            layer: RuleLayer::GlobalBridge,
            effect: RuleEffect::Deny,
            applies_to_slots: vec![],
            applies_to_roles: vec![],
            project_id: None,
            task_id: None,
            action_tag: "write_workspace_source".into(),
            source_decisions: "DEC-017, DEC-128, C05-R08".into(),
            summary: "Single-Writer & Sequential Execution: at most one Agent may hold ExclusiveWriter ownership per workspace; native sessions cannot be dual-bound.".into(),
            active: true,
        },
        GovernanceRule {
            rule_id: "GOV-G06".into(),
            version: v.clone(),
            layer: RuleLayer::GlobalBridge,
            effect: RuleEffect::Deny,
            applies_to_slots: vec![],
            applies_to_roles: vec![],
            project_id: None,
            task_id: None,
            action_tag: "vcp_local_stage_commit".into(),
            source_decisions: "DEC-068, DEC-142, VCP-P01-16, GVP-R131-138".into(),
            summary: "VCP Governance: All 5 AI agents are prohibited from direct git stage/commit in automated workflows; only Bridge DA0 may run scoped local commits after all verification & acceptance gates pass.".into(),
            active: true,
        },
        GovernanceRule {
            rule_id: "GOV-G07".into(),
            version: v.clone(),
            layer: RuleLayer::GlobalBridge,
            effect: RuleEffect::Deny,
            applies_to_slots: vec![],
            applies_to_roles: vec![],
            project_id: None,
            task_id: None,
            action_tag: "git_push_or_pull".into(),
            source_decisions: "DEC-068, AV-G08".into(),
            summary: "No automatic git push, pull, fetch, reset, stash, clean, amend, rollback, or history rewrite; user-owned and verified changes are preserved.".into(),
            active: true,
        },
        GovernanceRule {
            rule_id: "GOV-G08".into(),
            version: v.clone(),
            layer: RuleLayer::GlobalBridge,
            effect: RuleEffect::Deny,
            applies_to_slots: vec![],
            applies_to_roles: vec![],
            project_id: None,
            task_id: None,
            action_tag: "self_certify_own_work".into(),
            source_decisions: "DEC-024, DEC-090, IVC-P01-26".into(),
            summary: "Independent Verification required: an author slot cannot self-certify or accept its own changes.".into(),
            active: true,
        },
        GovernanceRule {
            rule_id: "GOV-G09".into(),
            version: v.clone(),
            layer: RuleLayer::GlobalBridge,
            effect: RuleEffect::RequireApproval,
            applies_to_slots: vec![],
            applies_to_roles: vec![],
            project_id: None,
            task_id: None,
            action_tag: "reconcile_unknown_operation".into(),
            source_decisions: "DEC-026, DEC-066, DEC-130".into(),
            summary: "Interrupted operations and unverified workspace ownership transition to Uncertain on restart; no blind replay or silent permission grant.".into(),
            active: true,
        },
        GovernanceRule {
            rule_id: "GOV-G10".into(),
            version: v.clone(),
            layer: RuleLayer::GlobalBridge,
            effect: RuleEffect::Advisory,
            applies_to_slots: vec![],
            applies_to_roles: vec![],
            project_id: None,
            task_id: None,
            action_tag: "direct_manual_chat".into(),
            source_decisions: "DEC-140, C05-R05".into(),
            summary: "Honest Enforcement Boundary: Bridge enforces dispatch gating and governance state deterministically, but cannot OS-sandbox arbitrary filesystem writes by an unrestricted native CLI runtime.".into(),
            active: true,
        },
        GovernanceRule {
            rule_id: "GOV-G11".into(),
            version: v.clone(),
            layer: RuleLayer::GlobalBridge,
            effect: RuleEffect::RequireApproval,
            applies_to_slots: vec![],
            applies_to_roles: vec![],
            project_id: None,
            task_id: None,
            action_tag: "cross_task_modification".into(),
            source_decisions: "DEC-102, BAA-P27, CTM-P01-10".into(),
            summary: "BAA-P27 Bounded Autonomy: Cross-task modifications require Codex technical authority (in-scope) or Product Authority approval (out-of-scope), minimal necessary edits, and targeted independent reverification.".into(),
            active: true,
        },
        GovernanceRule {
            rule_id: "GOV-G12".into(),
            version: v.clone(),
            layer: RuleLayer::GlobalBridge,
            effect: RuleEffect::RequireApproval,
            applies_to_slots: vec![],
            applies_to_roles: vec![],
            project_id: None,
            task_id: None,
            action_tag: "install_dependency".into(),
            source_decisions: "DEC-022, DEC-140, DP0-DP4".into(),
            summary: "Bounded Dependency Approval (DP0-DP4): DP0 existing allowed; DP1 minor requires Codex/User approval; DP2-DP4 external/system/sensitive require Product Authority approval.".into(),
            active: true,
        },
        GovernanceRule {
            rule_id: "GOV-R01".into(),
            version: v.clone(),
            layer: RuleLayer::AgentRole,
            effect: RuleEffect::Deny,
            applies_to_slots: vec!["codex".into()],
            applies_to_roles: vec![],
            project_id: None,
            task_id: None,
            action_tag: "write_workspace_source".into(),
            source_decisions: "DEC-001, DEC-103, DEC-136, DDS-P25, CSG10, CSR-R55..R59".into(),
            summary: "Codex (Slot 1 · DA2): Chief Technical Supervisor, prompt author, technical acceptance & mandatory final workflow reviewer; non-writing by default (CSR-R55). Bounded direct source edits permitted ONLY with explicit executor role assignment + explicit Product Authority (DA3) authorization (CSR-R56), never self-authorized and never self-reviewed (CSR-R59); cannot be replaced by AGY.".into(),
            active: true,
        },
        GovernanceRule {
            rule_id: "GOV-R02".into(),
            version: v.clone(),
            layer: RuleLayer::AgentRole,
            effect: RuleEffect::Deny,
            applies_to_slots: vec!["hydrogen".into(), "neon".into(), "carbon".into()],
            applies_to_roles: vec![],
            project_id: None,
            task_id: None,
            action_tag: "change_slot_model".into(),
            source_decisions: "DEC-015, DEC-137".into(),
            summary: "Fixed AGY Slots (Hydrogen/Neon/Carbon · DA1): Fixed provider & locked model identity prevent cross-identity drift; never hold ChiefSupervisor authority.".into(),
            active: true,
        },
        GovernanceRule {
            rule_id: "GOV-R03".into(),
            version: v.clone(),
            layer: RuleLayer::AgentRole,
            effect: RuleEffect::AllowWithinScope,
            applies_to_slots: vec!["carbon".into()],
            applies_to_roles: vec![AgentRole::IndependentReviewer, AgentRole::Tester],
            project_id: None,
            task_id: None,
            action_tag: "read_workspace".into(),
            source_decisions: "DEC-009, DEC-010, DEC-137".into(),
            summary: "Carbon (Slot 4 · DA1): Independent Reviewer & Tester; read/verify evidence independently without inheriting executor write ownership unless explicitly reassigned.".into(),
            active: true,
        },
        GovernanceRule {
            rule_id: "GOV-R04".into(),
            version: v.clone(),
            layer: RuleLayer::AgentRole,
            effect: RuleEffect::AllowWithinScope,
            applies_to_slots: vec!["flexible".into()],
            applies_to_roles: vec![],
            project_id: None,
            task_id: None,
            action_tag: "clear_flexible_context".into(),
            source_decisions: "DEC-016, DEC-137".into(),
            summary: "Flexible (Slot 5 · DA1): Mandatory clear between assignments; clearing revokes all stale approvals & ownership (zero permission inheritance) while preserving shared budgets.".into(),
            active: true,
        },
    ]
}

#[cfg(test)]
mod tests;
