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
    RequirementVersionRecord, SecurityFindingRecord, StructuredCheckpoint,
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
    pub context_conflicts: Vec<ContextConflictRecord>,
    pub agent_messages: Vec<AgentMessageEnvelope>,
    pub checkpoints: HashMap<String, StructuredCheckpoint>,
    pub security_findings: Vec<SecurityFindingRecord>,
    pub verification_reports: Vec<StructuredVerificationReport>,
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
            checkpoints: HashMap::new(),
            security_findings: Vec::new(),
            verification_reports: Vec::new(),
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
        attachment_refs: vec![],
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
            if let Some(task) = g
                .orchestration
                .tasks
                .iter_mut()
                .find(|t| t.task_id == req.task_id)
            {
                if paths_within_workspace(&task.workspace_path, &decision.granted_paths) {
                    let mut changed = false;
                    for p in &decision.granted_paths {
                        if !task.target_paths.iter().any(|existing| existing == p) {
                            task.target_paths.push(p.clone());
                            changed = true;
                        }
                    }
                    if changed {
                        task.updated_at = now_iso;
                        let t_clone = task.clone();
                        let _ = store.upsert_orchestrated_task(&t_clone);
                        g.sync_orchestration_snapshot();
                    }
                }
            }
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

    pub fn v4_messages_for_task(&self, task_id: &str, limit: usize) -> Vec<AgentMessageEnvelope> {
        self.inner
            .lock()
            .unwrap()
            .v4
            .messages_for_task(task_id, limit)
    }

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
                    attachment_refs: vec![],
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

    /// Revokes an active task delegation (blocks new delegated actions immediately, §4.2).
    pub fn v4_revoke_delegation(&self, task_id: &str, reason: &str) -> Result<String, String> {
        let now = Utc::now().to_rfc3339();
        let mut updated_id = None;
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
                g.push_event(
                    "V4-DLG-REVOKED",
                    "Delegation",
                    format!("Đã thu hồi ủy quyền '{}' cho '{}': {}", did, task_id, reason),
                    "Attention",
                );
            }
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

    /// Safe executor handoff (`Neon <-> Hydragon`, §7.4) checking canonical worktree writer lease.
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
        let now = Utc::now().to_rfc3339();
        let pkg = {
            let mut g = self.inner.lock().unwrap();
            let task = g
                .orchestration
                .task(task_id)
                .cloned()
                .ok_or_else(|| format!("Không tìm thấy tác vụ '{}'.", task_id))?;
            // Reject handoff while another executor holds an active write lock on the same worktree.
            let from_slot = department_role_to_slot(from_role);
            let gov_snap = g.governance.snapshot();
            let active_owner = gov_snap
                .ownerships
                .iter()
                .find(|o| {
                    o.state == crate::governance::OwnershipState::Active
                        && normalize_canonical_key(&o.workspace_path)
                            == normalize_canonical_key(&task.workspace_path)
                        && !o.holder_slot.eq_ignore_ascii_case(from_slot.id_str())
                });
            if let Some(conflict_own) = active_owner {
                return Err(format!(
                    "Không thể bàn giao khi '{}' đang giữ khóa ghi trên cùng workspace.",
                    conflict_own.holder_slot
                ));
            }
            let ctx_rev = g.v4.next_context_revision(task_id);
            let req_ver = g.v4.latest_requirement_version(task_id).max(1);
            let del_id = g
                .v4
                .active_delegation_for_task(task_id, Utc::now().timestamp_millis())
                .map(|d| vec![d.delegation_id.clone()])
                .unwrap_or_default();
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
                objective: task.title.clone(),
                must_follow: vec![],
                acceptance_criteria: vec![],
                repo_state: RepoContextState {
                    workspace_id: normalize_canonical_key(&task.workspace_path),
                    head: String::new(),
                    dirty_diff_ref: String::new(),
                    dirty_files: task.target_paths.clone(),
                },
                grants: del_id,
                inputs: vec![],
                verified_facts: vec![],
                open_questions: vec![],
                previous_progress: format!(
                    "Bàn giao từ {} sang {}.",
                    from_role.display_name(),
                    to_role.display_name()
                ),
                blockers: vec![],
                next_action: remaining_summary.to_string(),
                expected_outputs: vec!["diff".into(), "tests".into(), "report".into()],
                attachment_refs: vec![],
                created_at: now.clone(),
            };
            let _ = self.store.save_v4_context_package(&pkg);
            g.v4.context_packages.insert(0, pkg.clone());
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
                    code_revision: String::new(),
                    grant_id: pkg.grants.first().cloned().unwrap_or_default(),
                    sent_at: now,
                    delivery_state: MessageDeliveryState::Queued,
                    received_at: String::new(),
                    handled_at: String::new(),
                    priority: 2,
                },
            );
            pkg
        };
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

    /// Triggers a read-only security/logic audit request via Sol + Carbon (§10.2 Q03).
    pub fn v4_queue_security_audit(&self, task_id: &str, scope_note: &str) -> Result<String, String> {
        let now = Utc::now().to_rfc3339();
        let msg_id = format!("MSG-{}", &Uuid::new_v4().simple().to_string()[..12]);
        {
            let mut g = self.inner.lock().unwrap();
            let project_id = g
                .orchestration
                .task(task_id)
                .map(|t| t.project_id.clone())
                .unwrap_or_else(|| {
                    g.snapshot
                        .registered_projects
                        .first()
                        .map(|p| p.project_id.clone())
                        .unwrap_or_default()
                });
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
                refs: vec![],
                context_revision: g.v4.next_context_revision(task_id).saturating_sub(1),
                plan_revision: 0,
                code_revision: String::new(),
                grant_id: String::new(),
                sent_at: now,
                delivery_state: MessageDeliveryState::Queued,
                received_at: String::new(),
                handled_at: String::new(),
                priority: 3,
            };
            record_agent_message_locked(&mut g, &self.store, env);
        }
        self.emit();
        Ok(msg_id)
    }
}
