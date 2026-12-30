//! Bridge V2 V4.0 — Host Runtime Department Router & Durable State.
//!
//! Wires `orchestration::v4_department` into `RuntimeManager` and SQLite Schema v11:
//! - Host capability catalog (`codex` model/list, `agy` models, image modalities, desktop GUI)
//! - Goal-based delegation creation & revocation
//! - Immutable requirement versioning + ContextPackage/Delta/ACK/Conflict tracking
//! - Durable idempotent agent-to-agent outbox/inbox (`v4_agent_messages`)
//! - Auto-routing `ResearchRequest` -> Helium, `PermissionRequest` -> Sol,
//!   `ResearchResult` -> requester + Sol, `Neon <-> Hydragon` safe handoff
//! - Structured external handoff import (§9)

use super::{RuntimeInner, RuntimeManager, SlotId};
use crate::governance::paths_within_workspace;
use crate::orchestration::v4_department::{
    build_context_delta_or_full, evaluate_internal_permission_policy,
    normalize_canonical_key, parse_agent_protocol_directives, validate_context_ack,
    AgentMessageEnvelope, AgentMessageKind, ContextAckRecord, ContextConflictRecord,
    ContextDeliveryPayload, ContextPackage, DelegatedActionClass, DelegationStatus,
    DepartmentRole, ExternalHandoffImport, HostCapabilityCatalog, InternalPermissionDecision,
    InternalPermissionRequest, MessageDeliveryState, PermissionDecisionKind, RepoContextState,
    RequirementVersionRecord, StructuredCheckpoint,
    StructuredVerificationReport, TaskDelegationRecord, CARBON_MODEL_ID, HELIUM_MODEL_ID,
    HYDRAGON_MODEL_ID, LUNA_COMMIT_MODEL_ID, NEON_MODEL_ID, SOL_MODEL_ID,
};
use crate::storage::StateStore;
use chrono::Utc;
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Debug, Clone, Default)]
pub struct V4DepartmentState {
    pub capabilities: HostCapabilityCatalog,
    pub delegations: Vec<TaskDelegationRecord>,
    pub requirements: Vec<RequirementVersionRecord>,
    pub context_packages: Vec<ContextPackage>,
    pub context_acks: HashMap<String, ContextAckRecord>,
    #[allow(dead_code)]
    pub context_conflicts: Vec<ContextConflictRecord>,
    pub agent_messages: Vec<AgentMessageEnvelope>,
    pub checkpoints: HashMap<String, StructuredCheckpoint>,
    pub verification_reports: Vec<StructuredVerificationReport>,
    pub attachment_manifests: Vec<crate::runtime::chat_images::ChatImageAttachment>,
    pub task_attachments: HashMap<String, Vec<String>>,
}

impl V4DepartmentState {
    pub fn from_store(store: &StateStore) -> Self {
        let delegations = store.load_v4_delegations().unwrap_or_default();
        let requirements = store.load_v4_requirements().unwrap_or_default();
        let context_packages = store.load_v4_context_packages(200).unwrap_or_default();
        let ack_vec = store.load_v4_context_acks().unwrap_or_default();
        let mut context_acks = HashMap::new();
        for a in ack_vec {
            let k = format!("{}|{}|{}", a.workflow_id, a.actor.as_str(), a.session_id);
            context_acks.insert(k, a);
        }
        let context_conflicts = store.load_v4_context_conflicts().unwrap_or_default();
        let agent_messages = store.load_v4_agent_messages(300).unwrap_or_default();
        let cp_vec = store.load_v4_checkpoints(120).unwrap_or_default();
        let mut checkpoints = HashMap::new();
        for cp in cp_vec {
            checkpoints.entry(cp.workflow_id.clone()).or_insert(cp);
        }
        let verification_reports = store.load_v4_verification_reports(120).unwrap_or_default();
        let mut attachment_manifests = Vec::new();
        let mut task_attachments: HashMap<String, Vec<String>> = HashMap::new();
        for raw in store.load_v4_attachment_manifest_jsons(200).unwrap_or_default() {
            if let Ok(att) = serde_json::from_str::<crate::runtime::chat_images::ChatImageAttachment>(&raw) {
                attachment_manifests.push(att);
            }
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let (Some(tid), Some(aid)) = (
                    v.get("task_id").and_then(|x| x.as_str()).filter(|s| !s.is_empty()),
                    v.get("image_id")
                        .or_else(|| v.get("attachment_id"))
                        .and_then(|x| x.as_str())
                        .filter(|s| !s.is_empty()),
                ) {
                    let list = task_attachments.entry(tid.to_string()).or_default();
                    if !list.iter().any(|x| x == aid) {
                        list.push(aid.to_string());
                    }
                }
            }
        }

        let mut capabilities = HostCapabilityCatalog::default();
        capabilities.desktop_gui_interactive =
            crate::orchestration::v4_department::detect_desktop_gui_interactive();
        capabilities.git_available = which_bin("git");
        capabilities.node_available = which_bin("node");
        capabilities.cloudflared_available = which_bin("cloudflared");

        Self {
            capabilities,
            delegations,
            requirements,
            context_packages,
            context_acks,
            context_conflicts,
            agent_messages,
            checkpoints,
            verification_reports,
            attachment_manifests,
            task_attachments,
        }
    }

    pub fn active_delegation_for_task(
        &self,
        task_id: &str,
        now_ms: i64,
    ) -> Option<&TaskDelegationRecord> {
        self.delegations
            .iter()
            .find(|d| d.task_id == task_id && d.is_active_at(now_ms))
    }

    pub fn latest_requirement_version(&self, workflow_id: &str) -> u64 {
        self.requirements
            .iter()
            .filter(|r| r.workflow_id == workflow_id)
            .map(|r| r.version)
            .max()
            .unwrap_or(0)
    }

    pub fn next_context_revision(&self, workflow_id: &str) -> u64 {
        self.context_packages
            .iter()
            .filter(|p| p.workflow_id == workflow_id)
            .map(|p| p.context_revision)
            .max()
            .unwrap_or(0)
            + 1
    }

    pub fn latest_context_for_actor(
        &self,
        workflow_id: &str,
        actor: DepartmentRole,
    ) -> Option<&ContextPackage> {
        self.context_packages
            .iter()
            .filter(|p| p.workflow_id == workflow_id && p.actor == actor)
            .max_by_key(|p| p.context_revision)
    }

    pub fn update_capabilities_from_probes(
        &mut self,
        codex_available: bool,
        codex_version: &str,
        codex_models: &[String],
        agy_available: bool,
        agy_version: &str,
        agy_models: &[String],
    ) {
        let now = Utc::now().to_rfc3339();
        let has_model = |list: &[String], needle: &str| {
            let nl = needle.to_ascii_lowercase();
            list.iter().any(|m| {
                let ml = m.to_ascii_lowercase();
                ml == nl || ml.starts_with(&format!("{}-", nl))
            })
        };
        self.capabilities.probed_at = now;
        self.capabilities.codex_available = codex_available;
        self.capabilities.codex_version = codex_version.to_string();
        self.capabilities.codex_model_ids = codex_models.to_vec();
        self.capabilities.codex_sol_available = has_model(codex_models, SOL_MODEL_ID);
        self.capabilities.codex_luna_available = has_model(codex_models, LUNA_COMMIT_MODEL_ID);
        self.capabilities.codex_image_input = codex_available;
        self.capabilities.codex_steering_supported = false;

        self.capabilities.agy_available = agy_available;
        self.capabilities.agy_version = agy_version.to_string();
        self.capabilities.agy_model_ids = agy_models.to_vec();
        self.capabilities.agy_helium_available = has_model(agy_models, HELIUM_MODEL_ID);
        self.capabilities.agy_neon_available = has_model(agy_models, NEON_MODEL_ID);
        self.capabilities.agy_hydragon_available = has_model(agy_models, HYDRAGON_MODEL_ID);
        self.capabilities.agy_carbon_available = has_model(agy_models, CARBON_MODEL_ID);
        self.capabilities.agy_image_input = agy_available;
        self.capabilities.desktop_gui_interactive =
            crate::orchestration::v4_department::detect_desktop_gui_interactive();
        self.capabilities.git_available = which_bin("git");
        self.capabilities.node_available = which_bin("node");
        self.capabilities.cloudflared_available = which_bin("cloudflared");

        let mut notes = Vec::new();
        if codex_available && !self.capabilities.codex_sol_available {
            notes.push(format!(
                "Chưa thấy model '{}' trên Codex CLI (không tự đổi model thay thế).",
                SOL_MODEL_ID
            ));
        }
        if codex_available && !self.capabilities.codex_luna_available {
            notes.push(format!(
                "Chưa thấy model '{}' trên Codex CLI — chức năng commit sẽ chờ lưu phiên bản.",
                LUNA_COMMIT_MODEL_ID
            ));
        }
        if !self.capabilities.desktop_gui_interactive {
            notes.push(
                "Phiên hiện tại không có Desktop GUI tương tác — kiểm chứng giao diện thật sẽ báo BLOCKED."
                    .to_string(),
            );
        }
        self.capabilities.notes = notes;
    }

    #[allow(dead_code)]
    pub fn messages_for_task(&self, task_id: &str, limit: usize) -> Vec<AgentMessageEnvelope> {
        self.agent_messages
            .iter()
            .filter(|m| task_id.is_empty() || m.task_id == task_id)
            .take(limit)
            .cloned()
            .collect()
    }
}

pub fn slot_to_department_role(slot: SlotId) -> DepartmentRole {
    match slot {
        SlotId::Codex => DepartmentRole::Sol,
        SlotId::Hydrogen => DepartmentRole::Hydragon,
        SlotId::Neon | SlotId::NeonOrchestrator | SlotId::Flexible => DepartmentRole::Neon,
        SlotId::Carbon | SlotId::CarbonOrchestrator => DepartmentRole::Carbon,
        SlotId::Agent6 => DepartmentRole::Helium,
    }
}

pub fn department_role_to_slot(role: DepartmentRole) -> SlotId {
    match role {
        DepartmentRole::Sol | DepartmentRole::User | DepartmentRole::LunaLow => SlotId::Codex,
        DepartmentRole::Helium => SlotId::Agent6,
        DepartmentRole::Neon => SlotId::Neon,
        DepartmentRole::Hydragon => SlotId::Hydrogen,
        DepartmentRole::Carbon => SlotId::Carbon,
    }
}

fn which_bin(name: &str) -> bool {
    if let Ok(path_var) = std::env::var("PATH") {
        let sep = if cfg!(windows) { ';' } else { ':' };
        for dir in path_var.split(sep) {
            if dir.trim().is_empty() {
                continue;
            }
            let base = std::path::Path::new(dir);
            if base.join(name).is_file() {
                return true;
            }
            #[cfg(windows)]
            {
                for ext in [".exe", ".cmd", ".ps1", ".bat"] {
                    if base.join(format!("{}{}", name, ext)).is_file() {
                        return true;
                    }
                }
            }
        }
    }
    false
}

/// Classifies a live shell command deterministically for V4.0 delegation broker (§4.1 & §4.2).
/// Never allows git push/pull/reset/clean, destructive deletes, secret reads, or network deploys automatically.
pub(crate) fn classify_command_for_v4_delegation(cmd: &str) -> DelegatedActionClass {
    let low = cmd.trim().to_ascii_lowercase();
    if low.is_empty() {
        return DelegatedActionClass::ExternalNetworkOrDeploy;
    }
    // P1-1: Fail closed on shell chaining, redirection, command substitution, multiline, inline eval,
    // destructive Windows/POSIX aliases, secrets, remote git/deploy, or network commands.
    if low.contains("&&")
        || low.contains("||")
        || low.contains(';')
        || low.contains('|')
        || low.contains('`')
        || low.contains("$(")
        || low.contains('>')
        || low.contains('\n')
        || low.contains('\r')
        || low.contains("node -e")
        || low.contains("node --eval")
        || low.contains("python -c")
        || low.contains("python3 -c")
        || low.contains("git push")
        || low.contains("git pull")
        || low.contains("git reset")
        || low.contains("git clean")
        || low.contains("rm -r")
        || low.contains("rd /s")
        || low.contains("rmdir /s")
        || low.contains("del /s")
        || low.contains("del /f")
        || low.contains("remove-item")
        || low.contains("-recurse")
        || low.contains("format ")
        || low.contains(".env")
        || low.contains(".pem")
        || low.contains(".key")
        || low.contains("secret")
        || low.contains(".ssh")
        || low.contains("id_rsa")
        || low.contains("credentials")
        || low.contains("vercel deploy")
        || low.contains("wrangler deploy")
        || low.contains("supabase db push")
        || low.contains("curl ")
        || low.contains("invoke-webrequest")
        || low.contains("wget ")
    {
        return DelegatedActionClass::DestructiveOrSecrets;
    }
    // Package / dependency changes inside project
    if low.starts_with("npm install")
        || low.starts_with("npm i ")
        || low.starts_with("pnpm add")
        || low.starts_with("cargo add")
        || low.starts_with("pip install")
    {
        return DelegatedActionClass::ManageProjectDependencies;
    }
    // Safe build/test/typecheck/lint/read-only git commands
    if low.starts_with("cargo test")
        || low.starts_with("cargo check")
        || low.starts_with("cargo build")
        || low.starts_with("npm test")
        || low.starts_with("npm run build")
        || low.starts_with("npm run test")
        || low.starts_with("npm run lint")
        || low.starts_with("npx tsc")
        || low.starts_with("npx vitest")
        || low.starts_with("git status")
        || low.starts_with("git diff")
        || low.starts_with("git rev-parse")
        || low.starts_with("git log")
        || low.starts_with("rustc ")
        || low.starts_with("node ")
        || low.starts_with("python ")
    {
        return DelegatedActionClass::RunBuildAndTests;
    }
    DelegatedActionClass::ExternalNetworkOrDeploy
}

/// Captures live `(head_sha, dirty_files)` for a workspace without panicking on non-git dirs.
pub(crate) fn probe_live_git_repo_state(workspace_path: &str) -> (String, Vec<String>) {
    let ws = workspace_path.trim();
    if ws.is_empty() || !std::path::Path::new(ws).is_dir() {
        return (String::new(), Vec::new());
    }
    let run_git = |args: &[&str]| -> Option<String> {
        let mut cmd = std::process::Command::new("git");
        cmd.arg("-C").arg(ws).args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
        }
        let out = cmd.output().ok()?;
        if !out.status.success() {
            return None;
        }
        Some(String::from_utf8_lossy(&out.stdout).to_string())
    };
    let head = run_git(&["rev-parse", "HEAD"])
        .unwrap_or_default()
        .trim()
        .to_string();
    let dirty_raw = run_git(&["status", "--porcelain"]).unwrap_or_default();
    let dirty_files: Vec<String> = dirty_raw
        .lines()
        .filter_map(|l| {
            let trimmed = l.get(3..)?.trim();
            if trimmed.is_empty() {
                None
            } else {
                Some(trimmed.to_string())
            }
        })
        .take(80)
        .collect();
    (head, dirty_files)
}

/// Atomically applies Sol's delegated grant across all 4 authoritative stores (§4.2):
/// 1) `task.target_paths` (persisted via `upsert_orchestrated_task`)
/// 2) `g.task_dynamic_grants` (in-turn 0-token reuse)
/// 3) `g.governance.approvals` (`ApprovalActor::SolDelegatedPolicy`, persisted via `upsert_governance_approval`)
/// 4) `v4_agent_messages` (already audited by caller)
pub(crate) fn apply_sol_delegated_grant_locked(
    g: &mut RuntimeInner,
    store: &StateStore,
    task_id: &str,
    actor_slot: SlotId,
    granted_paths: &[String],
    delegation_id: &str,
    delegation_rev: u64,
    now_iso: &str,
) {
    let Some(task_snap) = g.orchestration.task(task_id).cloned() else {
        return;
    };
    if !paths_within_workspace(&task_snap.workspace_path, granted_paths) {
        return;
    }
    let mut newly_added = Vec::new();
    if let Some(task) = g.orchestration.tasks.iter_mut().find(|t| t.task_id == task_id) {
        for p in granted_paths {
            let rel_clean = p.trim().replace('\\', "/");
            if rel_clean.is_empty() {
                continue;
            }
            if !task.target_paths.iter().any(|e| e.replace('\\', "/").eq_ignore_ascii_case(&rel_clean)) {
                task.target_paths.push(rel_clean.clone());
                newly_added.push(rel_clean);
            }
        }
        if !newly_added.is_empty() {
            task.updated_at = now_iso.to_string();
            let t_clone = task.clone();
            let _ = store.upsert_orchestrated_task(&t_clone);
        }
    }
    let all_paths = g
        .orchestration
        .task(task_id)
        .map(|t| t.target_paths.clone())
        .unwrap_or_else(|| task_snap.target_paths.clone());

    // Update dynamic turn grants for immediate in-turn reuse without re-escalation.
    let dyn_arc = g
        .task_dynamic_grants
        .entry(task_id.to_string())
        .or_default()
        .clone();
    if let Ok(mut dg) = dyn_arc.lock() {
        for p in &newly_added {
            if !dg.extra_approved_write_paths.iter().any(|x| x.eq_ignore_ascii_case(p)) {
                dg.extra_approved_write_paths.push(p.clone());
            }
        }
    }

    // Update authoritative `governance_approvals` using structured `ApprovalActor::SolDelegatedPolicy`.
    let exec_slot = if !matches!(actor_slot, SlotId::Agent6 | SlotId::Carbon | SlotId::CarbonOrchestrator) {
        actor_slot
    } else {
        task_snap.executor_slot
    };
    let sess_gen = g.snapshot.slot(exec_slot).session_generation;
    let changed_aps = g.governance.sync_sol_delegated_scope_and_write_grant(
        &task_snap.project_id,
        &task_snap.workspace_path,
        task_id,
        exec_slot,
        sess_gen,
        &all_paths,
        &newly_added,
        delegation_id,
        delegation_rev,
    );
    for ap in &changed_aps {
        let _ = store.upsert_governance_approval(ap);
    }
    g.sync_governance_snapshot();
    g.sync_orchestration_snapshot();
}

/// Persists a durable `StructuredCheckpoint` into SQLite `v4_checkpoints` and RAM (§7.4).
pub(crate) fn save_checkpoint_locked(
    g: &mut RuntimeInner,
    store: &StateStore,
    cp: StructuredCheckpoint,
) {
    let _ = store.upsert_v4_checkpoint(&cp);
    g.v4.checkpoints.insert(cp.workflow_id.clone(), cp);
}

/// Persists a durable `StructuredVerificationReport` into SQLite and RAM (§10.1).
pub(crate) fn record_verification_report_locked(
    g: &mut RuntimeInner,
    store: &StateStore,
    rep: StructuredVerificationReport,
) {
    let _ = store.upsert_v4_verification_report(&rep);
    g.v4.verification_reports.insert(0, rep);
    if g.v4.verification_reports.len() > 120 {
        g.v4.verification_reports.truncate(120);
    }
}

/// Appends an immutable `RequirementVersionRecord`, supersedes the prior version,
/// invalidates stale ACKs for impacted actors, and bumps `context_revision` (§7.3, C03).
#[allow(dead_code)]
pub(crate) fn record_requirement_change_locked(
    g: &mut RuntimeInner,
    store: &StateStore,
    project_id: &str,
    workflow_id: &str,
    verbatim_user_text: &str,
    summary: &str,
    acceptance_criteria: Vec<String>,
) -> RequirementVersionRecord {
    let now = Utc::now().to_rfc3339();
    let prev_ver = g.v4.latest_requirement_version(workflow_id);
    let next_ver = prev_ver + 1;
    if prev_ver > 0 {
        for r in &mut g.v4.requirements {
            if r.workflow_id == workflow_id && r.version == prev_ver {
                r.superseded_by_version = Some(next_ver);
                let clone = r.clone();
                let _ = store.upsert_v4_requirement(&clone);
            }
        }
    }
    let req_rec = RequirementVersionRecord {
        req_id: format!("REQ-{}-V{}", workflow_id, next_ver),
        project_id: project_id.to_string(),
        workflow_id: workflow_id.to_string(),
        version: next_ver,
        verbatim_user_text: verbatim_user_text.to_string(),
        summary: summary.to_string(),
        must_follow_ids: vec![format!("REQ-{}-V{}", workflow_id, next_ver)],
        acceptance_criteria,
        superseded_by_version: None,
        source_message_id: String::new(),
        created_at: now,
    };
    let _ = store.upsert_v4_requirement(&req_rec);
    g.v4.requirements.push(req_rec.clone());

    let active_assignments: Vec<(DepartmentRole, Vec<String>)> = g
        .orchestration
        .tasks
        .iter()
        .filter(|t| t.task_id == workflow_id)
        .flat_map(|t| {
            vec![
                (slot_to_department_role(t.executor_slot), t.target_paths.clone()),
                (slot_to_department_role(t.verifier_slot), t.target_paths.clone()),
            ]
        })
        .collect();
    let impacted =
        crate::orchestration::v4_department::detect_impacted_actors(&[], true, &active_assignments);
    for actor in impacted {
        let prefix = format!("{}|{}|", workflow_id, actor.as_str());
        g.v4.context_acks.retain(|k, _| !k.starts_with(&prefix));
    }
    g.sync_v4_snapshot();
    req_rec
}

/// Records a task-bound image attachment ID in RAM & persists manifest binding.
pub(crate) fn bind_task_attachments_locked(
    g: &mut RuntimeInner,
    store: &StateStore,
    task_id: &str,
    images: &[crate::runtime::chat_images::ChatImageAttachment],
) {
    if images.is_empty() || task_id.trim().is_empty() {
        return;
    }
    let now = Utc::now().to_rfc3339();
    let ids = g.v4.task_attachments.entry(task_id.to_string()).or_default();
    for img in images {
        if !ids.iter().any(|x| x == &img.image_id) {
            ids.push(img.image_id.clone());
        }
        if !g.v4.attachment_manifests.iter().any(|m| m.image_id == img.image_id) {
            g.v4.attachment_manifests.insert(0, img.clone());
        }
        let mut val = serde_json::to_value(img).unwrap_or_default();
        if let Some(obj) = val.as_object_mut() {
            obj.insert("task_id".into(), serde_json::Value::String(task_id.to_string()));
        }
        let _ = store.upsert_v4_attachment_manifest_json(
            &img.image_id,
            task_id,
            &img.sha256,
            &val.to_string(),
            &now,
        );
    }
}

/// Resolves all `ChatImageAttachment` records bound to `task_id` (validating file presence on disk).
pub(crate) fn resolve_task_image_attachments_locked(
    g: &RuntimeInner,
    task_id: &str,
) -> Vec<crate::runtime::chat_images::ChatImageAttachment> {
    let mut out = Vec::new();
    let Some(ids) = g.v4.task_attachments.get(task_id) else {
        return out;
    };
    for id in ids {
        if let Some(att) = g.v4.attachment_manifests.iter().find(|m| &m.image_id == id) {
            if std::path::Path::new(&att.abs_path).is_file()
                || (!att.original_selected_path.is_empty()
                    && std::path::Path::new(&att.original_selected_path).is_file())
            {
                out.push(att.clone());
            }
        }
    }
    out
}

/// Builds a validated 7-layer V4.0 ContextPackage (or compact ContextDelta if ACKed on the same session)
/// and returns `(context_revision, prompt_block)` to prepend to dispatched operations (§7.2–§7.3).
pub(crate) fn build_and_deliver_context_block_locked(
    g: &mut RuntimeInner,
    store: &StateStore,
    task_id: &str,
    step_id: &str,
    attempt_id: &str,
    actor: DepartmentRole,
    session_id: &str,
    session_is_new_or_compacted: bool,
    repo_head: &str,
    dirty_files: &[String],
) -> (u64, String) {
    let Some(task) = g.orchestration.task(task_id).cloned() else {
        return (0, String::new());
    };
    let now = Utc::now().to_rfc3339();
    let now_ms = Utc::now().timestamp_millis();
    let prev_pkg = g.v4.latest_context_for_actor(task_id, actor).cloned();
    let ctx_rev = g.v4.next_context_revision(task_id);
    let latest_req = g
        .v4
        .requirements
        .iter()
        .filter(|r| r.workflow_id == task_id)
        .max_by_key(|r| r.version)
        .cloned();
    let req_ver = latest_req.as_ref().map(|r| r.version).unwrap_or(1);
    let must_follow = latest_req
        .as_ref()
        .map(|r| {
            let mut mf = r.must_follow_ids.clone();
            if !r.verbatim_user_text.trim().is_empty() {
                mf.push(r.verbatim_user_text.chars().take(400).collect());
            }
            mf
        })
        .unwrap_or_else(|| vec![task.objective.clone()]);
    let acceptance_criteria = latest_req
        .as_ref()
        .map(|r| r.acceptance_criteria.clone())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| vec!["Hoàn thành đúng mục tiêu và phạm vi được giao.".into()]);
    let grants = g
        .v4
        .active_delegation_for_task(task_id, now_ms)
        .map(|d| vec![d.delegation_id.clone()])
        .unwrap_or_default();

    // Collect Helium research facts strictly scoped to THIS task & project (LIVE-16 isolation!).
    let mut inputs = Vec::new();
    let mut verified_facts = Vec::new();
    for m in g
        .v4
        .agent_messages
        .iter()
        .filter(|m| m.task_id == task_id && m.project_id == task.project_id)
    {
        if m.kind == AgentMessageKind::ResearchResult {
            inputs.push(m.message_id.clone());
            let body_excerpt: String = m
                .body
                .trim()
                .chars()
                .take(600)
                .collect();
            let reply_tag = if m.reply_to.trim().is_empty() {
                String::new()
            } else {
                format!(" [reply_to={}]", m.reply_to.trim())
            };
            let fact = if !body_excerpt.is_empty() && body_excerpt != m.summary.trim() {
                format!("Helium{}: {} — {}", reply_tag, m.summary.trim(), body_excerpt)
            } else {
                format!("Helium{}: {}", reply_tag, m.summary.trim())
            };
            if !verified_facts.iter().any(|x| x == &fact) {
                verified_facts.push(fact);
            }
        }
    }
    let attachment_refs = g
        .v4
        .task_attachments
        .get(task_id)
        .cloned()
        .unwrap_or_default();
    // Blind-First Independent Verification (P2-1): NEVER leak Executor self-assessment prose
    // (`completed_summary`) into Carbon OR any `IndependentVerification` step prompt!
    let is_blind_verify = actor == DepartmentRole::Carbon
        || g.orchestration
            .operation(step_id)
            .is_some_and(|op| op.kind == crate::orchestration::OperationKind::IndependentVerification);
    let prev_progress = if is_blind_verify {
        String::new()
    } else {
        g.v4.checkpoints
            .get(task_id)
            .map(|cp| cp.completed_summary.clone())
            .unwrap_or_default()
    };
    let blockers = if task.blocker_reason.trim().is_empty() {
        vec![]
    } else {
        vec![task.blocker_reason.clone()]
    };

    let target_pkg = ContextPackage {
        context_id: format!("CTX-{}-R{}", task_id, ctx_rev),
        project_id: task.project_id.clone(),
        workflow_id: task_id.to_string(),
        step_id: step_id.to_string(),
        attempt_id: attempt_id.to_string(),
        actor,
        context_revision: ctx_rev,
        plan_revision: 1,
        requirements_revision: req_ver,
        objective: task.objective.clone(),
        must_follow,
        acceptance_criteria,
        repo_state: RepoContextState {
            workspace_id: normalize_canonical_key(&task.workspace_path),
            head: repo_head.to_string(),
            dirty_diff_ref: String::new(),
            dirty_files: dirty_files.to_vec(),
        },
        grants,
        inputs,
        verified_facts,
        open_questions: vec![],
        previous_progress: prev_progress,
        blockers,
        next_action: format!("Thực hiện bước {} cho tác vụ '{}'.", step_id, task.title),
        expected_outputs: match actor {
            DepartmentRole::Helium => vec!["research_report".into(), "source_refs".into()],
            DepartmentRole::Carbon => vec!["VERDICT: PASS|PASS_WITH_NOTES|FAIL|UNVERIFIED|BLOCKED".into(), "evidence".into()],
            _ => vec!["diff".into(), "tests".into(), "report".into()],
        },
        attachment_refs,
        created_at: now,
    };

    let ack_key = format!("{}|{}|{}", task_id, actor.as_str(), session_id);
    let acked_rev = g.v4.context_acks.get(&ack_key).map(|a| a.acked_context_revision);
    let delivery = build_context_delta_or_full(
        prev_pkg.as_ref(),
        &target_pkg,
        acked_rev,
        session_is_new_or_compacted,
    );
    let _ = store.save_v4_context_package(&target_pkg);
    g.v4.context_packages.insert(0, target_pkg.clone());
    if g.v4.context_packages.len() > 250 {
        g.v4.context_packages.truncate(250);
    }

    let mut block = match delivery {
        ContextDeliveryPayload::Full { package } => package.render_prompt_block(),
        ContextDeliveryPayload::Delta { delta } => {
            let mut d = format!(
                "[CẬP NHẬT NGỮ CẢNH V4.0 (DELTA) · base={} -> target={} · task={}]\n",
                delta.base_revision, delta.target_revision, task_id
            );
            if !delta.new_verified_facts.is_empty() {
                d.push_str(&format!("- Dữ kiện mới từ Helium/Host: {}\n", delta.new_verified_facts.join("; ")));
            }
            if !delta.added_or_changed_requirements.is_empty() {
                d.push_str(&format!("- Yêu cầu mới/đổi: {}\n", delta.added_or_changed_requirements.join("; ")));
            }
            if !delta.new_inputs_or_refs.is_empty() {
                d.push_str(&format!("- Đầu vào mới: {}\n", delta.new_inputs_or_refs.join(", ")));
            }
            if !delta.grant_changes.is_empty() {
                d.push_str(&format!("- Quyền hiện hành: {}\n", delta.grant_changes.join(", ")));
            }
            d.push_str(&format!("- Hành động kế tiếp: {}\n[KẾT THÚC DELTA V4.0]\n", delta.next_action));
            d
        }
    };

    // V4.0 §7 P2 / P1-01: Transition queued `ContextUpdate` envelopes addressed SPECIFICALLY to `actor`
    // and covered by this dispatched context revision to `Dispatched` (never cross-recipient, never `Acked`
    // until the runtime confirms turn completion for that recipient!).
    let now_disp = Utc::now().to_rfc3339();
    for m in &mut g.v4.agent_messages {
        if m.task_id == task_id
            && m.recipient == actor
            && m.kind == AgentMessageKind::ContextUpdate
            && m.context_revision <= ctx_rev
            && m.delivery_state == MessageDeliveryState::Queued
        {
            m.delivery_state = MessageDeliveryState::Dispatched;
            m.received_at = now_disp.clone();
            let mc = m.clone();
            let _ = store.update_v4_agent_message(&mc);
        }
    }

    // Concise V4.0 inter-agent protocol directive instructions (only 4 lines, saves tokens!).
    block.push_str(
        "\n[GIAO THỨC PHÒNG BAN V4.0 — TÙY CHỌN KHI THIẾU THÔNG TIN/QUYỀN]\n\
         - Thiếu thông tin repo/tài liệu ngoài: xuất 1 dòng `[BRIDGE_V4_DIRECTIVE] {\"kind\":\"research_request\",\"summary\":\"...\",\"question\":\"...\",\"paths\":[\"...\"]}` (Bridge tự gọi Helium và nối lại phiên của bạn).\n\
         - Cần sửa thêm tệp kỹ thuật trong workspace: xuất 1 dòng `[BRIDGE_V4_DIRECTIVE] {\"kind\":\"permission_request\",\"summary\":\"...\",\"body\":\"lý do\",\"paths\":[\"duong/dan co dau cach.rs\"]}` (Sol tự duyệt trong ủy quyền).\n\
         - Cần quyết định sản phẩm hoặc bị chặn ngoài ý muốn: dùng `\"kind\":\"product_decision_request\"` hoặc `\"kind\":\"blocker\"`.\n"
    );

    (ctx_rev, block)
}

/// Persists a confirmed `ContextAckRecord` and advances matching `Dispatched` `ContextUpdate`
/// envelopes addressed strictly to `actor` to `Acked` (or `Failed` on failed turn).
/// V4.0 P1-01: Never lets one actor's ACK alter another recipient's `ContextUpdate`, and
/// never lets an older `ctx_rev` ACK a newer revision (`m.context_revision <= ctx_rev`).
pub(crate) fn record_context_ack_and_advance_updates_locked(
    inner: &mut RuntimeInner,
    store: &StateStore,
    task_id: &str,
    actor: DepartmentRole,
    session_id: &str,
    ctx_rev: u64,
    req_rev: u64,
    succeeded: bool,
) {
    let now = Utc::now().to_rfc3339();
    if succeeded {
        let ack = ContextAckRecord {
            workflow_id: task_id.to_string(),
            actor,
            session_id: session_id.to_string(),
            acked_context_revision: ctx_rev,
            acked_requirements_revision: req_rev,
            acked_objective_summary: format!("Đã xác nhận hoàn tất lượt với CTX R{} / REQ v{}.", ctx_rev, req_rev),
            missing_inputs: vec![],
            valid: true,
            acked_at: now.clone(),
        };
        let key = format!("{}|{}|{}", task_id, actor.as_str(), session_id);
        let _ = store.upsert_v4_context_ack(&ack);
        inner.v4.context_acks.insert(key, ack);
        for m in &mut inner.v4.agent_messages {
            if m.task_id == task_id
                && m.recipient == actor
                && m.kind == AgentMessageKind::ContextUpdate
                && m.context_revision <= ctx_rev
                && m.delivery_state == MessageDeliveryState::Dispatched
            {
                m.delivery_state = MessageDeliveryState::Acked;
                m.handled_at = now.clone();
                let mc = m.clone();
                let _ = store.update_v4_agent_message(&mc);
            }
        }
    } else {
        for m in &mut inner.v4.agent_messages {
            if m.task_id == task_id
                && m.recipient == actor
                && m.kind == AgentMessageKind::ContextUpdate
                && m.context_revision <= ctx_rev
                && m.delivery_state == MessageDeliveryState::Dispatched
            {
                m.delivery_state = MessageDeliveryState::Failed;
                m.handled_at = now.clone();
                let mc = m.clone();
                let _ = store.update_v4_agent_message(&mc);
            }
        }
    }
    inner.sync_v4_snapshot();
}

/// Canonical P1-02 technical acceptance gate: prevents setting `technical_accepted = true` or
/// allowing normal commit when Carbon's latest verification failed, open blockers remain, or
/// required verification evidence is missing/stale.
pub(crate) fn can_grant_technical_acceptance_locked(
    g: &RuntimeInner,
    task_id: &str,
) -> Result<(), String> {
    // 1. Check latest structured Carbon verification report for this task (list is newest-first).
    if let Some(latest_vr) = g
        .v4
        .verification_reports
        .iter()
        .find(|r| r.task_id == task_id)
    {
        if matches!(
            latest_vr.overall_verdict,
            crate::orchestration::v4_department::StructuredVerdictKind::Fail
                | crate::orchestration::v4_department::StructuredVerdictKind::Blocked
        ) {
            return Err(format!(
                "Báo cáo kiểm chứng Carbon mới nhất ({}) có kết quả {:?} — không thể nghiệm thu kỹ thuật.",
                latest_vr.report_id, latest_vr.overall_verdict
            ));
        }
    }

    // 2. Check latest IndependentVerification operation state (if any exists on this task).
    let latest_ver_op = g
        .orchestration
        .operations
        .iter()
        .filter(|o| {
            o.task_id == task_id
                && o.kind == crate::orchestration::OperationKind::IndependentVerification
                && o.state != crate::orchestration::OperationState::Cancelled
        })
        .max_by_key(|o| o.sequence_order);
    if let Some(vop) = latest_ver_op {
        if vop.state != crate::orchestration::OperationState::Completed {
            return Err(format!(
                "Bước kiểm chứng độc lập mới nhất ({}) đang ở trạng thái {:?} (chưa hoàn tất ĐẠT).",
                vop.operation_id, vop.state
            ));
        }
    }

    // 3. Check unresolved Blocker agent messages on this task.
    let open_blockers: Vec<&AgentMessageEnvelope> = g
        .v4
        .agent_messages
        .iter()
        .filter(|m| {
            m.task_id == task_id
                && m.kind == AgentMessageKind::Blocker
                && matches!(
                    m.delivery_state,
                    MessageDeliveryState::Queued | MessageDeliveryState::Dispatched
                )
        })
        .collect();
    if !open_blockers.is_empty() {
        return Err(format!(
            "Còn {} blocker chưa được giải quyết ({}) — không thể nghiệm thu kỹ thuật.",
            open_blockers.len(),
            open_blockers[0].summary
        ));
    }

    // 4. Check open V3.1 defects recorded for this task.
    let open_defect_count = g
        .snapshot
        .v31
        .open_defects
        .iter()
        .filter(|d| d.workflow_id == task_id || d.step_id == task_id)
        .count();
    if open_defect_count > 0 {
        return Err(format!(
            "Còn {} lỗi mở chưa được khắc phục trên tác vụ '{}'.",
            open_defect_count, task_id
        ));
    }

    Ok(())
}

/// Marks previously queued/dispatched/received `Blocker` messages on `task_id` as `Handled`
/// ONLY when an independent verification genuinely passes (never silently on failure!).
pub(crate) fn resolve_open_blockers_on_verified_pass_locked(
    g: &mut RuntimeInner,
    store: &StateStore,
    task_id: &str,
) {
    let now = Utc::now().to_rfc3339();
    let mut changed = false;
    for m in &mut g.v4.agent_messages {
        if m.task_id == task_id
            && m.kind == AgentMessageKind::Blocker
            && matches!(
                m.delivery_state,
                MessageDeliveryState::Queued | MessageDeliveryState::Dispatched
            )
        {
            m.delivery_state = MessageDeliveryState::Handled;
            m.handled_at = now.clone();
            let mc = m.clone();
            let _ = store.update_v4_agent_message(&mc);
            changed = true;
        }
    }
    if changed {
        g.sync_v4_snapshot();
    }
}

/// Pure helper invoked while holding `inner` to record an idempotent agent message.
pub(crate) fn record_agent_message_locked(
    inner: &mut RuntimeInner,
    store: &StateStore,
    msg: AgentMessageEnvelope,
) -> bool {
    if inner
        .v4
        .agent_messages
        .iter()
        .any(|m| m.idempotency_key == msg.idempotency_key)
    {
        return false;
    }
    let inserted = store
        .insert_v4_agent_message_idempotent(&msg)
        .unwrap_or(true);
    if inserted {
        inner.v4.agent_messages.insert(0, msg);
        if inner.v4.agent_messages.len() > 300 {
            inner.v4.agent_messages.truncate(300);
        }
    }
    inserted
}

/// Pure helper invoked while holding `inner` to create a goal-based delegation when the user
/// approves an implementation plan. Never called from read-only `exchange`/`survey`/`quality_check`.
pub(crate) fn create_delegation_and_initial_context_locked(
    inner: &mut RuntimeInner,
    store: &StateStore,
    project_id: &str,
    workspace_path: &str,
    task_id: &str,
    verbatim_user_text: &str,
    goal_summary: &str,
    acceptance_criteria: Vec<String>,
    allow_gui_session: bool,
    authorized_extra_read_roots: Vec<String>,
) -> TaskDelegationRecord {
    let now = Utc::now().to_rfc3339();
    let del = TaskDelegationRecord::new_for_approved_goal(
        project_id,
        workspace_path,
        task_id,
        goal_summary,
        acceptance_criteria.clone(),
        allow_gui_session,
        authorized_extra_read_roots,
    );
    let _ = store.upsert_v4_delegation(&del);
    inner.v4.delegations.insert(0, del.clone());

    let next_ver = inner.v4.latest_requirement_version(task_id) + 1;
    let req_rec = RequirementVersionRecord {
        req_id: format!("REQ-{}-V{}", task_id, next_ver),
        project_id: project_id.to_string(),
        workflow_id: task_id.to_string(),
        version: next_ver,
        verbatim_user_text: verbatim_user_text.to_string(),
        summary: goal_summary.to_string(),
        must_follow_ids: vec![format!("REQ-{}-V{}", task_id, next_ver)],
        acceptance_criteria: acceptance_criteria.clone(),
        superseded_by_version: None,
        source_message_id: String::new(),
        created_at: now.clone(),
    };
    let _ = store.upsert_v4_requirement(&req_rec);
    inner.v4.requirements.push(req_rec);

    let ctx_rev = inner.v4.next_context_revision(task_id);
    let pkg = ContextPackage {
        context_id: format!("CTX-{}-R{}", task_id, ctx_rev),
        project_id: project_id.to_string(),
        workflow_id: task_id.to_string(),
        step_id: "init".to_string(),
        attempt_id: String::new(),
        actor: DepartmentRole::Sol,
        context_revision: ctx_rev,
        plan_revision: 1,
        requirements_revision: next_ver,
        objective: goal_summary.to_string(),
        must_follow: vec![format!("REQ-{}-V{}", task_id, next_ver)],
        acceptance_criteria,
        repo_state: RepoContextState {
            workspace_id: normalize_canonical_key(workspace_path),
            head: String::new(),
            dirty_diff_ref: String::new(),
            dirty_files: vec![],
        },
        grants: vec![del.delegation_id.clone()],
        inputs: vec![],
        verified_facts: vec![],
        open_questions: vec![],
        previous_progress: String::new(),
        blockers: vec![],
        next_action: "Sol điều phối thực thi theo kế hoạch đã duyệt.".to_string(),
        expected_outputs: vec!["diff".into(), "tests".into(), "report".into()],
        attachment_refs: inner
            .v4
            .task_attachments
            .get(task_id)
            .cloned()
            .unwrap_or_default(),
        created_at: now.clone(),
    };
    let _ = store.save_v4_context_package(&pkg);
    inner.v4.context_packages.insert(0, pkg);

    record_agent_message_locked(
        inner,
        store,
        AgentMessageEnvelope {
            message_id: format!("MSG-{}", &Uuid::new_v4().simple().to_string()[..12]),
            idempotency_key: format!("dlg_init:{}", del.delegation_id),
            schema_version: 4,
            project_id: project_id.to_string(),
            task_id: task_id.to_string(),
            stage_id: String::new(),
            step_id: "init".to_string(),
            attempt_id: String::new(),
            sender: DepartmentRole::User,
            recipient: DepartmentRole::Sol,
            sender_session_id: String::new(),
            thread_id: task_id.to_string(),
            reply_to: String::new(),
            correlation_id: del.delegation_id.clone(),
            kind: AgentMessageKind::Decision,
            summary: format!("Ủy quyền mục tiêu: {}", goal_summary.chars().take(120).collect::<String>()),
            body: verbatim_user_text.to_string(),
            refs: vec![del.delegation_id.clone()],
            context_revision: ctx_rev,
            plan_revision: 1,
            code_revision: String::new(),
            grant_id: del.delegation_id.clone(),
            sent_at: now,
            delivery_state: MessageDeliveryState::Handled,
            received_at: String::new(),
            handled_at: String::new(),
            priority: 2,
        },
    );

    del
}

pub(crate) fn evaluate_internal_permission_shared(
    inner: &crate::runtime::TrackedRuntimeMutex,
    store: &StateStore,
    on_update: &crate::runtime::SnapshotCallback,
    req: InternalPermissionRequest,
) -> InternalPermissionDecision {
    let now_ms = Utc::now().timestamp_millis();
    let now_iso = Utc::now().to_rfc3339();
    let (decision, snap_opt) = {
        let mut g = inner.lock().unwrap();
        let del = g.v4.active_delegation_for_task(&req.task_id, now_ms).cloned();
        let decision = evaluate_internal_permission_policy(&req, del.as_ref(), now_ms);
        let proj = g
            .orchestration
            .task(&req.task_id)
            .map(|t| t.project_id.clone())
            .unwrap_or_default();

        let req_msg = AgentMessageEnvelope {
            message_id: format!("MSG-{}", &Uuid::new_v4().simple().to_string()[..12]),
            idempotency_key: format!("perm_req:{}", req.request_id),
            schema_version: 4,
            project_id: proj.clone(),
            task_id: req.task_id.clone(),
            stage_id: String::new(),
            step_id: req.attempt_id.clone(),
            attempt_id: req.attempt_id.clone(),
            sender: req.actor,
            recipient: DepartmentRole::Sol,
            sender_session_id: req.session_id.clone(),
            thread_id: req.task_id.clone(),
            reply_to: String::new(),
            correlation_id: req.request_id.clone(),
            kind: AgentMessageKind::PermissionRequest,
            summary: format!(
                "{} yêu cầu quyền ({:?}): {}",
                req.actor.display_name(),
                req.action_class,
                req.requested_paths.join(", ")
            )
            .chars()
            .take(180)
            .collect(),
            body: req.reason.clone(),
            refs: req.requested_paths.clone(),
            context_revision: req.context_revision,
            plan_revision: 0,
            code_revision: String::new(),
            grant_id: req.current_grant_id.clone().unwrap_or_default(),
            sent_at: now_iso.clone(),
            delivery_state: MessageDeliveryState::Handled,
            received_at: now_iso.clone(),
            handled_at: now_iso.clone(),
            priority: 3,
        };
        record_agent_message_locked(&mut g, store, req_msg);

        let dec_msg = AgentMessageEnvelope {
            message_id: format!("MSG-{}", &Uuid::new_v4().simple().to_string()[..12]),
            idempotency_key: format!("perm_dec:{}", req.request_id),
            schema_version: 4,
            project_id: proj,
            task_id: req.task_id.clone(),
            stage_id: String::new(),
            step_id: req.attempt_id.clone(),
            attempt_id: req.attempt_id.clone(),
            sender: DepartmentRole::Sol,
            recipient: req.actor,
            sender_session_id: String::new(),
            thread_id: req.task_id.clone(),
            reply_to: req.request_id.clone(),
            correlation_id: req.request_id.clone(),
            kind: AgentMessageKind::PermissionDecision,
            summary: format!("{:?}: {}", decision.decision, decision.reason_vi)
                .chars()
                .take(180)
                .collect(),
            body: decision.reason_vi.clone(),
            refs: decision.granted_paths.clone(),
            context_revision: req.context_revision,
            plan_revision: 0,
            code_revision: String::new(),
            grant_id: del
                .as_ref()
                .map(|d| d.delegation_id.clone())
                .unwrap_or_default(),
            sent_at: now_iso.clone(),
            delivery_state: MessageDeliveryState::Handled,
            received_at: now_iso.clone(),
            handled_at: now_iso.clone(),
            priority: 3,
        };
        record_agent_message_locked(&mut g, store, dec_msg);

        if matches!(
            decision.decision,
            PermissionDecisionKind::Allow | PermissionDecisionKind::Partial
        ) && matches!(
            req.action_class,
            DelegatedActionClass::ExpandTechnicalScope | DelegatedActionClass::WriteProjectFiles
        ) && !decision.granted_paths.is_empty()
        {
            let exec_slot = department_role_to_slot(req.actor);
            let del_id = del
                .as_ref()
                .map(|d| d.delegation_id.as_str())
                .unwrap_or("");
            let del_rev = del.as_ref().map(|d| d.revision).unwrap_or(0);
            apply_sol_delegated_grant_locked(
                &mut g,
                store,
                &req.task_id,
                exec_slot,
                &decision.granted_paths,
                del_id,
                del_rev,
                &now_iso,
            );
        }
        g.sync_v4_snapshot();
        (decision, Some(g.snapshot.clone()))
    };
    if let Some(snap) = snap_opt {
        (on_update)(snap);
    }
    decision
}

/// Shared helper for both `RuntimeManager` and `OrchestrationRuntimeCtx` to parse & route
/// authenticated agent directives emitted at the end of a turn (§8.2–§8.4).
pub(crate) fn process_agent_turn_directives_shared(
    inner: &crate::runtime::TrackedRuntimeMutex,
    store: &StateStore,
    on_update: &crate::runtime::SnapshotCallback,
    sender_slot: SlotId,
    task_id: &str,
    step_id: &str,
    attempt_id: &str,
    session_id: &str,
    raw_response_body: &str,
) -> Vec<AgentMessageEnvelope> {
    let directives = parse_agent_protocol_directives(raw_response_body);
    if directives.is_empty() {
        return vec![];
    }
    let sender = slot_to_department_role(sender_slot);
    let now = Utc::now().to_rfc3339();
    let mut created = Vec::new();
    let mut perm_requests = Vec::new();

    {
        let mut g = inner.lock().unwrap();
        let (project_id, ws_path) = g
            .orchestration
            .task(task_id)
            .map(|t| (t.project_id.clone(), t.workspace_path.clone()))
            .unwrap_or_default();
        let ctx_rev = g.v4.next_context_revision(task_id).saturating_sub(1).max(1);

        for (idx, d) in directives.into_iter().enumerate() {
            if d.kind == AgentMessageKind::PermissionRequest {
                perm_requests.push(InternalPermissionRequest {
                    request_id: format!("PR-{}-{}-{}", task_id, attempt_id, idx),
                    actor: sender,
                    session_id: session_id.to_string(),
                    attempt_id: attempt_id.to_string(),
                    task_id: task_id.to_string(),
                    canonical_workspace: ws_path.clone(),
                    current_grant_id: g
                        .v4
                        .active_delegation_for_task(task_id, Utc::now().timestamp_millis())
                        .map(|dl| dl.delegation_id.clone()),
                    action_class: if sender.is_read_only_for_product_source() {
                        DelegatedActionClass::CrossRepoReadOnly
                    } else {
                        DelegatedActionClass::ExpandTechnicalScope
                    },
                    requested_paths: d.paths.clone(),
                    reason: d.body.clone(),
                    impact_summary: d.summary.clone(),
                    touches_sensitive_data: false,
                    context_revision: ctx_rev,
                    requested_ttl_ms: None,
                    untrusted_source: false,
                });
                continue;
            }
            let recipient = match d.kind {
                AgentMessageKind::ResearchRequest => DepartmentRole::Helium,
                AgentMessageKind::ProductDecisionRequest => DepartmentRole::User,
                _ => DepartmentRole::Sol,
            };
            let env = AgentMessageEnvelope {
                message_id: format!("MSG-{}", &Uuid::new_v4().simple().to_string()[..12]),
                idempotency_key: format!("dir:{}:{}:{}:{}", task_id, attempt_id, d.kind.as_str(), idx),
                schema_version: 4,
                project_id: project_id.clone(),
                task_id: task_id.to_string(),
                stage_id: String::new(),
                step_id: step_id.to_string(),
                attempt_id: attempt_id.to_string(),
                sender,
                recipient,
                sender_session_id: session_id.to_string(),
                thread_id: task_id.to_string(),
                reply_to: String::new(),
                correlation_id: attempt_id.to_string(),
                kind: d.kind,
                summary: d.summary,
                body: d.body,
                refs: d.paths,
                context_revision: ctx_rev,
                plan_revision: 0,
                code_revision: String::new(),
                grant_id: String::new(),
                sent_at: now.clone(),
                delivery_state: MessageDeliveryState::Queued,
                received_at: String::new(),
                handled_at: String::new(),
                priority: 2,
            };
            if record_agent_message_locked(&mut g, store, env.clone()) {
                created.push(env);
            }
        }
        if !created.is_empty() {
            g.sync_v4_snapshot();
        }
    }

    for preq in perm_requests {
        let _ = evaluate_internal_permission_shared(inner, store, on_update, preq);
    }
    if !created.is_empty() {
        let snap = inner.lock().unwrap().snapshot.clone();
        (on_update)(snap);
    }
    created
}

/// Returns compact V4.0 context prompt block for an operation dispatch when a context exists.
#[allow(dead_code)]
pub(crate) fn latest_context_prompt_block_locked(
    inner: &RuntimeInner,
    task_id: &str,
    actor: DepartmentRole,
) -> Option<String> {
    let pkg = inner
        .v4
        .latest_context_for_actor(task_id, actor)
        .or_else(|| {
            inner
                .v4
                .context_packages
                .iter()
                .filter(|p| p.workflow_id == task_id)
                .max_by_key(|p| p.context_revision)
        })?;
    Some(pkg.render_prompt_block())
}

impl RuntimeManager {
    #[allow(dead_code)]
    pub fn v4_capabilities(&self) -> HostCapabilityCatalog {
        self.inner.lock().unwrap().v4.capabilities.clone()
    }

    pub fn v4_delegations_for_task(&self, task_id: &str) -> Vec<TaskDelegationRecord> {
        let g = self.inner.lock().unwrap();
        g.v4.delegations
            .iter()
            .filter(|d| task_id.is_empty() || d.task_id == task_id)
            .cloned()
            .collect()
    }

    #[allow(dead_code)]
    pub fn v4_messages_for_task(&self, task_id: &str, limit: usize) -> Vec<AgentMessageEnvelope> {
        self.inner
            .lock()
            .unwrap()
            .v4
            .messages_for_task(task_id, limit)
    }

    #[allow(dead_code)]
    pub fn v4_context_summary_for_task(&self, task_id: &str) -> serde_json::Value {
        let g = self.inner.lock().unwrap();
        let req_ver = g.v4.latest_requirement_version(task_id);
        let latest_ctx = g
            .v4
            .context_packages
            .iter()
            .filter(|p| p.workflow_id == task_id)
            .max_by_key(|p| p.context_revision);
        let conflicts = g
            .v4
            .context_conflicts
            .iter()
            .filter(|c| c.workflow_id == task_id && !c.resolved)
            .count();
        let active_del = g
            .v4
            .active_delegation_for_task(task_id, Utc::now().timestamp_millis());
        serde_json::json!({
            "task_id": task_id,
            "requirements_revision": req_ver,
            "context_revision": latest_ctx.map(|c| c.context_revision).unwrap_or(0),
            "plan_revision": latest_ctx.map(|c| c.plan_revision).unwrap_or(0),
            "unresolved_conflicts": conflicts,
            "has_active_delegation": active_del.is_some(),
            "delegation_id": active_del.map(|d| d.delegation_id.clone()).unwrap_or_default(),
            "delegation_revision": active_del.map(|d| d.revision).unwrap_or(0),
        })
    }

    /// Evaluates & audits an internal permission request under V4.0 delegation policy (§4.2).
    /// Auto-updates `task.target_paths` if Sol approves `ExpandTechnicalScope` inside workspace.
    pub fn v4_evaluate_internal_permission(
        &self,
        req: InternalPermissionRequest,
    ) -> InternalPermissionDecision {
        evaluate_internal_permission_shared(&self.inner, &self.store, &self.on_update, req)
    }

    /// Records Helium's `ResearchResult`, bumps `context_revision`, creates a delta-linked
    /// `ContextPackage` for the requester & Sol, and updates `v4_agent_messages` (§8.4).
    pub fn v4_record_research_result(
        &self,
        task_id: &str,
        request_message_id: &str,
        requester: DepartmentRole,
        summary: &str,
        report_body: &str,
        source_refs: Vec<String>,
    ) -> Result<AgentMessageEnvelope, String> {
        let now = Utc::now().to_rfc3339();
        let env = {
            let mut g = self.inner.lock().unwrap();
            let project_id = g
                .orchestration
                .task(task_id)
                .map(|t| t.project_id.clone())
                .unwrap_or_default();
            let ctx_rev = g.v4.next_context_revision(task_id);
            let req_ver = g.v4.latest_requirement_version(task_id).max(1);
            let msg_id = format!("MSG-{}", &Uuid::new_v4().simple().to_string()[..12]);
            let env = AgentMessageEnvelope {
                message_id: msg_id.clone(),
                idempotency_key: format!("res_result:{}:{}", request_message_id, ctx_rev),
                schema_version: 4,
                project_id: project_id.clone(),
                task_id: task_id.to_string(),
                stage_id: String::new(),
                step_id: "research".to_string(),
                attempt_id: String::new(),
                sender: DepartmentRole::Helium,
                recipient: requester,
                sender_session_id: String::new(),
                thread_id: task_id.to_string(),
                reply_to: request_message_id.to_string(),
                correlation_id: request_message_id.to_string(),
                kind: AgentMessageKind::ResearchResult,
                summary: summary.chars().take(180).collect(),
                body: report_body.to_string(),
                refs: source_refs.clone(),
                context_revision: ctx_rev,
                plan_revision: 1,
                code_revision: String::new(),
                grant_id: String::new(),
                sent_at: now.clone(),
                delivery_state: MessageDeliveryState::Handled,
                received_at: now.clone(),
                handled_at: now.clone(),
                priority: 2,
            };
            record_agent_message_locked(&mut g, &self.store, env.clone());

            // Mark the originating ResearchRequest handled if found.
            if let Some(orig) = g
                .v4
                .agent_messages
                .iter_mut()
                .find(|m| m.message_id == request_message_id)
            {
                orig.delivery_state = MessageDeliveryState::Handled;
                orig.handled_at = now.clone();
                let clone = orig.clone();
                let _ = self.store.update_v4_agent_message(&clone);
            }

            // Bump context package for requester with new verified research reference.
            let mut next_pkg = g
                .v4
                .latest_context_for_actor(task_id, requester)
                .cloned()
                .unwrap_or_else(|| ContextPackage {
                    context_id: format!("CTX-{}-R{}", task_id, ctx_rev),
                    project_id: project_id.clone(),
                    workflow_id: task_id.to_string(),
                    step_id: "research".to_string(),
                    attempt_id: String::new(),
                    actor: requester,
                    context_revision: ctx_rev,
                    plan_revision: 1,
                    requirements_revision: req_ver,
                    objective: summary.to_string(),
                    must_follow: vec![],
                    acceptance_criteria: vec![],
                    repo_state: RepoContextState::default(),
                    grants: vec![],
                    inputs: vec![],
                    verified_facts: vec![],
                    open_questions: vec![],
                    previous_progress: String::new(),
                    blockers: vec![],
                    next_action: "Tiếp tục với báo cáo khảo sát từ Helium.".to_string(),
                    expected_outputs: vec!["diff".into(), "tests".into()],
                    attachment_refs: g
                        .v4
                        .task_attachments
                        .get(task_id)
                        .cloned()
                        .unwrap_or_default(),
                    created_at: now.clone(),
                });
            next_pkg.context_id = format!("CTX-{}-R{}", task_id, ctx_rev);
            next_pkg.context_revision = ctx_rev;
            next_pkg.inputs.push(msg_id);
            for r in source_refs {
                if !next_pkg.inputs.iter().any(|x| x == &r) {
                    next_pkg.inputs.push(r);
                }
            }
            next_pkg.verified_facts.push(summary.to_string());
            next_pkg.created_at = now;
            let _ = self.store.save_v4_context_package(&next_pkg);
            g.v4.context_packages.insert(0, next_pkg);
            g.sync_v4_snapshot();
            env
        };
        self.emit();
        Ok(env)
    }

    /// Revokes an active task delegation (blocks new delegated actions & revokes Sol grants immediately, §4.2).
    pub fn v4_revoke_delegation(&self, task_id: &str, reason: &str) -> Result<String, String> {
        let now = Utc::now().to_rfc3339();
        let mut updated_id = None;
        let mut revoked_aps = Vec::new();
        {
            let mut g = self.inner.lock().unwrap();
            if let Some(del) = g
                .v4
                .delegations
                .iter_mut()
                .find(|d| d.task_id == task_id && d.status == DelegationStatus::Active)
            {
                del.status = DelegationStatus::Revoked;
                del.revision += 1;
                del.updated_at = now.clone();
                let clone = del.clone();
                let _ = self.store.upsert_v4_delegation(&clone);
                updated_id = Some(clone.delegation_id.clone());
            }
            if let Some(did) = &updated_id {
                // Immediately revoke all `SolDelegatedPolicy` governance approvals & clear in-turn extra grants!
                revoked_aps = g.governance.revoke_sol_delegated_approvals_for_task(
                    task_id,
                    &format!("Thu hồi ủy quyền {}: {}", did, reason),
                );
                if let Some(dyn_arc) = g.task_dynamic_grants.get(task_id) {
                    if let Ok(mut dg) = dyn_arc.lock() {
                        dg.extra_approved_write_paths.clear();
                        dg.approved_command_patterns.clear();
                    }
                }
                g.sync_governance_snapshot();
                g.sync_v4_snapshot();
                g.push_event(
                    "V4-DLG-REVOKED",
                    "Delegation",
                    format!("Đã thu hồi ủy quyền '{}' cho '{}': {}", did, task_id, reason),
                    "Attention",
                );
            }
        }
        for ap in &revoked_aps {
            let _ = self.store.upsert_governance_approval(ap);
        }
        if let Some(did) = updated_id {
            self.emit();
            Ok(did)
        } else {
            Err(format!(
                "Không tìm thấy ủy quyền đang hoạt động cho tác vụ '{}'.",
                task_id
            ))
        }
    }

    /// Records & routes structured directives emitted by an authenticated agent turn (§8.2–§8.4).
    /// - `[RESEARCH_REQUEST]` -> auto-queued for Helium (`SlotId::Agent6`)
    /// - `[CONTEXT_REQUEST]` -> routed to Sol
    /// - `[PERMISSION_REQUEST]` -> evaluated through `v4_evaluate_internal_permission`
    /// - `[BLOCKER_REPORT]` / `[PRODUCT_DECISION_REQUEST]` -> routed to Sol / User
    pub fn v4_process_agent_turn_directives(
        &self,
        sender_slot: SlotId,
        task_id: &str,
        step_id: &str,
        attempt_id: &str,
        session_id: &str,
        raw_response_body: &str,
    ) -> Vec<AgentMessageEnvelope> {
        process_agent_turn_directives_shared(
            &self.inner,
            &self.store,
            &self.on_update,
            sender_slot,
            task_id,
            step_id,
            attempt_id,
            session_id,
            raw_response_body,
        )
    }

    /// Builds either a compact `ContextDelta` or full `ContextPackage` for an agent assignment.
    #[allow(dead_code)]
    pub fn v4_prepare_context_delivery(
        &self,
        workflow_id: &str,
        actor: DepartmentRole,
        session_id: &str,
        target: ContextPackage,
        session_is_new_or_compacted: bool,
    ) -> ContextDeliveryPayload {
        let mut g = self.inner.lock().unwrap();
        let prev = g.v4.latest_context_for_actor(workflow_id, actor).cloned();
        let ack_key = format!("{}|{}|{}", workflow_id, actor.as_str(), session_id);
        let acked_rev = g
            .v4
            .context_acks
            .get(&ack_key)
            .map(|a| a.acked_context_revision);
        let payload = build_context_delta_or_full(
            prev.as_ref(),
            &target,
            acked_rev,
            session_is_new_or_compacted,
        );
        let _ = self.store.save_v4_context_package(&target);
        g.v4.context_packages.insert(0, target);
        payload
    }

    #[allow(dead_code)]
    pub fn v4_record_context_ack(&self, ack: ContextAckRecord) -> Result<(), String> {
        let mut g = self.inner.lock().unwrap();
        let expected_ctx = g
            .v4
            .latest_context_for_actor(&ack.workflow_id, ack.actor)
            .map(|p| p.context_revision)
            .unwrap_or(ack.acked_context_revision);
        let expected_req = g
            .v4
            .latest_requirement_version(&ack.workflow_id)
            .max(ack.acked_requirements_revision);
        validate_context_ack(expected_ctx, expected_req, &ack)?;
        let key = format!("{}|{}|{}", ack.workflow_id, ack.actor.as_str(), ack.session_id);
        let _ = self.store.upsert_v4_context_ack(&ack);
        g.v4.context_acks.insert(key, ack);
        Ok(())
    }

    /// Safe executor handoff (`Neon <-> Hydragon`, §7.4) checking canonical worktree writer lease,
    /// cross-checking live Git HEAD/dirty files, transferring `task.executor_slot`, queued/waiting
    /// write ops, and `write_workspace_source` governance grants, and saving a durable checkpoint.
    pub fn v4_handoff_executor(
        &self,
        task_id: &str,
        from_role: DepartmentRole,
        to_role: DepartmentRole,
        remaining_summary: &str,
    ) -> Result<ContextPackage, String> {
        if !to_role.can_write_product_source() {
            return Err(format!(
                "Vai trò '{}' không được phép nhận bàn giao ghi mã sản phẩm.",
                to_role.display_name()
            ));
        }
        let ws_path_probe = {
            let g = self.inner.lock().unwrap();
            g.orchestration
                .task(task_id)
                .map(|t| t.workspace_path.clone())
                .ok_or_else(|| format!("Không tìm thấy tác vụ '{}'.", task_id))?
        };
        // Cross-check live Git HEAD & working tree outside the runtime mutex!
        let (live_head, live_dirty) = probe_live_git_repo_state(&ws_path_probe);
        let now = Utc::now().to_rfc3339();
        let mut ops_to_persist = Vec::new();
        let aps_to_persist: Vec<crate::governance::ApprovalRecord>;
        let mut owns_to_persist = Vec::new();
        let mut updated_task_opt = None;

        let pkg = {
            let mut g = self.inner.lock().unwrap();
            let task = g
                .orchestration
                .task(task_id)
                .cloned()
                .ok_or_else(|| format!("Không tìm thấy tác vụ '{}'.", task_id))?;
            let from_slot = department_role_to_slot(from_role);
            let to_slot = department_role_to_slot(to_role);
            // Reject handoff while another executor holds an active write lock on the same canonical worktree.
            let gov_snap = g.governance.snapshot();
            let task_ws_canon = crate::governance::normalize_workspace_path_canonical(&task.workspace_path);
            let active_owner = gov_snap.ownerships.iter().find(|o| {
                o.state == crate::governance::OwnershipState::Active
                    && crate::governance::normalize_workspace_path_canonical(&o.workspace_path)
                        == task_ws_canon
                    && !o.holder_slot.eq_ignore_ascii_case(from_slot.id_str())
            });
            if let Some(conflict_own) = active_owner {
                return Err(format!(
                    "Không thể bàn giao khi '{}' đang giữ khóa ghi trên cùng workspace.",
                    conflict_own.holder_slot
                ));
            }
            // Release prior executor's write lease cleanly before transferring.
            owns_to_persist.extend(g.governance.release_slot_ownerships(from_slot));

            // Mutate task executor + queued/waiting/blocked write operations to the new executor slot!
            if let Some(t_mut) = g.orchestration.task_mut(task_id) {
                t_mut.executor_slot = to_slot;
                t_mut.updated_at = now.clone();
                if t_mut.state == crate::orchestration::TaskState::SuspendedQuota {
                    t_mut.state = crate::orchestration::TaskState::InProgress;
                    t_mut.blocker_reason.clear();
                }
                updated_task_opt = Some(t_mut.clone());
            }
            for op in &mut g.orchestration.operations {
                if op.task_id == task_id
                    && op.kind.is_write_capable()
                    && op.slot_id == from_slot
                    && matches!(
                        op.state,
                        crate::orchestration::OperationState::Queued
                            | crate::orchestration::OperationState::Waiting
                            | crate::orchestration::OperationState::Blocked
                    )
                {
                    op.slot_id = to_slot;
                    op.state = crate::orchestration::OperationState::Queued;
                    op.waiting_reason = None;
                    op.blocker_reason.clear();
                    op.updated_at = now.clone();
                    ops_to_persist.push(op.clone());
                }
            }

            let del_id = g
                .v4
                .active_delegation_for_task(task_id, Utc::now().timestamp_millis())
                .map(|d| d.delegation_id.clone())
                .unwrap_or_default();
            let to_gen = g.snapshot.slot(to_slot).session_generation;
            aps_to_persist = g.governance.transfer_task_write_grant_slot(
                &task.project_id,
                &task.workspace_path,
                task_id,
                from_slot,
                to_slot,
                to_gen,
                &task.target_paths,
                &del_id,
            );

            // Carry full requirements, research facts, verified progress & attachments to the new executor!
            let latest_req = g
                .v4
                .requirements
                .iter()
                .filter(|r| r.workflow_id == task_id)
                .max_by_key(|r| r.version)
                .cloned();
            let req_ver = latest_req.as_ref().map(|r| r.version).unwrap_or(1);
            let must_follow = latest_req
                .as_ref()
                .map(|r| {
                    let mut v = r.must_follow_ids.clone();
                    if !r.verbatim_user_text.trim().is_empty() {
                        v.push(r.verbatim_user_text.chars().take(400).collect());
                    }
                    v
                })
                .unwrap_or_else(|| vec![task.objective.clone()]);
            let acceptance_criteria = latest_req
                .as_ref()
                .map(|r| r.acceptance_criteria.clone())
                .unwrap_or_default();
            let mut inputs = Vec::new();
            let mut verified_facts = Vec::new();
            for m in g
                .v4
                .agent_messages
                .iter()
                .filter(|m| m.task_id == task_id && m.project_id == task.project_id)
            {
                if m.kind == AgentMessageKind::ResearchResult {
                    inputs.push(m.message_id.clone());
                    verified_facts.push(format!("Helium: {}", m.summary.trim()));
                }
            }
            let attachment_refs = g.v4.task_attachments.get(task_id).cloned().unwrap_or_default();
            let dirty_union = if !live_dirty.is_empty() {
                live_dirty.clone()
            } else {
                task.target_paths.clone()
            };

            let ctx_rev = g.v4.next_context_revision(task_id);
            let pkg = ContextPackage {
                context_id: format!("CTX-{}-R{}", task_id, ctx_rev),
                project_id: task.project_id.clone(),
                workflow_id: task_id.to_string(),
                step_id: "handoff".to_string(),
                attempt_id: String::new(),
                actor: to_role,
                context_revision: ctx_rev,
                plan_revision: 1,
                requirements_revision: req_ver,
                objective: task.objective.clone(),
                must_follow,
                acceptance_criteria,
                repo_state: RepoContextState {
                    workspace_id: task_ws_canon,
                    head: live_head.clone(),
                    dirty_diff_ref: String::new(),
                    dirty_files: dirty_union.clone(),
                },
                grants: if del_id.is_empty() { vec![] } else { vec![del_id.clone()] },
                inputs,
                verified_facts,
                open_questions: vec![],
                previous_progress: format!(
                    "Bàn giao từ {} sang {} (HEAD={}, {} tệp đang đổi).",
                    from_role.display_name(),
                    to_role.display_name(),
                    if live_head.is_empty() { "unknown" } else { &live_head[..live_head.len().min(8)] },
                    dirty_union.len()
                ),
                blockers: vec![],
                next_action: remaining_summary.to_string(),
                expected_outputs: vec!["diff".into(), "tests".into(), "report".into()],
                attachment_refs,
                created_at: now.clone(),
            };
            let _ = self.store.save_v4_context_package(&pkg);
            g.v4.context_packages.insert(0, pkg.clone());
            save_checkpoint_locked(
                &mut g,
                &self.store,
                StructuredCheckpoint {
                    checkpoint_id: format!("CP-{}-HO-{}", task_id, ctx_rev),
                    workflow_id: task_id.to_string(),
                    step_id: "handoff".to_string(),
                    attempt_id: String::new(),
                    actor: to_role,
                    session_id: String::new(),
                    context_revision: ctx_rev,
                    plan_revision: 1,
                    requirements_revision: req_ver,
                    repo_head: live_head,
                    dirty_files: dirty_union,
                    grant_id: if del_id.is_empty() {
                        None
                    } else {
                        Some(del_id.clone())
                    },
                    write_lease_active: false,
                    completed_summary: pkg.previous_progress.clone(),
                    known_gaps: vec![],
                    blockers: vec![],
                    next_action: remaining_summary.to_string(),
                    updated_at: now.clone(),
                },
            );
            record_agent_message_locked(
                &mut g,
                &self.store,
                AgentMessageEnvelope {
                    message_id: format!("MSG-{}", &Uuid::new_v4().simple().to_string()[..12]),
                    idempotency_key: format!("handoff:{}:{}", task_id, ctx_rev),
                    schema_version: 4,
                    project_id: task.project_id.clone(),
                    task_id: task_id.to_string(),
                    stage_id: String::new(),
                    step_id: "handoff".to_string(),
                    attempt_id: String::new(),
                    sender: from_role,
                    recipient: to_role,
                    sender_session_id: String::new(),
                    thread_id: task_id.to_string(),
                    reply_to: String::new(),
                    correlation_id: pkg.context_id.clone(),
                    kind: AgentMessageKind::Handoff,
                    summary: format!(
                        "Bàn giao {} → {}: {}",
                        from_role.display_name(),
                        to_role.display_name(),
                        remaining_summary.chars().take(100).collect::<String>()
                    ),
                    body: remaining_summary.to_string(),
                    refs: pkg.repo_state.dirty_files.clone(),
                    context_revision: ctx_rev,
                    plan_revision: 1,
                    code_revision: pkg.repo_state.head.clone(),
                    grant_id: del_id,
                    sent_at: now,
                    delivery_state: MessageDeliveryState::Dispatched,
                    received_at: String::new(),
                    handled_at: String::new(),
                    priority: 2,
                },
            );
            g.sync_governance_snapshot();
            g.sync_orchestration_snapshot();
            pkg
        };
        if let Some(ref t) = updated_task_opt {
            let _ = self.store.upsert_orchestrated_task(t);
        }
        for op in &ops_to_persist {
            let _ = self.store.upsert_orchestration_operation(op);
        }
        for ap in &aps_to_persist {
            let _ = self.store.upsert_governance_approval(ap);
        }
        for own in &owns_to_persist {
            let _ = self.store.upsert_governance_ownership(own);
        }
        self.emit();
        Ok(pkg)
    }

    /// Structured external handoff import fallback (§9) when an external tool had to be used.
    pub fn v4_import_external_handoff(
        &self,
        handoff: ExternalHandoffImport,
    ) -> Result<AgentMessageEnvelope, String> {
        if handoff.task_id.trim().is_empty() || handoff.source_session_ref.trim().is_empty() {
            return Err("Thiếu task_id hoặc source_session_ref khi nhập bàn giao ngoài.".into());
        }
        let sender = DepartmentRole::from_actor_str(&handoff.actor)
            .ok_or_else(|| format!("Vai trò '{}' không hợp lệ khi nhập bàn giao ngoài.", handoff.actor))?;
        let now = Utc::now().to_rfc3339();
        let env = {
            let mut g = self.inner.lock().unwrap();
            let project_id = g
                .orchestration
                .task(&handoff.task_id)
                .map(|t| t.project_id.clone())
                .ok_or_else(|| format!("Không tìm thấy tác vụ '{}' để nhập bàn giao ngoài.", handoff.task_id))?;
            let ctx_rev = g.v4.next_context_revision(&handoff.task_id);
            let env = AgentMessageEnvelope {
                message_id: format!("MSG-{}", &Uuid::new_v4().simple().to_string()[..12]),
                idempotency_key: format!(
                    "ext_handoff:{}:{}",
                    handoff.task_id, handoff.source_session_ref
                ),
                schema_version: 4,
                project_id,
                task_id: handoff.task_id.clone(),
                stage_id: String::new(),
                step_id: handoff.step_id.clone(),
                attempt_id: handoff.source_session_ref.clone(),
                sender,
                recipient: DepartmentRole::Sol,
                sender_session_id: handoff.source_session_ref.clone(),
                thread_id: handoff.task_id.clone(),
                reply_to: String::new(),
                correlation_id: handoff.source_session_ref.clone(),
                kind: AgentMessageKind::ExecutionResult,
                summary: format!(
                    "[Bàn giao ngoài · {}] {} · verdict={}",
                    handoff.actor,
                    handoff.tests_summary.chars().take(80).collect::<String>(),
                    handoff.verdict
                ),
                body: format!(
                    "Diff: {}\nTests: {}\nGaps: {}\nChanged files: {}",
                    handoff.diff_summary,
                    handoff.tests_summary,
                    handoff.known_gaps.join("; "),
                    handoff.changed_files.join(", ")
                ),
                refs: handoff.evidence_refs.clone(),
                context_revision: ctx_rev,
                plan_revision: 0,
                code_revision: handoff.binary_sha256.clone(),
                grant_id: String::new(),
                sent_at: now,
                delivery_state: MessageDeliveryState::Queued,
                received_at: String::new(),
                handled_at: String::new(),
                priority: 2,
            };
            record_agent_message_locked(&mut g, &self.store, env.clone());
            env
        };
        self.emit();
        Ok(env)
    }

    #[allow(dead_code)]
    pub fn v4_record_conflict(
        &self,
        conflict: ContextConflictRecord,
    ) -> Result<(), String> {
        let mut g = self.inner.lock().unwrap();
        let _ = self.store.upsert_v4_context_conflict(&conflict);
        g.v4.context_conflicts.insert(0, conflict);
        drop(g);
        self.emit();
        Ok(())
    }

    /// V4.0 §5 P1 (`LIVE-07`): Live requirement change while a workflow is active.
    /// - Preserves verbatim new user text in `RequirementVersionRecord` (marking previous version superseded).
    /// - Bumps `requirements_revision` & `context_revision`.
    /// - Invalidates context ACKs for this task so agents never continue on stale requirements.
    /// - Marks older open `ResearchRequest`s `Stale` and cancels queued stale `helium_req:` ops.
    /// - Keeps completed prefix tasks untouched; updates active task objective & re-queues impacted op.
    /// - Cross-checks live Git HEAD/dirty files and saves a `StructuredCheckpoint`.
    pub fn v4_apply_live_requirement_change(
        &self,
        task_id: &str,
        new_requirement_text: &str,
        acceptance_criteria: Vec<String>,
    ) -> Result<(u64, u64, usize, usize), String> {
        let trimmed = new_requirement_text.trim();
        if trimmed.is_empty() {
            return Err("Nội dung yêu cầu mới không được để trống.".into());
        }
        let now = Utc::now().to_rfc3339();
        let ws_path = {
            let g = self.inner.lock().unwrap();
            let t = g
                .orchestration
                .task(task_id)
                .ok_or_else(|| format!("Không tìm thấy tác vụ '{}'.", task_id))?;
            t.workspace_path.clone()
        };
        // Live Git probe strictly outside `self.inner` mutex!
        let (repo_head, dirty_files) = probe_live_git_repo_state(&ws_path);

        let (new_req_ver, new_ctx_rev, stale_reqs, cancelled_ops, cancel_in_flight_slots) = {
            let mut g = self.inner.lock().unwrap();
            let (project_id, task_title) = {
                let t = g
                    .orchestration
                    .task_mut(task_id)
                    .ok_or_else(|| format!("Không tìm thấy tác vụ '{}'.", task_id))?;
                if matches!(t.state, crate::orchestration::TaskState::Completed | crate::orchestration::TaskState::Accepted) {
                    return Err("Bước này đã hoàn thành/nghiệm thu — không sửa ngược yêu cầu đã chốt.".into());
                }
                t.objective = trimmed.to_string();
                t.updated_at = now.clone();
                let tc = t.clone();
                let _ = self.store.upsert_orchestrated_task(&tc);
                (t.project_id.clone(), t.title.clone())
            };

            let prev_ver = g.v4.latest_requirement_version(task_id);
            let next_ver = prev_ver + 1;
            for r in &mut g.v4.requirements {
                if r.workflow_id == task_id && r.version == prev_ver && r.superseded_by_version.is_none() {
                    r.superseded_by_version = Some(next_ver);
                    let rc = r.clone();
                    let _ = self.store.upsert_v4_requirement(&rc);
                }
            }
            let summary: String = trimmed.lines().next().unwrap_or(trimmed).chars().take(180).collect();
            let criteria = if acceptance_criteria.is_empty() {
                vec![summary.clone()]
            } else {
                acceptance_criteria
            };
            let req_rec = RequirementVersionRecord {
                req_id: format!("REQ-{}-V{}", task_id, next_ver),
                project_id: project_id.clone(),
                workflow_id: task_id.to_string(),
                version: next_ver,
                verbatim_user_text: trimmed.to_string(),
                summary: summary.clone(),
                must_follow_ids: vec![format!("REQ-{}-V{}", task_id, next_ver)],
                acceptance_criteria: criteria.clone(),
                superseded_by_version: None,
                source_message_id: String::new(),
                created_at: now.clone(),
            };
            let _ = self.store.upsert_v4_requirement(&req_rec);
            g.v4.requirements.push(req_rec);

            let ctx_rev = g.v4.next_context_revision(task_id);

            // Invalidate ACKs for this task so next turn strictly receives updated Context Delta/Full!
            let prefix = format!("{}|", task_id);
            g.v4.context_acks.retain(|k, _| !k.starts_with(&prefix));

            // Mark older open `ResearchRequest`s AND older open `ContextUpdate`s as `Stale` (§7 P2, never delete history!).
            let mut stale_ids = Vec::new();
            for m in &mut g.v4.agent_messages {
                if m.task_id == task_id
                    && matches!(m.kind, AgentMessageKind::ResearchRequest | AgentMessageKind::ContextUpdate)
                    && m.context_revision < ctx_rev
                    && !matches!(
                        m.delivery_state,
                        MessageDeliveryState::Handled | MessageDeliveryState::Acked | MessageDeliveryState::Stale | MessageDeliveryState::Failed
                    )
                {
                    m.delivery_state = MessageDeliveryState::Stale;
                    m.handled_at = now.clone();
                    if m.kind == AgentMessageKind::ResearchRequest {
                        stale_ids.push(m.message_id.clone());
                    }
                    let mc = m.clone();
                    let _ = self.store.update_v4_agent_message(&mc);
                }
            }

            // V4.0 §4 P1: Track ALL impacted in-flight slots (not just one!) so every affected agent
            // stops cleanly and receives the updated Context Delta without touching unrelated agents.
            let mut cancelled_stale_ops = 0usize;
            let mut cancelled_hreq_ids: Vec<String> = Vec::new();
            let mut active_slots_to_interrupt: Vec<SlotId> = Vec::new();
            for op in &mut g.orchestration.operations {
                if op.task_id != task_id {
                    continue;
                }
                if let Some(req_id) = op
                    .assembly_mode
                    .split(';')
                    .find_map(|p| p.strip_prefix("helium_req:"))
                {
                    if stale_ids.iter().any(|s| s == req_id)
                        && op.state == crate::orchestration::OperationState::Queued
                    {
                        op.state = crate::orchestration::OperationState::Cancelled;
                        op.stop_confirmed = true;
                        op.blocker_reason = format!("Yêu cầu khảo sát cũ đã lỗi thời sau REQ v{}.", next_ver);
                        op.updated_at = now.clone();
                        cancelled_hreq_ids.push(op.operation_id.clone());
                        let oc = op.clone();
                        let _ = self.store.upsert_orchestration_operation(&oc);
                        cancelled_stale_ops += 1;
                    }
                    continue;
                }
                if op.state.is_in_flight() {
                    if !active_slots_to_interrupt.contains(&op.slot_id) {
                        active_slots_to_interrupt.push(op.slot_id);
                    }
                    op.blocker_reason = format!(
                        "[REQ_CHANGE_REQUEUE] Đang dừng an toàn để cập nhật theo yêu cầu mới (REQ v{}, CTX R{}).",
                        next_ver, ctx_rev
                    );
                    op.updated_at = now.clone();
                    let oc = op.clone();
                    let _ = self.store.upsert_orchestration_operation(&oc);
                } else if op.state == crate::orchestration::OperationState::Queued {
                    op.blocker_reason = format!("Cần thực hiện theo yêu cầu mới (REQ v{}, CTX R{}).", next_ver, ctx_rev);
                    op.updated_at = now.clone();
                    let oc = op.clone();
                    let _ = self.store.upsert_orchestration_operation(&oc);
                }
                // P1-2: NEVER unconditionally clear `OperationState::Blocked` or `TaskState::Blocked`!
                // Unresolved DA3/permission/escalation/quota holds require explicit user resolution.
            }
            // P1-1: Strip cancelled stale `helium_req:` op IDs from sibling `depends_on_ops`
            // so parent executor ops never deadlock waiting for a Cancelled operation.
            if !cancelled_hreq_ids.is_empty() {
                for op in &mut g.orchestration.operations {
                    if op.task_id != task_id {
                        continue;
                    }
                    let before_len = op.depends_on_ops.len();
                    op.depends_on_ops.retain(|d| !cancelled_hreq_ids.contains(d));
                    if op.depends_on_ops.len() != before_len {
                        op.updated_at = now.clone();
                        let oc = op.clone();
                        let _ = self.store.upsert_orchestration_operation(&oc);
                    }
                }
            }

            // Save authoritative ContextPackage & StructuredCheckpoint reflecting live Git state.
            let pkg = ContextPackage {
                context_id: format!("CTX-{}-R{}", task_id, ctx_rev),
                project_id: project_id.clone(),
                workflow_id: task_id.to_string(),
                step_id: "requirement_change".to_string(),
                attempt_id: String::new(),
                actor: DepartmentRole::Sol,
                context_revision: ctx_rev,
                plan_revision: g.snapshot.v31.current_plan_version(task_id) as u64,
                requirements_revision: next_ver,
                objective: trimmed.to_string(),
                must_follow: vec![format!("REQ-{}-V{}", task_id, next_ver)],
                acceptance_criteria: criteria,
                repo_state: RepoContextState {
                    workspace_id: normalize_canonical_key(&ws_path),
                    head: repo_head.clone(),
                    dirty_diff_ref: String::new(),
                    dirty_files: dirty_files.clone(),
                },
                grants: g
                    .v4
                    .active_delegation_for_task(task_id, Utc::now().timestamp_millis())
                    .map(|d| vec![d.delegation_id.clone()])
                    .unwrap_or_default(),
                inputs: vec![],
                verified_facts: vec![format!(
                    "Yêu cầu cập nhật từ người dùng (v{} -> v{}): {}",
                    prev_ver, next_ver, summary
                )],
                open_questions: vec![],
                previous_progress: String::new(),
                blockers: vec![],
                next_action: format!(
                    "Áp dụng Context Delta v{} cho bước '{}' và để Carbon kiểm chứng theo tiêu chí mới nhất.",
                    next_ver, task_title
                ),
                expected_outputs: vec!["diff".into(), "tests".into(), "report".into()],
                attachment_refs: g.v4.task_attachments.get(task_id).cloned().unwrap_or_default(),
                created_at: now.clone(),
            };
            let _ = self.store.save_v4_context_package(&pkg);
            g.v4.context_packages.insert(0, pkg);

            let cp = StructuredCheckpoint {
                checkpoint_id: format!("CPV4-REQ-{}-{}", task_id, &Uuid::new_v4().simple().to_string()[..8]),
                workflow_id: task_id.to_string(),
                step_id: "requirement_change".to_string(),
                attempt_id: String::new(),
                actor: DepartmentRole::User,
                session_id: String::new(),
                context_revision: ctx_rev,
                plan_revision: g.snapshot.v31.current_plan_version(task_id) as u64,
                requirements_revision: next_ver,
                repo_head,
                dirty_files,
                grant_id: g
                    .v4
                    .active_delegation_for_task(task_id, Utc::now().timestamp_millis())
                    .map(|d| d.delegation_id.clone()),
                write_lease_active: false,
                completed_summary: format!(
                    "Cập nhật yêu cầu sống v{} -> v{} (CTX R{}), vô hiệu hóa {} khảo sát cũ, hủy {} lượt chờ.",
                    prev_ver,
                    next_ver,
                    ctx_rev,
                    stale_ids.len(),
                    cancelled_stale_ops
                ),
                known_gaps: vec![],
                blockers: vec![],
                next_action: "Gửi Context Delta ở lượt kế tiếp; chưa đánh dấu ACK cho tới khi runtime xác nhận.".into(),
                updated_at: now.clone(),
            };
            save_checkpoint_locked(&mut g, &self.store, cp);

            // Record per-recipient notice envelopes so Sol and each impacted agent independently
            // receive and ACK the exact requirement delta (P1-01 strict recipient isolation).
            let mut recipients: Vec<DepartmentRole> = vec![DepartmentRole::Sol];
            for op in g
                .orchestration
                .operations
                .iter()
                .filter(|o| o.task_id == task_id)
            {
                let role = slot_to_department_role(op.slot_id);
                if !recipients.contains(&role) {
                    recipients.push(role);
                }
            }
            let plan_rev = g.snapshot.v31.current_plan_version(task_id) as u64;
            for recip in recipients {
                let env = AgentMessageEnvelope {
                    message_id: format!("MSG-{}", &Uuid::new_v4().simple().to_string()[..12]),
                    idempotency_key: format!("req_change:{}:v{}:{}", task_id, next_ver, recip.as_str()),
                    schema_version: 4,
                    project_id: project_id.clone(),
                    task_id: task_id.to_string(),
                    stage_id: String::new(),
                    step_id: "requirement_change".to_string(),
                    attempt_id: String::new(),
                    sender: DepartmentRole::User,
                    recipient: recip,
                    sender_session_id: String::new(),
                    thread_id: task_id.to_string(),
                    reply_to: String::new(),
                    correlation_id: format!("REQ-{}-V{}", task_id, next_ver),
                    kind: AgentMessageKind::ContextUpdate,
                    summary: format!("Thay đổi yêu cầu (v{}): {}", next_ver, summary),
                    body: trimmed.to_string(),
                    refs: vec![],
                    context_revision: ctx_rev,
                    plan_revision: plan_rev,
                    code_revision: String::new(),
                    grant_id: String::new(),
                    sent_at: now.clone(),
                    delivery_state: MessageDeliveryState::Queued,
                    received_at: String::new(),
                    handled_at: String::new(),
                    priority: 1,
                };
                record_agent_message_locked(&mut g, &self.store, env);
            }
            g.sync_v4_snapshot();
            g.sync_orchestration_snapshot();
            g.push_event(
                "V4-REQ-CHANGE",
                "Context",
                format!(
                    "REQ v{} / CTX R{} cho {} (stale_reqs={}, cancelled_ops={}).",
                    next_ver,
                    ctx_rev,
                    task_id,
                    stale_ids.len(),
                    cancelled_stale_ops
                ),
                "Updated",
            );
            (next_ver, ctx_rev, stale_ids.len(), cancelled_stale_ops, active_slots_to_interrupt)
        };
        for slot_id in cancel_in_flight_slots {
            self.cancel_active_turn(slot_id);
        }
        self.emit();
        Ok((new_req_ver, new_ctx_rev, stale_reqs, cancelled_ops))
    }

    /// Triggers a read-only security/logic audit via Carbon (`LIVE-21`, §8 P2, §10.2 Q03).
    /// Strictly forwards ONLY task-scoped `attachment_refs` (never cross-project!) as multimodal images + paths.
    pub fn v4_queue_security_audit(&self, task_id: &str, scope_note: &str) -> Result<String, String> {
        let now = Utc::now().to_rfc3339();
        let msg_id = format!("MSG-{}", &Uuid::new_v4().simple().to_string()[..12]);
        let (ws_path, can_dispatch_carbon, task_images) = {
            let mut g = self.inner.lock().unwrap();
            let (project_id, ws) = g
                .orchestration
                .task(task_id)
                .map(|t| (t.project_id.clone(), t.workspace_path.clone()))
                .unwrap_or_else(|| {
                    g.snapshot
                        .registered_projects
                        .first()
                        .map(|p| (p.project_id.clone(), p.workspace_path.clone()))
                        .unwrap_or_default()
                });
            // V4.0 §8 P2: Resolve strictly task-scoped attachments (zero cross-project bleed!).
            let scoped_images: Vec<crate::runtime::chat_images::ChatImageAttachment> = if !task_id.trim().is_empty()
                && g.orchestration.task(task_id).is_some()
            {
                resolve_task_image_attachments_locked(&g, task_id)
            } else {
                vec![]
            };
            let attachment_ref_ids: Vec<String> = scoped_images
                .iter()
                .map(|i| i.image_id.clone())
                .collect();
            let c_slot = g.snapshot.slot(SlotId::Carbon);
            let dispatchable = c_slot.connection_state
                == crate::runtime::SlotConnectionState::Connected
                && c_slot.operation_state == crate::SlotOperationState::Idle
                && !ws.trim().is_empty();
            let env = AgentMessageEnvelope {
                message_id: msg_id.clone(),
                idempotency_key: format!("audit:{}:{}", task_id, msg_id),
                schema_version: 4,
                project_id,
                task_id: task_id.to_string(),
                stage_id: String::new(),
                step_id: "security_audit".to_string(),
                attempt_id: String::new(),
                sender: DepartmentRole::User,
                recipient: DepartmentRole::Carbon,
                sender_session_id: String::new(),
                thread_id: task_id.to_string(),
                reply_to: String::new(),
                correlation_id: msg_id.clone(),
                kind: AgentMessageKind::ResearchRequest,
                summary: format!(
                    "Yêu cầu kiểm tra bảo mật/logic (chỉ đọc): {}",
                    scope_note.chars().take(120).collect::<String>()
                ),
                body: scope_note.to_string(),
                refs: attachment_ref_ids,
                context_revision: g.v4.next_context_revision(task_id).saturating_sub(1),
                plan_revision: 0,
                code_revision: String::new(),
                grant_id: String::new(),
                sent_at: now.clone(),
                delivery_state: if dispatchable && !cfg!(test) {
                    MessageDeliveryState::Dispatched
                } else {
                    MessageDeliveryState::Queued
                },
                received_at: String::new(),
                handled_at: String::new(),
                priority: 3,
            };
            record_agent_message_locked(&mut g, &self.store, env);
            (ws, dispatchable, scoped_images)
        };
        #[cfg(not(test))]
        if can_dispatch_carbon {
            let mut img_block = String::new();
            if !task_images.is_empty() {
                img_block.push_str("\n[ĐÍNH KÈM ẢNH / TÀI LIỆU PHẠM VI TÁC VỤ]:\n");
                for img in &task_images {
                    let host_p = crate::runtime::chat_images::resolve_preferred_host_image_path(img);
                    img_block.push_str(&format!(
                        "- id={} | sha256={} | path=\"{}\"\n",
                        img.image_id,
                        &img.sha256[..img.sha256.len().min(12)],
                        host_p
                    ));
                }
            }
            let visible_prompt = format!(
                "[KIỂM TRA BẢO MẬT / LOGIC CHỈ ĐỌC · {} · {}]\nPhạm vi kiểm tra: {}",
                msg_id,
                if task_id.is_empty() { "workspace" } else { task_id },
                scope_note
            );
            let wire_prompt = format!(
                "[KIỂM TRA BẢO MẬT / LOGIC CHỈ ĐỌC · {} · {}]\n\
                 Tuyệt đối KHÔNG sửa mã nguồn sản phẩm, KHÔNG commit/push.{}\n\
                 Phạm vi kiểm tra: {}\n\
                 Hãy kiểm tra trực tiếp mã nguồn trong workspace và trả báo cáo ngắn gọn gồm: \
                 (1) phát hiện P0/P1/P2 kèm file:dòng nếu có, (2) bằng chứng đã kiểm tra, \
                 (3) dòng kết luận cuối cùng `VERDICT: PASS|PASS_WITH_NOTES|FAIL`.",
                msg_id,
                if task_id.is_empty() { "workspace" } else { task_id },
                img_block,
                scope_note
            );
            let ctx_meta = if !task_images.is_empty() {
                Some(crate::runtime::v31_ops::DirectTurnContextMeta {
                    project_key: crate::runtime::v31_ops::resolve_context_project_key(
                        &self.inner.lock().unwrap().snapshot,
                        &ws_path,
                    ),
                    chat_mode: "security_audit".to_string(),
                    actor_label: "Carbon".to_string(),
                    visible_prompt: visible_prompt.clone(),
                    watermark_key: String::new(),
                    forwarded_max_seq: 0,
                    handover_watermark_key: String::new(),
                    handover_watermark_seq: 0,
                    images: task_images,
                })
            } else {
                None
            };
            if let Err(err) = self.send_message_with_wire_prompt_and_ctx(
                SlotId::Carbon,
                visible_prompt,
                wire_prompt,
                &ws_path,
                ctx_meta,
            ) {
                let mut g = self.inner.lock().unwrap();
                if let Some(m) = g.v4.agent_messages.iter_mut().find(|m| m.message_id == msg_id) {
                    m.delivery_state = MessageDeliveryState::Failed;
                    m.handled_at = Utc::now().to_rfc3339();
                    let mc = m.clone();
                    let _ = self.store.update_v4_agent_message(&mc);
                }
                g.sync_v4_snapshot();
                drop(g);
                self.emit();
                return Err(err);
            }
        }
        #[cfg(test)]
        let _ = (ws_path, can_dispatch_carbon, task_images);
        self.emit();
        Ok(msg_id)
    }
}
