//! Bridge V2 — V3.1 RC2 End-to-End Integration Tests (All 8 Priority Scenarios).
//!
//! Drives the REAL production stack:
//!   `MobileSyncController::execute_mobile_command` -> `RuntimeManager::v31_*`
//!   -> `StateStore` (SQLite v10) -> `project_mobile_sync_state` DTO projection
//!   -> real temporary Git repositories (never touching user DB or repos).

use crate::adapters;
use crate::mobile_sync::MobileSyncController;
use crate::orchestration::workspace::sha256_bytes;
use crate::orchestration::{OrchestratedTask, TaskState};
use crate::runtime::{RuntimeManager, SlotId};
use crate::storage::StateStore;
use chrono::Utc;
use serde_json::json;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::Instant;
use uuid::Uuid;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

fn git_run(repo: &Path, args: &[&str]) -> String {
    let mut cmd = Command::new("git");
    cmd.current_dir(repo).args(args);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let out = cmd.output().expect("git command");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn setup_e2e(tag: &str) -> (PathBuf, PathBuf, StateStore, Arc<RuntimeManager>, Arc<MobileSyncController>) {
    let dir = std::env::temp_dir().join(format!("bridge_v31_e2e_{}_{}", tag, Uuid::new_v4().simple()));
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("state.sqlite");
    let store = StateStore::open_at(db_path.clone()).expect("open SQLite v10");
    let rt = Arc::new(RuntimeManager::new(store.clone(), Arc::new(|_| {})).expect("rt"));
    let ctrl = MobileSyncController::new(
        Arc::clone(&rt),
        store.clone(),
        db_path.to_string_lossy().to_string(),
    );
    let _ = rt.register_project("E2EProj", &dir.to_string_lossy(), true);
    (dir, db_path, store, rt, ctrl)
}

fn seed_task(rt: &RuntimeManager, store: &StateStore, ws: &Path, task_id: &str, state: TaskState, targets: Vec<String>, tech_ok: bool, user_ok: bool) {
    let now = Utc::now().to_rfc3339();
    let task = OrchestratedTask {
        task_id: task_id.to_string(),
        title: format!("E2E Task {}", task_id),
        objective: "Verify V3.1 end-to-end production path".to_string(),
        project_id: "E2EProj".to_string(),
        workspace_path: ws.to_string_lossy().to_string(),
        target_paths: targets,
        depends_on: Vec::new(),
        supervisor_slot: SlotId::Codex,
        executor_slot: SlotId::Neon,
        verifier_slot: SlotId::Carbon,
        state,
        technical_accepted: tech_ok,
        user_accepted: user_ok,
        consecutive_revision_failures: 0,
        reassessment_required: false,
        reassessment_completed: false,
        blocker_reason: String::new(),
        verified_digest_json: String::new(),
        created_at: now.clone(),
        updated_at: now,
    };
    store.upsert_orchestrated_task(&task).expect("persist task");
    let _ = rt.v31_record_initial_plan_metadata(task_id, &task.title, vec![format!("OP-{}-1", task_id)]);
    rt.seed_task_for_test(task);
}

#[test]
fn e2e_1_gui_limit_grant_orchestrator_recovery_and_checkpoint_resume() {
    let (dir, _db, store, rt, ctrl) = setup_e2e("gui_rec");
    let tid = "TASK-E2E-GUI";
    let target_file = dir.join("app.ts");
    std::fs::write(&target_file, "export const colorOk = true;\n").unwrap();
    seed_task(&rt, &store, &dir, tid, TaskState::InProgress, vec!["app.ts".into()], false, false);

    // 1. GUI blocker raises structured Flowcard permission request & saves checkpoint
    //    WITHOUT burning MAX_NO_PROGRESS_ATTEMPTS
    let cp = rt.v31_raise_blocker_and_checkpoint(
        tid,
        "STG-1",
        "step-active",
        "op-1",
        crate::orchestration::v31_hardening::BlockerCategory::ToolGapGui,
        "Cần thao tác GUI Windows thật để chụp ảnh kiểm chứng",
    );
    assert_eq!(cp.attempt_no, 0, "GUI tool gap must NEVER count as failed code attempt");
    let prms = rt.snapshot().v31.permission_requests;
    assert_eq!(prms.len(), 1, "Blocker must auto-create structured Flowcard permission request");
    assert_eq!(prms[0].orchestrator_slot_id, "carbon_orchestrator");
    assert!(prms[0].gui_required);
    assert_eq!(prms[0].status, "pending");
    let prm_id = prms[0].request_id.clone();

    // 2. Starting recovery before grant fails closed AND keeps permission request pending
    let no_grant = ctrl.execute_mobile_command(
        "iphone-13",
        "e2e1-start-nogrant",
        "v31_start_orchestrator_recovery",
        &json!({
            "workflow_id": tid, "stage_id": "STG-1", "step_id": "step-active",
            "orchestrator_agent": "Carbon Orchestrator", "required_op": "gui_control",
            "file_scope": ["app.ts"]
        }),
    );
    assert!(!no_grant.ok && no_grant.message.contains("MISSING_OR_EXPIRED_GRANT"));

    // 3. Approve Flowcard permission request (atomically creates 30-min TTL grant)
    let gr = ctrl.execute_mobile_command(
        "iphone-13",
        "e2e1-perm-ok",
        "v31_decide_permission_request",
        &json!({
            "request_id": prm_id, "decision": "approve", "ttl_minutes": 30
        }),
    );
    assert!(gr.ok, "permission request approve failed: {}", gr.message);

    // 4. Starting recovery while Carbon Orchestrator is OFFLINE must fail closed (NEVER fake running!)
    let offline = ctrl.execute_mobile_command(
        "iphone-13",
        "e2e1-start-offline",
        "v31_start_orchestrator_recovery",
        &json!({
            "workflow_id": tid, "stage_id": "STG-1", "step_id": "step-active",
            "orchestrator_agent": "Carbon Orchestrator", "required_op": "gui_control",
            "file_scope": ["app.ts"]
        }),
    );
    assert!(!offline.ok && offline.message.contains("ORCHESTRATOR_OFFLINE"));
    assert!(rt.snapshot().v31.recovery_sessions.is_empty());

    // 5. Connect Carbon Orchestrator (isolated slot 08, NOT normal Carbon slot 04!) and dispatch REAL turn
    rt.set_slot_connected_for_test(SlotId::CarbonOrchestrator, "carbon-orch-sess-e2e1");
    rt.set_test_live_turn_fn(Arc::new(|slot, _op, _prompt, tx| {
        assert_eq!(slot, SlotId::CarbonOrchestrator);
        let _ = tx.try_send(adapters::TurnEvent::TurnStarted { turn_id: "orch-turn-1".into() });
        let _ = tx.try_send(adapters::TurnEvent::TextDelta { text: "Đã mở GUI và xác minh app.ts đạt chuẩn.".into() });
        adapters::TurnOutcome {
            turn_id: "orch-turn-1".into(),
            end_kind: adapters::TurnEndKind::Completed,
            final_text: "Đã mở GUI và xác minh app.ts đạt chuẩn.".into(),
            model_observed: Some("gemini-pro-orchestrator".into()),
            effort_observed: None,
            quota_snapshot: None,
            error_detail: None,
            uncertain_dispatch: false,
            process_exited: false,
            reused_connection: true,
        }
    }));

    let rs = ctrl.execute_mobile_command(
        "iphone-13",
        "e2e1-start-ok",
        "v31_start_orchestrator_recovery",
        &json!({
            "workflow_id": tid, "stage_id": "STG-1", "step_id": "step-active",
            "orchestrator_agent": "Carbon Orchestrator", "required_op": "gui_control",
            "file_scope": ["app.ts"],
            "reason": "Kiểm tra giao diện thật"
        }),
    );
    assert!(rs.ok, "recovery start failed: {}", rs.message);
    let rs_id = rs.data.unwrap()["recovery_session_id"].as_str().unwrap().to_string();

    // 6. Wait for real async Orchestrator turn completion -> REAL on-disk artifact + SHA-256 evidence!
    let mut completed = false;
    for _ in 0..50 {
        if rt.snapshot().v31.recovery_sessions.iter().any(|r| r.recovery_session_id == rs_id && r.status == "completed") {
            completed = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    assert!(completed, "Carbon Orchestrator turn should auto-complete recovery with real artifact evidence");

    // 7. Verify strict isolation: messages landed ONLY in CarbonOrchestrator, NOT normal Carbon!
    let snap = rt.snapshot();
    assert!(snap.slot(SlotId::Carbon).messages.is_empty(), "Normal Carbon history MUST stay isolated");
    assert!(snap.slot(SlotId::CarbonOrchestrator).messages.len() >= 2, "Orchestrator channel must record dispatch + reply");
    assert_eq!(snap.v31.evidence_ledger.len(), 1);
    let ev = &snap.v31.evidence_ledger[0];
    assert!(ev.content_ref.ends_with(".md") && Path::new(&ev.content_ref).is_file(), "Evidence must point to real file on disk");
    let fake_hash = sha256_bytes(rs_id.as_bytes());
    assert!(!ev.source_digests.values().any(|d| d == &fake_hash), "Evidence MUST NEVER hash recovery_session_id");
    assert!(snap.v31.pending_requests.is_empty());

    // 8. External Mobile API manual completion MUST be forbidden!
    let manual_err = ctrl.execute_mobile_command(
        "iphone-13",
        "e2e1-manual-forbid",
        "v31_complete_orchestrator_recovery",
        &json!({
            "recovery_session_id": rs_id,
            "summary": "Fake manual complete",
            "source_digests": {"fake.txt": sha256_bytes(b"fake")},
            "verifier_agent": "Carbon"
        }),
    );
    assert!(!manual_err.ok && manual_err.message.contains("MANUAL_RECOVERY_COMPLETION_FORBIDDEN"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn e2e_2_scope_denial_and_immediate_grant_revoke_blocks_completion() {
    let (dir, _db, store, rt, ctrl) = setup_e2e("revoke");
    let tid = "TASK-E2E-REV";
    seed_task(&rt, &store, &dir, tid, TaskState::InProgress, vec!["a.ts".into()], false, false);

    // Deny keeps no active grants
    let deny = ctrl.execute_mobile_command(
        "iphone-13",
        "e2e2-deny",
        "v31_grant_decision",
        &json!({"workflow_id": tid, "step_id": "step-active", "decision": "deny"}),
    );
    assert!(deny.ok);
    assert!(rt.snapshot().v31.grants.is_empty());

    // Approve -> Connect Orchestrator -> Start recovery (slow turn) -> Revoke mid-flight -> Completion MUST fail!
    rt.set_slot_connected_for_test(SlotId::CarbonOrchestrator, "carbon-orch-rev");
    rt.set_test_live_turn_fn(Arc::new(|_slot, _op, _prompt, _tx| {
        std::thread::sleep(std::time::Duration::from_millis(250));
        adapters::TurnOutcome {
            turn_id: "t-rev".into(),
            end_kind: adapters::TurnEndKind::Completed,
            final_text: "Late result after revoke".into(),
            model_observed: None, effort_observed: None, quota_snapshot: None,
            error_detail: None, uncertain_dispatch: false, process_exited: false, reused_connection: true,
        }
    }));

    let gr = ctrl.execute_mobile_command(
        "iphone-13",
        "e2e2-approve",
        "v31_grant_decision",
        &json!({
            "workflow_id": tid, "step_id": "step-active", "grantee_agent": "Carbon Orchestrator",
            "decision": "approve", "ttl_minutes": 15, "allowed_operations": ["gui_control"]
        }),
    );
    let gid = gr.data.unwrap()["grant_id"].as_str().unwrap().to_string();
    let rs = ctrl.execute_mobile_command(
        "iphone-13",
        "e2e2-start",
        "v31_start_orchestrator_recovery",
        &json!({
            "workflow_id": tid, "step_id": "step-active",
            "orchestrator_agent": "Carbon Orchestrator", "required_op": "gui_control"
        }),
    );
    assert!(rs.ok, "start failed: {}", rs.message);
    let rs_id = rs.data.unwrap()["recovery_session_id"].as_str().unwrap().to_string();

    let rev = ctrl.execute_mobile_command(
        "iphone-13",
        "e2e2-revoke",
        "v31_revoke_grant",
        &json!({"grant_id": gid, "reason": "Người dùng thu hồi giữa chừng"}),
    );
    assert!(rev.ok);

    let comp_err = rt.v31_complete_orchestrator_recovery(
        &rs_id, "Should fail", BTreeMap::from([("real.txt".into(), sha256_bytes(b"real"))]), "Carbon"
    ).expect_err("revoked grant must block completion");
    assert!(comp_err.contains("GRANT_REVOKED"));

    // Anti-fabrication: hashing recovery_session_id MUST be rejected!
    let fab_err = rt.v31_complete_orchestrator_recovery(
        &rs_id, "Fake hash", BTreeMap::from([("fake.md".into(), sha256_bytes(rs_id.as_bytes()))]), "Carbon"
    ).expect_err("fabricated digest must be rejected");
    assert!(fab_err.contains("FABRICATED_EVIDENCE_REJECTED"));

    // Wait for slow turn to settle -> MUST stay revoked, zero evidence recorded!
    std::thread::sleep(std::time::Duration::from_millis(350));
    assert!(rt.snapshot().v31.evidence_ledger.is_empty());
    assert_eq!(rev.state.unwrap().workflows.v31_grants[0].status, "revoked");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn e2e_3_recheck_completed_flowcard_persists_defect_without_editing_code() {
    let (dir, _db, store, rt, ctrl) = setup_e2e("recheck");
    let src_file = dir.join("calc.ts");
    let original_bytes = b"export const add = (a: number, b: number) => a - b;\n";
    std::fs::write(&src_file, original_bytes).unwrap();
    let tid = "TASK-E2E-RECHECK";
    seed_task(&rt, &store, &dir, tid, TaskState::Accepted, vec!["calc.ts".into()], true, false);

    let recheck = ctrl.execute_mobile_command(
        "iphone-13",
        "e2e3-recheck",
        "v31_recheck_step",
        &json!({
            "workflow_id": tid,
            "step_id": "step-active",
            "new_defects": [{
                "defect_code": "BUG-SIGN",
                "path": "calc.ts",
                "detected_at_sha": sha256_bytes(original_bytes),
                "message": "Phép cộng dùng sai dấu trừ",
                "detected_at_ms": Utc::now().timestamp_millis()
            }]
        }),
    );
    assert!(recheck.ok);
    assert_eq!(recheck.data.unwrap()["verdict"], "defect_persists");

    // File must NEVER be auto-edited by recheck!
    assert_eq!(std::fs::read(&src_file).unwrap(), original_bytes);
    // Acceptance MUST now be blocked by open defect!
    let acc_err = rt.accept_task_as_user(tid).expect_err("open defect must block accept");
    assert!(acc_err.contains("V31_ACCEPT_BLOCKED"));
    // Defect persists in SQLite across reload!
    let loaded = store.v31_list_open_defects(tid, "step-active").unwrap();
    assert_eq!(loaded.len(), 1);
    assert_eq!(loaded[0].defect_code, "BUG-SIGN");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn e2e_4_post_acceptance_plan_adjustment_preserves_acceptance_history() {
    let (dir, _db, store, rt, ctrl) = setup_e2e("adjust");
    let tid = "TASK-E2E-ADJ";
    seed_task(&rt, &store, &dir, tid, TaskState::Completed, vec!["ui.ts".into()], true, true);

    // Wrong mode (`exchange`) MUST be rejected!
    let bad = ctrl.execute_mobile_command(
        "iphone-13",
        "e2e4-bad-mode",
        "v31_adjust_plan_post_acceptance",
        &json!({"task_id": tid, "channel": "general", "chat_mode": "exchange", "summary": "Sửa không đúng mode"}),
    );
    assert!(!bad.ok && bad.message.contains("ADJUST_WRONG_CHAT_MODE"));

    // Valid `adjust_plan` mode bumps v1 -> v2 and preserves prior acceptance!
    let ok = ctrl.execute_mobile_command(
        "iphone-13",
        "e2e4-good-mode",
        "v31_adjust_plan_post_acceptance",
        &json!({"task_id": tid, "channel": "general", "chat_mode": "adjust_plan", "summary": "Bổ sung nút xuất CSV"}),
    );
    assert!(ok.ok, "adjust failed: {}", ok.message);
    let state_arc = ok.state.unwrap();
    let wf = &state_arc.workflows;
    assert_eq!(wf.v31_plan_version, 2);
    assert_eq!(wf.v31_acceptance_count, 1, "Prior acceptance must be preserved immutably");
    assert_eq!(wf.v31_business_status_label, "Cần kiểm chứng lại");

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn e2e_5_remote_commit_mobile_luna_low_selective_hunks_and_wip_guard() {
    let (dir, _db, store, rt, ctrl) = setup_e2e("commit_luna");
    git_run(&dir, &["init"]);
    git_run(&dir, &["config", "user.name", "Bridge Test"]);
    git_run(&dir, &["config", "user.email", "bridge@example.com"]);
    std::fs::write(dir.join("owned.txt"), "line1\nline2\n").unwrap();
    std::fs::write(dir.join("other.txt"), "other1\n").unwrap();
    std::fs::write(dir.join("wip.txt"), "wip_base\n").unwrap();
    git_run(&dir, &["add", "."]);
    git_run(&dir, &["commit", "-m", "initial"]);

    // Modify owned file, other-task file, AND stage a user WIP file
    std::fs::write(dir.join("owned.txt"), "line1_task\nline2\n").unwrap();
    std::fs::write(dir.join("other.txt"), "other1_other_task\n").unwrap();
    std::fs::write(dir.join("wip.txt"), "wip_staged_by_user\n").unwrap();
    git_run(&dir, &["add", "wip.txt"]);

    let tid = "TASK-E2E-COMMIT";
    seed_task(&rt, &store, &dir, tid, TaskState::Completed, vec!["owned.txt".into()], true, true);

    // 1. Mobile `vcp_local_commit` with luna_available=false -> LUNA_UNAVAILABLE (no fallback!)
    let unavail = ctrl.execute_mobile_command(
        "iphone-13",
        "e2e5-luna-off",
        "vcp_local_commit",
        &json!({"task_id": tid, "luna_available": false}),
    );
    assert!(!unavail.ok && unavail.message.contains("LUNA_UNAVAILABLE"));

    // 2. Mobile `vcp_local_commit` with staged user WIP -> BLOCKED by USER_STAGED_INDEX_PRESENT!
    let wip_blk = ctrl.execute_mobile_command(
        "iphone-13",
        "e2e5-wip-blocked",
        "vcp_local_commit",
        &json!({"task_id": tid, "luna_available": true}),
    );
    assert!(!wip_blk.ok && wip_blk.message.contains("USER_STAGED_INDEX_PRESENT"));

    // Unstage user WIP to test selective hunk commit (other.txt must stay uncommitted!)
    git_run(&dir, &["reset", "HEAD", "wip.txt"]);
    let prep = ctrl.execute_mobile_command(
        "iphone-13",
        "e2e5-prep",
        "vcp_local_commit",
        &json!({"task_id": tid, "luna_available": true}),
    );
    assert!(prep.ok, "prep failed: {}", prep.message);
    let cand_id = prep.data.as_ref().unwrap()["candidate"]["candidate_id"].as_str().unwrap().to_string();
    let cand_dig = prep.data.as_ref().unwrap()["candidate"]["candidate_digest"].as_str().unwrap().to_string();
    assert_eq!(prep.data.as_ref().unwrap()["candidate"]["model_id"], "gpt-6-luna");
    assert_eq!(prep.data.as_ref().unwrap()["candidate"]["effort"], "low");

    // 3. Selecting non-owned hunk (other.txt) MUST be rejected!
    let bad_hunk = ctrl.execute_mobile_command(
        "iphone-13",
        "e2e5-bad-hunk",
        "v31_select_candidate_hunks",
        &json!({"task_id": tid, "selected_hunk_ids": ["H1", "H2"], "luna_available": true}),
    );
    assert!(!bad_hunk.ok && bad_hunk.message.contains("HUNK_NOT_OWNED"));

    // 4. Approve & Execute commit via Luna-Low
    let app = ctrl.execute_mobile_command(
        "iphone-13",
        "e2e5-approve",
        "v31_approve_commit_candidate",
        &json!({"candidate_id": cand_id, "candidate_digest": cand_dig}),
    );
    assert!(app.ok, "approve failed: {}", app.message);

    let exec = ctrl.execute_mobile_command(
        "iphone-13",
        "e2e5-exec",
        "v31_execute_luna_commit",
        &json!({
            "candidate_id": cand_id,
            "request_id": "req-e2e5-1",
            "current_commit_message": "vcp(TASK-E2E-COMMIT): E2E Task TASK-E2E-COMMIT",
            "current_plan_version": 1,
            "luna_available": true
        }),
    );
    assert!(exec.ok, "exec failed: {}", exec.message);
    let head = git_run(&dir, &["rev-parse", "HEAD"]);
    assert_eq!(exec.data.unwrap()["commit_hash"].as_str().unwrap(), head);
    // Verify other.txt was NOT committed!
    let committed_files = git_run(&dir, &["show", "--name-only", "--pretty=", "HEAD"]);
    assert!(committed_files.contains("owned.txt"));
    assert!(!committed_files.contains("other.txt"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn e2e_6_disconnect_lost_ack_recovery_and_commit_reconciliation() {
    let (dir, _db, store, rt, ctrl) = setup_e2e("lost_ack");
    let tid = "TASK-E2E-LOST";
    seed_task(&rt, &store, &dir, tid, TaskState::InProgress, vec!["x.txt".into()], false, false);

    // Mid-recovery interrupt keeps lock; reconcile requires confirmed_stopped=true
    rt.set_slot_connected_for_test(SlotId::NeonOrchestrator, "neon-orch-lost");
    rt.set_test_live_turn_fn(Arc::new(|_s, _op, _p, _tx| {
        std::thread::sleep(std::time::Duration::from_millis(250));
        adapters::TurnOutcome {
            turn_id: "t-lost".into(),
            end_kind: adapters::TurnEndKind::Interrupted,
            final_text: String::new(),
            model_observed: None, effort_observed: None, quota_snapshot: None,
            error_detail: Some("Mất kết nối giữa chừng".into()),
            uncertain_dispatch: true, process_exited: false, reused_connection: true,
        }
    }));
    let _ = rt.v31_decide_grant(
        tid, "", "step-active", "Neon Orchestrator",
        crate::orchestration::v31_hardening::GrantKind::OrchestratorTempRescue,
        "approve", 30, vec!["gui_control".into()], vec![], None, "", "pc-ui",
    ).unwrap();
    let rs = rt.v31_start_orchestrator_recovery(
        tid, "", "step-active", "Neon Orchestrator", "gui_control", &[], None, "Test disconnect",
    ).unwrap();
    rt.v31_mark_recovery_interrupted(&dir.to_string_lossy(), &rs.recovery_session_id);

    let fail_rec = ctrl.execute_mobile_command(
        "iphone-13", "e2e6-lock-no", "v31_reconcile_lock",
        &json!({"workspace_root": dir.to_string_lossy(), "confirmed_stopped": false}),
    );
    assert!(!fail_rec.ok && fail_rec.message.contains("STOP_NOT_CONFIRMED"));

    let ok_rec = ctrl.execute_mobile_command(
        "iphone-13", "e2e6-lock-yes", "v31_reconcile_lock",
        &json!({"workspace_root": dir.to_string_lossy(), "confirmed_stopped": true}),
    );
    assert!(ok_rec.ok);

    // Durable idempotent command replay with same client_action_id
    let replay = ctrl.execute_mobile_command(
        "iphone-13", "e2e6-lock-yes", "v31_reconcile_lock",
        &json!({"workspace_root": dir.to_string_lossy(), "confirmed_stopped": true}),
    );
    assert!(replay.ok);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn e2e_7_mobile_local_view_isolation_409_conflict_and_4_chat_modes() {
    let (dir, _db, store, rt, ctrl) = setup_e2e("modes_sync");
    rt.set_slot_connected_for_test(SlotId::Codex, "codex-e2e7");
    let seen = Arc::new(Mutex::new(Vec::<String>::new()));
    let sc = Arc::clone(&seen);
    rt.set_test_live_turn_fn(Arc::new(move |_s, _op, prompt, _tx| {
        sc.lock().unwrap().push(prompt.to_string());
        adapters::TurnOutcome {
            turn_id: "t-e2e7".into(),
            end_kind: adapters::TurnEndKind::Completed,
            final_text: "OK".into(),
            model_observed: None, effort_observed: None, quota_snapshot: None,
            error_detail: None, uncertain_dispatch: false, process_exited: false, reused_connection: true,
        }
    }));

    seed_task(&rt, &store, &dir, "TASK-PC-ACTIVE", TaskState::InProgress, vec![], false, false);

    // 1. Mobile local view does NOT mutate PC active task
    let view = ctrl.execute_mobile_command(
        "iphone-13", "e2e7-view", "v31_set_device_view",
        &json!({"viewed_workflow_id": "TASK-OTHER-LOCAL"}),
    );
    assert!(view.ok);
    assert_eq!(rt.snapshot().orchestration.control.active_task_id, "TASK-PC-ACTIVE");

    // 2. Stale expected_revision returns REVISION_CONFLICT
    let conflict = ctrl.execute_mobile_command(
        "iphone-13", "e2e7-conflict", "v31_grant_decision",
        &json!({
            "workflow_id": "TASK-PC-ACTIVE", "step_id": "s1", "decision": "deny",
            "expected_revision": 999
        }),
    );
    assert!(!conflict.ok && conflict.message.contains("REVISION_CONFLICT"));
    assert_eq!(conflict.data.unwrap()["error_code"], "REVISION_CONFLICT");

    // 3. Exchange mode produces mode suggestion WITHOUT auto-switching; read-only agent channel rejected
    let sug = rt.v31_send_general_chat("general", "exchange", "Hãy khảo sát thư mục src".into(), None, &dir.to_string_lossy()).unwrap();
    assert_eq!(sug, Some(crate::orchestration::v31_hardening::GeneralChatMode::Survey));
    assert_eq!(rt.snapshot().v31.last_chat_mode_used, crate::orchestration::v31_hardening::GeneralChatMode::Exchange);

    let ro_err = rt.v31_send_general_chat("neon", "exchange", "Hello".into(), None, &dir.to_string_lossy()).expect_err("read-only");
    assert!(ro_err.contains("READ_ONLY_CHANNEL"));

    let (survey_p, _) = crate::runtime::v31_ops::prepare_general_chat_prompt(
        "general", crate::orchestration::v31_hardening::GeneralChatMode::Survey, "Kiểm tra repo", None
    ).unwrap();
    assert!(survey_p.contains("CHỈ ĐỌC"));

    let (adj_p, _) = crate::runtime::v31_ops::prepare_general_chat_prompt(
        "general", crate::orchestration::v31_hardening::GeneralChatMode::AdjustPlan, "Thêm bước test", None
    ).unwrap();
    assert!(adj_p.contains("Điều chỉnh kế hoạch"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn e2e_8_projection_latency_and_v10_schema_integrity() {
    let (dir, _db, store, rt, ctrl) = setup_e2e("perf");
    seed_task(&rt, &store, &dir, "TASK-PERF", TaskState::InProgress, vec!["a.ts".into()], false, false);
    assert_eq!(store.schema_version().unwrap(), 10);

    let t0 = Instant::now();
    for _ in 0..20 {
        let _ = ctrl.execute_mobile_command(
            "iphone-13", "", "v31_set_device_view", &json!({"viewed_workflow_id": "TASK-PERF"})
        );
    }
    let avg_ms = t0.elapsed().as_secs_f64() * 1000.0 / 20.0;
    assert!(avg_ms < 100.0, "Expected fast local-view projection, got {:.2}ms avg", avg_ms);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn e2e_9_rc3_orchestrator_channels_isolation_and_readonly() {
    let (dir, _db, store, rt, ctrl) = setup_e2e("rc3_channels");
    let slots = store.load_slots().unwrap();
    assert_eq!(slots.len(), 8, "SQLite must auto-seed all 8 slots including both Orchestrators");
    let ids: Vec<&str> = slots.iter().map(|s| s.slot_id.as_str()).collect();
    assert!(ids.contains(&"neon_orchestrator"));
    assert!(ids.contains(&"carbon_orchestrator"));

    // Both Orchestrator channels are STRICTLY read-only for user input on PC & Mobile
    for ch in ["neon_orchestrator", "carbon_orchestrator"] {
        let err = rt.v31_send_general_chat(ch, "exchange", "Test".into(), None, &dir.to_string_lossy())
            .expect_err("Orchestrator channel must be read-only");
        assert!(err.contains("READ_ONLY_CHANNEL"), "got: {}", err);

        let mob = ctrl.execute_mobile_command(
            "iphone-13", &format!("ro-{}", ch), "send_message",
            &json!({"slot_id": ch, "text": "Try write"})
        );
        assert!(!mob.ok && mob.message.contains("READ_ONLY_CHANNEL"), "mobile ro failed for {}: {}", ch, mob.message);
    }

    // Model policy isolation: normal slots still block Orchestrator models; Orchestrators allow ONLY theirs
    assert!(!SlotId::Neon.allows_model("gemini-pro-orchestrator-neon"));
    assert!(!SlotId::Carbon.allows_model("gemini-pro-orchestrator"));
    assert!(SlotId::NeonOrchestrator.allows_model("gemini-pro-orchestrator-neon"));
    assert!(!SlotId::NeonOrchestrator.allows_model("gemini-4-neon"));
    assert!(SlotId::CarbonOrchestrator.allows_model("gemini-pro-orchestrator"));
    assert!(!SlotId::CarbonOrchestrator.allows_model("gemini-4-carbon"));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn e2e_10_rc3_orchestrator_failed_turn_never_marks_completed() {
    let (dir, _db, store, rt, ctrl) = setup_e2e("rc3_fail");
    let tid = "TASK-RC3-FAIL";
    seed_task(&rt, &store, &dir, tid, TaskState::InProgress, vec!["x.ts".into()], false, false);

    let gr = ctrl.execute_mobile_command(
        "iphone-13", "rc3f-grant", "v31_grant_decision",
        &json!({
            "workflow_id": tid, "step_id": "step-active", "grantee_agent": "Neon Orchestrator",
            "decision": "approve", "ttl_minutes": 15, "allowed_operations": ["gui_control"]
        }),
    );
    assert!(gr.ok);

    rt.set_slot_connected_for_test(SlotId::NeonOrchestrator, "neon-orch-fail-sess");
    rt.set_test_live_turn_fn(Arc::new(|slot, _op, _prompt, _tx| {
        assert_eq!(slot, SlotId::NeonOrchestrator);
        adapters::TurnOutcome {
            turn_id: "t-fail".into(),
            end_kind: adapters::TurnEndKind::Failed,
            final_text: String::new(),
            model_observed: None, effort_observed: None, quota_snapshot: None,
            error_detail: Some("Build thất bại: exit code 1".into()),
            uncertain_dispatch: false, process_exited: false, reused_connection: true,
        }
    }));

    let rs = ctrl.execute_mobile_command(
        "iphone-13", "rc3f-start", "v31_start_orchestrator_recovery",
        &json!({
            "workflow_id": tid, "step_id": "step-active",
            "orchestrator_agent": "Neon Orchestrator", "required_op": "gui_control"
        }),
    );
    assert!(rs.ok);
    let rs_id = rs.data.unwrap()["recovery_session_id"].as_str().unwrap().to_string();

    let mut failed = false;
    for _ in 0..50 {
        if rt.snapshot().v31.recovery_sessions.iter().any(|r| r.recovery_session_id == rs_id && r.status == "failed") {
            failed = true;
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(40));
    }
    assert!(failed, "Failed Orchestrator turn MUST mark recovery session 'failed', never 'completed'");
    assert!(rt.snapshot().v31.evidence_ledger.is_empty(), "No fake evidence on failed recovery");
    assert_eq!(
        rt.snapshot().v31.business_status.get(tid).copied(),
        Some(crate::orchestration::v31_hardening::BusinessStatus::WaitingAction)
    );
    assert!(rt.snapshot().slot(SlotId::Neon).messages.is_empty(), "Normal Neon history MUST stay untouched");
    assert!(rt.snapshot().slot(SlotId::NeonOrchestrator).messages.len() >= 2);

    let _ = std::fs::remove_dir_all(&dir);
}
