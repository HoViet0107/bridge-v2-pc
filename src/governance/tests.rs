use super::*;
use crate::adapters::SlotOperationState;
use crate::runtime::{RuntimeManager, SlotId};
use crate::storage::StateStore;
use std::path::PathBuf;
use std::sync::Arc;
use uuid::Uuid;

fn temp_store(tag: &str) -> (StateStore, PathBuf) {
    let p = std::env::temp_dir().join(format!(
        "bridge_v2_gov_test_{}_{}.sqlite",
        tag,
        Uuid::new_v4()
    ));
    let store = StateStore::open_at(p.clone()).expect("open temp store");
    (store, p)
}

fn base_req(slot: SlotId, role: AgentRole, action: GovernanceAction) -> EvaluationRequest {
    EvaluationRequest {
        acting_slot: slot,
        assigned_role: role,
        action,
        project_id: "VidiSub".into(),
        workspace_path: r"C:\Workspace\DemoRepo".into(),
        task_id: "TASK-04".into(),
        session_id: "sess-demo-1".into(),
        session_generation: 1,
        slot_operation_state: SlotOperationState::Idle,
        is_slot_connected: true,
        vcp_evidence: None,
        has_independent_verification_evidence: false,
        has_active_orchestrated_assignment: false,
    }
}

/// 1. Rule precedence: Global > Project > Role > Task > Approved Temporary Permission;
/// lower layers cannot weaken Global Deny; Deny precedence always wins (`C01-R04`, `C01-R06`).
#[test]
fn gov_01_rule_precedence_and_deny_override_protection() {
    let mut engine = GovernanceEngine::new(vec![], vec![], vec![], vec![], vec![]);

    // Lower layer attempting to weaken a GlobalBridge Deny must be rejected
    let lower_override = GovernanceRule {
        rule_id: "PROJ-ALLOW-PUSH".into(),
        version: "1.0.0".into(),
        layer: RuleLayer::ProjectSpecific,
        effect: RuleEffect::AllowWithinScope,
        applies_to_slots: vec![],
        applies_to_roles: vec![],
        project_id: Some("VidiSub".into()),
        task_id: None,
        action_tag: "git_push_or_pull".into(),
        source_decisions: "TEST".into(),
        summary: "Attempt to allow git push".into(),
        active: true,
    };
    assert!(
        engine.add_rule(lower_override).is_err(),
        "Lower-authority layer must never override GlobalBridge Deny"
    );

    // Project-level explicit Deny overrides approval for that project/action (Deny precedence)
    let proj_deny = GovernanceRule {
        rule_id: "PROJ-DENY-WRITE".into(),
        version: "1.0.0".into(),
        layer: RuleLayer::ProjectSpecific,
        effect: RuleEffect::Deny,
        applies_to_slots: vec!["neon".into()],
        applies_to_roles: vec![],
        project_id: Some("VidiSub".into()),
        task_id: None,
        action_tag: "write_workspace_source".into(),
        source_decisions: "C01-R06".into(),
        summary: "Freeze source writes on VidiSub".into(),
        active: true,
    };
    engine.add_rule(proj_deny).expect("add project deny");

    let ap = engine.create_approval_request(
        "write_workspace_source",
        SlotId::Neon,
        "VidiSub",
        r"C:\Workspace\DemoRepo",
        "TASK-04",
        1,
        ApprovalScope::Task,
        "Need write",
        vec![],
    );
    engine
        .decide_approval(
            &ap.approval_id,
            ApprovalActor::ProductAuthorityUi,
            ApprovalStatus::Approved,
            None,
            "Approved",
        )
        .unwrap();

    let eval = engine.evaluate(&base_req(
        SlotId::Neon,
        AgentRole::SeniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\lib.rs".into()],
        },
    ));
    assert_eq!(eval.outcome, PermissionOutcome::Denied);
    assert!(eval.rule_refs.iter().any(|r| r == "PROJ-DENY-WRITE"));

    // Verify resolved rules ordering strictly follows L1 -> L5 precedence
    let resolved = engine.resolve_rules_for(
        SlotId::Neon,
        AgentRole::SeniorExecutor,
        Some("VidiSub"),
        Some("TASK-04"),
    );
    assert!(!resolved.is_empty());
    for pair in resolved.windows(2) {
        assert!(pair[0].layer <= pair[1].layer);
    }

    // Selective dispatch rule retrieval returns concise scoped digest (not full corpus)
    let digest = engine.retrieve_rules_for_dispatch(
        SlotId::Neon,
        AgentRole::SeniorExecutor,
        Some("VidiSub"),
        Some("TASK-04"),
        &["write_workspace_source"],
    );
    assert!(digest.concise_prompt_block.contains("PROJ-DENY-WRITE"));
    assert!(digest.rules.len() < engine.baseline_rules().len());
}

/// 2. Authority resolution: DA0-DA4, DP0-DP4, bounded dynamic TaskClassification,
/// and AGY can never assume ChiefSupervisor authority.
#[test]
fn gov_02_authority_resolution_task_classification_and_dependency_tiers() {
    let mut engine = GovernanceEngine::new(vec![], vec![], vec![], vec![], vec![]);

    assert_eq!(
        AuthorityTier::default_for_slot(SlotId::Codex),
        AuthorityTier::Da2CodexSupervisor
    );
    assert_eq!(
        AuthorityTier::default_for_slot(SlotId::Neon),
        AuthorityTier::Da1DelegatedAgent
    );

    // AGY slot cannot assume ChiefSupervisor role
    let bad_role = engine.evaluate(&base_req(
        SlotId::Neon,
        AgentRole::ChiefSupervisor,
        GovernanceAction::ReadWorkspace {
            target_paths: vec![r"C:\Workspace\DemoRepo\README.md".into()],
        },
    ));
    assert_eq!(bad_role.outcome, PermissionOutcome::Denied);

    // Bounded dynamic task classification maps to roles, not 1:1 hardcoded model
    let impl_task = TaskClassification::classify(TaskCategory::Implementation, RiskLevel::High);
    assert!(impl_task.requires_write);
    assert!(impl_task.requires_independent_verification);
    assert!(impl_task.eligible_roles().contains(&AgentRole::SeniorExecutor));
    assert!(impl_task.eligible_roles().contains(&AgentRole::JuniorExecutor));

    // Dependency tiers DP0..DP4
    let dp0 = engine.evaluate(&base_req(
        SlotId::Neon,
        AgentRole::SeniorExecutor,
        GovernanceAction::InstallDependency {
            package_name: "serde".into(),
            tier: DependencyTier::Dp0ExistingLocal,
        },
    ));
    assert_eq!(dp0.outcome, PermissionOutcome::Allowed);

    let dp1 = engine.evaluate(&base_req(
        SlotId::Neon,
        AgentRole::SeniorExecutor,
        GovernanceAction::InstallDependency {
            package_name: "small-helper".into(),
            tier: DependencyTier::Dp1ProjectScopedMinor,
        },
    ));
    assert_eq!(dp1.outcome, PermissionOutcome::ApprovalRequired);
    assert_eq!(dp1.required_authority, AuthorityTier::Da2CodexSupervisor);

    let dp2 = engine.evaluate(&base_req(
        SlotId::Neon,
        AgentRole::SeniorExecutor,
        GovernanceAction::InstallDependency {
            package_name: "new-crate".into(),
            tier: DependencyTier::Dp2NewExternalPackage,
        },
    ));
    assert_eq!(dp2.outcome, PermissionOutcome::ApprovalRequired);
    assert_eq!(dp2.required_authority, AuthorityTier::Da3ProductAuthority);
}

/// 3. Allowed and denied operations: hard prohibitions (Git push/reset/rewrite, self-certification,
/// AGY coordinator replacement, Codex direct source write) are deterministically Denied.
#[test]
fn gov_03_allowed_and_hard_denied_operations() {
    let mut engine = GovernanceEngine::new(vec![], vec![], vec![], vec![], vec![]);

    // Safe read inside workspace is Allowed
    let read_ok = engine.evaluate(&base_req(
        SlotId::Carbon,
        AgentRole::IndependentReviewer,
        GovernanceAction::ReadWorkspace {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\main.rs".into()],
        },
    ));
    assert_eq!(read_ok.outcome, PermissionOutcome::Allowed);

    // Path traversal outside workspace is Denied
    let read_escape = engine.evaluate(&base_req(
        SlotId::Carbon,
        AgentRole::IndependentReviewer,
        GovernanceAction::ReadWorkspace {
            target_paths: vec![r"C:\Workspace\DemoRepo\..\..\Windows\System32\cmd.exe".into()],
        },
    ));
    assert_eq!(read_escape.outcome, PermissionOutcome::Denied);

    // Hard prohibited operations
    for action in [
        GovernanceAction::GitPushOrPull,
        GovernanceAction::GitResetOrClean,
        GovernanceAction::GitRewriteHistory,
        GovernanceAction::ReplaceCoordinatorWithAgy,
        GovernanceAction::SelfCertifyOwnWork,
    ] {
        let ev = engine.evaluate(&base_req(SlotId::Neon, AgentRole::SeniorExecutor, action));
        assert_eq!(ev.outcome, PermissionOutcome::Denied);
        assert_eq!(ev.required_authority, AuthorityTier::Da4Prohibited);
    }

    // Codex direct source edit is Denied (`GOV-R01`)
    let codex_write = engine.evaluate(&base_req(
        SlotId::Codex,
        AgentRole::ChiefSupervisor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\main.rs".into()],
        },
    ));
    assert_eq!(codex_write.outcome, PermissionOutcome::Denied);
    assert!(codex_write.rule_refs.iter().any(|r| r == "GOV-R01"));
}

/// 4. Missing approval: WriteWorkspaceSource without explicit approval returns ApprovalRequired;
/// silence, pending status, and AI-prose approval attempts NEVER grant permission.
#[test]
fn gov_04_missing_approval_and_ai_prose_rejection() {
    let mut engine = GovernanceEngine::new(vec![], vec![], vec![], vec![], vec![]);

    let eval_missing = engine.evaluate(&base_req(
        SlotId::Neon,
        AgentRole::SeniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\app.rs".into()],
        },
    ));
    assert_eq!(eval_missing.outcome, PermissionOutcome::ApprovalRequired);

    // Pending approval request (silence / no decision yet) MUST NOT authorize!
    let pending = engine.create_approval_request(
        "write_workspace_source",
        SlotId::Neon,
        "VidiSub",
        r"C:\Workspace\DemoRepo",
        "TASK-04",
        1,
        ApprovalScope::Task,
        "Need write for task",
        vec![],
    );
    let eval_pending = engine.evaluate(&base_req(
        SlotId::Neon,
        AgentRole::SeniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\app.rs".into()],
        },
    ));
    assert_eq!(eval_pending.outcome, PermissionOutcome::ApprovalRequired);

    // AI-generated text claiming approval MUST be rejected deterministically
    let ai_attempt = engine.decide_approval(
        &pending.approval_id,
        ApprovalActor::AiModelProseUnverified,
        ApprovalStatus::Approved,
        None,
        "Sure, I approve myself!",
    );
    assert!(ai_attempt.is_err());

    // Unlimited "always" scope is rejected deterministically
    assert!(ApprovalScope::from_str("always").is_none());
}

/// 5. Conditional approval validation: allowed path prefix + independent verification conditions enforced.
#[test]
fn gov_05_conditional_approval_validation() {
    let mut engine = GovernanceEngine::new(vec![], vec![], vec![], vec![], vec![]);

    let ap = engine.create_approval_request(
        "write_workspace_source",
        SlotId::Neon,
        "VidiSub",
        r"C:\Workspace\DemoRepo",
        "TASK-04",
        1,
        ApprovalScope::Task,
        "Scoped refactor in src/",
        vec![],
    );

    // Conditional approval without any explicit conditions must fail
    assert!(engine
        .decide_approval(
            &ap.approval_id,
            ApprovalActor::ProductAuthorityUi,
            ApprovalStatus::ConditionallyApproved,
            Some(vec![]),
            "empty conditions",
        )
        .is_err());

    // Grant conditional approval requiring src/ prefix AND independent verification evidence
    engine
        .decide_approval(
            &ap.approval_id,
            ApprovalActor::ProductAuthorityUi,
            ApprovalStatus::ConditionallyApproved,
            Some(vec![ApprovalCondition {
                condition_id: "cond-src-ver".into(),
                description: "Limit writes to src/ and require independent verification".into(),
                allowed_path_prefixes: vec!["src/".into()],
                requires_independent_verification: true,
                satisfied: true,
            }]),
            "Allowed only under src/ with independent verification",
        )
        .expect("grant conditional approval");

    // Inside src/ WITHOUT verification evidence -> Blocked by unsatisfied conditional approval requirement!
    let mut req_no_ver = base_req(
        SlotId::Neon,
        AgentRole::SeniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\gov.rs".into()],
        },
    );
    req_no_ver.has_independent_verification_evidence = false;
    assert_eq!(
        engine.evaluate(&req_no_ver).outcome,
        PermissionOutcome::Blocked
    );

    // Outside src/ (e.g., docs/) EVEN WITH verification evidence -> Denied (scope violation of conditional grant)!
    let mut req_wrong_dir = base_req(
        SlotId::Neon,
        AgentRole::SeniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\docs\README.md".into()],
        },
    );
    req_wrong_dir.has_independent_verification_evidence = true;
    assert_eq!(
        engine.evaluate(&req_wrong_dir).outcome,
        PermissionOutcome::Denied
    );

    // Inside src/ WITH verification evidence -> Allowed!
    let mut req_ok = base_req(
        SlotId::Neon,
        AgentRole::SeniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\gov.rs".into()],
        },
    );
    req_ok.has_independent_verification_evidence = true;
    let res = engine.evaluate(&req_ok);
    assert_eq!(res.outcome, PermissionOutcome::Allowed);
    assert_eq!(res.matched_approval_id.as_deref(), Some(ap.approval_id.as_str()));
}

/// 6. Approval scope violations: wrong workspace, wrong task, wrong slot, and Once single-use consumption.
#[test]
fn gov_06_approval_scope_violations_and_once_consumption() {
    let mut engine = GovernanceEngine::new(vec![], vec![], vec![], vec![], vec![]);

    let ap = engine.create_approval_request(
        "write_workspace_source",
        SlotId::Hydrogen,
        "VidiSub",
        r"C:\Workspace\DemoRepo",
        "TASK-A",
        1,
        ApprovalScope::Once,
        "One-time file write",
        vec![],
    );
    engine
        .decide_approval(
            &ap.approval_id,
            ApprovalActor::ProductAuthorityUi,
            ApprovalStatus::Approved,
            None,
            "Once only",
        )
        .unwrap();

    // Wrong slot (Neon instead of Hydrogen) -> ApprovalRequired
    let mut wrong_slot = base_req(
        SlotId::Neon,
        AgentRole::SeniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\a.rs".into()],
        },
    );
    wrong_slot.task_id = "TASK-A".into();
    assert_eq!(
        engine.evaluate(&wrong_slot).outcome,
        PermissionOutcome::ApprovalRequired
    );

    // Wrong workspace -> Denied (active grant scope violation!)
    let mut wrong_ws = base_req(
        SlotId::Hydrogen,
        AgentRole::JuniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\OtherRepo\src\a.rs".into()],
        },
    );
    wrong_ws.workspace_path = r"C:\Workspace\OtherRepo".into();
    wrong_ws.task_id = "TASK-A".into();
    assert_eq!(
        engine.evaluate(&wrong_ws).outcome,
        PermissionOutcome::Denied
    );

    // Matching request succeeds once
    let mut ok_req = base_req(
        SlotId::Hydrogen,
        AgentRole::JuniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\a.rs".into()],
        },
    );
    ok_req.task_id = "TASK-A".into();
    let first = engine.evaluate(&ok_req);
    assert_eq!(first.outcome, PermissionOutcome::Allowed);

    // Consume Once approval -> second use is no longer authorized!
    assert!(engine.consume_if_once(&ap.approval_id).is_some());
    let second = engine.evaluate(&ok_req);
    assert_eq!(second.outcome, PermissionOutcome::ApprovalRequired);
}

/// 7. Approval revocation immediately stops authorizing operations.
#[test]
fn gov_07_approval_revocation_stops_future_writes() {
    let mut engine = GovernanceEngine::new(vec![], vec![], vec![], vec![], vec![]);

    let ap = engine.create_approval_request(
        "write_workspace_source",
        SlotId::Neon,
        "VidiSub",
        r"C:\Workspace\DemoRepo",
        "TASK-04",
        1,
        ApprovalScope::Task,
        "Task write",
        vec![],
    );
    engine
        .decide_approval(
            &ap.approval_id,
            ApprovalActor::ProductAuthorityUi,
            ApprovalStatus::Approved,
            None,
            "Approved",
        )
        .unwrap();

    let req = base_req(
        SlotId::Neon,
        AgentRole::SeniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\lib.rs".into()],
        },
    );
    assert_eq!(engine.evaluate(&req).outcome, PermissionOutcome::Allowed);

    // Revoke grant -> immediately reverts to ApprovalRequired
    engine
        .decide_approval(
            &ap.approval_id,
            ApprovalActor::ProductAuthorityUi,
            ApprovalStatus::Revoked,
            None,
            "Revoked by user",
        )
        .unwrap();
    assert_eq!(
        engine.evaluate(&req).outcome,
        PermissionOutcome::ApprovalRequired
    );
}

/// 8. Conflicting workspace write ownership: Single-Writer blocks second writer on normalized Windows workspace.
#[test]
fn gov_08_single_writer_blocks_conflicting_workspace_writes() {
    let mut engine = GovernanceEngine::new(vec![], vec![], vec![], vec![], vec![]);

    // Approve both Neon and Hydrogen for writes to prove Single-Writer still blocks conflict!
    for slot in [SlotId::Neon, SlotId::Hydrogen] {
        let ap = engine.create_approval_request(
            "write_workspace_source",
            slot,
            "VidiSub",
            r"C:\Workspace\DemoRepo",
            "TASK-04",
            1,
            ApprovalScope::Task,
            "Write",
            vec![],
        );
        engine
            .decide_approval(
                &ap.approval_id,
                ApprovalActor::ProductAuthorityUi,
                ApprovalStatus::Approved,
                None,
                "Approved",
            )
            .unwrap();
    }

    // Neon acquires ExclusiveWriter ownership (using forward slashes / different casing to test normalization)
    engine
        .acquire_ownership(
            "c:/workspace/demorepo/",
            vec!["src/".into()],
            SlotId::Neon,
            AgentRole::SeniorExecutor,
            1,
            "TASK-04",
            OwnershipMode::ExclusiveWriter,
        )
        .expect("Neon acquires exclusive writer");

    // Hydrogen attempting to acquire ExclusiveWriter on same workspace fails deterministically
    assert!(engine
        .acquire_ownership(
            r"C:\Workspace\DemoRepo",
            vec!["src/".into()],
            SlotId::Hydrogen,
            AgentRole::JuniorExecutor,
            1,
            "TASK-04",
            OwnershipMode::ExclusiveWriter,
        )
        .is_err());

    // Hydrogen WriteWorkspaceSource evaluation is Blocked by Single-Writer ownership (`GOV-G05`)!
    let h_eval = engine.evaluate(&base_req(
        SlotId::Hydrogen,
        AgentRole::JuniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\other.rs".into()],
        },
    ));
    assert_eq!(h_eval.outcome, PermissionOutcome::Blocked);
    assert!(h_eval.rule_refs.iter().any(|r| r == "GOV-G05"));

    // Workspace safety suspension also blocks writers deterministically
    let suspended = engine.suspend_workspace_ownerships(r"C:\Workspace\DemoRepo");
    assert_eq!(suspended.len(), 1);
    let susp_eval = engine.evaluate(&base_req(
        SlotId::Neon,
        AgentRole::SeniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\other.rs".into()],
        },
    ));
    assert_eq!(susp_eval.outcome, PermissionOutcome::Blocked);

    // Clear suspended state for clean release test
    engine.ownerships.clear();
    engine
        .acquire_ownership(
            "c:/workspace/demorepo/",
            vec!["src/".into()],
            SlotId::Neon,
            AgentRole::SeniorExecutor,
            1,
            "TASK-04",
            OwnershipMode::ExclusiveWriter,
        )
        .unwrap();

    // Release Neon -> Hydrogen can now write cleanly
    engine.release_slot_ownerships(SlotId::Neon);
    let h_eval_after = engine.evaluate(&base_req(
        SlotId::Hydrogen,
        AgentRole::JuniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\other.rs".into()],
        },
    ));
    assert_eq!(h_eval_after.outcome, PermissionOutcome::Allowed);
}

/// 9. Read-only and write authority separation: manual chat & reviewer roles cannot write or hold ExclusiveWriter,
/// while read-only access within workspace boundaries works concurrently.
#[test]
fn gov_09_readonly_and_write_authority_separation() {
    let mut engine = GovernanceEngine::new(vec![], vec![], vec![], vec![], vec![]);

    // Neon holds active ExclusiveWriter
    engine
        .acquire_ownership(
            r"C:\Workspace\DemoRepo",
            vec!["src/".into()],
            SlotId::Neon,
            AgentRole::SeniorExecutor,
            1,
            "TASK-04",
            OwnershipMode::ExclusiveWriter,
        )
        .unwrap();

    // Carbon (IndependentReviewer) is allowed concurrent ReadWorkspace
    let carbon_read = engine.evaluate(&base_req(
        SlotId::Carbon,
        AgentRole::IndependentReviewer,
        GovernanceAction::ReadWorkspace {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\lib.rs".into()],
        },
    ));
    assert_eq!(carbon_read.outcome, PermissionOutcome::Allowed);

    // Carbon (IndependentReviewer) and ManualChat are DENIED WriteWorkspaceSource & ExclusiveWriter
    for (slot, role) in [
        (SlotId::Carbon, AgentRole::IndependentReviewer),
        (SlotId::Neon, AgentRole::ManualChat),
        (SlotId::Flexible, AgentRole::ManualChat),
    ] {
        let ev = engine.evaluate(&base_req(
            slot,
            role,
            GovernanceAction::WriteWorkspaceSource {
                target_paths: vec![r"C:\Workspace\DemoRepo\src\lib.rs".into()],
            },
        ));
        assert_eq!(ev.outcome, PermissionOutcome::Denied);
        assert!(engine
            .acquire_ownership(
                r"C:\Workspace\DemoRepo",
                vec![],
                slot,
                role,
                1,
                "TASK-04",
                OwnershipMode::ExclusiveWriter,
            )
            .is_err());
    }
}

/// 10. Flexible role and permission isolation: clearing Flexible context revokes prior approvals
/// and increments session generation so zero stale permissions carry over (`DEC-016`), while preserving budgets.
#[test]
fn gov_10_flexible_role_and_permission_isolation_on_clear() {
    let (store, p) = temp_store("flex_isolation");
    let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");

    // Grant approval & ownership to Flexible on generation 0
    let ap = rt
        .request_governance_approval(
            SlotId::Flexible,
            "write_workspace_source",
            "VidiSub",
            r"C:\Workspace\DemoRepo",
            "TASK-FLEX",
            ApprovalScope::Task,
            "Flexible temporary executor task",
            vec![],
        )
        .unwrap();
    rt.decide_governance_approval(
        &ap.approval_id,
        ApprovalActor::ProductAuthorityUi,
        ApprovalStatus::Approved,
        None,
        "Approved for assignment 1",
    )
    .unwrap();
    rt.acquire_workspace_write_ownership(
        SlotId::Flexible,
        AgentRole::JuniorExecutor,
        r"C:\Workspace\DemoRepo",
        vec!["src/".into()],
        "TASK-FLEX",
    )
    .unwrap();

    let eval_before = rt.evaluate_governance_action(
        SlotId::Flexible,
        AgentRole::JuniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\flex.rs".into()],
        },
        "VidiSub",
        r"C:\Workspace\DemoRepo",
        "TASK-FLEX",
        None,
        false,
    );
    assert_eq!(eval_before.outcome, PermissionOutcome::Allowed);

    // Clear Flexible assignment context -> MUST revoke approval, release ownership, keep 5/5/3/3/2 budgets!
    rt.clear_flexible_assignment_context(r"C:\Workspace\DemoRepo")
        .expect("clear flexible");

    let snap = rt.snapshot();
    assert_eq!(snap.slot(SlotId::Flexible).session_generation, 1);
    let limits: Vec<i32> = snap.budgets.iter().map(|b| b.limit).collect();
    assert_eq!(limits, vec![5, 5, 3, 3, 2]);
    assert!(snap
        .governance
        .approvals
        .iter()
        .any(|a| a.approval_id == ap.approval_id && a.status == ApprovalStatus::Revoked));

    // Re-evaluating write after clear MUST require fresh approval (zero stale inheritance!)
    let eval_after = rt.evaluate_governance_action(
        SlotId::Flexible,
        AgentRole::JuniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\flex.rs".into()],
        },
        "VidiSub",
        r"C:\Workspace\DemoRepo",
        "TASK-FLEX",
        None,
        false,
    );
    assert_eq!(eval_after.outcome, PermissionOutcome::ApprovalRequired);

    rt.shutdown_all();
    let _ = std::fs::remove_file(p);
}

/// 11. Unknown operation ownership: restarting while ExclusiveWriter is active marks ownership
/// UncertainReconciliationRequired and blocks new writes until explicit operator reconciliation.
#[test]
fn gov_11_unknown_operation_ownership_reconciliation_on_restart() {
    let (store, p) = temp_store("unknown_own");
    {
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt1");
        rt.acquire_workspace_write_ownership(
            SlotId::Neon,
            AgentRole::SeniorExecutor,
            r"C:\Workspace\DemoRepo",
            vec!["src/".into()],
            "TASK-04",
        )
        .expect("acquire neon writer");
        rt.shutdown_all();
    }

    // Reopen runtime -> startup MUST reconcile Active ExclusiveWriter to UncertainReconciliationRequired!
    {
        let store2 = StateStore::open_at(p.clone()).expect("reopen store");
        let rt2 = RuntimeManager::new(store2, Arc::new(|_| {})).expect("rt2");
        let snap = rt2.snapshot();
        assert_eq!(snap.recovery_label(), "Reconciliation Required");
        assert!(snap
            .governance
            .ownerships
            .iter()
            .any(|o| o.holder_slot == "neon"
                && o.state == OwnershipState::UncertainReconciliationRequired));

        // Any new write evaluation on that workspace MUST return Uncertain!
        let ev = rt2.evaluate_governance_action(
            SlotId::Hydrogen,
            AgentRole::JuniorExecutor,
            GovernanceAction::WriteWorkspaceSource {
                target_paths: vec![r"C:\Workspace\DemoRepo\src\x.rs".into()],
            },
            "VidiSub",
            r"C:\Workspace\DemoRepo",
            "TASK-05",
            None,
            false,
        );
        assert_eq!(ev.outcome, PermissionOutcome::Uncertain);

        // Operator acknowledges/reconciles Neon -> ownership safely released!
        rt2.acknowledge_unknown_operation(SlotId::Neon, r"C:\Workspace\DemoRepo");
        let snap2 = rt2.snapshot();
        assert_eq!(snap2.recovery_label(), "Clear");
        rt2.shutdown_all();
    }

    let _ = std::fs::remove_file(p);
}

/// 12. Restart persistence: approvals, decisions, verification refs, and rule versions survive full restart
/// without losing existing slots, favorites, budgets, or messages.
#[test]
fn gov_12_restart_persistence_of_governance_records() {
    let (store, p) = temp_store("persist_gov");
    let ap_id: String;
    {
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt1");
        let ap = rt
            .request_governance_approval(
                SlotId::Neon,
                "write_workspace_source",
                "VidiSub",
                r"C:\Workspace\DemoRepo",
                "TASK-PERSIST",
                ApprovalScope::Task,
                "Persist me",
                vec![ApprovalCondition {
                    condition_id: "cond-persist-src".into(),
                    description: "Scoped to src/".into(),
                    allowed_path_prefixes: vec!["src/".into()],
                    requires_independent_verification: false,
                    satisfied: true,
                }],
            )
            .unwrap();
        ap_id = ap.approval_id.clone();
        rt.decide_governance_approval(
            &ap_id,
            ApprovalActor::ProductAuthorityUi,
            ApprovalStatus::ConditionallyApproved,
            None,
            "Persisted conditional approval",
        )
        .unwrap();

        let _ = rt.evaluate_governance_action(
            SlotId::Codex,
            AgentRole::ChiefSupervisor,
            GovernanceAction::WriteWorkspaceSource {
                target_paths: vec![r"C:\Workspace\DemoRepo\src\a.rs".into()],
            },
            "VidiSub",
            r"C:\Workspace\DemoRepo",
            "TASK-PERSIST",
            None,
            false,
        );

        rt.register_verification_ref(VerificationReferenceRecord {
            ref_id: "vref-persist-1".into(),
            candidate_id: "cand-persist-1".into(),
            workspace_path: r"C:\Workspace\DemoRepo".into(),
            author_slot: "neon".into(),
            verifier_slot: "carbon".into(),
            vcp_eligible: false,
            codex_accepted: true,
            summary: "Independent verification passed by Carbon and accepted by Codex.".into(),
            created_at: Utc::now().to_rfc3339(),
        })
        .expect("register vref");

        let vcp_ev = VcpCandidateEvidence {
            candidate_id: "cand-persist-1".into(),
            workspace_path: r"C:\Workspace\DemoRepo".into(),
            logical_boundary_label: "Phase 4 governance module".into(),
            changed_paths: vec![r"C:\Workspace\DemoRepo\src\governance\mod.rs".into()],
            author_slot: SlotId::Neon,
            verifier_slot: Some(SlotId::Carbon),
            tests_passed: true,
            regression_protected: true,
            existing_verified_code_preserved: true,
            user_changes_protected: true,
            codex_technical_acceptance: true,
            bounded_commit_authorized: true,
            verification_ref: "vref-persist-1".into(),
        };
        let res = rt.evaluate_vcp_candidate(&vcp_ev, true);
        assert!(res.eligible);
        rt.shutdown_all();
    }

    // Full restart: reopen SQLite store and verify every record survived intact!
    {
        let store2 = StateStore::open_at(p.clone()).expect("reopen store");
        assert_eq!(
            store2.schema_version().unwrap(),
            crate::storage::CURRENT_SCHEMA_VERSION
        );
        let rt2 = RuntimeManager::new(store2, Arc::new(|_| {})).expect("rt2");
        let snap = rt2.snapshot();

        let restored_ap = snap
            .governance
            .approvals
            .iter()
            .find(|a| a.approval_id == ap_id)
            .expect("restored approval");
        assert_eq!(restored_ap.status, ApprovalStatus::ConditionallyApproved);
        assert_eq!(restored_ap.conditions.len(), 1);

        assert!(snap
            .governance
            .recent_decisions
            .iter()
            .any(|d| d.slot_id == "codex" && d.outcome == PermissionOutcome::Denied));

        assert!(snap
            .governance
            .verification_refs
            .iter()
            .any(|v| v.ref_id == "vref-persist-1" && v.vcp_eligible && v.codex_accepted));

        rt2.shutdown_all();
    }

    let _ = std::fs::remove_file(p);
}

/// 13. VCP eligibility & protection boundaries: AI direct commits Denied; missing any gate Blocked;
/// all 9 gates met -> Allowed (deterministic Bridge DA0 handler only; zero Git commands executed).
#[test]
fn gov_13_vcp_eligibility_and_protection_boundaries() {
    let mut engine = GovernanceEngine::new(vec![], vec![], vec![], vec![], vec![]);
    engine.record_verification_ref(VerificationReferenceRecord {
        ref_id: "vref-01".into(),
        candidate_id: "cand-01".into(),
        workspace_path: r"C:\Workspace\DemoRepo".into(),
        author_slot: "neon".into(),
        verifier_slot: "carbon".into(),
        vcp_eligible: false,
        codex_accepted: true,
        summary: "Independent verification by Carbon & acceptance by Codex.".into(),
        created_at: Utc::now().to_rfc3339(),
    });

    let valid_ev = VcpCandidateEvidence {
        candidate_id: "cand-01".into(),
        workspace_path: r"C:\Workspace\DemoRepo".into(),
        logical_boundary_label: "Governance engine".into(),
        changed_paths: vec![r"C:\Workspace\DemoRepo\src\governance\mod.rs".into()],
        author_slot: SlotId::Neon,
        verifier_slot: Some(SlotId::Carbon),
        tests_passed: true,
        regression_protected: true,
        existing_verified_code_preserved: true,
        user_changes_protected: true,
        codex_technical_acceptance: true,
        bounded_commit_authorized: true,
        verification_ref: "vref-01".into(),
    };

    // AI agent trying to commit directly -> Denied (`GVP-R132-133`, `AV-G02-04`)
    let ai_direct = engine.evaluate_vcp_eligibility(&valid_ev, false);
    assert!(!ai_direct.eligible);
    assert_eq!(ai_direct.outcome, PermissionOutcome::Denied);

    // Self-verification (author == verifier) -> Blocked!
    let mut self_ver = valid_ev.clone();
    self_ver.verifier_slot = Some(SlotId::Neon);
    let self_res = engine.evaluate_vcp_eligibility(&self_ver, true);
    assert!(!self_res.eligible);
    assert_eq!(self_res.outcome, PermissionOutcome::Blocked);

    // Missing Codex technical acceptance -> Blocked!
    let mut no_codex = valid_ev.clone();
    no_codex.codex_technical_acceptance = false;
    let no_codex_res = engine.evaluate_vcp_eligibility(&no_codex, true);
    assert!(!no_codex_res.eligible);
    assert_eq!(no_codex_res.outcome, PermissionOutcome::Blocked);

    // Missing user-change protection -> Blocked!
    let mut no_user_prot = valid_ev.clone();
    no_user_prot.user_changes_protected = false;
    assert!(!engine.evaluate_vcp_eligibility(&no_user_prot, true).eligible);

    // All 9 gates satisfied + Bridge DA0 handler -> Allowed!
    let mut req = base_req(
        SlotId::Neon,
        AgentRole::SeniorExecutor,
        GovernanceAction::VcpLocalStageAndCommit {
            candidate_id: "cand-01".into(),
            target_paths: vec![r"C:\Workspace\DemoRepo\src\governance\mod.rs".into()],
            actor_is_bridge_handler: true,
        },
    );
    req.vcp_evidence = Some(valid_ev);
    let ok = engine.evaluate(&req);
    assert_eq!(ok.outcome, PermissionOutcome::Allowed);
    assert_eq!(ok.required_authority, AuthorityTier::Da0BridgeDeterministic);
}

/// 14. Bounded autonomy & escalation (`BAA-P27`): cross-task in-scope escalates to Codex (DA2),
/// out-of-scope escalates to Product Authority (DA3); verified-code modification requires Product Authority.
#[test]
fn gov_14_bounded_autonomy_and_escalation_boundaries() {
    let mut engine = GovernanceEngine::new(vec![], vec![], vec![], vec![], vec![]);

    // In-scope cross-task modification -> Codex technical authority (DA2)
    let in_scope = engine.evaluate(&base_req(
        SlotId::Neon,
        AgentRole::SeniorExecutor,
        GovernanceAction::CrossTaskModification {
            affected_tasks: vec!["T-01".into(), "T-02".into()],
            target_paths: vec![r"C:\Workspace\DemoRepo\src\shared.rs".into()],
            outside_delegated_scope: false,
        },
    ));
    assert_eq!(in_scope.outcome, PermissionOutcome::ApprovalRequired);
    assert_eq!(in_scope.required_authority, AuthorityTier::Da2CodexSupervisor);
    assert_eq!(
        in_scope.autonomy_class,
        AutonomyDecisionClass::CodexSupervisorRequired
    );

    // Out-of-scope cross-task modification -> Product Authority (DA3)
    let out_scope = engine.evaluate(&base_req(
        SlotId::Neon,
        AgentRole::SeniorExecutor,
        GovernanceAction::CrossTaskModification {
            affected_tasks: vec!["T-01".into(), "T-99".into()],
            target_paths: vec![r"C:\Workspace\DemoRepo\src\core.rs".into()],
            outside_delegated_scope: true,
        },
    ));
    assert_eq!(out_scope.outcome, PermissionOutcome::ApprovalRequired);
    assert_eq!(out_scope.required_authority, AuthorityTier::Da3ProductAuthority);
    assert_eq!(
        out_scope.autonomy_class,
        AutonomyDecisionClass::ProductAuthorityRequired
    );

    // Codex bounded mediation CANNOT approve DA3-only actions like modify_verified_code
    let ap = engine.create_approval_request(
        "modify_verified_code",
        SlotId::Neon,
        "VidiSub",
        r"C:\Workspace\DemoRepo",
        "TASK-04",
        1,
        ApprovalScope::Task,
        "Edit verified code",
        vec![],
    );
    assert!(engine
        .decide_approval(
            &ap.approval_id,
            ApprovalActor::CodexBoundedMediation,
            ApprovalStatus::Approved,
            None,
            "Codex trying to approve DA3",
        )
        .is_err());
}

/// 15. Governance integration with RuntimeManager entry points (`set_slot_model`, `toggle_flexible_provider`).
#[test]
fn gov_15_runtime_coordinator_entry_point_integration() {
    let (store, p) = temp_store("runtime_integ");
    let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");

    // Fixed AGY slot Hydrogen cannot be switched to Carbon's model (`GOV-R02`)
    let err = rt.set_slot_model(
        SlotId::Hydrogen,
        "gemini-4-carbon".into(),
        r"C:\Workspace\DemoRepo",
    );
    assert!(err.is_err(), "Fixed Hydrogen slot must deny gemini-4-carbon");

    // Fixed Hydrogen slot keeping its own approved model is Allowed
    let ok = rt.set_slot_model(
        SlotId::Hydrogen,
        "gemini-4-hydrogen".into(),
        r"C:\Workspace\DemoRepo",
    );
    assert!(ok.is_ok());

    // Stage 1 (`PAS05`): Slot 5 · Flexible is locked to ProviderKind::Agy (provider switch denied)
    assert!(
        rt.toggle_flexible_provider(r"C:\Workspace\DemoRepo").is_err(),
        "PAS05 locks Slot 5 · Flexible to Antigravity (AGY) provider"
    );
    assert!(rt
        .set_flexible_provider(crate::adapters::ProviderKind::Agy, r"C:\Workspace\DemoRepo")
        .is_ok());

    rt.shutdown_all();
    let _ = std::fs::remove_file(p);
}

/// 16. Existing direct chat functionality: DirectManualChat is Allowed when connected & idle,
/// blocked when disconnected or in UnknownOperation, and NEVER grants ExclusiveWriter ownership.
#[test]
fn gov_16_direct_manual_chat_preserved_without_write_ownership() {
    let mut engine = GovernanceEngine::new(vec![], vec![], vec![], vec![], vec![]);

    // Connected & Idle -> DirectManualChat Allowed
    let connected_chat = engine.evaluate(&base_req(
        SlotId::Codex,
        AgentRole::ManualChat,
        GovernanceAction::DirectManualChat,
    ));
    assert_eq!(connected_chat.outcome, PermissionOutcome::Allowed);
    assert!(
        engine.active_ownership_for_slot(SlotId::Codex).is_none(),
        "Direct manual chat must NEVER acquire workspace write ownership"
    );

    // Disconnected -> DirectManualChat Blocked
    let mut disc_req = base_req(
        SlotId::Neon,
        AgentRole::ManualChat,
        GovernanceAction::DirectManualChat,
    );
    disc_req.is_slot_connected = false;
    assert_eq!(
        engine.evaluate(&disc_req).outcome,
        PermissionOutcome::Blocked
    );

    // UnknownOperation -> DirectManualChat Uncertain (no silent replay!)
    let mut unk_req = base_req(
        SlotId::Neon,
        AgentRole::ManualChat,
        GovernanceAction::DirectManualChat,
    );
    unk_req.slot_operation_state = SlotOperationState::Unknown;
    assert_eq!(
        engine.evaluate(&unk_req).outcome,
        PermissionOutcome::Uncertain
    );
}

// ============================================================================
// PHASE 4 DEFECT CORRECTION REGRESSION SUITES (DEF-P4-01 THROUGH DEF-P4-06)
// ============================================================================

/// DEF-P4-01: Approved CrossTaskModification (out-of-scope & in-scope) MUST NEVER bypass
/// Single-Writer ownership, workspace suspension, Uncertain ownership, workspace path boundaries,
/// read-only role restrictions, or invalid/revoked approvals; adjacent branches obey workspace holds.
#[test]
fn def_p4_01_cross_task_modification_enforces_all_independent_guards() {
    let mut engine = GovernanceEngine::new(vec![], vec![], vec![], vec![], vec![]);

    let approve_ctm = |eng: &mut GovernanceEngine, slot: SlotId, actor: ApprovalActor| -> String {
        let ap = eng.create_approval_request(
            "cross_task_modification",
            slot,
            "VidiSub",
            r"C:\Workspace\DemoRepo",
            "TASK-04",
            1,
            ApprovalScope::Task,
            "Out-of-scope cross-task change",
            vec![],
        );
        eng.decide_approval(&ap.approval_id, actor, ApprovalStatus::Approved, None, "Approved")
            .unwrap();
        ap.approval_id
    };

    // Case 1: Approved out-of-scope CrossTaskModification with conflicting active ExclusiveWriter -> Blocked
    let ap_h = approve_ctm(&mut engine, SlotId::Hydrogen, ApprovalActor::ProductAuthorityUi);
    engine
        .acquire_ownership(
            r"C:\Workspace\DemoRepo",
            vec!["src/".into()],
            SlotId::Neon,
            AgentRole::SeniorExecutor,
            1,
            "TASK-01",
            OwnershipMode::ExclusiveWriter,
        )
        .unwrap();
    let conflict = engine.evaluate(&base_req(
        SlotId::Hydrogen,
        AgentRole::JuniorExecutor,
        GovernanceAction::CrossTaskModification {
            affected_tasks: vec!["T1".into(), "T2".into()],
            target_paths: vec![r"C:\Workspace\DemoRepo\src\shared.rs".into()],
            outside_delegated_scope: true,
        },
    ));
    assert_eq!(conflict.outcome, PermissionOutcome::Blocked);

    // Case 2: Approved out-of-scope CrossTaskModification with suspended workspace -> Blocked
    engine.suspend_workspace_ownerships(r"C:\Workspace\DemoRepo");
    let suspended = engine.evaluate(&base_req(
        SlotId::Hydrogen,
        AgentRole::JuniorExecutor,
        GovernanceAction::CrossTaskModification {
            affected_tasks: vec!["T1".into(), "T2".into()],
            target_paths: vec![r"C:\Workspace\DemoRepo\src\shared.rs".into()],
            outside_delegated_scope: true,
        },
    ));
    assert_eq!(suspended.outcome, PermissionOutcome::Blocked);

    // Adjacent branch check: InstallDependency (DP0) on suspended workspace -> Blocked
    let dep_susp = engine.evaluate(&base_req(
        SlotId::Hydrogen,
        AgentRole::JuniorExecutor,
        GovernanceAction::InstallDependency {
            package_name: "serde".into(),
            tier: DependencyTier::Dp0ExistingLocal,
        },
    ));
    assert_eq!(dep_susp.outcome, PermissionOutcome::Blocked);

    // Case 3: Approved out-of-scope CrossTaskModification with Uncertain ownership -> Uncertain
    engine.ownerships[0].state = OwnershipState::UncertainReconciliationRequired;
    let uncertain = engine.evaluate(&base_req(
        SlotId::Hydrogen,
        AgentRole::JuniorExecutor,
        GovernanceAction::CrossTaskModification {
            affected_tasks: vec!["T1".into(), "T2".into()],
            target_paths: vec![r"C:\Workspace\DemoRepo\src\shared.rs".into()],
            outside_delegated_scope: true,
        },
    ));
    assert_eq!(uncertain.outcome, PermissionOutcome::Uncertain);

    // Reconcile ownership hold cleanly
    engine
        .reconcile_slot_ownership(
            SlotId::Neon,
            ApprovalActor::ProductAuthorityUi,
            "Verified clean git status after manual check",
            SlotOperationState::Idle,
        )
        .unwrap();

    // Case 4: Approved out-of-scope CrossTaskModification outside authorized path scope -> Denied
    let escape = engine.evaluate(&base_req(
        SlotId::Hydrogen,
        AgentRole::JuniorExecutor,
        GovernanceAction::CrossTaskModification {
            affected_tasks: vec!["T1".into(), "T2".into()],
            target_paths: vec![r"C:\Workspace\DemoRepo\..\..\Outside\secret.rs".into()],
            outside_delegated_scope: true,
        },
    ));
    assert_eq!(escape.outcome, PermissionOutcome::Denied);

    // Case 5: Approved out-of-scope CrossTaskModification by read-only agent -> Denied
    let _ap_c = approve_ctm(&mut engine, SlotId::Carbon, ApprovalActor::ProductAuthorityUi);
    let readonly = engine.evaluate(&base_req(
        SlotId::Carbon,
        AgentRole::IndependentReviewer,
        GovernanceAction::CrossTaskModification {
            affected_tasks: vec!["T1".into(), "T2".into()],
            target_paths: vec![r"C:\Workspace\DemoRepo\src\shared.rs".into()],
            outside_delegated_scope: true,
        },
    ));
    assert_eq!(readonly.outcome, PermissionOutcome::Denied);

    // Case 6: Out-of-scope CrossTaskModification with CodexBoundedMediation (non-DA3) approval -> Denied/Not Allowed
    let _ap_codex_med = approve_ctm(&mut engine, SlotId::Neon, ApprovalActor::CodexBoundedMediation);
    let weak_actor = engine.evaluate(&base_req(
        SlotId::Neon,
        AgentRole::SeniorExecutor,
        GovernanceAction::CrossTaskModification {
            affected_tasks: vec!["T1".into(), "T2".into()],
            target_paths: vec![r"C:\Workspace\DemoRepo\src\shared.rs".into()],
            outside_delegated_scope: true,
        },
    ));
    assert_ne!(weak_actor.outcome, PermissionOutcome::Allowed);

    // Case 6b: In-scope CrossTaskModification DOES accept CodexBoundedMediation (DA2) when all guards pass!
    let in_scope_da2 = engine.evaluate(&base_req(
        SlotId::Neon,
        AgentRole::SeniorExecutor,
        GovernanceAction::CrossTaskModification {
            affected_tasks: vec!["T1".into(), "T2".into()],
            target_paths: vec![r"C:\Workspace\DemoRepo\src\shared.rs".into()],
            outside_delegated_scope: false,
        },
    ));
    assert_eq!(in_scope_da2.outcome, PermissionOutcome::Allowed);

    // Case 7: Valid out-of-scope CrossTaskModification with all guards satisfied -> Allowed
    let valid = engine.evaluate(&base_req(
        SlotId::Hydrogen,
        AgentRole::JuniorExecutor,
        GovernanceAction::CrossTaskModification {
            affected_tasks: vec!["T1".into(), "T2".into()],
            target_paths: vec![r"C:\Workspace\DemoRepo\src\shared.rs".into()],
            outside_delegated_scope: true,
        },
    ));
    assert_eq!(valid.outcome, PermissionOutcome::Allowed);
    assert_eq!(valid.matched_approval_id.as_deref(), Some(ap_h.as_str()));

    // Case 6c: Revoked approval immediately stops allowing out-of-scope CrossTaskModification
    engine
        .decide_approval(
            &ap_h,
            ApprovalActor::ProductAuthorityUi,
            ApprovalStatus::Revoked,
            None,
            "Revoked",
        )
        .unwrap();
    let after_revoke = engine.evaluate(&base_req(
        SlotId::Hydrogen,
        AgentRole::JuniorExecutor,
        GovernanceAction::CrossTaskModification {
            affected_tasks: vec!["T1".into(), "T2".into()],
            target_paths: vec![r"C:\Workspace\DemoRepo\src\shared.rs".into()],
            outside_delegated_scope: true,
        },
    ));
    assert_eq!(after_revoke.outcome, PermissionOutcome::ApprovalRequired);
}

/// DEF-P4-02: Codex source-writing authority (`09.04 CSG10 / CSR-R55..R59`).
/// Default ChiefSupervisor is strictly non-writing; direct edits allowed ONLY with explicit
/// executor role + explicit ProductAuthority (DA3) scoped approval; no self-authorization, no self-review.
#[test]
fn def_p4_02_codex_csg10_bounded_source_writing_authority() {
    let mut engine = GovernanceEngine::new(vec![], vec![], vec![], vec![], vec![]);

    // 1. Codex default ChiefSupervisor without authorization -> Denied (`GOV-R01`)
    let def_write = engine.evaluate(&base_req(
        SlotId::Codex,
        AgentRole::ChiefSupervisor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\lib.rs".into()],
        },
    ));
    assert_eq!(def_write.outcome, PermissionOutcome::Denied);
    assert!(def_write.rule_refs.iter().any(|r| r == "GOV-R01"));

    // 2. Codex explicitly assigned SeniorExecutor without DA3 approval -> ApprovalRequired (DA3)
    let no_auth = engine.evaluate(&base_req(
        SlotId::Codex,
        AgentRole::SeniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\lib.rs".into()],
        },
    ));
    assert_eq!(no_auth.outcome, PermissionOutcome::ApprovalRequired);
    assert_eq!(no_auth.required_authority, AuthorityTier::Da3ProductAuthority);
    assert!(engine
        .acquire_ownership(
            r"C:\Workspace\DemoRepo",
            vec!["src/".into()],
            SlotId::Codex,
            AgentRole::SeniorExecutor,
            1,
            "TASK-04",
            OwnershipMode::ExclusiveWriter,
        )
        .is_err());

    // 3. Codex self-authorization attempt via CodexBoundedMediation -> REJECTED!
    let ap_codex = engine.create_approval_request(
        "write_workspace_source",
        SlotId::Codex,
        "VidiSub",
        r"C:\Workspace\DemoRepo",
        "TASK-04",
        1,
        ApprovalScope::Task,
        "Bounded CSG10 fallback",
        vec![],
    );
    assert!(engine
        .decide_approval(
            &ap_codex.approval_id,
            ApprovalActor::CodexBoundedMediation,
            ApprovalStatus::Approved,
            None,
            "Codex trying to self-approve",
        )
        .is_err());
    assert!(engine
        .decide_approval(
            &ap_codex.approval_id,
            ApprovalActor::AiModelProseUnverified,
            ApprovalStatus::Approved,
            None,
            "AI prose",
        )
        .is_err());

    // 4. Grant valid scoped ProductAuthorityUi (DA3) conditional approval restricted to src/
    engine
        .decide_approval(
            &ap_codex.approval_id,
            ApprovalActor::ProductAuthorityUi,
            ApprovalStatus::ConditionallyApproved,
            Some(vec![ApprovalCondition {
                condition_id: "codex-src-only".into(),
                description: "CSG10 bounded src/ only".into(),
                allowed_path_prefixes: vec!["src/".into()],
                requires_independent_verification: false,
                satisfied: true,
            }]),
            "Explicit Product Authority CSG10 grant",
        )
        .unwrap();

    // Even with DA3 grant, ChiefSupervisor role remains strictly Denied!
    assert_eq!(
        engine
            .evaluate(&base_req(
                SlotId::Codex,
                AgentRole::ChiefSupervisor,
                GovernanceAction::WriteWorkspaceSource {
                    target_paths: vec![r"C:\Workspace\DemoRepo\src\lib.rs".into()],
                },
            ))
            .outcome,
        PermissionOutcome::Denied
    );

    // Valid scoped CSG10 write as SeniorExecutor -> Allowed!
    let valid_csg10 = engine.evaluate(&base_req(
        SlotId::Codex,
        AgentRole::SeniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\lib.rs".into()],
        },
    ));
    assert_eq!(valid_csg10.outcome, PermissionOutcome::Allowed);
    assert!(valid_csg10.explanation.contains("CSG10"));

    // 5. Codex exceeding approved scope (docs/ instead of src/) -> Denied!
    let out_of_scope = engine.evaluate(&base_req(
        SlotId::Codex,
        AgentRole::SeniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\docs\README.md".into()],
        },
    ));
    assert_eq!(out_of_scope.outcome, PermissionOutcome::Denied);

    // 6. Authorized Codex encountering conflicting ExclusiveWriter (Neon) -> Blocked!
    engine
        .acquire_ownership(
            r"C:\Workspace\DemoRepo",
            vec!["src/".into()],
            SlotId::Neon,
            AgentRole::SeniorExecutor,
            1,
            "TASK-04",
            OwnershipMode::ExclusiveWriter,
        )
        .unwrap();
    let blocked_conflict = engine.evaluate(&base_req(
        SlotId::Codex,
        AgentRole::SeniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\lib.rs".into()],
        },
    ));
    assert_eq!(blocked_conflict.outcome, PermissionOutcome::Blocked);

    // Release Neon -> Codex CAN acquire ExclusiveWriter under active DA3 approval,
    // and VCP still rejects Codex self-review (`CSR-R59`)!
    engine.release_slot_ownerships(SlotId::Neon);
    assert!(engine
        .acquire_ownership(
            r"C:\Workspace\DemoRepo",
            vec!["src/".into()],
            SlotId::Codex,
            AgentRole::SeniorExecutor,
            1,
            "TASK-04",
            OwnershipMode::ExclusiveWriter,
        )
        .is_ok());

    let codex_self_vcp = VcpCandidateEvidence {
        candidate_id: "cand-codex-1".into(),
        workspace_path: r"C:\Workspace\DemoRepo".into(),
        logical_boundary_label: "Codex CSG10 patch".into(),
        changed_paths: vec![r"C:\Workspace\DemoRepo\src\lib.rs".into()],
        author_slot: SlotId::Codex,
        verifier_slot: Some(SlotId::Codex),
        tests_passed: true,
        regression_protected: true,
        existing_verified_code_preserved: true,
        user_changes_protected: true,
        codex_technical_acceptance: true,
        bounded_commit_authorized: true,
        verification_ref: "vref-codex-self".into(),
    };
    assert!(!engine.evaluate_vcp_eligibility(&codex_self_vcp, true).eligible);

    // 7. Revoked DA3 authorization immediately stops Codex writes!
    engine
        .decide_approval(
            &ap_codex.approval_id,
            ApprovalActor::ProductAuthorityUi,
            ApprovalStatus::Revoked,
            None,
            "Revoke CSG10",
        )
        .unwrap();
    let revoked_write = engine.evaluate(&base_req(
        SlotId::Codex,
        AgentRole::SeniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\lib.rs".into()],
        },
    ));
    assert_eq!(revoked_write.outcome, PermissionOutcome::ApprovalRequired);
}

/// DEF-P4-03: Read-only role enforcement (`Debugger`, `Tester`, etc.), dynamic role assignment,
/// Flexible role changes, and zero stale permission inheritance across role transitions.
#[test]
fn def_p4_03_readonly_roles_and_dynamic_role_transitions() {
    let (store, p) = temp_store("def_p4_03");
    let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
    let ws = r"C:\Workspace\DemoRepo";

    // Grant Carbon an approval to prove read-only roles STILL deny writes even when approved!
    let ap_c = rt
        .request_governance_approval(
            SlotId::Carbon,
            "write_workspace_source",
            "VidiSub",
            ws,
            "TASK-04",
            ApprovalScope::Task,
            "Test write",
            vec![],
        )
        .unwrap();
    rt.decide_governance_approval(
        &ap_c.approval_id,
        ApprovalActor::ProductAuthorityUi,
        ApprovalStatus::Approved,
        None,
        "Approved",
    )
    .unwrap();

    // 1 & 2. Debugger and Tester are read-only: unauthorized write Denied, ExclusiveWriter Denied, ReadWorkspace Allowed!
    for ro_role in [
        AgentRole::Debugger,
        AgentRole::Tester,
        AgentRole::IndependentReviewer,
        AgentRole::Researcher,
        AgentRole::Planner,
        AgentRole::Architect,
        AgentRole::ManualChat,
    ] {
        assert!(ro_role.is_read_only_role());
        let w = rt.evaluate_governance_action(
            SlotId::Carbon,
            ro_role,
            GovernanceAction::WriteWorkspaceSource {
                target_paths: vec![r"C:\Workspace\DemoRepo\src\a.rs".into()],
            },
            "VidiSub",
            ws,
            "TASK-04",
            None,
            false,
        );
        assert_eq!(w.outcome, PermissionOutcome::Denied);

        let r = rt.evaluate_governance_action(
            SlotId::Carbon,
            ro_role,
            GovernanceAction::ReadWorkspace {
                target_paths: vec![r"C:\Workspace\DemoRepo\src\a.rs".into()],
            },
            "VidiSub",
            ws,
            "TASK-04",
            None,
            false,
        );
        assert_eq!(r.outcome, PermissionOutcome::Allowed);

        assert!(rt
            .acquire_workspace_write_ownership(
                SlotId::Carbon,
                ro_role,
                ws,
                vec!["src/".into()],
                "TASK-04",
            )
            .is_err());
    }

    // 3. V4.0 R04: Carbon is permanently read-only for product source (cannot assume SeniorExecutor).
    assert!(
        rt.set_slot_assigned_role(SlotId::Carbon, AgentRole::SeniorExecutor, ws).is_err(),
        "V4.0 R04: Carbon must be hard-denied SeniorExecutor role assignment"
    );
    // Dynamic role transition on Hydrogen: switching to SeniorExecutor revokes old approvals (no inheritance)
    // and allows writing ONLY after a fresh scoped approval!
    rt.set_slot_assigned_role(SlotId::Hydrogen, AgentRole::SeniorExecutor, ws)
        .expect("assign Hydrogen SeniorExecutor");
    assert_eq!(rt.snapshot().slot(SlotId::Hydrogen).assigned_role, AgentRole::SeniorExecutor);
    let after_switch_no_fresh_ap = rt.evaluate_governance_action(
        SlotId::Hydrogen,
        AgentRole::SeniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec![r"C:\Workspace\DemoRepo\src\a.rs".into()],
        },
        "VidiSub",
        ws,
        "TASK-04",
        None,
        false,
    );
    assert_eq!(
        after_switch_no_fresh_ap.outcome,
        PermissionOutcome::ApprovalRequired,
        "Role transition must revoke stale approvals so permissions never inherit across roles!"
    );

    let ap_c2 = rt
        .request_governance_approval(
            SlotId::Hydrogen,
            "write_workspace_source",
            "VidiSub",
            ws,
            "TASK-04",
            ApprovalScope::Task,
            "Hydrogen executor assignment",
            vec![],
        )
        .unwrap();
    rt.decide_governance_approval(
        &ap_c2.approval_id,
        ApprovalActor::ProductAuthorityUi,
        ApprovalStatus::Approved,
        None,
        "Approved for SeniorExecutor",
    )
    .unwrap();
    assert_eq!(
        rt.evaluate_governance_action(
            SlotId::Hydrogen,
            AgentRole::SeniorExecutor,
            GovernanceAction::WriteWorkspaceSource {
                target_paths: vec![r"C:\Workspace\DemoRepo\src\a.rs".into()],
            },
            "VidiSub",
            ws,
            "TASK-04",
            None,
            false,
        )
        .outcome,
        PermissionOutcome::Allowed
    );

    // 4. Flexible role transition + model change isolation (changing model NEVER changes role or grants authority!)
    rt.set_slot_assigned_role(SlotId::Flexible, AgentRole::JuniorExecutor, ws)
        .unwrap();
    let ap_f = rt
        .request_governance_approval(
            SlotId::Flexible,
            "write_workspace_source",
            "VidiSub",
            ws,
            "TASK-FLEX",
            ApprovalScope::Task,
            "Flexible impl",
            vec![],
        )
        .unwrap();
    rt.decide_governance_approval(
        &ap_f.approval_id,
        ApprovalActor::ProductAuthorityUi,
        ApprovalStatus::Approved,
        None,
        "Approved",
    )
    .unwrap();
    rt.set_slot_assigned_role(SlotId::Flexible, AgentRole::Tester, ws)
        .unwrap();
    rt.set_slot_model(SlotId::Flexible, "gemini-4-neon".into(), ws)
        .unwrap();
    assert_eq!(
        rt.snapshot().slot(SlotId::Flexible).assigned_role,
        AgentRole::Tester,
        "Changing model must never implicitly expand or change assigned role!"
    );
    assert_eq!(
        rt.evaluate_governance_action(
            SlotId::Flexible,
            AgentRole::Tester,
            GovernanceAction::WriteWorkspaceSource {
                target_paths: vec![r"C:\Workspace\DemoRepo\src\a.rs".into()],
            },
            "VidiSub",
            ws,
            "TASK-FLEX",
            None,
            false,
        )
        .outcome,
        PermissionOutcome::Denied
    );

    // AGY slot can NEVER be assigned ChiefSupervisor
    assert!(rt
        .set_slot_assigned_role(SlotId::Flexible, AgentRole::ChiefSupervisor, ws)
        .is_err());

    rt.shutdown_all();
    let _ = std::fs::remove_file(p);
}

/// DEF-P4-04: Direct `evaluate_vcp_eligibility` enforces Windows workspace path containment and
/// strict candidate/workspace-bound `verification_ref`; empty write scope is rejected everywhere.
#[test]
fn def_p4_04_vcp_path_validation_evidence_binding_and_empty_write_scope() {
    let mut engine = GovernanceEngine::new(vec![], vec![], vec![], vec![], vec![]);
    let ws = r"C:\Workspace\DemoRepo";

    // Approve Neon for WriteWorkspaceSource & ModifyVerifiedCode & CrossTaskModification
    for kind in ["write_workspace_source", "modify_verified_code", "cross_task_modification"] {
        let ap = engine.create_approval_request(
            kind,
            SlotId::Neon,
            "VidiSub",
            ws,
            "TASK-04",
            1,
            ApprovalScope::Task,
            "Approved write",
            vec![],
        );
        engine
            .decide_approval(
                &ap.approval_id,
                ApprovalActor::ProductAuthorityUi,
                ApprovalStatus::Approved,
                None,
                "Approved",
            )
            .unwrap();
    }

    // 1. Empty target_paths MUST be Denied on all write actions!
    for act in [
        GovernanceAction::WriteWorkspaceSource { target_paths: vec![] },
        GovernanceAction::ModifyVerifiedCode {
            target_paths: vec![],
            verification_ref: "vref-empty-test".into(),
        },
        GovernanceAction::CrossTaskModification {
            affected_tasks: vec!["T1".into()],
            target_paths: vec![],
            outside_delegated_scope: true,
        },
    ] {
        assert_eq!(
            engine
                .evaluate(&base_req(SlotId::Neon, AgentRole::SeniorExecutor, act))
                .outcome,
            PermissionOutcome::Denied
        );
    }

    // 2. Hardened Windows path boundary checks (sibling prefix, drive-relative, root-relative, verbatim \\?\)
    let norm = normalize_workspace_path(ws);
    assert!(!paths_within_workspace(&norm, &[]));
    assert!(!paths_within_workspace(&norm, &["".into()]));
    assert!(!paths_within_workspace(&norm, &[r"C:\Workspace\DemoRepo2\src\a.rs".into()]));
    assert!(!paths_within_workspace(&norm, &[r"C:src\a.rs".into()]));
    assert!(!paths_within_workspace(&norm, &[r"\outside.rs".into()]));
    assert!(!paths_within_workspace(&norm, &[r"C:\Workspace\DemoRepo\..\Other\a.rs".into()]));
    assert!(paths_within_workspace(&norm, &[r"\\?\C:\Workspace\DemoRepo\src\a.rs".into()]));
    assert!(paths_within_workspace(&norm, &["c:/workspace/demorepo/src/a.rs".into()]));

    // 3. Direct evaluate_vcp_eligibility: path escape -> Denied!
    engine.record_verification_ref(VerificationReferenceRecord {
        ref_id: "vref-valid-1".into(),
        candidate_id: "cand-vcp-1".into(),
        workspace_path: ws.into(),
        author_slot: "neon".into(),
        verifier_slot: "carbon".into(),
        vcp_eligible: false,
        codex_accepted: true,
        summary: "Verified".into(),
        created_at: Utc::now().to_rfc3339(),
    });
    let mut ev = VcpCandidateEvidence {
        candidate_id: "cand-vcp-1".into(),
        workspace_path: ws.into(),
        logical_boundary_label: "Scoped patch".into(),
        changed_paths: vec![r"C:\Workspace\DemoRepo\..\..\Outside\secret.rs".into()],
        author_slot: SlotId::Neon,
        verifier_slot: Some(SlotId::Carbon),
        tests_passed: true,
        regression_protected: true,
        existing_verified_code_preserved: true,
        user_changes_protected: true,
        codex_technical_acceptance: true,
        bounded_commit_authorized: true,
        verification_ref: "vref-valid-1".into(),
    };
    let esc_res = engine.evaluate_vcp_eligibility(&ev, true);
    assert!(!esc_res.eligible);
    assert_eq!(esc_res.outcome, PermissionOutcome::Denied);

    // 4. Empty verification_ref -> Blocked; arbitrary unrecorded ref -> Blocked; unrelated candidate/workspace ref -> Blocked!
    ev.changed_paths = vec![r"C:\Workspace\DemoRepo\src\lib.rs".into()];
    ev.verification_ref = "".into();
    assert!(!engine.evaluate_vcp_eligibility(&ev, true).eligible);

    ev.verification_ref = "arbitrary-unrecorded-string".into();
    assert!(!engine.evaluate_vcp_eligibility(&ev, true).eligible);

    engine.record_verification_ref(VerificationReferenceRecord {
        ref_id: "vref-wrong-cand".into(),
        candidate_id: "cand-OTHER".into(),
        workspace_path: ws.into(),
        author_slot: "neon".into(),
        verifier_slot: "carbon".into(),
        vcp_eligible: true,
        codex_accepted: true,
        summary: "Other candidate".into(),
        created_at: Utc::now().to_rfc3339(),
    });
    ev.verification_ref = "vref-wrong-cand".into();
    assert!(!engine.evaluate_vcp_eligibility(&ev, true).eligible);

    engine.record_verification_ref(VerificationReferenceRecord {
        ref_id: "vref-wrong-ws".into(),
        candidate_id: "cand-vcp-1".into(),
        workspace_path: r"C:\Workspace\OtherRepo".into(),
        author_slot: "neon".into(),
        verifier_slot: "carbon".into(),
        vcp_eligible: true,
        codex_accepted: true,
        summary: "Other workspace".into(),
        created_at: Utc::now().to_rfc3339(),
    });
    ev.verification_ref = "vref-wrong-ws".into();
    assert!(!engine.evaluate_vcp_eligibility(&ev, true).eligible);

    // 5. Properly bound verification_ref + valid paths -> Allowed (`eligible: true`)!
    ev.verification_ref = "vref-valid-1".into();
    let ok = engine.evaluate_vcp_eligibility(&ev, true);
    assert!(ok.eligible);
    assert_eq!(ok.outcome, PermissionOutcome::Allowed);
}

/// DEF-P4-05: Ownership reconciliation works independently of `Idle` slot state for both
/// `Uncertain` and `Suspended` holds, blocks unsafe release, survives restart, and evaluates
/// actual persisted assigned roles (including Flexible role changes).
#[test]
fn def_p4_05_idle_ownership_reconciliation_and_persisted_assigned_roles() {
    let (store, p) = temp_store("def_p4_05");
    let ws = r"C:\Workspace\DemoRepo";

    // Session 1: Neon acquires ExclusiveWriter on ws, Hydrogen assigned SeniorExecutor, Carbon stays read-only Researcher, then restart!
    {
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt1");
        rt.acquire_workspace_write_ownership(
            SlotId::Neon,
            AgentRole::SeniorExecutor,
            ws,
            vec!["src/".into()],
            "TASK-05",
        )
        .unwrap();
        rt.set_slot_assigned_role(SlotId::Hydrogen, AgentRole::SeniorExecutor, ws)
            .unwrap();
        rt.set_slot_assigned_role(SlotId::Carbon, AgentRole::Researcher, ws)
            .unwrap();
        rt.shutdown_all();
    }

    // Session 2: Restart -> Neon is Idle yet holds Uncertain ownership; Hydrogen & Carbon retain persisted roles!
    {
        let store2 = StateStore::open_at(p.clone()).expect("reopen2");
        let rt2 = RuntimeManager::new(store2, Arc::new(|_| {})).expect("rt2");
        let snap = rt2.snapshot();
        assert_eq!(snap.slot(SlotId::Neon).operation_state, SlotOperationState::Idle);
        assert_eq!(snap.slot(SlotId::Hydrogen).assigned_role, AgentRole::SeniorExecutor);
        assert_eq!(snap.slot(SlotId::Carbon).assigned_role, AgentRole::Researcher);
        assert_eq!(snap.recovery_label(), "Reconciliation Required");

        // Unsafe release attempts MUST fail!
        assert!(rt2
            .reconcile_workspace_ownership(SlotId::Neon, ApprovalActor::ProductAuthorityUi, "short", ws)
            .is_err());
        assert!(rt2
            .reconcile_workspace_ownership(
                SlotId::Neon,
                ApprovalActor::AiModelProseUnverified,
                "AI claims everything is clean",
                ws,
            )
            .is_err());
        assert!(rt2
            .reconcile_workspace_ownership(
                SlotId::Neon,
                ApprovalActor::CodexBoundedMediation,
                "Codex claims clean without DA3",
                ws,
            )
            .is_err());

        // Normal release_workspace_ownership MUST NOT silently release Uncertain hold!
        rt2.release_workspace_ownership(SlotId::Neon);
        assert_eq!(rt2.snapshot().recovery_label(), "Reconciliation Required");

        // Authorized ProductAuthorityUi reconciliation with valid evidence on Idle slot SUCCEEDS!
        let rec_unc = rt2
            .reconcile_workspace_ownership(
                SlotId::Neon,
                ApprovalActor::ProductAuthorityUi,
                "Manually verified git status clean after crash",
                ws,
            )
            .expect("reconcile Uncertain while Idle");
        assert_eq!(rec_unc.len(), 1);
        assert_eq!(rt2.snapshot().recovery_label(), "Clear");

        // Now test Idle slot with Suspended ownership hold surviving restart!
        rt2.acquire_workspace_write_ownership(
            SlotId::Hydrogen,
            AgentRole::JuniorExecutor,
            ws,
            vec!["src/".into()],
            "TASK-SUS",
        )
        .unwrap();
        let sus = rt2.suspend_workspace_ownership(ws);
        assert_eq!(sus.len(), 1);
        rt2.shutdown_all();
    }

    // Session 3: Restart -> Suspended hold persists on Idle Hydrogen; release_workspace_ownership cannot bypass;
    // explicit reconciliation with evidence clears it cleanly!
    {
        let store3 = StateStore::open_at(p.clone()).expect("reopen3");
        let rt3 = RuntimeManager::new(store3, Arc::new(|_| {})).expect("rt3");
        assert_eq!(rt3.snapshot().slot(SlotId::Hydrogen).operation_state, SlotOperationState::Idle);
        assert_eq!(rt3.snapshot().recovery_label(), "Reconciliation Required");

        // Normal release cannot bypass Suspended hold
        rt3.release_workspace_ownership(SlotId::Hydrogen);
        assert_eq!(rt3.snapshot().recovery_label(), "Reconciliation Required");

        // Reconcile Suspended hold while Idle with valid evidence -> Clear!
        let rec_sus = rt3
            .reconcile_workspace_ownership(
                SlotId::Hydrogen,
                ApprovalActor::ProductAuthorityUi,
                "Inspected suspended workspace; confirmed no stray edits",
                ws,
            )
            .expect("reconcile Suspended while Idle");
        assert_eq!(rec_sus.len(), 1);
        assert_eq!(rt3.snapshot().recovery_label(), "Clear");

        // Active Sending operation state blocks ownership reconciliation!
        let mut eng = GovernanceEngine::new(vec![], vec![], vec![], vec![], vec![]);
        eng.acquire_ownership(
            ws,
            vec!["src/".into()],
            SlotId::Neon,
            AgentRole::SeniorExecutor,
            1,
            "TASK-BUSY",
            OwnershipMode::ExclusiveWriter,
        )
        .unwrap();
        eng.suspend_workspace_ownerships(ws);
        assert!(eng
            .reconcile_slot_ownership(
                SlotId::Neon,
                ApprovalActor::ProductAuthorityUi,
                "Attempt while sending",
                SlotOperationState::Sending,
            )
            .is_err());

        rt3.shutdown_all();
    }

    let _ = std::fs::remove_file(p);
}

/// DEF-P4-06: Durable governance decision records on `set_slot_effort` / `bind_session`,
/// same-slot ownership idempotency (zero duplicate rows), and rejection of silent task/scope merging.
#[test]
fn def_p4_06_governance_records_and_same_slot_ownership_idempotency() {
    let (store, p) = temp_store("def_p4_06");
    let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
    let ws = r"C:\Workspace\DemoRepo";

    // 1. set_slot_effort persists durable GovernanceDecisionRecord
    rt.set_slot_effort(SlotId::Neon, "high".into(), ws)
        .expect("set effort");
    assert!(rt
        .snapshot()
        .governance
        .recent_decisions
        .iter()
        .any(|d| d.slot_id == "neon"
            && d.action_kind == "change_slot_effort"
            && d.outcome == PermissionOutcome::Allowed));

    // 2. Duplicate session bind logs Blocked GovernanceDecisionRecord
    let _ = rt.bind_and_connect_existing_session(
        SlotId::Hydrogen,
        ws.into(),
        "sess-dup-gov-check".into(),
        "Hydrogen Session".into(),
    );
    let dup_res = rt.bind_and_connect_existing_session(
        SlotId::Neon,
        ws.into(),
        "sess-dup-gov-check".into(),
        "Duplicate Attempt".into(),
    );
    assert!(dup_res.is_err());
    assert!(rt
        .snapshot()
        .governance
        .recent_decisions
        .iter()
        .any(|d| d.slot_id == "neon"
            && d.action_kind == "bind_session"
            && d.outcome == PermissionOutcome::Blocked));

    // 3. Same-slot identical acquire_ownership is idempotent (same ownership_id, 1 active row!)
    let first = rt
        .acquire_workspace_write_ownership(
            SlotId::Neon,
            AgentRole::SeniorExecutor,
            ws,
            vec!["src/".into()],
            "TASK-IDEM",
        )
        .unwrap();
    let second = rt
        .acquire_workspace_write_ownership(
            SlotId::Neon,
            AgentRole::SeniorExecutor,
            "c:/workspace/demorepo/",
            vec!["SRC/".into()],
            "TASK-IDEM",
        )
        .unwrap();
    assert_eq!(first.ownership_id, second.ownership_id);
    let active_count = rt
        .snapshot()
        .governance
        .ownerships
        .iter()
        .filter(|o| o.state == OwnershipState::Active && o.mode == OwnershipMode::ExclusiveWriter)
        .count();
    assert_eq!(active_count, 1, "Idempotent acquisition must never create duplicate active rows!");

    // 4. Same-slot acquisition with DIFFERENT task_id or DIFFERENT path_scope is REJECTED (no silent merge!)
    assert!(rt
        .acquire_workspace_write_ownership(
            SlotId::Neon,
            AgentRole::SeniorExecutor,
            ws,
            vec!["src/".into()],
            "TASK-OTHER",
        )
        .is_err());
    assert!(rt
        .acquire_workspace_write_ownership(
            SlotId::Neon,
            AgentRole::SeniorExecutor,
            ws,
            vec!["ui/".into()],
            "TASK-IDEM",
        )
        .is_err());

    // 5. 8-thread concurrent Single-Writer & same-slot idempotency race test
    let barrier = std::sync::Arc::new(std::sync::Barrier::new(8));
    let rt_arc = std::sync::Arc::new(rt);
    rt_arc.release_workspace_ownership(SlotId::Neon);
    let mut handles = Vec::new();
    for i in 0..8 {
        let b = std::sync::Arc::clone(&barrier);
        let r = std::sync::Arc::clone(&rt_arc);
        let slot = if i % 2 == 0 {
            SlotId::Neon
        } else {
            SlotId::Hydrogen
        };
        let role = if slot == SlotId::Neon {
            AgentRole::SeniorExecutor
        } else {
            AgentRole::JuniorExecutor
        };
        let ws_variant = if i % 2 == 0 {
            r"C:\Workspace\DemoRepo".to_string()
        } else {
            "c:/workspace/demorepo/".to_string()
        };
        handles.push(std::thread::spawn(move || {
            b.wait();
            r.acquire_workspace_write_ownership(
                slot,
                role,
                &ws_variant,
                vec!["src/".into()],
                "TASK-RACE",
            )
        }));
    }
    let mut ok_ids = Vec::new();
    for h in handles {
        if let Ok(rec) = h.join().unwrap() {
            ok_ids.push(rec.ownership_id);
        }
    }
    assert!(!ok_ids.is_empty());
    // Every successful thread must share the EXACT same single ownership_id (zero duplicates, strict Single-Writer)!
    let first_id = &ok_ids[0];
    assert!(ok_ids.iter().all(|id| id == first_id));
    let race_active = rt_arc
        .snapshot()
        .governance
        .ownerships
        .iter()
        .filter(|o| o.state == OwnershipState::Active && o.mode == OwnershipMode::ExclusiveWriter)
        .count();
    assert_eq!(race_active, 1);

    // 6. Reopen SQLite and verify durable GovernanceDecisionRecords survived restart
    rt_arc.shutdown_all();
    let store2 = StateStore::open_at(p.clone()).expect("reopen");
    let decs = store2.load_recent_governance_decisions(50).unwrap();
    assert!(decs.iter().any(|d| d.action_kind == "change_slot_effort"));
    assert!(decs
        .iter()
        .any(|d| d.action_kind == "bind_session" && d.outcome == PermissionOutcome::Blocked));

    let _ = std::fs::remove_file(p);
}
