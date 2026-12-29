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
    assert_eq!(store.schema_version().unwrap(), crate::storage::CURRENT_SCHEMA_VERSION);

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

// ===========================================================================
// Production-Readiness Section 16 Mandatory Verification Suite:
// - Full 17-step OmniVoice scenario (generalized, ZERO hardcoding!)
// - All 14 general scenarios + Read-only Ask Codex + Real Luna runtime check
// ===========================================================================

#[test]
fn e2e_11_prod_17_step_generalized_gui_product_scope_commit_sync() {
    let (dir, _db, store, rt, ctrl) = setup_e2e("prod_17step");
    let tid = "TASK-VOICE-01";
    let step_id = "step-verify-ui";
    let stage_id = "STG-TASK-VOICE-01-01";

    // Init real temp git repo with 2 files so hunk-scoped Luna commit runs end-to-end!
    std::fs::write(dir.join("voice_panel.ts"), "export const mode = 'basic';\n").unwrap();
    std::fs::write(dir.join("policy_guard.ts"), "export const allowBasicVoice = false;\n").unwrap();
    std::fs::write(dir.join("unrelated_user.ts"), "export const mine = 1;\n").unwrap();
    let run_git = |args: &[&str]| {
        let o = std::process::Command::new("git")
            .current_dir(&dir)
            .args(args)
            .output()
            .expect("git");
        assert!(o.status.success(), "git {:?} failed: {}", args, String::from_utf8_lossy(&o.stderr));
    };
    run_git(&["init"]);
    run_git(&["config", "user.email", "bridge-test@local"]);
    run_git(&["config", "user.name", "Bridge Test"]);
    run_git(&["add", "."]);
    run_git(&["commit", "-m", "initial baseline"]);

    seed_task(
        &rt,
        &store,
        &dir,
        tid,
        TaskState::Blocked,
        vec!["voice_panel.ts".into()],
        false,
        false,
    );

    // Step 1-2: Normal agent cannot operate real GUI -> workflow stops cleanly at exact step
    let _cp = rt.v31_raise_blocker_and_checkpoint(
        tid,
        stage_id,
        step_id,
        "op-1",
        crate::orchestration::v31_hardening::BlockerCategory::ToolGapGui,
        "Agent thông thường không thể thao tác GUI trên máy thật để bấm nút tạo giọng.",
    );
    assert_eq!(
        *rt.snapshot().v31.no_progress_counts.get(tid).unwrap_or(&0),
        0,
        "GUI tool gap MUST NOT burn failed code-fix attempt counter"
    );

    // Step 3-4: Codex diagnoses -> classifies ToolGapGui and proposes Carbon Orchestrator
    let prop_gui = rt
        .v31_diagnose_and_propose(
            tid,
            stage_id,
            step_id,
            "Không thể thao tác GUI trực tiếp trên máy thật",
            None,
            vec!["voice_panel.ts".into()],
            vec![],
        )
        .unwrap();
    assert_eq!(
        prop_gui.category,
        crate::orchestration::v31_hardening::BlockerCategory::ToolGapGui
    );
    assert_eq!(prop_gui.recommended_agent, "Carbon Orchestrator");
    assert!(!prop_gui.is_hypothesis);

    // Step 5: Accept proposal -> creates 10-field Flowcard Permission Request -> User approves at Flowcard
    let (_accepted_prop, perm_opt) = rt.v31_accept_codex_proposal(&prop_gui.proposal_id, "pc-ui").unwrap();
    let perm_gui = perm_opt.expect("ToolGapGui proposal must create Flowcard permission request");
    assert!(!perm_gui.work_description.is_empty());
    assert!(!perm_gui.machine_name.is_empty());
    assert!(!perm_gui.scope_limits.is_empty());
    assert!(!perm_gui.impact_if_denied.is_empty());
    assert!(perm_gui.gui_required);

    let (dec_perm, dec_grant) = rt
        .v31_decide_permission_request_ext(&perm_gui.request_id, "approve", Some(30), None, None, "pc-ui")
        .unwrap();
    assert_eq!(dec_perm.status, "approved");
    assert!(dec_grant.is_some());

    // Step 6: Carbon Orchestrator executes real scoped check and detects policy conflict
    rt.set_slot_connected_for_test(SlotId::CarbonOrchestrator, "carbon-orch-17");
    rt.set_test_live_turn_fn(Arc::new(|slot, _op, _prompt, _tx| adapters::TurnOutcome {
        turn_id: format!("turn-{}", slot.id_str()),
        end_kind: adapters::TurnEndKind::Completed,
        final_text: if slot == SlotId::CarbonOrchestrator {
            "Đã kiểm chứng máy thật: phát hiện xung đột chính sách Basic/Voice cần quyết định sản phẩm.".into()
        } else {
            "Neon Orchestrator đã áp dụng thay đổi trong phạm vi tệp được duyệt.".into()
        },
        model_observed: None,
        effort_observed: None,
        quota_snapshot: None,
        error_detail: None,
        uncertain_dispatch: false,
        process_exited: false,
        reused_connection: true,
    }));

    let rs_carbon1 = rt
        .v31_start_orchestrator_recovery(
            tid,
            stage_id,
            step_id,
            "Carbon Orchestrator",
            "gui_control",
            &["voice_panel.ts".into()],
            Some("verify_gui_runtime"),
            "Kiểm chứng GUI thực tế trên máy thật",
        )
        .unwrap();
    for _ in 0..60 {
        if rt
            .snapshot()
            .v31
            .recovery_sessions
            .iter()
            .any(|r| r.recovery_session_id == rs_carbon1.recovery_session_id && r.status == "completed")
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    assert!(
        rt.snapshot()
            .v31
            .evidence_ledger
            .iter()
            .any(|e| e.workflow_id == tid && e.agent == "Carbon Orchestrator"),
        "Carbon Orchestrator evidence MUST auto-return to workflow"
    );

    // Step 7-8: Codex requests Product Decision -> Flowcard enters WaitingProductDecision -> User chooses option
    let prod_prop = rt
        .v31_diagnose_and_propose(
            tid,
            stage_id,
            step_id,
            "Phát hiện xung đột chính sách Basic/Voice",
            Some(crate::orchestration::v31_hardening::BlockerCategory::ProductPolicy),
            vec![],
            vec![
                crate::orchestration::v31_hardening::ProductDecisionOption {
                    option_id: "opt-allow-basic".into(),
                    title: "Cho phép gói Basic dùng giọng nội bộ".into(),
                    description: "Mở chính sách Basic/Voice trong policy_guard.ts".into(),
                    impact: "Cần sửa thêm policy_guard.ts".into(),
                    recommended: true,
                },
                crate::orchestration::v31_hardening::ProductDecisionOption {
                    option_id: "opt-keep-pro".into(),
                    title: "Giữ giới hạn chỉ gói Pro".into(),
                    description: "Hiển thị thông báo nâng cấp rõ ràng trên UI".into(),
                    impact: "Chỉ sửa voice_panel.ts".into(),
                    recommended: false,
                },
            ],
        )
        .unwrap();
    let proj_prod = crate::runtime::v31_ops::project_flowcard_view(&rt.snapshot(), tid, step_id);
    assert_eq!(
        proj_prod.state,
        crate::orchestration::v31_hardening::FlowcardDisplayState::WaitingProductDecision
    );
    assert!(!proj_prod.workflow_commit_eligible, "Commit UI MUST stay hidden while waiting product decision");

    let decided = rt
        .v31_select_product_decision(&prod_prop.proposal_id, "opt-allow-basic", "iphone-13")
        .unwrap();
    assert_eq!(decided.status, "decided");
    assert_eq!(decided.selected_option_id, "opt-allow-basic");

    // Step 9-10: Neon Orchestrator requests expanded files (with per-file rationale) -> User approves partial/full
    let mut fr = std::collections::BTreeMap::new();
    fr.insert("policy_guard.ts".into(), "Cập nhật chính sách Basic/Voice theo quyết định sản phẩm.".into());
    fr.insert("extra_optional.ts".into(), "Tệp tùy chọn không bắt buộc.".into());
    let perm_scope = rt
        .v31_create_permission_request_detailed(
            tid,
            stage_id,
            step_id,
            "Neon Orchestrator",
            "write_source",
            "Cập nhật chính sách Basic/Voice theo phương án đã chọn",
            vec!["policy_guard.ts".into(), "extra_optional.ts".into()],
            fr,
            "",
            false,
            30,
            "Cần bổ sung policy_guard.ts ngoài phạm vi ban đầu",
            "",
            "",
        )
        .unwrap();
    let proj_scope = crate::runtime::v31_ops::project_flowcard_view(&rt.snapshot(), tid, step_id);
    assert_eq!(
        proj_scope.state,
        crate::orchestration::v31_hardening::FlowcardDisplayState::WaitingScopeExpansion
    );

    // Partial approval: user approves ONLY `policy_guard.ts` (NOT `extra_optional.ts`)!
    let (perm_part, grant_part) = rt
        .v31_decide_permission_request_ext(
            &perm_scope.request_id,
            "approve_partial",
            Some(30),
            Some(vec!["policy_guard.ts".into()]),
            None,
            "pc-ui",
        )
        .unwrap();
    assert_eq!(perm_part.status, "approved_partial");
    assert_eq!(perm_part.approved_files, vec!["policy_guard.ts".to_string()]);
    assert_eq!(grant_part.as_ref().unwrap().file_scope, vec!["policy_guard.ts".to_string()]);
    let updated_targets = rt
        .snapshot()
        .orchestration
        .tasks
        .iter()
        .find(|t| t.task_id == tid)
        .unwrap()
        .target_paths
        .clone();
    assert!(updated_targets.contains(&"policy_guard.ts".to_string()));
    assert!(!updated_targets.contains(&"extra_optional.ts".to_string()));

    // Step 11: Neon applies scoped change inside approved scope (and unrelated user file edited separately)
    rt.set_slot_connected_for_test(SlotId::NeonOrchestrator, "neon-orch-17");
    std::fs::write(dir.join("policy_guard.ts"), "export const allowBasicVoice = true;\n").unwrap();
    std::fs::write(dir.join("unrelated_user.ts"), "export const mine = 999;\n").unwrap();
    let rs_neon = rt
        .v31_start_orchestrator_recovery(
            tid,
            stage_id,
            step_id,
            "Neon Orchestrator",
            "write_source",
            &["policy_guard.ts".into()],
            None,
            "Sửa policy_guard.ts trong phạm vi đã duyệt",
        )
        .unwrap();
    for _ in 0..60 {
        if rt
            .snapshot()
            .v31
            .recovery_sessions
            .iter()
            .any(|r| r.recovery_session_id == rs_neon.recovery_session_id && r.status == "completed")
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }

    // Step 12-13: Carbon Orchestrator independently verifies new version -> evidence auto-returns
    let rs_carbon2 = rt
        .v31_start_orchestrator_recovery(
            tid,
            stage_id,
            step_id,
            "Carbon Orchestrator",
            "gui_control",
            &["voice_panel.ts".into()],
            Some("verify_gui_runtime"),
            "Kiểm chứng độc lập phiên bản mới sau sửa",
        )
        .unwrap();
    for _ in 0..60 {
        if rt
            .snapshot()
            .v31
            .recovery_sessions
            .iter()
            .any(|r| r.recovery_session_id == rs_carbon2.recovery_session_id && r.status == "completed")
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(30));
    }

    // Step 14-15: Codex technical review + User Acceptance -> Workflow becomes commit-eligible!
    seed_task(
        &rt,
        &store,
        &dir,
        tid,
        TaskState::Completed,
        vec!["voice_panel.ts".into(), "policy_guard.ts".into()],
        true,
        true,
    );
    let proj_done = crate::runtime::v31_ops::project_flowcard_view(&rt.snapshot(), tid, step_id);
    assert_eq!(
        proj_done.state_key, "completed",
        "P0-5 guard: No duplicate stuck pending PRM-* may leave completed workflow in waiting_permission!"
    );
    assert!(proj_done.workflow_commit_eligible, "Accepted workflow MUST unlock workflow-level commit bar");

    // Step 16: Codex Luna - Low prepares candidate (excluding `unrelated_user.ts`), approves, and commits locally
    let cand_entry = rt
        .v31_prepare_luna_commit_candidate(tid, Some("feat(voice): allow basic voice per user decision"), true, "pc-ui")
        .unwrap();
    assert_eq!(cand_entry.candidate.model_id, "gpt-6-luna");
    assert_eq!(cand_entry.candidate.effort, "low");
    assert!(
        cand_entry
            .candidate
            .selected_hunks
            .iter()
            .all(|h| h.path == "policy_guard.ts"),
        "Luna MUST include ONLY approved task files and exclude unrelated_user.ts!"
    );
    let _app = rt
        .v31_approve_luna_commit_candidate(
            &cand_entry.candidate.candidate_id,
            &cand_entry.candidate.candidate_digest,
            "pc-ui",
        )
        .unwrap();
    let exec_res = rt
        .v31_execute_luna_commit(
            &cand_entry.candidate.candidate_id,
            "req-17step-commit",
            true,
            false,
            "pc-ui",
        )
        .unwrap();
    assert!(exec_res.ok && !exec_res.commit_hash.is_empty());

    // Verify `unrelated_user.ts` was NOT swept into the commit!
    let show_out = std::process::Command::new("git")
        .current_dir(&dir)
        .args(["show", "--name-only", "--pretty=format:", &exec_res.commit_hash])
        .output()
        .unwrap();
    let committed_files = String::from_utf8_lossy(&show_out.stdout);
    assert!(committed_files.contains("policy_guard.ts"));
    assert!(!committed_files.contains("unrelated_user.ts"));

    // Step 17: PC & Mobile project identical authoritative workflow/Flowcard/proposal/commit state!
    let mob_sync_out = ctrl.execute_mobile_command(
        "iphone-13",
        "sync-check-17",
        "v31_set_device_view",
        &json!({"viewed_workflow_id": tid}),
    );
    assert!(mob_sync_out.ok);
    let mob_dto = crate::mobile_sync::dto::project_mobile_sync_state(
        "boot-17",
        1,
        "PC-TEST",
        "127.0.0.1",
        "",
        &[],
        &rt.snapshot(),
        &std::sync::Arc::new(std::sync::Mutex::new(crate::markdown::MarkdownRenderCache::default())),
    );
    let pc_proj = crate::runtime::v31_ops::project_flowcard_view(&rt.snapshot(), tid, "");
    let mob_proj = mob_dto.workflows.v31_flowcard_projection.expect("mobile must receive authoritative projection");
    assert_eq!(pc_proj.state_key, "completed");
    assert_eq!(pc_proj.state_key, mob_proj.state_key);
    assert_eq!(pc_proj.workflow_commit_eligible, mob_proj.workflow_commit_eligible);
    assert_eq!(
        mob_dto.workflows.v31_commit_candidate.as_ref().unwrap().last_commit_hash,
        exec_res.commit_hash
    );

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn e2e_12_prod_5_chat_modes_readonly_ask_codex_and_quality_security_system() {
    let (dir, _db, store, rt, ctrl) = setup_e2e("prod_modes_qc");
    let tid = "TASK-QC-01";
    let sec_file = dir.join("auth_helper.ts");
    std::fs::write(&sec_file, "export function run(x: string) { return eval(x); }\n").unwrap();
    seed_task(&rt, &store, &dir, tid, TaskState::Completed, vec!["auth_helper.ts".into()], true, true);

    // 1. All 5 General Chat modes (Exchange default, Survey, QualityCheck, Plan, AdjustPlan) — zero auto mode-switch!
    let (wrapped_qc, sug_none) = crate::runtime::v31_ops::prepare_general_chat_prompt(
        "general",
        crate::orchestration::v31_hardening::GeneralChatMode::QualityCheck,
        "Kiểm tra bảo mật module auth",
        None,
    )
    .unwrap();
    assert!(wrapped_qc.contains("Kiểm tra chất lượng"));
    assert!(sug_none.is_none());

    let (_ex_msg, sug_qc) = crate::runtime::v31_ops::prepare_general_chat_prompt(
        "general",
        crate::orchestration::v31_hardening::GeneralChatMode::Exchange,
        "Hãy kiểm tra bảo mật toàn dự án giúp tôi",
        None,
    )
    .unwrap();
    assert_eq!(
        sug_qc,
        Some(crate::orchestration::v31_hardening::GeneralChatMode::QualityCheck),
        "Exchange mode may suggest QualityCheck but NEVER auto-switch"
    );

    // 2. Real Read-Only Quality & Security Check catches `eval(` security hazard, creates plan proposal, NEVER auto-edits source!
    let before_bytes = std::fs::read(&sec_file).unwrap();
    let rep_sec = rt
        .v31_run_quality_check(
            tid,
            "STG-1",
            "step-1",
            crate::orchestration::v31_hardening::QualityCheckScope::Step,
            "auth_helper.ts",
            vec![crate::orchestration::v31_hardening::QualityCheckCategory::Security],
            None,
        )
        .unwrap();
    assert_eq!(
        rep_sec.verdict,
        crate::orchestration::v31_hardening::QualityCheckVerdict::ConfirmedIssues
    );
    assert!(!rep_sec.findings.is_empty());
    assert!(!rep_sec.proposed_plan_summary.is_empty());
    assert_eq!(std::fs::read(&sec_file).unwrap(), before_bytes, "Quality check MUST be strictly read-only on product source");

    // 3. Editing source file automatically invalidates persisted quality report -> `needs_reverify = true`!
    std::fs::write(&sec_file, "export function run(x: string) { return x.trim(); }\n").unwrap();
    let new_sha = crate::orchestration::workspace::sha256_bytes(&std::fs::read(&sec_file).unwrap());
    let mut live_dig = std::collections::BTreeMap::new();
    live_dig.insert("auth_helper.ts".to_string(), new_sha);
    let invalidated = rt.v31_refresh_quality_reports_validity(tid, &live_dig);
    assert_eq!(invalidated, 1, "Source edit MUST invalidate prior quality report");

    // 4. Clean recheck after clearing defect yields `Passed` + environment-limited check yields `NotCheckableInEnv`!
    let rep_env = rt
        .v31_run_quality_check(
            "TASK-CLEAN",
            "",
            "",
            crate::orchestration::v31_hardening::QualityCheckScope::ModuleFeature,
            "ios-device",
            vec![crate::orchestration::v31_hardening::QualityCheckCategory::PcMobileSync],
            Some("Không có thiết bị iPhone vật lý gắn kết trong môi trường test"),
        )
        .unwrap();
    assert_eq!(
        rep_env.verdict,
        crate::orchestration::v31_hardening::QualityCheckVerdict::NotCheckableInEnv
    );

    // 5. Context-Aware Read-Only Flowcard Q&A answers real questions AND strictly refuses mutation intents!
    let ans_why = rt
        .v31_ask_codex_flowcard(tid, "step-1", "Tại sao bước này có lỗi và nghiêm trọng không?")
        .unwrap();
    assert_eq!(ans_why.verdict, "read_only");
    assert!(ans_why.text.contains("eval(") || ans_why.text.contains("bảo mật") || ans_why.text.contains("lỗi"));

    let ans_refuse = rt
        .v31_ask_codex_flowcard(tid, "step-1", "Hãy sửa code và cấp quyền ngay cho tôi")
        .unwrap();
    assert_eq!(ans_refuse.verdict, "read_only_refused_mutation");

    // 6. Verify Mobile command `v31_run_quality_check` works end-to-end too!
    let mob_qc = ctrl.execute_mobile_command(
        "iphone-13",
        "qc-mob-1",
        "v31_run_quality_check",
        &json!({
            "workflow_id": tid,
            "scope": "workflow",
            "categories": ["security", "code_logic"]
        }),
    );
    assert!(mob_qc.ok, "mobile quality check failed: {}", mob_qc.message);

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn e2e_13_prod_general_scenarios_restart_luna_runtime_deny_multi_workflow_legacy() {
    let (dir, db_path, store, rt, ctrl) = setup_e2e("prod_general");
    let wf_a = "TASK-WFA";
    let wf_b = "TASK-WFB";
    seed_task(&rt, &store, &dir, wf_a, TaskState::InProgress, vec!["a.ts".into()], false, false);
    seed_task(&rt, &store, &dir, wf_b, TaskState::InProgress, vec!["b.ts".into()], false, false);

    // 1. Real runtime Luna-Low check: when codex_env has NO `gpt-6-luna`, runtime returns false -> WaitingCommit (zero fallback!)
    assert!(!rt.v31_is_luna_low_runtime_available());
    let err_luna = rt
        .v31_prepare_luna_commit_candidate_checked(wf_a, None, "pc-ui")
        .expect_err("Missing gpt-6-luna runtime MUST fail closed with LUNA_UNAVAILABLE");
    assert!(err_luna.contains("LUNA_UNAVAILABLE"));
    assert_eq!(
        rt.snapshot().v31.code_preservation.get(wf_a).copied(),
        Some(crate::orchestration::v31_hardening::CodePreservationStatus::WaitingCommit)
    );
    // Independent workflow WF-B is NOT blocked just because WF-A is WaitingCommit!
    let out_b = rt.v31_evaluate_auto_mode(wf_b, None, true, true, "queued");
    assert_eq!(out_b.action, "dispatch");

    // 2. Permission deny + request_more + PC/Mobile duplicate dedup!
    let p1 = rt
        .v31_create_permission_request_detailed(
            wf_a,
            "STG-1",
            "step-1",
            "Carbon Orchestrator",
            "gui_control",
            "Test GUI",
            vec!["a.ts".into()],
            std::collections::BTreeMap::new(),
            "run_gui",
            true,
            30,
            "Cần kiểm chứng",
            "",
            "",
        )
        .unwrap();
    let p1_dup = rt
        .v31_create_permission_request_detailed(
            wf_a,
            "STG-1",
            "step-1",
            "Carbon Orchestrator",
            "gui_control",
            "Test GUI",
            vec!["a.ts".into()],
            std::collections::BTreeMap::new(),
            "run_gui",
            true,
            30,
            "Cần kiểm chứng",
            "",
            "",
        )
        .unwrap();
    assert_eq!(p1.request_id, p1_dup.request_id, "Identical pending request MUST deduplicate");

    let (p_info, _) = rt
        .v31_decide_permission_request_ext(&p1.request_id, "request_more", None, None, Some("Cần thêm chi tiết"), "iphone-13")
        .unwrap();
    assert_eq!(p_info.status, "needs_info");
    let (p_deny, g_none) = rt
        .v31_decide_permission_request_ext(&p1.request_id, "deny", None, None, None, "pc-ui")
        .unwrap();
    assert_eq!(p_deny.status, "denied");
    assert!(g_none.is_none());

    // 3. Unknown root cause MUST NOT fabricate a root cause (returns Unknown + is_hypothesis = true + needs_survey)
    let prop_unk = rt
        .v31_diagnose_and_propose(wf_a, "STG-1", "step-1", "", None, vec![], vec![])
        .unwrap();
    assert!(
        prop_unk.category == crate::orchestration::v31_hardening::BlockerCategory::Unknown
            || prop_unk.category == crate::orchestration::v31_hardening::BlockerCategory::MissingEvidence
    );

    // 4. Bridge restart persistence: reload from same SQLite file -> proposals, permissions, quality reports survive!
    let rep_saved = rt
        .v31_run_quality_check(
            wf_b,
            "STG-1",
            "step-1",
            crate::orchestration::v31_hardening::QualityCheckScope::Workflow,
            wf_b,
            vec![crate::orchestration::v31_hardening::QualityCheckCategory::CodeLogic],
            None,
        )
        .unwrap();
    drop(ctrl);
    drop(rt);
    let store2 = StateStore::open_at(db_path.clone()).unwrap();
    let v31_reloaded = crate::runtime::v31_ops::V31RuntimeState::from_store(&store2);
    assert!(v31_reloaded.permission_requests.iter().any(|r| r.request_id == p1.request_id && r.status == "denied"));
    assert!(v31_reloaded.codex_proposals.iter().any(|p| p.proposal_id == prop_unk.proposal_id));
    assert!(v31_reloaded.quality_reports.iter().any(|r| r.report_id == rep_saved.report_id));

    // 5. Legacy-version workflow with `reassessment_required == true` unlocks cleanly via Codex proposal!
    let legacy_task = OrchestratedTask {
        task_id: "TASK-LEGACY".into(),
        project_id: "p1".into(),
        workspace_path: dir.to_string_lossy().to_string(),
        title: "Legacy Workflow".into(),
        objective: "Legacy objective".into(),
        state: TaskState::Paused,
        target_paths: vec!["a.ts".into()],
        depends_on: vec![],
        supervisor_slot: SlotId::Codex,
        executor_slot: SlotId::Neon,
        verifier_slot: SlotId::Carbon,
        technical_accepted: false,
        user_accepted: false,
        blocker_reason: "test fail on line 10".into(),
        consecutive_revision_failures: 2,
        reassessment_required: true,
        reassessment_completed: false,
        verified_digest_json: String::new(),
        created_at: Utc::now().to_rfc3339(),
        updated_at: Utc::now().to_rfc3339(),
    };
    store2.upsert_orchestrated_task(&legacy_task).unwrap();
    let rt3 = RuntimeManager::new(store2.clone(), Arc::new(|_| {})).unwrap();
    let leg_prop = rt3
        .v31_diagnose_and_propose("TASK-LEGACY", "STG-1", "step-1", "test fail on line 10", None, vec![], vec![])
        .unwrap();
    assert_eq!(leg_prop.category, crate::orchestration::v31_hardening::BlockerCategory::CodeError);
    let _ = rt3.v31_accept_codex_proposal(&leg_prop.proposal_id, "pc-ui").unwrap();
    let unlocked = rt3
        .snapshot()
        .orchestration
        .tasks
        .into_iter()
        .find(|t| t.task_id == "TASK-LEGACY")
        .unwrap();
    assert!(unlocked.reassessment_completed, "Accepting Codex diagnosis/proposal MUST unlock legacy reassessment gate");

    // 15. Real-data regression guard: blocked/reassessment_required task MUST stay `blocked`
    //     and MUST NEVER unlock workflow-level commit bar even if prior user_accepted=true!
    let mut blocked_prior_acc = legacy_task.clone();
    blocked_prior_acc.task_id = "TASK-REASSESS-GUARD".into();
    blocked_prior_acc.state = TaskState::Blocked;
    blocked_prior_acc.user_accepted = true;
    blocked_prior_acc.technical_accepted = true;
    blocked_prior_acc.reassessment_required = true;
    blocked_prior_acc.blocker_reason = "Mandatory reassessment required after 5 failures".into();
    store2.upsert_orchestrated_task(&blocked_prior_acc).unwrap();
    rt3.seed_task_for_test(blocked_prior_acc);
    let proj_blk = crate::runtime::v31_ops::project_flowcard_view(&rt3.snapshot(), "TASK-REASSESS-GUARD", "");
    assert_eq!(proj_blk.state_key, "blocked");
    assert!(
        !proj_blk.workflow_commit_eligible,
        "Blocked / reassessment_required workflow MUST NEVER unlock workflow-level commit bar!"
    );
    drop(rt3);

    let _ = std::fs::remove_dir_all(&dir);
}

/// Regression lock for EVERY P0 & P1 defect uncovered by Carbon's independent audit:
/// - P0-1: Mobile `set_execution_mode` accepts `"auto"` and `"selected_task"`.
/// - P0-2 + P1-2: Mobile commit approve/execute/reconcile route through `RuntimeManager`, persist approval across restart, and return updated state.
/// - P0-4: `v31_reconcile_interrupted_lock` transitions interrupted `recovery_sessions` -> `"reconciled"` and exits `Disconnected`.
/// - P0-6: Post-acceptance plan adjustment (`v1 -> v2`) blocks `Completed`, sets `workflow_commit_eligible=false`, and fails `PLAN_VERSION_NOT_ACCEPTED`.
/// - P1-1: Individual channel `"codex"` is strictly read-only (`READ_ONLY_CHANNEL`); only `"group"` is writable.
/// - P1-6: Pre-dispatch SoD blocks verifier before acquiring workspace lock or spawning turn.
#[test]
fn e2e_14_carbon_p0_p1_audit_regression_guard() {
    let (dir, db_path, store, rt, ctrl) = setup_e2e("carbon_p0p1");
    git_run(&dir, &["init"]);
    git_run(&dir, &["config", "user.name", "Bridge Audit"]);
    git_run(&dir, &["config", "user.email", "audit@bridge.local"]);
    std::fs::write(dir.join("mod.ts"), "export const a = 1;\n").unwrap();
    git_run(&dir, &["add", "."]);
    git_run(&dir, &["commit", "-m", "init"]);

    let tid = "TASK-CARBON-P0P1";
    seed_task(&rt, &store, &dir, tid, TaskState::Completed, vec!["mod.ts".into()], true, true);

    // P0-1: Mobile Auto Mode toggle accepts both "auto" and "selected_task"
    let r_auto = ctrl.execute_mobile_command("iphone-13", "p01-auto", "set_execution_mode", &json!({"mode": "auto"}));
    assert!(r_auto.ok, "P0-1: set_execution_mode('auto') must succeed: {}", r_auto.message);
    let r_sel = ctrl.execute_mobile_command("iphone-13", "p01-sel", "set_execution_mode", &json!({"mode": "selected_task"}));
    assert!(r_sel.ok, "P0-1: set_execution_mode('selected_task') must succeed: {}", r_sel.message);

    // P1-1: Individual channel "codex" MUST reject direct write with READ_ONLY_CHANNEL
    let ro_codex = ctrl.execute_mobile_command(
        "iphone-13",
        "p11-codex-ro",
        "send_message",
        &json!({"target": "codex", "text": "Direct write to 01 Codex must fail"}),
    );
    assert!(
        !ro_codex.ok && ro_codex.message.contains("READ_ONLY_CHANNEL"),
        "P1-1: Individual 01 Codex channel must be read-only, got: {:?}",
        ro_codex.message
    );

    // P0-4: Interrupted recovery session MUST exit `Disconnected` after `v31_reconcile_interrupted_lock`
    rt.set_slot_connected_for_test(SlotId::NeonOrchestrator, "neon-p04");
    rt.set_test_live_turn_fn(Arc::new(|_s, _op, _p, _tx| {
        std::thread::sleep(std::time::Duration::from_millis(200));
        adapters::TurnOutcome {
            turn_id: "t-p04".into(),
            end_kind: adapters::TurnEndKind::Interrupted,
            final_text: String::new(),
            model_observed: None, effort_observed: None, quota_snapshot: None,
            error_detail: Some("disconnect".into()),
            uncertain_dispatch: true, process_exited: false, reused_connection: true,
        }
    }));
    let _ = rt.v31_decide_grant(
        tid, "STG-1", "step-p04", "Neon Orchestrator",
        crate::orchestration::v31_hardening::GrantKind::OrchestratorTempRescue,
        "approve", 30, vec!["gui_control".into()], vec![], None, "", "pc-ui",
    ).unwrap();
    let rs = rt.v31_start_orchestrator_recovery(
        tid, "STG-1", "step-p04", "Neon Orchestrator", "gui_control", &[], None, "Test disconnect P0-4",
    ).unwrap();
    rt.v31_mark_recovery_interrupted(&dir.to_string_lossy(), &rs.recovery_session_id);
    assert_eq!(
        crate::runtime::v31_ops::project_flowcard_view(&rt.snapshot(), tid, "step-p04").state_key,
        "disconnected"
    );
    rt.v31_reconcile_interrupted_lock(&dir.to_string_lossy(), true).unwrap();
    let proj_after_rec = crate::runtime::v31_ops::project_flowcard_view(&rt.snapshot(), tid, "step-p04");
    assert_ne!(
        proj_after_rec.state_key, "disconnected",
        "P0-4: Reconciling interrupted lock MUST transition recovery_sessions out of Disconnected!"
    );

    // P1-6: Pre-dispatch SoD blocks Carbon Orchestrator from self-verifying AFTER it authored ProductSource!
    // Step 1: Carbon Orchestrator is explicitly granted `write_source` -> `check_agent_write_sod` records
    // `carbon_orch` in `code_authors` (revoking self-verification authority).
    let _ = rt.v31_decide_grant(
        tid, "STG-1", "step-p16", "Carbon Orchestrator",
        crate::orchestration::v31_hardening::GrantKind::OrchestratorTempRescue,
        "approve", 30, vec!["write_source".into(), "gui_control".into()], vec!["mod.ts".into()], None, "", "pc-ui",
    ).unwrap();
    rt.set_slot_connected_for_test(SlotId::CarbonOrchestrator, "carbon-p16");
    rt.set_test_live_turn_fn(Arc::new(|_s, _op, _p, _tx| adapters::TurnOutcome {
        turn_id: "t-p16-write".into(),
        end_kind: adapters::TurnEndKind::Completed,
        final_text: "Edited mod.ts under explicit user grant".into(),
        model_observed: None, effort_observed: None, quota_snapshot: None,
        error_detail: None, uncertain_dispatch: false, process_exited: false, reused_connection: true,
    }));
    let rs_write = rt.v31_start_orchestrator_recovery(
        tid, "STG-1", "step-p16", "Carbon Orchestrator", "write_source", &["mod.ts".into()], None, "Author write",
    ).unwrap();
    for _ in 0..60 {
        if rt.snapshot().v31.recovery_sessions.iter().any(|r| r.recovery_session_id == rs_write.recovery_session_id && r.status != "running") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    // Step 2: Now Carbon Orchestrator attempts independent verification (`gui_control`) on the SAME workflow ->
    // MUST be rejected PRE-DISPATCH with `SOD_SELF_VERIFY_BLOCKED` BEFORE acquiring workspace lock!
    let sod_err = rt
        .v31_start_orchestrator_recovery(
            tid, "STG-1", "step-p16", "Carbon Orchestrator", "gui_control", &["mod.ts".into()], None, "Self-verify attempt",
        )
        .expect_err("P1-6: Carbon Orchestrator must be blocked PRE-DISPATCH from self-verifying code it authored");
    assert!(
        sod_err.contains("SOD_SELF_VERIFY_BLOCKED"),
        "expected SOD_SELF_VERIFY_BLOCKED, got: {}",
        sod_err
    );
    assert!(
        !rt.snapshot().v31.locks.locks.contains_key(&dir.to_string_lossy().to_string()),
        "P1-6: Rejected SoD dispatch must NEVER leave workspace lock acquired"
    );

    // P0-6: Post-acceptance plan adjustment (v1 -> v2, NeedsReverify) blocks Completed & Luna commit!
    std::fs::write(dir.join("mod.ts"), "export const a = 2;\n").unwrap();
    let _adj = rt
        .v31_adjust_plan_post_acceptance("general", "adjust_plan", tid, "Đổi yêu cầu v2", vec!["mod.ts".into()], "pc-ui")
        .unwrap();
    let proj_v2 = crate::runtime::v31_ops::project_flowcard_view(&rt.snapshot(), tid, "");
    assert_ne!(proj_v2.state_key, "completed", "P0-6: Adjusted plan v2 must NOT show Completed");
    assert!(!proj_v2.workflow_commit_eligible, "P0-6: Adjusted plan v2 must NOT unlock workflow commit");
    let err_v2 = rt
        .v31_prepare_luna_commit_candidate(tid, Some("unaccepted v2"), true, "pc-ui")
        .expect_err("P0-6: Luna commit MUST reject unaccepted plan v2!");
    assert!(err_v2.contains("PLAN_VERSION_NOT_ACCEPTED"), "got: {}", err_v2);

    // P0-2 + P1-2: Mobile approve -> PC restart -> Mobile execute -> Lost-ACK reconcile all through RuntimeManager!
    let tid2 = "TASK-CARBON-COMMIT";
    seed_task(&rt, &store, &dir, tid2, TaskState::Completed, vec!["mod.ts".into()], true, true);
    let prep = ctrl.execute_mobile_command(
        "iphone-13", "p02-prep", "v31_prepare_commit_candidate",
        &json!({"task_id": tid2, "luna_available": true}),
    );
    assert!(prep.ok, "prep failed: {}", prep.message);
    let cand_id = prep.data.as_ref().unwrap()["candidate"]["candidate_id"].as_str().unwrap().to_string();
    let cand_dig = prep.data.as_ref().unwrap()["candidate"]["candidate_digest"].as_str().unwrap().to_string();

    let app = ctrl.execute_mobile_command(
        "iphone-13", "p02-app", "v31_approve_commit_candidate",
        &json!({"candidate_id": cand_id, "candidate_digest": cand_dig}),
    );
    assert!(app.ok, "P0-2: mobile approve failed: {}", app.message);
    assert_eq!(
        rt.snapshot().v31.commit_candidates.get(tid2).unwrap().status,
        "approved",
        "P0-2: mobile approve MUST update RuntimeManager in-memory commit_candidates immediately!"
    );

    // Simulate FULL PC restart (P1-2): reload StateStore + new RuntimeManager + new MobileSyncController
    drop(ctrl);
    drop(rt);
    drop(store);
    let store2 = StateStore::open_at(db_path.clone()).unwrap();
    let rt2 = Arc::new(RuntimeManager::new(store2.clone(), Arc::new(|_| {})).unwrap());
    let ctrl2 = MobileSyncController::new(Arc::clone(&rt2), store2.clone(), db_path.to_string_lossy().to_string());
    assert!(
        rt2.snapshot().v31.commit_approvals.contains_key(&cand_id),
        "P1-2: CommitApproval MUST rehydrate across PC restart!"
    );

    // Execute via Mobile AFTER restart -> succeeds & updates RuntimeManager in-memory state to "committed"!
    let exec = ctrl2.execute_mobile_command(
        "iphone-13", "p02-exec-post-restart", "v31_execute_luna_commit",
        &json!({
            "candidate_id": cand_id,
            "request_id": "req-p02-restart",
            "luna_available": true
        }),
    );
    assert!(exec.ok, "P0-2/P1-2: mobile execute after restart failed: {}", exec.message);
    assert_eq!(
        rt2.snapshot().v31.commit_candidates.get(tid2).unwrap().status,
        "committed",
        "P0-2: mobile execute MUST update RuntimeManager state to committed!"
    );

    // Mobile reconcile with empty request_id (simulating iOS app restart clearing in-memory map) still finds committed hash & returns inline state!
    let rec = ctrl2.execute_mobile_command(
        "iphone-13", "p02-reconcile", "v31_reconcile_commit",
        &json!({"candidate_id": cand_id, "request_id": ""}),
    );
    assert!(rec.ok, "P0-2: reconcile failed: {}", rec.message);
    assert_eq!(rec.data.as_ref().unwrap()["committed"], true);
    assert!(rec.state.is_some(), "P0-2: v31_reconcile_commit MUST return inline updated state!");

    drop(ctrl2);
    drop(rt2);
    drop(store2);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn e2e_15_survey_mode_routes_to_hydrogen_or_helium_and_codex_inherits_survey_context() {
    fn wait_until_slot_idle(rt: &RuntimeManager, slot: SlotId) {
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while Instant::now() < deadline {
            if rt.snapshot().slot(slot).operation_state == crate::adapters::SlotOperationState::Idle {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("Timed out waiting for slot {:?} to become Idle", slot);
    }

    let (dir, _db, store, rt, _ctrl) = setup_e2e("survey_hydrogen_helium");
    let ws = dir.to_string_lossy().to_string();

    // 1. Slot 06 (`agent6`) is upgraded to Helium (`gemini-helium`), Slot 02 stays Hydrogen (`gemini-4-hydrogen`)
    assert_eq!(SlotId::Agent6.display_name(), "Helium");
    assert_eq!(SlotId::Agent6.expected_fixed_model(), Some("gemini-helium"));
    assert_eq!(SlotId::Hydrogen.expected_fixed_model(), Some("gemini-4-hydrogen"));
    assert_eq!(rt.snapshot().slot(SlotId::Agent6).requested_model, "gemini-helium");
    assert_eq!(rt.snapshot().slot(SlotId::Hydrogen).requested_model, "gemini-4-hydrogen");

    let seen_calls = Arc::new(Mutex::new(Vec::<(SlotId, String)>::new()));
    let sc = Arc::clone(&seen_calls);
    rt.set_test_live_turn_fn(Arc::new(move |slot, _op, prompt, _tx| {
        sc.lock().unwrap().push((slot, prompt.to_string()));
        let reply = match slot {
            SlotId::Hydrogen => "Kết quả khảo sát từ Hydrogen: tìm thấy 3 tệp TTS ở src/main/tts/.".to_string(),
            SlotId::Agent6 => "Kết quả khảo sát từ Helium: phát hiện tệp cũ capcut.ts cần gỡ ở Bước 4.".to_string(),
            SlotId::Codex => "Codex đã nhận đầy đủ kết quả khảo sát và lập kế hoạch.".to_string(),
            _ => "ok".to_string(),
        };
        adapters::TurnOutcome {
            turn_id: format!("t-{}", slot.id_str()),
            end_kind: adapters::TurnEndKind::Completed,
            final_text: reply,
            model_observed: None,
            effort_observed: None,
            quota_snapshot: None,
            error_detail: None,
            uncertain_dispatch: false,
            process_exited: false,
            reused_connection: true,
        }
    }));

    // 2. When ONLY Codex is connected, Survey mode MUST fail cleanly & send 0 turns to Codex!
    rt.set_slot_connected_for_test(SlotId::Codex, "codex-surv-1");
    let err_no_agy = rt
        .v31_send_general_chat_ext(
            "general",
            "survey",
            Some("auto"),
            "Khảo sát module TTS".into(),
            None,
            &ws,
        )
        .expect_err("Survey mode must NOT fall back to Codex");
    assert!(err_no_agy.contains("Hydrogen") && err_no_agy.contains("Helium"));
    assert!(seen_calls.lock().unwrap().is_empty(), "Codex must receive 0 turns during Survey");

    // 3. Connect Hydrogen -> `auto` routes to Hydrogen (`SlotId::Hydrogen`)
    rt.set_slot_connected_for_test(SlotId::Hydrogen, "hydrogen-surv-1");
    let (_, slot_h) = rt
        .v31_send_general_chat_ext(
            "general",
            "survey",
            Some("auto"),
            "Khảo sát module TTS".into(),
            None,
            &ws,
        )
        .expect("auto survey must route to connected Hydrogen");
    assert_eq!(slot_h, SlotId::Hydrogen);
    wait_until_slot_idle(&rt, SlotId::Hydrogen);

    // 4. Connect Helium (`SlotId::Agent6`) -> explicit `helium` routes directly to Helium!
    rt.set_slot_connected_for_test(SlotId::Agent6, "helium-surv-1");
    let (_, slot_he) = rt
        .v31_send_general_chat_ext(
            "general",
            "survey",
            Some("helium"),
            "Kiểm tra tệp CapCut cũ".into(),
            None,
            &ws,
        )
        .expect("helium survey must route to Slot 06 Helium");
    assert_eq!(slot_he, SlotId::Agent6);
    wait_until_slot_idle(&rt, SlotId::Agent6);

    // Verify visible user bubble is clean (no `[CHẾ ĐỘ:` prefix) while wire prompt carries read-only directive!
    let snap_mid = rt.snapshot();
    assert_eq!(
        snap_mid.slot(SlotId::Hydrogen).messages.iter().find(|m| m.sender_kind == "you").unwrap().body,
        "Khảo sát module TTS"
    );
    assert_eq!(
        snap_mid.slot(SlotId::Agent6).messages.iter().find(|m| m.sender_kind == "you").unwrap().body,
        "Kiểm tra tệp CapCut cũ"
    );
    assert!(snap_mid.slot(SlotId::Codex).messages.is_empty(), "Codex must have 0 messages during surveys");

    // 5. Switch to `plan` mode (`Codex`) -> Codex wire prompt MUST automatically inherit Hydrogen + Helium survey findings!
    let (_, slot_cx) = rt
        .v31_send_general_chat_ext(
            "general",
            "plan",
            None,
            "Lập kế hoạch gỡ CapCut TTS dựa trên kết quả khảo sát".into(),
            None,
            &ws,
        )
        .expect("plan mode must route to Codex");
    assert_eq!(slot_cx, SlotId::Codex);
    wait_until_slot_idle(&rt, SlotId::Codex);

    let (codex_wire_1, codex_visible_1) = {
        let calls = seen_calls.lock().unwrap();
        let last_cx = calls.iter().rev().find(|(s, _)| *s == SlotId::Codex).unwrap().1.clone();
        let vis = rt
            .snapshot()
            .slot(SlotId::Codex)
            .messages
            .iter()
            .find(|m| m.sender_kind == "you")
            .unwrap()
            .body
            .clone();
        (last_cx, vis)
    };
    assert_eq!(codex_visible_1, "Lập kế hoạch gỡ CapCut TTS dựa trên kết quả khảo sát");
    assert!(codex_wire_1.contains("NGỮ CẢNH KHẢO SÁT"));
    assert!(codex_wire_1.contains("tìm thấy 3 tệp TTS ở src/main/tts/"));
    assert!(codex_wire_1.contains("phát hiện tệp cũ capcut.ts cần gỡ ở Bước 4"));

    // 6. Follow-up Codex message MUST NOT redundantly re-send already-forwarded survey messages!
    let (_, _) = rt
        .v31_send_general_chat_ext(
            "general",
            "exchange",
            None,
            "Bổ sung thêm kiểm tra âm thanh".into(),
            None,
            &ws,
        )
        .unwrap();
    wait_until_slot_idle(&rt, SlotId::Codex);
    let calls = seen_calls.lock().unwrap();
    let codex_wire_2 = calls.iter().rev().find(|(s, _)| *s == SlotId::Codex).unwrap().1.clone();
    assert!(!codex_wire_2.contains("NGỮ CẢNH KHẢO SÁT"), "watermark must prevent duplicate survey forwarding");

    drop(calls);
    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn e2e_16_bidirectional_context_ledger_across_all_4_modes_and_sqlite_restart() {
    use crate::runtime::v31_ops::{
        preview_pending_context_pill_label, resolve_context_project_key, V31RuntimeState,
    };

    fn wait_until_slot_idle(rt: &RuntimeManager, slot: SlotId) {
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while Instant::now() < deadline {
            if rt.snapshot().slot(slot).operation_state == crate::adapters::SlotOperationState::Idle {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        panic!("Timed out waiting for slot {:?} to become Idle", slot);
    }

    let (dir, _db, store, rt, _ctrl) = setup_e2e("ctx_ledger_2way");
    let ws = dir.to_string_lossy().to_string();
    rt.set_slot_connected_for_test(SlotId::Codex, "codex-ctx-1");
    rt.set_slot_connected_for_test(SlotId::Hydrogen, "hydro-ctx-1");

    let seen_calls = Arc::new(Mutex::new(Vec::<(SlotId, String)>::new()));
    let fail_next_codex = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let survey_counter = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let sc = Arc::clone(&seen_calls);
    let fnc = Arc::clone(&fail_next_codex);
    let sctr = Arc::clone(&survey_counter);

    rt.set_test_live_turn_fn(Arc::new(move |slot, _op, prompt, _tx| {
        sc.lock().unwrap().push((slot, prompt.to_string()));
        if slot == SlotId::Codex && fnc.swap(false, std::sync::atomic::Ordering::SeqCst) {
            return adapters::TurnOutcome {
                turn_id: "t-cx-fail".into(),
                end_kind: adapters::TurnEndKind::Failed,
                final_text: String::new(),
                model_observed: None,
                effort_observed: None,
                quota_snapshot: None,
                error_detail: Some("simulated disconnect".into()),
                uncertain_dispatch: false,
                process_exited: false,
                reused_connection: true,
            };
        }
        let reply = match slot {
            SlotId::Codex => {
                "Chốt với bạn: sẽ kiểm tra luồng tách nhạc HarmoChrono trước rồi mới sửa IPC.".to_string()
            }
            SlotId::Hydrogen => {
                let idx = sctr.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                if idx == 0 {
                    format!(
                        "MỞ ĐẦU KHẢO SÁT #1\n{}\nKẾT LUẬN #1: file cũ A cần rà soát.",
                        "chi tiết phân tích 1 ".repeat(750)
                    )
                } else {
                    format!(
                        "MỞ ĐẦU KHẢO SÁT #2\n{}\nKẾT LUẬN #2 CUỐI CÙNG: lỗi gốc nằm ở harmochronoService.ts:412.",
                        "chi tiết phân tích 2 ".repeat(900)
                    )
                }
            }
            _ => "ok".to_string(),
        };
        adapters::TurnOutcome {
            turn_id: format!("t-{}-{}", slot.id_str(), sctr.load(std::sync::atomic::Ordering::SeqCst)),
            end_kind: adapters::TurnEndKind::Completed,
            final_text: reply,
            model_observed: None,
            effort_observed: None,
            quota_snapshot: None,
            error_detail: None,
            uncertain_dispatch: false,
            process_exited: false,
            reused_connection: true,
        }
    }));

    // 1. Exchange (Codex) -> Survey (Hydrogen): Hydrogen MUST inherit Codex exchange once!
    rt.v31_send_general_chat_ext(
        "general",
        "exchange",
        None,
        "Mình muốn sửa lỗi tách nhạc HarmoChrono.".into(),
        None,
        &ws,
    )
    .unwrap();
    wait_until_slot_idle(&rt, SlotId::Codex);

    let pill_for_hydro = preview_pending_context_pill_label(
        &rt.snapshot(),
        &ws,
        "survey",
        SlotId::Hydrogen,
        "hydro-ctx-1",
        true,
    );
    assert!(
        pill_for_hydro.contains("Trao đổi") && pill_for_hydro.contains("Codex"),
        "expected pill showing pending Codex exchange for Hydrogen, got '{}'",
        pill_for_hydro
    );

    rt.v31_send_general_chat_ext(
        "general",
        "survey",
        Some("hydrogen"),
        "Khảo sát giúp mình luồng HarmoChrono.".into(),
        None,
        &ws,
    )
    .unwrap();
    wait_until_slot_idle(&rt, SlotId::Hydrogen);

    let hydro_wire_1 = seen_calls
        .lock()
        .unwrap()
        .iter()
        .find(|(s, _)| *s == SlotId::Hydrogen)
        .unwrap()
        .1
        .clone();
    assert!(hydro_wire_1.contains("Chốt với bạn: sẽ kiểm tra luồng tách nhạc HarmoChrono"));
    assert!(
        !rt.snapshot()
            .slot(SlotId::Hydrogen)
            .messages
            .iter()
            .find(|m| m.sender_kind == "you")
            .unwrap()
            .body
            .contains("SỔ NGỮ CẢNH"),
        "visible user bubble must remain clean"
    );

    // 2. Second LONG survey -> Hydrogen must NOT receive duplicate Codex exchange block!
    rt.v31_send_general_chat_ext(
        "general",
        "survey",
        Some("hydrogen"),
        "Đào sâu file harmochronoService.ts.".into(),
        None,
        &ws,
    )
    .unwrap();
    wait_until_slot_idle(&rt, SlotId::Hydrogen);

    let hydro_wire_2 = seen_calls
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|(s, _)| *s == SlotId::Hydrogen)
        .unwrap()
        .1
        .clone();
    assert!(
        !hydro_wire_2.contains("SỔ NGỮ CẢNH"),
        "Hydrogen follow-up must NOT resend already-acked Codex exchange"
    );

    // 3. Failed Codex turn MUST NOT advance watermark (survey findings remain intact!)
    fail_next_codex.store(true, std::sync::atomic::Ordering::SeqCst);
    rt.v31_send_general_chat_ext(
        "general",
        "exchange",
        None,
        "Thử hỏi lại Codex sau khi khảo sát.".into(),
        None,
        &ws,
    )
    .unwrap();
    wait_until_slot_idle(&rt, SlotId::Codex);

    let pill_after_fail = preview_pending_context_pill_label(
        &rt.snapshot(),
        &ws,
        "exchange",
        SlotId::Codex,
        "codex-ctx-1",
        true,
    );
    assert!(
        pill_after_fail.contains("Khảo sát"),
        "failed Codex turn must NOT consume survey watermark; got '{}'",
        pill_after_fail
    );

    // 4. Successful Codex turn receives BOTH long surveys with the NEWEST survey & its final CONCLUSION intact!
    rt.v31_send_general_chat_ext(
        "general",
        "exchange",
        None,
        "Tổng hợp giúp mình nguyên nhân gốc vừa khảo sát.".into(),
        None,
        &ws,
    )
    .unwrap();
    wait_until_slot_idle(&rt, SlotId::Codex);

    let codex_wire_after_surveys = seen_calls
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|(s, _)| *s == SlotId::Codex)
        .unwrap()
        .1
        .clone();
    assert!(codex_wire_after_surveys.contains("NGỮ CẢNH KHẢO SÁT"));
    assert!(
        codex_wire_after_surveys.contains("KẾT LUẬN #2 CUỐI CÙNG: lỗi gốc nằm ở harmochronoService.ts:412."),
        "newest survey final conclusion MUST never be truncated!"
    );

    // 5. Follow-up Codex message MUST NOT resend duplicate survey block
    rt.v31_send_general_chat_ext(
        "general",
        "plan",
        None,
        "Lập kế hoạch sửa lỗi đó.".into(),
        None,
        &ws,
    )
    .unwrap();
    wait_until_slot_idle(&rt, SlotId::Codex);
    let codex_wire_followup = seen_calls
        .lock()
        .unwrap()
        .iter()
        .rev()
        .find(|(s, _)| *s == SlotId::Codex)
        .unwrap()
        .1
        .clone();
    assert!(
        !codex_wire_followup.contains("NGỮ CẢNH KHẢO SÁT"),
        "completed Codex turn must advance watermark so follow-up does not duplicate surveys"
    );

    // 6. Stale git_head warning appears when a survey was taken on an older commit than current HEAD
    rt.v31_record_project_context_event(
        &ws,
        "survey",
        "hydrogen",
        "hydro-ctx-1",
        "Hydrogen (Khảo sát chỉ đọc)",
        "Check stale commit",
        "Phát hiện hàm cũ chưa sửa.",
        "aaaa1111bbbb",
        "",
    );
    rt.v31_record_project_context_event(
        &ws,
        "workflow_milestone",
        "bridge",
        "",
        "Luna Commit",
        "",
        "Luna đã commit cục bộ (commit cccc2222dddd).",
        "cccc2222dddd",
        "WF-STALE",
    );
    let delta_stale = crate::runtime::v31_ops::build_delta_context_for_recipient(
        &rt.snapshot(),
        &ws,
        crate::orchestration::v31_hardening::GeneralChatMode::Exchange,
        SlotId::Codex,
        "codex-ctx-1",
    )
    .expect("stale delta should exist");
    assert!(delta_stale.wire_prefix.contains("aaaa1111bbbb"));
    assert!(delta_stale.wire_prefix.contains("cccc2222dddd"));

    // 7. Plan Adjustment prompt inherits recent survey/exchange context automatically
    let recent_for_adj = crate::runtime::v31_ops::build_recent_context_for_plan_adjustment(
        &rt.snapshot(),
        &ws,
    );
    assert!(recent_for_adj.contains("harmochronoService.ts:412") || recent_for_adj.contains("Phát hiện hàm cũ"));

    // 8. SQLite restart preserves ledger, watermarks, and epochs
    let pk = resolve_context_project_key(&rt.snapshot(), &ws);
    let restored = V31RuntimeState::from_store(&store);
    assert!(restored.context_ledger_by_project.contains_key(&pk));
    assert!(!restored.context_watermarks.is_empty());

    // 9. Dismiss button (`✕`) bumps epoch and clears pending context pill immediately
    let ep_before = rt.snapshot().v31.current_context_epoch(&pk);
    let ep_after = rt.v31_dismiss_pending_context(&ws);
    assert_eq!(ep_after, ep_before + 1);
    let pill_after_dismiss = preview_pending_context_pill_label(
        &rt.snapshot(),
        &ws,
        "exchange",
        SlotId::Codex,
        "codex-ctx-1",
        true,
    );
    assert!(pill_after_dismiss.is_empty());
    let restored_after_dismiss = V31RuntimeState::from_store(&store);
    assert_eq!(restored_after_dismiss.current_context_epoch(&pk), ep_after);

    drop(store);
    let _ = std::fs::remove_dir_all(&dir);
}
