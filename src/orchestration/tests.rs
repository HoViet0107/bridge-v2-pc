use super::workspace::{capture_workspace_snapshot, compare_workspace_snapshots, sha256_bytes};
use super::*;
use crate::adapters::{SlotOperationState, TurnEndKind, TurnEvent, TurnOutcome};
use crate::governance::{
    paths_within_workspace, AgentRole, ApprovalActor, ApprovalCondition, ApprovalScope,
    ApprovalStatus, GovernanceAction, OwnershipMode, OwnershipState, PermissionOutcome,
};
use crate::runtime::{RuntimeManager, SlotId};
use crate::storage::{StateStore, CURRENT_SCHEMA_VERSION};
use std::path::PathBuf;
use std::sync::{Arc, Barrier};
use uuid::Uuid;

fn temp_db(tag: &str) -> (StateStore, PathBuf) {
    let p = std::env::temp_dir().join(format!(
        "bridge_v2_orch_test_{}_{}.sqlite",
        tag,
        Uuid::new_v4()
    ));
    let store = StateStore::open_at(p.clone()).expect("open temp store");
    (store, p)
}

fn temp_workspace(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "bridge_v2_orch_ws_{}_{}",
        tag,
        Uuid::new_v4()
    ));
    std::fs::create_dir_all(dir.join("src")).expect("create temp workspace");
    std::fs::write(dir.join("src").join("main.rs"), "fn main() {}\n").expect("seed main.rs");
    dir
}

fn grant_write_approval(
    rt: &RuntimeManager,
    slot_id: SlotId,
    workspace: &str,
    task_id: &str,
    scope: ApprovalScope,
) -> String {
    let req = rt
        .request_governance_approval(
            slot_id,
            "write_workspace_source",
            "VidiSub",
            workspace,
            task_id,
            scope,
            "Authorized for Phase 5 test",
            vec![],
        )
        .expect("request approval");
    rt.decide_governance_approval(
        &req.approval_id,
        ApprovalActor::ProductAuthorityUi,
        ApprovalStatus::Approved,
        None,
        "Product Authority approved",
    )
    .expect("approve");
    req.approval_id
}

/// 1. Operation lifecycle transitions, simulated crash recovery (`Dispatching`/`Running` -> `Unknown`
///    retaining ownership, zero blind replay), and `Technical Acceptance` != `User Acceptance` != `Completed`.
#[test]
fn orch_01_operation_lifecycle_crash_recovery_and_acceptance_separation() {
    let (store, db_path) = temp_db("lifecycle_crash");
    let ws = temp_workspace("lifecycle_crash");
    let ws_str = ws.to_string_lossy().to_string();

    let (task_id, impl_op_id) = {
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let (task, ops) = rt
            .create_orchestrated_task(
                "Implement Export Fix".into(),
                "Fix subtitle export timing".into(),
                "VidiSub".into(),
                ws_str.clone(),
                vec!["src/main.rs".into()],
                vec![],
                SlotId::Hydrogen,
                SlotId::Carbon,
                false,
            )
            .expect("create task");
        let op1 = &ops[0]; // Codex FrameTaskPrompt
        let op2 = &ops[1]; // Hydrogen ImplementChange
        assert_eq!(op1.state, OperationState::Queued);

        // Dispatch & complete op1 (read-only: acquires ActiveExecutionOwner WITHOUT ExclusiveWriter!)
        let h1 = rt
            .dispatch_orchestrated_operation_atomic(&op1.operation_id, false, false)
            .expect("dispatch op1");
        assert!(h1.ownership_id.is_none());
        rt.mark_operation_running(&h1.operation_id, &h1.attempt_id, "turn-1")
            .expect("mark running");
        let st1 = rt
            .finalize_orchestrated_operation(
                &h1.operation_id,
                &h1.attempt_id,
                TurnEndKind::Completed,
                "Codex framed task scope cleanly.".into(),
                None,
                None,
                true,
                None,
            )
            .expect("finalize op1");
        assert_eq!(st1, OperationState::Completed);

        // Grant write approval for Hydrogen & dispatch op2 (`ImplementChange`)
        grant_write_approval(&rt, SlotId::Hydrogen, &ws_str, &task.task_id, ApprovalScope::Task);
        let h2 = rt
            .dispatch_orchestrated_operation_atomic(&op2.operation_id, false, false)
            .expect("dispatch op2");
        assert!(h2.ownership_id.is_some());
        rt.mark_operation_running(&h2.operation_id, &h2.attempt_id, "turn-2")
            .expect("mark op2 running");

        // Simulate abrupt Bridge crash BEFORE finalize (drop RuntimeManager while op2 is Running!)
        rt.shutdown_all();
        (task.task_id, op2.operation_id.clone())
    };

    // Cold restart: reopen SQLite store and verify op2 -> Unknown, ownership -> UncertainReconciliationRequired,
    // ZERO blind replay, and handover blocked by HG-02 until reconciled!
    {
        let store2 = StateStore::open_at(db_path.clone()).expect("reopen store");
        assert_eq!(store2.schema_version().unwrap(), CURRENT_SCHEMA_VERSION);
        let rt2 = RuntimeManager::new(store2, Arc::new(|_| {})).expect("rt2");
        let snap = rt2.snapshot();

        let recovered_op = snap
            .orchestration
            .operations
            .iter()
            .find(|o| o.operation_id == impl_op_id)
            .expect("op2 persisted");
        assert_eq!(recovered_op.state, OperationState::Unknown);
        assert!(!recovered_op.stop_confirmed);

        assert!(
            snap.governance.ownerships.iter().any(|o| {
                o.holder_slot == "hydrogen"
                    && o.mode == OwnershipMode::ExclusiveWriter
                    && o.state == OwnershipState::UncertainReconciliationRequired
            }),
            "Active ExclusiveWriter must become UncertainReconciliationRequired on crash restart"
        );

        // HG-02 blocks any downstream operation while Uncertain hold & Unknown op remain
        let ver_op = snap
            .orchestration
            .operations
            .iter()
            .find(|o| o.task_id == task_id && o.kind == OperationKind::IndependentVerification)
            .unwrap()
            .clone();
        let eval = rt2.evaluate_handover_for_operation(&ver_op.operation_id, false);
        assert!(!eval.all_passed);
        assert!(eval.gates.iter().any(|g| g.gate_id == "HG-02" && !g.passed));

        // Explicit Product Authority reconciliation clears hold with machine-observed snapshot
        rt2.reconcile_workspace_ownership(
            SlotId::Hydrogen,
            ApprovalActor::ProductAuthorityUi,
            "Verified Hydrogen process exited and checked files manually.",
            &ws_str,
        )
        .expect("reconcile ownership");

        // User acceptance cannot bypass mandatory Codex Technical Acceptance (`IV.9`)
        assert!(
            rt2.accept_task_as_user(&task_id).is_err(),
            "User acceptance must be rejected before Technical Acceptance"
        );

        rt2.shutdown_all();
    }

    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_dir_all(&ws);
}


/// 2. Sequential execution invariant (second op queued/blocked while first slot executes),
///    dependency-aware queue, and all 7 handover gates (`HG-01`..`HG-07`).
#[test]
fn orch_02_sequential_execution_dependency_aware_queue_and_seven_handover_gates() {
    let (store, db_path) = temp_db("seq_gates");
    let ws = temp_workspace("seq_gates");
    let ws_str = ws.to_string_lossy().to_string();
    let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");

    let (task, ops) = rt
        .create_orchestrated_task(
            "Sequential Handover Chain".into(),
            "Verify HG-01..HG-07".into(),
            "VidiSub".into(),
            ws_str.clone(),
            vec!["src/main.rs".into()],
            vec![],
            SlotId::Hydrogen,
            SlotId::Carbon,
            false,
        )
        .expect("create task");
    let op_frame = ops[0].operation_id.clone();
    let op_impl = ops[1].operation_id.clone();
    let op_verify = ops[2].operation_id.clone();
    let op_review = ops[3].operation_id.clone();

    // Enqueue an independent read-only survey on Neon (no dependencies)
    let ind_op = rt
        .enqueue_independent_readonly_op(&task.task_id, SlotId::Neon, OperationKind::SurveyOrResearch)
        .expect("enqueue independent survey");

    // HG-01 blocks op_impl before op_frame completes
    let eval_impl_early = rt.evaluate_handover_for_operation(&op_impl, false);
    assert!(!eval_impl_early.all_passed);
    assert!(eval_impl_early.gates.iter().any(|g| g.gate_id == "HG-01" && !g.passed));

    // Dispatch op_frame on Codex (holds ActiveExecutionOwner WITHOUT ExclusiveWriter!)
    let h_frame = rt
        .dispatch_orchestrated_operation_atomic(&op_frame, false, false)
        .expect("dispatch frame");
    assert_eq!(
        rt.snapshot().orchestration.control.active_execution_owner_slot,
        Some(SlotId::Codex)
    );
    assert!(
        rt.snapshot()
            .governance
            .ownerships
            .iter()
            .all(|o| o.mode != OwnershipMode::ExclusiveWriter),
        "Read-only FrameTaskPrompt must NOT acquire ExclusiveWriter"
    );

    // V4.0 §4.3: Canonical-worktree Single-Writer allows parallel read-only ops on non-conflicting slots
    // while strictly blocking a concurrent write-capable op on the same canonical workspace.
    let eval_ro = rt.evaluate_handover_for_operation(&ind_op.operation_id, false);
    let hg03_ro = eval_ro.gates.iter().find(|g| g.gate_id == "HG-03").expect("HG-03 read-only");
    assert!(
        hg03_ro.passed,
        "V4.0 allows parallel read-only ops on non-conflicting slots: {}",
        hg03_ro.detail
    );

    // Enqueue a second task targeting the SAME canonical workspace and verify HG-03 rejects its write op!
    let (_conflict_task, conflict_ops) = rt
        .create_orchestrated_task(
            "Concurrent write conflict check".into(),
            "Verify HG-03 blocks concurrent write on same workspace".into(),
            "VidiSub".into(),
            ws_str.clone(),
            vec!["src/other.rs".into()],
            vec![],
            SlotId::Neon,
            SlotId::Carbon,
            false,
        )
        .expect("create conflict task");
    let conflict_write_op = conflict_ops
        .iter()
        .find(|o| o.kind.is_write_capable())
        .expect("write op in conflict task");
    let eval_wr = rt.evaluate_handover_for_operation(&conflict_write_op.operation_id, false);
    let hg03_wr = eval_wr.gates.iter().find(|g| g.gate_id == "HG-03").expect("HG-03 write");
    assert!(!hg03_wr.passed, "HG-03 must reject concurrent write on same canonical workspace");
    assert!(
        hg03_wr.detail.contains("Single-Writer"),
        "Expected Single-Writer detail, got: {}",
        hg03_wr.detail
    );
    let err_concurrent = rt.dispatch_orchestrated_operation_atomic(&conflict_write_op.operation_id, false, false);
    assert!(err_concurrent.is_err());
    let err_msg = err_concurrent.unwrap_err();
    assert!(
        err_msg.contains("HG-03") || err_msg.contains("HG-01"),
        "Expected HG-03 (or predecessor HG-01) failure, got: {}",
        err_msg
    );

    // Complete op_frame cleanly
    rt.finalize_orchestrated_operation(
        &h_frame.operation_id,
        &h_frame.attempt_id,
        TurnEndKind::Completed,
        "Scope framed for src/main.rs".into(),
        None,
        None,
        true,
        None,
    )
    .expect("complete frame");

    // Now op_impl is blocked on HG-07 (missing write approval), while independent Neon survey IS eligible!
    // Dependency-aware queue MUST NOT hide eligible independent read-only check behind blocked op_impl!
    let eval_impl_no_apr = rt.evaluate_handover_for_operation(&op_impl, false);
    assert!(eval_impl_no_apr.gates.iter().any(|g| g.gate_id == "HG-07" && !g.passed));
    let h_ind = rt
        .dispatch_orchestrated_operation_atomic(&ind_op.operation_id, false, false)
        .expect("independent read-only survey eligible when head write op is waiting approval");
    rt.finalize_orchestrated_operation(
        &h_ind.operation_id,
        &h_ind.attempt_id,
        TurnEndKind::Completed,
        "Independent survey complete".into(),
        None,
        None,
        true,
        None,
    )
    .expect("complete survey");

    // Grant write approval -> dispatch & complete op_impl (acquires & releases ExclusiveWriter + captures snapshots!)
    grant_write_approval(&rt, SlotId::Hydrogen, &ws_str, &task.task_id, ApprovalScope::Task);
    let h_impl = rt
        .dispatch_orchestrated_operation_atomic(&op_impl, false, false)
        .expect("dispatch impl");
    assert!(h_impl.ownership_id.is_some());
    rt.finalize_orchestrated_operation(
        &h_impl.operation_id,
        &h_impl.attempt_id,
        TurnEndKind::Completed,
        "Implemented fix cleanly".into(),
        None,
        None,
        true,
        None,
    )
    .expect("complete impl");

    // Verify HG-04 passed & dispatch Carbon IndependentVerification -> Codex TechnicalReview -> Accepted != Completed
    let h_ver = rt
        .dispatch_orchestrated_operation_atomic(&op_verify, false, false)
        .expect("dispatch independent verify on Carbon");
    assert!(h_ver.ownership_id.is_none());
    rt.finalize_orchestrated_operation(
        &h_ver.operation_id,
        &h_ver.attempt_id,
        TurnEndKind::Completed,
        "Carbon independent verification passed".into(),
        None,
        None,
        true,
        None,
    )
    .expect("complete verify");

    let h_rev = rt
        .dispatch_orchestrated_operation_atomic(&op_review, false, false)
        .expect("dispatch Codex technical review");
    rt.finalize_orchestrated_operation(
        &h_rev.operation_id,
        &h_rev.attempt_id,
        TurnEndKind::Completed,
        "Codex technical review accepted".into(),
        None,
        None,
        true,
        None,
    )
    .expect("complete tech review");

    let snap_after_rev = rt.snapshot();
    let t = snap_after_rev
        .orchestration
        .tasks
        .iter()
        .find(|t| t.task_id == task.task_id)
        .unwrap();
    assert!(t.technical_accepted);
    assert!(!t.user_accepted);
    assert_eq!(t.state, TaskState::Accepted, "Accepted MUST remain distinct from Completed");

    // Explicit Product Authority User Acceptance finalizes Completed
    let t_done = rt.accept_task_as_user(&task.task_id).expect("user accept");
    assert_eq!(t_done.state, TaskState::Completed);

    rt.shutdown_all();
    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_dir_all(&ws);
}


/// 3. Conflict-aware separation of duties (`Author`/`Modifier` slot or session—including `Flexible`
///    after mandatory context clear and `Codex` under `CSG10`—blocked from `IndependentVerification`),
///    plus Flexible mandatory post-assignment context-clear gate before reuse on a new task!
#[test]
fn orch_03_separation_of_duties_flexible_clear_gate_and_codex_csg10() {
    let (store, db_path) = temp_db("sod_flex_csg10");
    let ws = temp_workspace("sod_flex_csg10");
    let ws_str = ws.to_string_lossy().to_string();
    let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");

    // Part A: Flexible (Slot 5) authors Task 1 -> must clear before Task 2 -> STILL blocked from verifying Task 1!
    rt.set_slot_assigned_role(SlotId::Flexible, AgentRole::SeniorExecutor, &ws_str)
        .expect("assign Flexible executor");
    let (task1, ops1) = rt
        .create_orchestrated_task(
            "Flexible Author Task".into(),
            "Flexible edits src/main.rs".into(),
            "VidiSub".into(),
            ws_str.clone(),
            vec!["src/main.rs".into()],
            vec![],
            SlotId::Flexible,
            SlotId::Flexible, // Intentionally set verifier == Flexible to prove HG-05 blocks self-review!
            false,
        )
        .expect("create task1");
    let h_f1 = rt
        .dispatch_orchestrated_operation_atomic(&ops1[0].operation_id, false, false)
        .expect("frame1");
    rt.finalize_orchestrated_operation(
        &h_f1.operation_id,
        &h_f1.attempt_id,
        TurnEndKind::Completed,
        "Framed".into(),
        None,
        None,
        true,
        None,
    )
    .unwrap();

    grant_write_approval(&rt, SlotId::Flexible, &ws_str, &task1.task_id, ApprovalScope::Task);
    let h_impl1 = rt
        .dispatch_orchestrated_operation_atomic(&ops1[1].operation_id, false, false)
        .expect("flexible impl");
    rt.finalize_orchestrated_operation(
        &h_impl1.operation_id,
        &h_impl1.attempt_id,
        TurnEndKind::Completed,
        "Flexible edited src/main.rs".into(),
        None,
        None,
        true,
        None,
    )
    .unwrap();

    // Flexible is now PendingClearAfterCompletion!
    assert_eq!(
        rt.snapshot().orchestration.control.flexible_context_state,
        FlexibleSlotContextState::PendingClearAfterCompletion
    );

    // Create a NEW task (Task 2) assigning Flexible -> MUST be blocked until context clear!
    let (task2, ops2) = rt
        .create_orchestrated_task(
            "New Task Using Flexible".into(),
            "Survey on Task 2".into(),
            "VidiSub".into(),
            ws_str.clone(),
            vec!["src/main.rs".into()],
            vec![],
            SlotId::Hydrogen,
            SlotId::Flexible,
            false,
        )
        .expect("create task2");
    let flex_survey_t2 = rt
        .enqueue_independent_readonly_op(&task2.task_id, SlotId::Flexible, OperationKind::SurveyOrResearch)
        .expect("enqueue flexible survey on task2");
    let blocked_before_clear =
        rt.dispatch_orchestrated_operation_atomic(&flex_survey_t2.operation_id, false, false);
    assert!(blocked_before_clear.is_err());
    assert!(
        blocked_before_clear.unwrap_err().contains("MUST clear working context"),
        "Flexible must be blocked on new task before clearing prior assignment context"
    );

    // Clear Flexible context -> now eligible for Task 2!
    rt.clear_flexible_assignment_context(&ws_str)
        .expect("clear flexible context");
    assert_eq!(
        rt.snapshot().orchestration.control.flexible_context_state,
        FlexibleSlotContextState::Clean
    );
    let h_t2 = rt
        .dispatch_orchestrated_operation_atomic(&flex_survey_t2.operation_id, false, false)
        .expect("Flexible eligible on new task after mandatory clear");
    rt.finalize_orchestrated_operation(
        &h_t2.operation_id,
        &h_t2.attempt_id,
        TurnEndKind::Completed,
        "Survey done".into(),
        None,
        None,
        true,
        None,
    )
    .unwrap();
    rt.clear_flexible_assignment_context(&ws_str).unwrap();

    // CRITICAL: Even AFTER context clear, Flexible STILL CANNOT verify Task 1 (`ops1[2]`)!
    let err_flex_self_verify =
        rt.dispatch_orchestrated_operation_atomic(&ops1[2].operation_id, false, false);
    assert!(err_flex_self_verify.is_err());
    assert!(
        err_flex_self_verify.unwrap_err().contains("Conflict of interest"),
        "Cleared Flexible slot must STILL be blocked from verifying its own prior task edits"
    );

    // Part B: Codex under CSG10 (SeniorExecutor + DA3 approval) authors Task 3 ->
    // Codex CANNOT self-verify (`IndependentVerification` rejected by HG-05)!
    let _ = ops2;
    rt.set_slot_assigned_role(SlotId::Codex, AgentRole::SeniorExecutor, &ws_str)
        .expect("assign Codex CSG10 executor");
    let (task3, ops3) = rt
        .create_orchestrated_task(
            "Codex CSG10 Task".into(),
            "Bounded Codex direct edit".into(),
            "VidiSub".into(),
            ws_str.clone(),
            vec!["src/main.rs".into()],
            vec![],
            SlotId::Codex,
            SlotId::Codex, // Self-verify attempt under CSG10
            false,
        )
        .expect("create task3");
    let h_f3 = rt
        .dispatch_orchestrated_operation_atomic(&ops3[0].operation_id, false, false)
        .expect("frame3");
    rt.finalize_orchestrated_operation(
        &h_f3.operation_id,
        &h_f3.attempt_id,
        TurnEndKind::Completed,
        "Framed".into(),
        None,
        None,
        true,
        None,
    )
    .unwrap();
    grant_write_approval(&rt, SlotId::Codex, &ws_str, &task3.task_id, ApprovalScope::Task);
    let h_impl3 = rt
        .dispatch_orchestrated_operation_atomic(&ops3[1].operation_id, false, false)
        .expect("Codex CSG10 write allowed with DA3 approval");
    rt.finalize_orchestrated_operation(
        &h_impl3.operation_id,
        &h_impl3.attempt_id,
        TurnEndKind::Completed,
        "Codex CSG10 edit completed".into(),
        None,
        None,
        true,
        None,
    )
    .unwrap();

    let err_codex_self_ver =
        rt.dispatch_orchestrated_operation_atomic(&ops3[2].operation_id, false, false);
    assert!(err_codex_self_ver.is_err());
    assert!(
        err_codex_self_ver.unwrap_err().contains("Conflict of interest"),
        "Codex CSG10 author must be rejected as IndependentVerification reviewer (CSR-R59)"
    );

    rt.shutdown_all();
    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_dir_all(&ws);
}


/// 4. `KL-P4-04`: Atomic 12-thread race on `evaluate + consume_if_once + acquire_ownership + intent_persist`,
///    rollback on durable pre-dispatch intent failure, and `AssignSlotRole` blocked while assignment is active!
#[test]
fn orch_04_kl_p4_04_atomic_12_thread_race_rollback_and_active_assignment_role_lock() {
    let (store, db_path) = temp_db("kl_p4_04");
    let ws = temp_workspace("kl_p4_04");
    let ws_str = ws.to_string_lossy().to_string();
    let rt = Arc::new(RuntimeManager::new(store, Arc::new(|_| {})).expect("rt"));

    let (task, ops) = rt
        .create_orchestrated_task(
            "Atomic Race Task".into(),
            "Verify KL-P4-04 atomicity".into(),
            "VidiSub".into(),
            ws_str.clone(),
            vec!["src/main.rs".into()],
            vec![],
            SlotId::Hydrogen,
            SlotId::Carbon,
            false,
        )
        .expect("create task");
    let h_f = rt
        .dispatch_orchestrated_operation_atomic(&ops[0].operation_id, false, false)
        .unwrap();
    rt.finalize_orchestrated_operation(
        &h_f.operation_id,
        &h_f.attempt_id,
        TurnEndKind::Completed,
        "Framed".into(),
        None,
        None,
        true,
        None,
    )
    .unwrap();

    // Grant a `Once`-scoped write approval to Hydrogen
    let once_apr_id =
        grant_write_approval(&rt, SlotId::Hydrogen, &ws_str, &task.task_id, ApprovalScope::Once);
    let impl_op_id = ops[1].operation_id.clone();

    // Part A: Simulated pre-dispatch SQLite intent failure MUST roll back `Once` approval,
    // `ActiveExecutionOwner`, and `ExclusiveWriter` cleanly!
    let fail_res = rt.dispatch_orchestrated_operation_atomic(&impl_op_id, false, true);
    assert!(fail_res.is_err());
    let snap_after_rb = rt.snapshot();
    assert!(snap_after_rb.orchestration.control.active_execution_owner_slot.is_none());
    assert!(snap_after_rb
        .governance
        .ownerships
        .iter()
        .all(|o| o.state != OwnershipState::Active));
    let ap_after_rb = snap_after_rb
        .governance
        .approvals
        .iter()
        .find(|a| a.approval_id == once_apr_id)
        .unwrap();
    assert_eq!(
        ap_after_rb.status,
        ApprovalStatus::Approved,
        "Once approval must be rolled back to Approved if pre-dispatch intent persist fails"
    );

    // Part B: 12-thread concurrent race competing to dispatch the same operation & `Once` approval!
    let barrier = Arc::new(Barrier::new(12));
    let mut handles = Vec::new();
    for _ in 0..12 {
        let rt_c = Arc::clone(&rt);
        let b_c = Arc::clone(&barrier);
        let op_c = impl_op_id.clone();
        handles.push(std::thread::spawn(move || {
            b_c.wait();
            rt_c.dispatch_orchestrated_operation_atomic(&op_c, false, false)
        }));
    }
    let mut successes = 0usize;
    let mut failures = 0usize;
    for h in handles {
        match h.join().unwrap() {
            Ok(_) => successes += 1,
            Err(_) => failures += 1,
        }
    }
    assert_eq!(successes, 1, "EXACTLY 1 thread must win the atomic dispatch critical section");
    assert_eq!(failures, 11, "All 11 losing threads must be deterministically rejected");

    let snap = rt.snapshot();
    let ap_consumed = snap
        .governance
        .approvals
        .iter()
        .find(|a| a.approval_id == once_apr_id)
        .unwrap();
    assert_eq!(ap_consumed.status, ApprovalStatus::Consumed);

    // Part C: Active-assignment role-switch lock (`KL-P4-04`):
    // Hydrogen currently holds an active orchestrated assignment (even with SlotOperationState::Idle!).
    // BOTH GovernanceAction::AssignSlotRole AND set_slot_assigned_role MUST block role switch!
    assert_eq!(snap.slot(SlotId::Hydrogen).operation_state, SlotOperationState::Idle);
    let role_eval = rt.evaluate_governance_action(
        SlotId::Hydrogen,
        AgentRole::JuniorExecutor,
        GovernanceAction::AssignSlotRole {
            target_role: AgentRole::Researcher,
        },
        "VidiSub",
        &ws_str,
        &task.task_id,
        None,
        false,
    );
    assert_eq!(role_eval.outcome, PermissionOutcome::Blocked);
    assert!(
        rt.set_slot_assigned_role(SlotId::Hydrogen, AgentRole::Researcher, &ws_str)
            .is_err(),
        "set_slot_assigned_role MUST be blocked while slot holds an active orchestrated assignment"
    );

    rt.shutdown_all();
    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_dir_all(&ws);
}


/// 5. `KL-P4-05`: Live Windows NTFS directory junction (`mklink /J`) pointing outside workspace
///    MUST deterministically fail closed (`Denied`) for both existing and future non-existent targets!
#[test]
fn orch_05_kl_p4_05_live_ntfs_directory_junction_denied() {
    let base = std::env::temp_dir().join(format!("bridge_v2_junc_{}", Uuid::new_v4()));
    let ws_root = base.join("workspace");
    let outside_dir = base.join("outside_secret");
    std::fs::create_dir_all(ws_root.join("src")).expect("create ws_root");
    std::fs::create_dir_all(&outside_dir).expect("create outside_dir");
    std::fs::write(ws_root.join("src").join("ok.rs"), "// inside\n").expect("write ok.rs");
    std::fs::write(outside_dir.join("secret.txt"), "top secret\n").expect("write secret.txt");

    let junction_path = ws_root.join("escape_link");
    let status = std::process::Command::new("cmd")
        .args([
            "/C",
            "mklink",
            "/J",
            &junction_path.to_string_lossy(),
            &outside_dir.to_string_lossy(),
        ])
        .output()
        .expect("run mklink /J");
    assert!(
        status.status.success(),
        "mklink /J failed: {}",
        String::from_utf8_lossy(&status.stderr)
    );

    let ws_str = ws_root.to_string_lossy().to_string();
    // Legitimate in-workspace path passes
    assert!(paths_within_workspace(&ws_str, &["src\\ok.rs".into()]));
    assert!(paths_within_workspace(&ws_str, &["src\\future_file.rs".into()]));

    // Existing file via NTFS junction escaping workspace -> FAIL CLOSED!
    assert!(
        !paths_within_workspace(&ws_str, &["escape_link\\secret.txt".into()]),
        "Existing file inside escaping NTFS junction MUST be denied"
    );
    // Future non-existent file inside NTFS junction -> nearest existing ancestor canonicalizes outside -> FAIL CLOSED!
    assert!(
        !paths_within_workspace(&ws_str, &["escape_link\\nested\\new_escape.rs".into()]),
        "Future non-existent file inside escaping NTFS junction MUST be denied"
    );
    // Absolute path through NTFS junction -> FAIL CLOSED!
    let abs_via_junc = junction_path.join("secret.txt").to_string_lossy().to_string();
    assert!(!paths_within_workspace(&ws_str, &[abs_via_junc.clone()]));

    // Verify GovernanceEngine denies WriteWorkspaceSource through the live junction even with approval!
    let (store, db_path) = temp_db("ntfs_junc_gov");
    let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
    grant_write_approval(&rt, SlotId::Neon, &ws_str, "TASK-JUNC", ApprovalScope::Task);
    let eval = rt.evaluate_governance_action(
        SlotId::Neon,
        AgentRole::SeniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec!["escape_link\\secret.txt".into()],
        },
        "VidiSub",
        &ws_str,
        "TASK-JUNC",
        None,
        false,
    );
    assert_eq!(
        eval.outcome,
        PermissionOutcome::Denied,
        "GovernanceEngine must deterministically deny writes through an escaping NTFS junction"
    );

    // Clean up junction safely BEFORE removing directories
    rt.shutdown_all();
    let _ = std::fs::remove_dir(&junction_path);
    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_dir_all(&base);
}

/// 6. `KL-P4-06`: Confirmed stop vs request + read-only machine-observed workspace snapshot
///    (pure-Rust SHA-256 verification, pre/post diff detection, unconfirmed stop retains ownership).
#[test]
fn orch_06_kl_p4_06_confirmed_stop_and_machine_observed_workspace_snapshot() {
    // Verify pure-Rust FIPS 180-4 SHA-256 against official NIST test vectors
    assert_eq!(
        sha256_bytes(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_bytes(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    let (store, db_path) = temp_db("stop_snapshot");
    let ws = temp_workspace("stop_snapshot");
    let ws_str = ws.to_string_lossy().to_string();
    let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");

    let (task, ops) = rt
        .create_orchestrated_task(
            "Stop & Snapshot Test".into(),
            "Verify KL-P4-06".into(),
            "VidiSub".into(),
            ws_str.clone(),
            vec!["src/main.rs".into()],
            vec![],
            SlotId::Neon,
            SlotId::Carbon,
            false,
        )
        .unwrap();
    let h_f = rt
        .dispatch_orchestrated_operation_atomic(&ops[0].operation_id, false, false)
        .unwrap();
    rt.finalize_orchestrated_operation(
        &h_f.operation_id,
        &h_f.attempt_id,
        TurnEndKind::Completed,
        "Framed".into(),
        None,
        None,
        true,
        None,
    )
    .unwrap();

    grant_write_approval(&rt, SlotId::Neon, &ws_str, &task.task_id, ApprovalScope::Task);
    let h_impl = rt
        .dispatch_orchestrated_operation_atomic(&ops[1].operation_id, false, false)
        .unwrap();
    let pre_snap = capture_workspace_snapshot(&ws_str, &["src/main.rs".into()]);
    assert!(pre_snap.workspace_exists);
    assert_eq!(pre_snap.target_digests.len(), 1);
    assert_eq!(pre_snap.target_digests[0].sha256.len(), 64);

    // Simulate file edit while Neon runs, then request cancel!
    std::fs::write(ws.join("src").join("main.rs"), "fn main() { println!(\"edited\"); }\n")
        .expect("modify target file");
    let ctrl_state = rt.cancel_orchestration().expect("cancel requested");
    assert_eq!(
        ctrl_state,
        OrchestrationControlState::CancelRequested,
        "Cancel request must NOT immediately declare Cancelled while op is active"
    );
    let snap_req = rt.snapshot();
    let op_mid = snap_req
        .orchestration
        .operations
        .iter()
        .find(|o| o.operation_id == h_impl.operation_id)
        .unwrap();
    assert_eq!(op_mid.state, OperationState::Interrupting);
    assert!(!op_mid.stop_confirmed);
    assert!(
        snap_req
            .governance
            .ownerships
            .iter()
            .any(|o| o.holder_slot == "neon" && o.state == OwnershipState::Active),
        "ExclusiveWriter MUST be retained until stop is confirmed"
    );

    // Case A: Unconfirmed stop (`confirmed_stop = false`) -> marks Unknown & suspends ownership!
    let st_unconfirmed = rt
        .finalize_orchestrated_operation(
            &h_impl.operation_id,
            &h_impl.attempt_id,
            TurnEndKind::Interrupted,
            "Adapter disconnected before stop confirmation".into(),
            Some("Unconfirmed stop".into()),
            None,
            false,
            None,
        )
        .unwrap();
    assert_eq!(st_unconfirmed, OperationState::Unknown);
    let snap_after = rt.snapshot();
    assert!(
        snap_after
            .governance
            .ownerships
            .iter()
            .any(|o| o.holder_slot == "neon" && o.state == OwnershipState::Suspended),
        "Unconfirmed stop must retain Suspended safety hold on ExclusiveWriter"
    );

    // Post-operation workspace snapshot captured & detects the modified target file hash!
    let op_after = snap_after
        .orchestration
        .operations
        .iter()
        .find(|o| o.operation_id == h_impl.operation_id)
        .unwrap();
    let post_snap: super::workspace::WorkspaceObservationSnapshot =
        serde_json::from_str(&op_after.post_snapshot_json).expect("post snapshot persisted");
    let diff = compare_workspace_snapshots(&pre_snap, &post_snap);
    assert_eq!(diff.changed_targets, vec!["src/main.rs".to_string()]);

    // Reconcile ownership hold and verify machine-observed snapshot is attached to decision!
    rt.reconcile_workspace_ownership(
        SlotId::Neon,
        ApprovalActor::ProductAuthorityUi,
        "Verified Neon stopped and reviewed modified src/main.rs.",
        &ws_str,
    )
    .expect("reconcile suspended hold");
    let last_dec = rt
        .snapshot()
        .governance
        .recent_decisions
        .first()
        .cloned()
        .expect("decision recorded");
    assert!(last_dec.explanation.contains("Observed workspace:"));

    rt.shutdown_all();
    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_dir_all(&ws);
}


/// 7. Per-logical-operation transport retry (`3` retries on Op 1 do NOT starve Op 2),
///    2-failure mandatory reassessment gate (`Reassessment` budget `2`),
///    and `QuotaExhausted -> WaitingQuota` preserving `Implementation Revision` budget!
#[test]
fn orch_07_per_op_transport_retry_reassessment_gate_and_quota_wait() {
    let (store, db_path) = temp_db("retry_reassess_quota");
    let ws = temp_workspace("retry_reassess_quota");
    let ws_str = ws.to_string_lossy().to_string();
    let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");

    let (task, ops) = rt
        .create_orchestrated_task(
            "Retry, Reassessment & Quota".into(),
            "Verify budgets and quota wait".into(),
            "VidiSub".into(),
            ws_str.clone(),
            vec!["src/main.rs".into()],
            vec![],
            SlotId::Hydrogen,
            SlotId::Carbon,
            false,
        )
        .unwrap();

    // Part A: Op 1 suffers 3 retryable transport errors -> SAME operation_id, 4 distinct ExecutionAttempts!
    let op1_id = ops[0].operation_id.clone();
    for attempt_num in 1..=3 {
        let h = rt
            .dispatch_orchestrated_operation_atomic(&op1_id, false, false)
            .expect("dispatch op1 retry");
        assert_eq!(h.operation_id, op1_id);
        assert_eq!(h.attempt_index, attempt_num);
        let st = rt
            .finalize_orchestrated_operation(
                &h.operation_id,
                &h.attempt_id,
                TurnEndKind::TransportError { retryable: true },
                String::new(),
                Some("Transient stdio EOF".into()),
                None,
                true,
                None,
            )
            .unwrap();
        assert_eq!(st, OperationState::Queued, "Retry {attempt_num}/3 must re-queue same op");
    }
    // Attempt #4 succeeds!
    let h1_ok = rt
        .dispatch_orchestrated_operation_atomic(&op1_id, false, false)
        .expect("attempt 4 succeeds");
    assert_eq!(h1_ok.attempt_index, 4);
    rt.finalize_orchestrated_operation(
        &h1_ok.operation_id,
        &h1_ok.attempt_id,
        TurnEndKind::Completed,
        "Op 1 completed after 3 retries".into(),
        None,
        None,
        true,
        None,
    )
    .unwrap();

    // Part B: Op 2 (`ImplementChange`) STILL has its own full 3 transport retries (Op 1 did NOT starve Op 2!)
    grant_write_approval(&rt, SlotId::Hydrogen, &ws_str, &task.task_id, ApprovalScope::Task);
    let op2_id = ops[1].operation_id.clone();
    for retry_i in 1..=3 {
        let h2 = rt
            .dispatch_orchestrated_operation_atomic(&op2_id, false, false)
            .expect("op2 still has full 3 retries");
        assert_eq!(h2.attempt_index, retry_i);
        let st = rt
            .finalize_orchestrated_operation(
                &h2.operation_id,
                &h2.attempt_id,
                TurnEndKind::TransportError { retryable: true },
                String::new(),
                Some("Transient network drop".into()),
                None,
                true,
                None,
            )
            .unwrap();
        assert_eq!(st, OperationState::Queued);
    }
    let h2_ok = rt
        .dispatch_orchestrated_operation_atomic(&op2_id, false, false)
        .expect("op2 attempt 4");
    rt.finalize_orchestrated_operation(
        &h2_ok.operation_id,
        &h2_ok.attempt_id,
        TurnEndKind::Completed,
        "Impl complete".into(),
        None,
        None,
        true,
        None,
    )
    .unwrap();

    // Part C: `QuotaExhausted -> WaitingQuota` on a `ReviseImplementation` op MUST NOT consume
    // `Implementation Revision` budget or auto-switch model!
    let rev_q = rt
        .enqueue_revision_for_task(&task.task_id, SlotId::Hydrogen, Some(op2_id.clone()))
        .unwrap();
    let h_rq = rt
        .dispatch_orchestrated_operation_atomic(&rev_q.operation_id, false, false)
        .unwrap();
    assert!(h_rq.budget_reservation_id.is_some());
    let model_before = rt.snapshot().slot(SlotId::Hydrogen).requested_model.clone();
    let st_q = rt
        .finalize_orchestrated_operation(
            &h_rq.operation_id,
            &h_rq.attempt_id,
            TurnEndKind::QuotaExhausted,
            String::new(),
            Some("429 Quota Exceeded".into()),
            Some("Resets Dec 12, 23:00".into()),
            true,
            h_rq.budget_reservation_id.as_deref(),
        )
        .unwrap();
    assert_eq!(st_q, OperationState::Waiting);
    let snap_q = rt.snapshot();
    let impl_rev_budget = snap_q
        .budgets
        .iter()
        .find(|b| b.key == "implementation_revision")
        .unwrap();
    assert_eq!(
        impl_rev_budget.used, 0,
        "QuotaExhausted must NEVER burn Implementation Revision budget (DEC-023 / IV.10)"
    );
    assert_eq!(
        snap_q.slot(SlotId::Hydrogen).requested_model,
        model_before,
        "QuotaExhausted must NEVER auto-switch slot model"
    );
    assert_eq!(
        snap_q
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == task.task_id)
            .unwrap()
            .state,
        TaskState::SuspendedQuota
    );

    // Explicit Resume moves WaitingQuota back to Queued cleanly!
    rt.resume_orchestration().expect("resume after quota reset");

    // Part D: 2 consecutive failed revisions trigger mandatory reassessment gate blocking blind revision #3!
    let h_r1 = rt
        .dispatch_orchestrated_operation_atomic(&rev_q.operation_id, false, false)
        .unwrap();
    rt.finalize_orchestrated_operation(
        &h_r1.operation_id,
        &h_r1.attempt_id,
        TurnEndKind::Failed,
        "Revision #1 still failed tests".into(),
        Some("Assertion failure".into()),
        None,
        true,
        h_r1.budget_reservation_id.as_deref(),
    )
    .unwrap();

    let rev2 = rt
        .enqueue_revision_for_task(&task.task_id, SlotId::Hydrogen, Some(op2_id.clone()))
        .unwrap();
    let h_r2 = rt
        .dispatch_orchestrated_operation_atomic(&rev2.operation_id, false, false)
        .unwrap();
    rt.finalize_orchestrated_operation(
        &h_r2.operation_id,
        &h_r2.attempt_id,
        TurnEndKind::Failed,
        "Revision #2 still failed tests".into(),
        Some("Same assertion failure".into()),
        None,
        true,
        h_r2.budget_reservation_id.as_deref(),
    )
    .unwrap();

    let rev3 = rt
        .enqueue_revision_for_task(&task.task_id, SlotId::Hydrogen, Some(op2_id))
        .unwrap();
    let blind_r3 = rt.dispatch_orchestrated_operation_atomic(&rev3.operation_id, false, false);
    assert!(blind_r3.is_err());
    assert!(
        blind_r3.unwrap_err().contains("Mandatory Reassessment Gate"),
        "Blind revision #3 must be deterministically blocked after 2 consecutive revision failures"
    );

    // Performing explicit reassessment consumes 1/2 from Reassessment budget and unlocks revision #3!
    rt.reassess_orchestrated_task(&task.task_id, "Root cause diagnosed: off-by-one timestamp rounding")
        .expect("reassess task");
    let snap_ra = rt.snapshot();
    assert_eq!(
        snap_ra
            .budgets
            .iter()
            .find(|b| b.key == "reassessment")
            .unwrap()
            .used,
        1
    );
    assert_eq!(
        snap_ra
            .budgets
            .iter()
            .find(|b| b.key == "implementation_revision")
            .unwrap()
            .used,
        2
    );
    let h_r3 = rt
        .dispatch_orchestrated_operation_atomic(&rev3.operation_id, false, false)
        .expect("revision #3 allowed after mandatory reassessment");
    rt.finalize_orchestrated_operation(
        &h_r3.operation_id,
        &h_r3.attempt_id,
        TurnEndKind::Completed,
        "Revision #3 succeeded after reassessment".into(),
        None,
        None,
        true,
        h_r3.budget_reservation_id.as_deref(),
    )
    .unwrap();

    rt.shutdown_all();
    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_dir_all(&ws);
}


/// 8. Durable Manual `Pause` surviving restart without auto-resume, truthful `PauseRequested -> Paused`,
///    and `APM01 (ReviewOnly)` blocking write dispatch & persisting across restart without auto-escalation!
#[test]
fn orch_08_manual_pause_survives_restart_and_apm_modes() {
    let (store, db_path) = temp_db("pause_restart");
    let ws = temp_workspace("pause_restart");
    let ws_str = ws.to_string_lossy().to_string();

    let (task_id, op_impl_id) = {
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let (task, ops) = rt
            .create_orchestrated_task(
                "Pause Persistence Task".into(),
                "Verify durable manual pause".into(),
                "VidiSub".into(),
                ws_str.clone(),
                vec!["src/main.rs".into()],
                vec![],
                SlotId::Neon,
                SlotId::Carbon,
                false,
            )
            .unwrap();

        // Set APM01 ReviewOnly -> allows FrameTaskPrompt, blocks ImplementChange!
        rt.set_execution_mode(ExecutionMode::ReviewOnly).unwrap();
        let h_f = rt
            .dispatch_orchestrated_operation_atomic(&ops[0].operation_id, false, false)
            .expect("APM01 allows read-only framing");

        // Pause while op1 is actively running -> truthful intermediate `PauseRequested`!
        let p_st = rt.pause_orchestration().unwrap();
        assert_eq!(p_st, OrchestrationControlState::PauseRequested);

        // Finishing active turn transitions PauseRequested -> Paused durably!
        rt.finalize_orchestrated_operation(
            &h_f.operation_id,
            &h_f.attempt_id,
            TurnEndKind::Completed,
            "Framed cleanly".into(),
            None,
            None,
            true,
            None,
        )
        .unwrap();
        assert_eq!(
            rt.snapshot().orchestration.control.control_state,
            OrchestrationControlState::Paused
        );
        assert!(rt.snapshot().orchestration.control.manual_pause_active);

        grant_write_approval(&rt, SlotId::Neon, &ws_str, &task.task_id, ApprovalScope::Task);
        rt.shutdown_all();
        (task.task_id, ops[1].operation_id.clone())
    };

    // Full app restart: Manual Pause & APM01 ReviewOnly MUST persist without auto-resume or auto-escalation!
    {
        let store2 = StateStore::open_at(db_path.clone()).expect("reopen");
        let rt2 = RuntimeManager::new(store2, Arc::new(|_| {})).expect("rt2");
        let snap = rt2.snapshot();
        assert_eq!(
            snap.orchestration.control.control_state,
            OrchestrationControlState::Paused,
            "Manual Pause MUST survive restart without auto-resuming"
        );
        assert!(snap.orchestration.control.manual_pause_active);
        assert_eq!(
            snap.orchestration.control.execution_mode,
            ExecutionMode::ReviewOnly,
            "Execution mode must persist across restart without auto-escalating autonomy"
        );

        // Dispatch is blocked while Paused
        let err_paused = rt2.dispatch_orchestrated_operation_atomic(&op_impl_id, false, false);
        assert!(err_paused.is_err());
        assert!(err_paused.unwrap_err().contains("HG-06"));

        // Explicit Resume clears manual pause, but APM01 ReviewOnly STILL blocks write dispatch!
        rt2.resume_orchestration().expect("explicit resume");
        let err_apm01 = rt2.dispatch_orchestrated_operation_atomic(&op_impl_id, false, false);
        assert!(err_apm01.is_err());
        assert!(err_apm01.unwrap_err().contains("APM01"));

        // Switching to APM02 ManualTaskExecution now permits write dispatch!
        rt2.set_execution_mode(ExecutionMode::ManualTaskExecution)
            .unwrap();
        let h_impl = rt2
            .dispatch_orchestrated_operation_atomic(&op_impl_id, false, false)
            .expect("APM02 permits authorized write dispatch");
        assert_eq!(h_impl.task_id, task_id);

        rt2.shutdown_all();
    }

    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_dir_all(&ws);
}

// ============================================================================
// Phase 5 Defect Correction Regression Tests (`DEF-P5-01` .. `DEF-P5-05`)
// ============================================================================

fn wait_until(timeout_ms: u64, mut cond: impl FnMut() -> bool) -> bool {
    let deadline = std::time::Instant::now() + std::time::Duration::from_millis(timeout_ms);
    while std::time::Instant::now() < deadline {
        if cond() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    cond()
}

/// DEF-P5-01: Unifies `spawn_live_orchestrated_turn` with `finalize_orchestrated_operation`,
/// persists `Running` + `native_turn_id` on `TurnStarted`, persists final `ExecutionAttempt`
/// (`stop_confirmed = true`, `ended_at` non-empty) and `TaskAssignment.active == false`,
/// enforces 2-failure mandatory reassessment gate and `FlexibleSlotContextState::PendingClearAfterCompletion`
/// on live turns, handles `!confirmed_stop` during `CancelRequested`, and runs deterministic
/// post-turn auto-progression in `APM03` (scoped to `active_task_id`) and `APM04` (halting at gates/pause).
#[test]
fn def_p5_01_live_turn_unified_finalizer_reassessment_flexible_clear_and_apm03_apm04() {
    // Part A: Disconnected handle live turn (exact reproduction of Carbon's adversarial probe)
    {
        let (store, db_path) = temp_db("def_p5_01a");
        let ws = temp_workspace("def_p5_01a");
        let ws_str = ws.to_string_lossy().to_string();

        let rt = RuntimeManager::new(store.clone(), Arc::new(|_| {})).expect("rt");
        let (_task, ops) = rt
            .create_orchestrated_task(
                "Live Disconnected Turn Audit".into(),
                "Verify live finalizer parity".into(),
                "VidiSub".into(),
                ws_str.clone(),
                vec!["src/main.rs".into()],
                vec![],
                SlotId::Hydrogen,
                SlotId::Carbon,
                false,
            )
            .unwrap();
        let op1_id = ops[0].operation_id.clone();
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-live-disc");

        rt.step_next_orchestration(&ws_str).expect("step next");
        assert!(wait_until(8000, || {
            rt.snapshot()
                .orchestration
                .control
                .active_execution_op_id
                .is_none()
        }));

        let db_attempts = store.load_orchestration_attempts().unwrap();
        let att = db_attempts
            .iter()
            .find(|a| a.operation_id == op1_id)
            .expect("attempt row");
        assert_eq!(
            att.state,
            OperationState::Queued,
            "Live finalizer must persist retryable TransportError attempt state to SQLite"
        );
        assert!(
            att.stop_confirmed,
            "Live finalizer must persist stop_confirmed=true"
        );
        assert!(
            !att.ended_at.is_empty(),
            "Live finalizer must persist ended_at timestamp"
        );
        let db_assignments = store.load_orchestration_assignments().unwrap();
        let asg = db_assignments
            .iter()
            .find(|a| a.slot_id == SlotId::Codex)
            .expect("assignment row");
        assert!(
            !asg.active,
            "Live finalizer must deactivate TaskAssignment (active=false) in SQLite"
        );

        rt.shutdown_all();
        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_dir_all(&ws);
    }

    // Part B: Scripted live turns verifying TurnStarted -> Running + native_turn_id,
    // APM03 SelectedTaskExecution multi-step progression (scoped to active_task_id, halting at Accepted),
    // Flexible PendingClearAfterCompletion on live turn, and 2-failure mandatory reassessment gate.
    {
        let (store, db_path) = temp_db("def_p5_01b");
        let ws = temp_workspace("def_p5_01b");
        let ws_str = ws.to_string_lossy().to_string();

        let rt = RuntimeManager::new(store.clone(), Arc::new(|_| {})).expect("rt");
        rt.set_slot_connected_for_test(SlotId::Codex, "codex-live-1");
        rt.set_slot_connected_for_test(SlotId::Hydrogen, "agy-h-live-1");
        rt.set_slot_connected_for_test(SlotId::Carbon, "agy-c-live-1");
        rt.set_slot_connected_for_test(SlotId::Flexible, "agy-f-live-1");
        rt.set_slot_assigned_role(SlotId::Flexible, AgentRole::JuniorExecutor, &ws_str)
            .unwrap();

        let turn_counter = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let tc = Arc::clone(&turn_counter);
        rt.set_test_live_turn_fn(Arc::new(move |_slot, op_id, _prompt, ev_tx| {
            let n = tc.fetch_add(1, std::sync::atomic::Ordering::SeqCst) + 1;
            let tid = format!("native-turn-{}", n);
            let _ = ev_tx.try_send(TurnEvent::TurnStarted {
                turn_id: tid.clone(),
            });
            let _ = ev_tx.try_send(TurnEvent::TextDelta {
                text: format!("Completed {}", op_id),
            });
            TurnOutcome {
                turn_id: tid,
                end_kind: TurnEndKind::Completed,
                final_text: format!("Completed {}", op_id),
                model_observed: None,
                effort_observed: None,
                quota_snapshot: None,
                error_detail: None,
                uncertain_dispatch: false,
                process_exited: false,
                reused_connection: true,
            }
        }));

        // Create Task B (background unstarted task) and Task A (active task under APM03)
        let (task_b, ops_b) = rt
            .create_orchestrated_task(
                "Task B Unstarted".into(),
                "Must NOT auto-start under APM03".into(),
                "VidiSub".into(),
                ws_str.clone(),
                vec!["src/main.rs".into()],
                vec![],
                SlotId::Hydrogen,
                SlotId::Carbon,
                false,
            )
            .unwrap();
        let (task_a, ops_a) = rt
            .create_orchestrated_task(
                "Task A APM03 Flow".into(),
                "Auto-advance all 4 ops under APM03".into(),
                "VidiSub".into(),
                ws_str.clone(),
                vec!["src/main.rs".into()],
                vec![],
                SlotId::Flexible,
                SlotId::Carbon,
                false,
            )
            .unwrap();
        grant_write_approval(&rt, SlotId::Flexible, &ws_str, &task_a.task_id, ApprovalScope::Task);

        rt.set_execution_mode(ExecutionMode::SelectedTaskExecution)
            .unwrap();
        rt.start_orchestration(&ws_str).expect("start APM03");

        // Wait for all 4 ops of Task A to auto-progress cleanly to TaskState::Accepted
        assert!(
            wait_until(8000, || {
                rt.snapshot()
                    .orchestration
                    .tasks
                    .iter()
                    .find(|t| t.task_id == task_a.task_id)
                    .map(|t| t.state == TaskState::Accepted)
                    .unwrap_or(false)
            }),
            "APM03 must auto-progress all 4 operations of active task to Accepted (awaiting User Acceptance)"
        );

        let snap = rt.snapshot();
        // Verify Task A reached Accepted (NOT Completed without User Acceptance), and Task B stayed Ready!
        let ta = snap
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == task_a.task_id)
            .unwrap();
        assert_eq!(ta.state, TaskState::Accepted);
        assert!(ta.technical_accepted);
        assert!(!ta.user_accepted);
        let tb = snap
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == task_b.task_id)
            .unwrap();
        assert_eq!(
            tb.state,
            TaskState::Ready,
            "APM03 SelectedTaskExecution must stay scoped to active_task_id and NOT auto-start Task B"
        );
        assert_eq!(
            snap.orchestration.control.control_state,
            OrchestrationControlState::Idle,
            "APM03 must settle cleanly to Idle at the human User Acceptance boundary"
        );
        // Verify Flexible post-assignment context-clear gate was armed by the live turn!
        assert_eq!(
            snap.orchestration.control.flexible_context_state,
            FlexibleSlotContextState::PendingClearAfterCompletion,
            "Live Flexible turn completion must arm PendingClearAfterCompletion"
        );
        // Verify native_turn_id and stop_confirmed persisted in SQLite for all 4 attempts
        let db_attempts = store.load_orchestration_attempts().unwrap();
        for op in &ops_a {
            let att = db_attempts
                .iter()
                .find(|a| a.operation_id == op.operation_id)
                .expect("attempt in DB");
            assert_eq!(att.state, OperationState::Completed);
            assert!(att.stop_confirmed);
            assert!(att.native_turn_id.starts_with("native-turn-"));
            assert!(!att.ended_at.is_empty());
        }

        // Now test APM04 BoundedAutonomousExecution advancing into Task B AND halting at HG-07 (no write approval for Hydrogen on Task B)!
        rt.set_execution_mode(ExecutionMode::BoundedAutonomousExecution)
            .unwrap();
        rt.start_orchestration(&ws_str).expect("start APM04");
        assert!(
            wait_until(8000, || {
                let s = rt.snapshot();
                let op1_done = s
                    .orchestration
                    .operations
                    .iter()
                    .find(|o| o.operation_id == ops_b[0].operation_id)
                    .map(|o| o.state == OperationState::Completed)
                    .unwrap_or(false);
                op1_done && s.orchestration.control.control_state == OrchestrationControlState::Idle
            }),
            "APM04 must auto-advance into Task B Frame, then halt cleanly at Idle when op2 blocks on HG-07 ApprovalRequired"
        );
        assert!(
            rt.snapshot()
                .orchestration
                .control
                .last_feedback
                .contains("HG-07")
                || rt
                    .snapshot()
                    .orchestration
                    .control
                    .last_feedback
                    .contains("Approval"),
            "APM04 halt feedback should surface the HG-07 approval gate"
        );

        // Also test 2-failure mandatory reassessment gate through live turns!
        rt.set_execution_mode(ExecutionMode::ManualTaskExecution)
            .unwrap();
        rt.set_test_live_turn_fn(Arc::new(move |_slot, _op_id, _prompt, ev_tx| {
            let _ = ev_tx.try_send(TurnEvent::TurnStarted {
                turn_id: "fail-turn".into(),
            });
            TurnOutcome {
                turn_id: "fail-turn".into(),
                end_kind: TurnEndKind::Failed,
                final_text: "Test verification failed".into(),
                model_observed: None,
                effort_observed: None,
                quota_snapshot: None,
                error_detail: Some("Semantic regression detected".into()),
                uncertain_dispatch: false,
                process_exited: false,
                reused_connection: true,
            }
        }));
        grant_write_approval(&rt, SlotId::Hydrogen, &ws_str, &task_b.task_id, ApprovalScope::Task);
        let rev1 = rt
            .enqueue_revision_for_task(&task_b.task_id, SlotId::Hydrogen, None)
            .unwrap();
        let rev2 = rt
            .enqueue_revision_for_task(&task_b.task_id, SlotId::Hydrogen, None)
            .unwrap();
        rt.select_orchestrated_task(&task_b.task_id).unwrap();
        // Complete op2 via direct finalize so rev1/rev2 are queued next
        let h_impl = rt
            .dispatch_orchestrated_operation_atomic(&ops_b[1].operation_id, false, false)
            .unwrap();
        rt.finalize_orchestrated_operation(
            &h_impl.operation_id,
            &h_impl.attempt_id,
            TurnEndKind::Completed,
            "impl ok".into(),
            None,
            None,
            true,
            None,
        )
        .unwrap();
        // Live turn fail #1 on Verify (ops_b[2])
        rt.step_next_orchestration(&ws_str).expect("live fail #1");
        assert!(wait_until(8000, || {
            rt.snapshot()
                .orchestration
                .operations
                .iter()
                .find(|o| o.operation_id == ops_b[2].operation_id)
                .map(|o| o.state == OperationState::Failed)
                .unwrap_or(false)
        }));
        // Live turn fail #2 on rev1
        rt.step_next_orchestration(&ws_str).expect("live fail #2");
        assert!(wait_until(8000, || {
            rt.snapshot()
                .orchestration
                .operations
                .iter()
                .find(|o| o.operation_id == rev1.operation_id)
                .map(|o| o.state == OperationState::Failed)
                .unwrap_or(false)
        }));
        let tb_after = rt
            .snapshot()
            .orchestration
            .tasks
            .into_iter()
            .find(|t| t.task_id == task_b.task_id)
            .unwrap();
        assert!(
            tb_after.reassessment_required,
            "2 consecutive live revision/verification failures must trigger mandatory reassessment gate"
        );
        let blocked_rev2 = rt.dispatch_orchestrated_operation_atomic(&rev2.operation_id, false, false);
        assert!(blocked_rev2.is_err());

        rt.shutdown_all();
        let _ = std::fs::remove_file(&db_path);
        let _ = std::fs::remove_dir_all(&ws);
    }
}

/// DEF-P5-02: End-to-end task-bound write-approval flow (`TASK-XXXXXX`) unlocks `HG-07 BLOCK` -> `HG-07 OK`
/// and permits `ImplementChange` dispatch cleanly.
#[test]
fn def_p5_02_ui_task_bound_write_approval_unlocks_hg07_and_implement_dispatch() {
    let (store, db_path) = temp_db("def_p5_02");
    let ws = temp_workspace("def_p5_02");
    let ws_str = ws.to_string_lossy().to_string();

    let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
    let (task, ops) = rt
        .create_orchestrated_task(
            "Task-Bound Write Approval".into(),
            "Verify HG-07 unlocks cleanly".into(),
            "VidiSub".into(),
            ws_str.clone(),
            vec!["src/main.rs".into()],
            vec![],
            SlotId::Hydrogen,
            SlotId::Carbon,
            false,
        )
        .unwrap();

    // Complete Frame (op1)
    let h1 = rt
        .dispatch_orchestrated_operation_atomic(&ops[0].operation_id, false, false)
        .unwrap();
    rt.finalize_orchestrated_operation(
        &h1.operation_id,
        &h1.attempt_id,
        TurnEndKind::Completed,
        "Framed".into(),
        None,
        None,
        true,
        None,
    )
    .unwrap();

    // Before approval: HG-07 blocks with Waiting for Approval
    let eval_before = rt.evaluate_handover_for_operation(&ops[1].operation_id, false);
    assert!(!eval_before.all_passed);
    let hg07_before = eval_before
        .gates
        .iter()
        .find(|g| g.gate_id == "HG-07")
        .unwrap();
    assert!(!hg07_before.passed);
    assert!(hg07_before.detail.contains("Waiting for Approval"));

    // Request Task-scoped approval bound to the active orchestrated task's real fields
    let req = rt
        .request_governance_approval(
            task.executor_slot,
            "write_workspace_source",
            &task.project_id,
            &task.workspace_path,
            &task.task_id,
            ApprovalScope::Task,
            "UI task-bound write approval",
            vec![],
        )
        .unwrap();
    rt.decide_governance_approval(
        &req.approval_id,
        ApprovalActor::ProductAuthorityUi,
        ApprovalStatus::Approved,
        None,
        "Approved by Product Authority",
    )
    .unwrap();

    // Immediately after approval: HG-07 turns green HG-07 OK and ImplementChange dispatches cleanly!
    let eval_after = rt.evaluate_handover_for_operation(&ops[1].operation_id, false);
    assert!(
        eval_after.all_passed,
        "All 7 handover gates including HG-07 must pass once task-bound write approval is granted: {:?}",
        eval_after.first_blocker
    );
    let h2 = rt
        .dispatch_orchestrated_operation_atomic(&ops[1].operation_id, false, false)
        .expect("ImplementChange must dispatch cleanly after task-bound approval");
    assert_eq!(h2.operation_id, ops[1].operation_id);

    rt.shutdown_all();
    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_dir_all(&ws);
}

/// DEF-P5-03: Scoped cancellation cancels ONLY active task + in-flight op (preserving other unstarted tasks),
/// releases `Reserved` budget reservations on cancelled ops, allows newly created or selected `Ready` tasks
/// to reset terminal `Cancelled -> Idle` immediately, and normalizes stale `"cancelled"` on cold restart
/// while strictly preserving durable manual `Paused`.
#[test]
fn def_p5_03_scoped_cancel_preserves_other_tasks_and_recovers_after_cancel_and_restart() {
    let (store, db_path) = temp_db("def_p5_03");
    let ws = temp_workspace("def_p5_03");
    let ws_str = ws.to_string_lossy().to_string();

    let task1_id = {
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let (task1, ops1) = rt
            .create_orchestrated_task(
                "Task 1 Preserved".into(),
                "Keep untouched when Task 2 is cancelled".into(),
                "VidiSub".into(),
                ws_str.clone(),
                vec!["src/main.rs".into()],
                vec![],
                SlotId::Hydrogen,
                SlotId::Carbon,
                false,
            )
            .unwrap();
        let (task2, _ops2) = rt
            .create_orchestrated_task(
                "Task 2 To Cancel".into(),
                "Active task being cancelled".into(),
                "VidiSub".into(),
                ws_str.clone(),
                vec!["src/main.rs".into()],
                vec![],
                SlotId::Hydrogen,
                SlotId::Carbon,
                false,
            )
            .unwrap();

        // Active task is Task 2 -> Cancel must cancel ONLY Task 2 and preserve Task 1 as Ready!
        let st = rt.cancel_orchestration().expect("cancel task 2");
        assert_eq!(st, OrchestrationControlState::Cancelled);
        let snap = rt.snapshot();
        let t1 = snap
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == task1.task_id)
            .unwrap();
        let t2 = snap
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == task2.task_id)
            .unwrap();
        assert_eq!(t2.state, TaskState::Cancelled);
        assert_eq!(
            t1.state,
            TaskState::Ready,
            "Scoped cancel must NOT cancel unrelated Task 1"
        );

        // Creating Task 3 resets terminal Cancelled -> Idle immediately and allows dispatch!
        let (_task3, ops3) = rt
            .create_orchestrated_task(
                "Task 3 Fresh After Cancel".into(),
                "Must be immediately runnable".into(),
                "VidiSub".into(),
                ws_str.clone(),
                vec!["src/main.rs".into()],
                vec![],
                SlotId::Hydrogen,
                SlotId::Carbon,
                false,
            )
            .unwrap();
        assert_eq!(
            rt.snapshot().orchestration.control.control_state,
            OrchestrationControlState::Idle
        );
        let h3 = rt
            .dispatch_orchestrated_operation_atomic(&ops3[0].operation_id, false, false)
            .expect("New task created after Cancel must dispatch immediately");
        rt.finalize_orchestrated_operation(
            &h3.operation_id,
            &h3.attempt_id,
            TurnEndKind::Completed,
            "ok".into(),
            None,
            None,
            true,
            None,
        )
        .unwrap();

        // Cancel Task 3, then select preserved Task 1 -> resets Cancelled -> Idle cleanly!
        rt.cancel_orchestration().unwrap();
        assert_eq!(
            rt.snapshot().orchestration.control.control_state,
            OrchestrationControlState::Cancelled
        );
        rt.select_orchestrated_task(&task1.task_id).unwrap();
        assert_eq!(
            rt.snapshot().orchestration.control.control_state,
            OrchestrationControlState::Idle
        );
        let h1 = rt
            .dispatch_orchestrated_operation_atomic(&ops1[0].operation_id, false, false)
            .expect("Selected preserved Task 1 must dispatch cleanly");
        rt.finalize_orchestrated_operation(
            &h1.operation_id,
            &h1.attempt_id,
            TurnEndKind::Completed,
            "ok".into(),
            None,
            None,
            true,
            None,
        )
        .unwrap();

        // Cancel once more before restart to verify startup normalizes terminal Cancelled -> Idle
        rt.cancel_orchestration().unwrap();
        assert_eq!(
            rt.snapshot().orchestration.control.control_state,
            OrchestrationControlState::Cancelled
        );
        rt.shutdown_all();
        task1.task_id
    };

    {
        let store2 = StateStore::open_at(db_path.clone()).expect("reopen");
        let rt2 = RuntimeManager::new(store2, Arc::new(|_| {})).expect("rt2");
        assert_eq!(
            rt2.snapshot().orchestration.control.control_state,
            OrchestrationControlState::Idle,
            "Cold startup must normalize stale terminal Cancelled -> Idle (while preserving manual Pause)"
        );
        assert!(rt2
            .snapshot()
            .orchestration
            .tasks
            .iter()
            .any(|t| t.task_id == task1_id));
        rt2.shutdown_all();
    }

    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_dir_all(&ws);
}

/// DEF-P5-04: Crash during in-flight write `ReviseImplementation` -> restart (`Unknown` + `Uncertain`) ->
/// single `reconcile_workspace_ownership` clears `SlotOperationState::Unknown -> Idle`, deactivates
/// `TaskAssignment` (unlocking `set_slot_assigned_role`), releases stranded `Reserved` `BudgetReservation`,
/// marks task `Blocked` (zero auto-replay!), and explicit `requeue_interrupted_operation` re-queues on same `operation_id`.
#[test]
fn def_p5_04_crash_reconciliation_unlocks_role_clears_budget_reservation_and_explicit_requeue() {
    let (store, db_path) = temp_db("def_p5_04");
    let ws = temp_workspace("def_p5_04");
    let ws_str = ws.to_string_lossy().to_string();

    let (task_id, rev_op_id) = {
        let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
        let (task, ops) = rt
            .create_orchestrated_task(
                "Crash Reconcile Full Cleanup".into(),
                "Verify assignment unlock + budget release + explicit requeue".into(),
                "VidiSub".into(),
                ws_str.clone(),
                vec!["src/main.rs".into()],
                vec![],
                SlotId::Hydrogen,
                SlotId::Carbon,
                false,
            )
            .unwrap();
        let h1 = rt
            .dispatch_orchestrated_operation_atomic(&ops[0].operation_id, false, false)
            .unwrap();
        rt.finalize_orchestrated_operation(
            &h1.operation_id,
            &h1.attempt_id,
            TurnEndKind::Completed,
            "Framed".into(),
            None,
            None,
            true,
            None,
        )
        .unwrap();
        grant_write_approval(&rt, SlotId::Hydrogen, &ws_str, &task.task_id, ApprovalScope::Task);

        // Enqueue a ReviseImplementation op (which reserves Implementation Revision budget!) and crash mid-flight
        let rev_op = rt
            .enqueue_revision_for_task(&task.task_id, SlotId::Hydrogen, None)
            .unwrap();
        let h_rev = rt
            .dispatch_orchestrated_operation_atomic(&rev_op.operation_id, false, false)
            .expect("dispatch revision op");
        assert!(h_rev.budget_reservation_id.is_some());
        rt.shutdown_all();
        (task.task_id, rev_op.operation_id)
    };

    {
        let store2 = StateStore::open_at(db_path.clone()).expect("reopen");
        let rt2 = RuntimeManager::new(store2.clone(), Arc::new(|_| {})).expect("rt2");

        // Startup marked the crashed op Unknown and held ownership Uncertain (zero auto-replay!)
        let op_u = rt2
            .snapshot()
            .orchestration
            .operations
            .into_iter()
            .find(|o| o.operation_id == rev_op_id)
            .unwrap();
        assert_eq!(op_u.state, OperationState::Unknown);
        assert!(!op_u.stop_confirmed);

        // Single reconcile_workspace_ownership call clears slot Unknown->Idle, deactivates TaskAssignment,
        // releases stranded Reserved BudgetReservation, and marks task Blocked!
        rt2.reconcile_workspace_ownership(
            SlotId::Hydrogen,
            ApprovalActor::ProductAuthorityUi,
            "Verified clean workspace after crash",
            &ws_str,
        )
        .expect("reconcile ownership");

        let snap_rec = rt2.snapshot();
        assert_eq!(
            snap_rec.slot(SlotId::Hydrogen).operation_state,
            SlotOperationState::Idle,
            "reconcile_workspace_ownership must clear SlotOperationState::Unknown -> Idle"
        );
        let op_int = snap_rec
            .orchestration
            .operations
            .iter()
            .find(|o| o.operation_id == rev_op_id)
            .unwrap();
        assert_eq!(op_int.state, OperationState::Interrupted);
        assert!(op_int.stop_confirmed);
        let task_blk = snap_rec
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == task_id)
            .unwrap();
        assert_eq!(task_blk.state, TaskState::Blocked);

        // Verify persisted TaskAssignments are deactivated AND set_slot_assigned_role succeeds immediately!
        let db_assigns = store2.load_orchestration_assignments().unwrap();
        assert!(
            db_assigns
                .iter()
                .filter(|a| a.slot_id == SlotId::Hydrogen)
                .all(|a| !a.active),
            "All TaskAssignments for reconciled Unknown ops must be persisted active=false"
        );
        rt2.set_slot_assigned_role(SlotId::Hydrogen, AgentRole::Researcher, &ws_str)
            .expect("set_slot_assigned_role must unlock after crash reconciliation");
        rt2.set_slot_assigned_role(SlotId::Hydrogen, AgentRole::JuniorExecutor, &ws_str)
            .expect("restore executor role");

        // Verify stranded Reserved budget reservation was released (no phantom budget leak!)
        let db_bres = store2.load_orchestration_budget_reservations().unwrap();
        assert!(
            db_bres
                .iter()
                .filter(|r| r.operation_id == rev_op_id)
                .all(|r| r.state == BudgetReservationState::Released),
            "Stranded Reserved budget reservations must be released on crash reconciliation"
        );

        // Explicit operator-initiated Re-queue Interrupted transitions the SAME operation_id back to Queued
        // (zero auto-replay!) and next dispatch creates attempt #2 cleanly!
        let requeued = rt2
            .requeue_interrupted_operation(&task_id)
            .expect("explicit requeue interrupted op");
        assert_eq!(requeued.operation_id, rev_op_id);
        assert_eq!(requeued.state, OperationState::Queued);

        // Grant fresh approval (since role switch revoked prior approval cleanly) and dispatch attempt #2
        grant_write_approval(&rt2, SlotId::Hydrogen, &ws_str, &task_id, ApprovalScope::Task);
        let h_att2 = rt2
            .dispatch_orchestrated_operation_atomic(&rev_op_id, false, false)
            .expect("dispatch attempt #2 on same operation_id after explicit requeue");
        assert_eq!(h_att2.operation_id, rev_op_id);
        assert_eq!(h_att2.attempt_index, 2);

        rt2.shutdown_all();
    }

    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_dir_all(&ws);
}

/// DEF-P5-05: Live intra-workspace Windows NTFS directory junction (`ws\src\junc_docs -> ws\docs`)
/// is deterministically DENIED under `ConditionallyApproved` `allowed_path_prefixes = ["src/"]`
/// for both existing and non-existent nested targets, while legitimate `src/main.rs` is Allowed.
#[cfg(windows)]
#[test]
fn def_p5_05_intra_workspace_ntfs_junction_rejected_by_conditional_prefix() {
    use std::process::Command;

    let (store, db_path) = temp_db("def_p5_05");
    let ws = temp_workspace("def_p5_05");
    std::fs::create_dir_all(ws.join("docs")).unwrap();
    std::fs::write(ws.join("docs").join("notes.md"), "# Secret Docs\n").unwrap();

    let intra_junc = ws.join("src").join("junc_docs");
    let docs_dir = ws.join("docs");
    let status = Command::new("cmd")
        .args([
            "/C",
            "mklink",
            "/J",
            &intra_junc.to_string_lossy(),
            &docs_dir.to_string_lossy(),
        ])
        .output()
        .expect("create intra-workspace NTFS junction");
    assert!(
        status.status.success(),
        "mklink /J failed: {:?}",
        String::from_utf8_lossy(&status.stderr)
    );

    let ws_str = ws.to_string_lossy().to_string();
    let rt = RuntimeManager::new(store, Arc::new(|_| {})).expect("rt");
    let req = rt
        .request_governance_approval(
            SlotId::Hydrogen,
            "write_workspace_source",
            "VidiSub",
            &ws_str,
            "TASK-COND-INTRA",
            ApprovalScope::Task,
            "Conditional src/ only",
            vec![],
        )
        .unwrap();
    rt.decide_governance_approval(
        &req.approval_id,
        ApprovalActor::ProductAuthorityUi,
        ApprovalStatus::ConditionallyApproved,
        Some(vec![ApprovalCondition {
            condition_id: "cond-src-only".into(),
            description: "Restrict writes strictly to src/".into(),
            allowed_path_prefixes: vec!["src/".into()],
            requires_independent_verification: false,
            satisfied: true,
        }]),
        "src/ only",
    )
    .unwrap();

    // 1. Existing file through intra-workspace junction -> MUST BE DENIED!
    let eval_existing = rt.evaluate_governance_action(
        SlotId::Hydrogen,
        AgentRole::JuniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec!["src/junc_docs/notes.md".into()],
        },
        "VidiSub",
        &ws_str,
        "TASK-COND-INTRA",
        None,
        false,
    );
    assert_eq!(
        eval_existing.outcome,
        PermissionOutcome::Denied,
        "Intra-workspace NTFS junction escaping allowed_path_prefixes=['src/'] to docs/ must be DENIED"
    );

    // 2. Non-existent nested file through intra-workspace junction -> MUST ALSO BE DENIED!
    let eval_new = rt.evaluate_governance_action(
        SlotId::Hydrogen,
        AgentRole::JuniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec!["src/junc_docs/new_dir/evil.rs".into()],
        },
        "VidiSub",
        &ws_str,
        "TASK-COND-INTRA",
        None,
        false,
    );
    assert_eq!(
        eval_new.outcome,
        PermissionOutcome::Denied,
        "Non-existent nested target under intra-workspace NTFS junction escaping src/ must be DENIED"
    );

    // 3. Legitimate file strictly inside src/ -> MUST BE ALLOWED!
    let eval_ok = rt.evaluate_governance_action(
        SlotId::Hydrogen,
        AgentRole::JuniorExecutor,
        GovernanceAction::WriteWorkspaceSource {
            target_paths: vec!["src/main.rs".into()],
        },
        "VidiSub",
        &ws_str,
        "TASK-COND-INTRA",
        None,
        false,
    );
    assert_eq!(eval_ok.outcome, PermissionOutcome::Allowed);

    rt.shutdown_all();
    let _ = std::fs::remove_dir(&intra_junc);
    let _ = std::fs::remove_file(&db_path);
    let _ = std::fs::remove_dir_all(&ws);
}
