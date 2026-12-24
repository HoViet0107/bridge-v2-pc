use crate::adapters::{
    format_timestamp_for_ui, parse_rfc3339_to_unix, ConnectError, HistoryMessage, JsonRpcProcess,
    ModelOption, ProviderKind, QuotaSnapshot, RuntimeAvailability, SessionAvailability,
    SessionSummary, TurnEndKind, TurnEvent, TurnOutcome, CREATE_NO_WINDOW,
};
use crate::governance::{
    normalize_workspace_path_canonical, paths_match_prefixes, paths_within_workspace,
};
use crate::orchestration::workspace::sha256_bytes;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};
use uuid::Uuid;

/// Exact SHA-256-pinned command grant authorized for a task or single turn (`BSD07`, `PDR01–08`).
/// Reused at Tier 1 (`0` tokens) ONLY while every referenced workspace file/script retains its
/// exact `referenced_file_sha256` digest on disk!
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovedCommandGrant {
    pub normalized_command: String,
    pub referenced_file_sha256: BTreeMap<String, String>,
    pub consume_once: bool,
    pub granted_by: String,
}

/// Shared mutable dynamic grants for a running orchestrated turn / task (`Stage 3.6 §2.1.5`).
#[derive(Debug, Clone, Default)]
pub struct DynamicTurnGrants {
    pub extra_approved_write_paths: Vec<String>,
    pub approved_delete_paths: Vec<String>,
    pub approved_command_patterns: Vec<ApprovedCommandGrant>,
}

/// Structured summary of a blocked/declined ACP tool request recorded for post-block resolution (`Stage 3.6 §2.3.2`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlockedToolRequestRecord {
    pub request_id: String,
    pub tool_label: String,
    pub action_class: String,
    pub command_line: String,
    pub cwd: String,
    pub extracted_paths: Vec<String>,
    pub reason: String,
    pub hard_da4: bool,
}

/// Candidate payload sent from `AgyConnection::send_message` to `OrchestrationRuntimeCtx`
/// for live in-turn Tier 2 `Codex (DA2)` permission mediation (`Stage 3.6 §2.2`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LivePermissionEscalationCandidate {
    pub request_id: String,
    pub method: String,
    pub tool_label: String,
    pub action_class: String, // "execute_command" | "write_auxiliary_workspace_path"
    pub command_line: String,
    pub cwd: String,
    pub extracted_paths: Vec<String>,
    pub referenced_file_sha256: BTreeMap<String, String>,
    pub fingerprint: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LiveEscalationResolution {
    AllowOnce {
        summary: String,
    },
    RejectOrEscalateUser {
        reason: String,
        park_for_user: bool,
    },
}

pub struct LivePermissionEscalationMsg {
    pub candidate: LivePermissionEscalationCandidate,
    pub reply_tx: oneshot::Sender<LiveEscalationResolution>,
}

/// Deterministic per-turn permission policy passed by `RuntimeManager` to `AgyConnection::send_message`
/// (`VIII.8`, `X.4 NRE12/NRE13`, `X.20 NAC13`, `Stage 3.6`).
/// - NEVER grants `"allow_always"` and NEVER passes `--dangerously-skip-permissions`.
/// - Selects single-use `"allow_once"` at Tier 1 (`0` tokens) when the classified `toolCall` satisfies
///   workspace/task scope boundaries or `OPT17` read-only Git inspection, escalates bounded technical
///   ambiguities to Tier 2 `Codex (DA2)` when `allow_codex_da2_escalation == true`, and declines via
///   single-use `reject_once` (without cascade-cancelling the whole ACP turn) otherwise.
#[derive(Debug, Clone, Default)]
pub struct NativeTurnPermissionPolicy {
    pub workspace_path: String,
    pub task_id: String,
    pub operation_id: String,
    pub allow_workspace_read: bool,
    pub allow_scoped_write: bool,
    pub allow_codex_da2_escalation: bool,
    pub allowed_target_paths: Vec<String>,
    pub extra_allowed_readonly_paths: Vec<String>,
    pub allow_bounded_verification_commands: bool,
    pub dynamic_grants: Arc<Mutex<DynamicTurnGrants>>,
    pub context_label: String,
    pub language_vi: bool,
}

impl NativeTurnPermissionPolicy {
    /// Strict read-only policy for Direct Free Chat and read-only orchestrated operations
    /// (`SurveyOrResearch`, `IndependentVerification`, `TechnicalReview`):
    /// allows in-workspace read/search/list (`OPT01–02`) and `OPT17` read-only git inspection;
    /// zero file writes or deletes.
    pub fn read_only_in_workspace(workspace_path: &str, context_label: &str, language_vi: bool) -> Self {
        Self {
            workspace_path: workspace_path.trim().to_string(),
            task_id: String::new(),
            operation_id: String::new(),
            allow_workspace_read: !workspace_path.trim().is_empty(),
            allow_scoped_write: false,
            allow_codex_da2_escalation: false,
            allowed_target_paths: Vec::new(),
            extra_allowed_readonly_paths: Vec::new(),
            allow_bounded_verification_commands: false,
            dynamic_grants: Arc::new(Mutex::new(DynamicTurnGrants::default())),
            context_label: context_label.to_string(),
            language_vi,
        }
    }

    /// Strict zero-workspace-access policy (e.g. isolated Sidecar Translator): declines every tool permission request.
    pub fn deny_all(context_label: &str, language_vi: bool) -> Self {
        Self {
            workspace_path: String::new(),
            task_id: String::new(),
            operation_id: String::new(),
            allow_workspace_read: false,
            allow_scoped_write: false,
            allow_codex_da2_escalation: false,
            allowed_target_paths: Vec::new(),
            extra_allowed_readonly_paths: Vec::new(),
            allow_bounded_verification_commands: false,
            dynamic_grants: Arc::new(Mutex::new(DynamicTurnGrants::default())),
            context_label: context_label.to_string(),
            language_vi,
        }
    }

    /// Authorized write-capable orchestrated step policy (`ImplementChange`, `ReviseImplementation`):
    /// allows in-workspace read/search/list, `OPT17` read-only Git inspection, AND single-use `"allow_once"`
    /// file create/edit/write strictly inside `allowed_target_paths` (plus any dynamic `DA2`/`DA3` grants)
    /// within `workspace_path`.
    pub fn authorized_scoped_write(
        workspace_path: &str,
        allowed_target_paths: Vec<String>,
        context_label: &str,
        language_vi: bool,
    ) -> Self {
        let valid_targets = !workspace_path.trim().is_empty()
            && !allowed_target_paths.is_empty()
            && paths_within_workspace(workspace_path, &allowed_target_paths);
        Self {
            workspace_path: workspace_path.trim().to_string(),
            task_id: String::new(),
            operation_id: String::new(),
            allow_workspace_read: !workspace_path.trim().is_empty(),
            allow_scoped_write: valid_targets,
            allow_codex_da2_escalation: false,
            allowed_target_paths: if valid_targets {
                allowed_target_paths
            } else {
                Vec::new()
            },
            extra_allowed_readonly_paths: Vec::new(),
            allow_bounded_verification_commands: false,
            dynamic_grants: Arc::new(Mutex::new(DynamicTurnGrants::default())),
            context_label: context_label.to_string(),
            language_vi,
        }
    }

    /// Scoped policy for final real-environment Workflow Acceptance Verification by Carbon:
    /// - Full read inside `workspace_path` + exact approved external read-only sample video paths.
    /// - Write ONLY inside `evidence_rel_dir` (e.g. `.bridge/evidence/<task_id>`), NEVER product source files.
    /// - Bounded verification commands allowed via single-use `allow_once` (hard DA4 still blocks destructive/git-write/remote/secret access).
    pub fn carbon_acceptance_verification(
        workspace_path: &str,
        task_id: &str,
        evidence_rel_dir: &str,
        extra_readonly_files: Vec<String>,
        language_vi: bool,
    ) -> Self {
        let clean_ev = evidence_rel_dir
            .trim()
            .replace('\\', "/")
            .trim_start_matches("./")
            .trim_end_matches('/')
            .to_string();
        let valid_ev = !workspace_path.trim().is_empty()
            && !clean_ev.is_empty()
            && paths_within_workspace(workspace_path, std::slice::from_ref(&clean_ev));
        Self {
            workspace_path: workspace_path.trim().to_string(),
            task_id: task_id.trim().to_string(),
            operation_id: format!("ACCEPT-{}", task_id.trim()),
            allow_workspace_read: !workspace_path.trim().is_empty(),
            allow_scoped_write: valid_ev,
            allow_codex_da2_escalation: false,
            allowed_target_paths: if valid_ev {
                vec![clean_ev]
            } else {
                Vec::new()
            },
            extra_allowed_readonly_paths: extra_readonly_files
                .into_iter()
                .map(|p| p.trim().to_string())
                .filter(|p| !p.is_empty() && !is_protected_da4_path(p))
                .collect(),
            allow_bounded_verification_commands: true,
            dynamic_grants: Arc::new(Mutex::new(DynamicTurnGrants::default())),
            context_label: "CarbonAcceptanceVerification".to_string(),
            language_vi,
        }
    }

    pub fn with_orchestrated_escalation(
        mut self,
        task_id: &str,
        operation_id: &str,
        allow_codex_da2_escalation: bool,
        dynamic_grants: Arc<Mutex<DynamicTurnGrants>>,
    ) -> Self {
        self.task_id = task_id.trim().to_string();
        self.operation_id = operation_id.trim().to_string();
        self.allow_codex_da2_escalation = allow_codex_da2_escalation;
        self.dynamic_grants = dynamic_grants;
        self
    }
}

/// Legacy two-state Tier 1 projection kept for existing Stage 3 contract tests.
#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcpPermissionDecision {
    SelectAllowOnce {
        option_id: String,
        activity_summary: String,
    },
    CancelSafely {
        reason: String,
    },
}

/// Full Stage 3.6 3-Tier evaluator outcome (`DA0 AllowOnce` | `DA0/DA4 Decline` | `EscalateToCodexDa2`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcpTier1PermissionDecision {
    AllowOnce {
        option_id: String,
        summary: String,
    },
    Decline {
        reject_option_id: Option<String>,
        summary: String,
        hard_da4: bool,
        blocked_record: BlockedToolRequestRecord,
    },
    EscalateToCodexDa2 {
        allow_option_id: String,
        reject_option_id: Option<String>,
        candidate: LivePermissionEscalationCandidate,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcpClassifiedToolCall {
    WorkspaceReadSearch {
        tool_label: String,
    },
    FileCreateOrModify {
        tool_label: String,
    },
    FileDelete {
        tool_label: String,
    },
    ExecuteCommand {
        tool_label: String,
        command_line: String,
        cwd: String,
    },
    DestructiveOrNetwork {
        tool_label: String,
    },
    UnknownOther {
        tool_label: String,
    },
}

/// Finds a single-use `allow_once` option ID in `params.options`, handling omitted or camelCase `kind`
/// while strictly rejecting any `*always*` option (`X.4 §8`, `Stage 3.6 §2.1.1`).
pub fn find_allow_once_option_id(params: &Value) -> Option<String> {
    let options = params
        .get("options")
        .or_else(|| params.get("permissionOptions"))
        .and_then(Value::as_array)?;

    // Pass 1: explicit `kind` matching `allow_once | allowOnce | allow-once`
    for opt in options {
        let kind = opt
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let raw_id = opt
            .get("optionId")
            .or_else(|| opt.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let id_low = raw_id.to_ascii_lowercase();
        if raw_id.is_empty() || kind.contains("always") || id_low.contains("always") {
            continue;
        }
        if matches!(kind.as_str(), "allow_once" | "allowonce" | "allow-once") {
            return Some(raw_id.to_string());
        }
    }

    // Pass 2: fallback when `kind` is omitted or generic, matching single-use allow option IDs
    for opt in options {
        let kind = opt
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let name_low = opt
            .get("name")
            .or_else(|| opt.get("label"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let raw_id = opt
            .get("optionId")
            .or_else(|| opt.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let id_low = raw_id.to_ascii_lowercase();
        if raw_id.is_empty()
            || kind.contains("always")
            || id_low.contains("always")
            || name_low.contains("always")
            || kind.contains("reject")
            || kind.contains("deny")
        {
            continue;
        }
        if matches!(
            id_low.as_str(),
            "allow_once" | "allow-once" | "allowonce" | "allow" | "accept" | "approve_once"
        ) || matches!(kind.as_str(), "allow" | "accept" | "approve_once")
        {
            return Some(raw_id.to_string());
        }
    }
    None
}

/// Finds a single-use `reject_once` option ID in `params.options` so declining a single tool call
/// does NOT trigger `CancelCascadeInvocation` (`"outcome": "cancelled"`) inside AGY ACP `1.5.30` (`Stage 3.6 §2.1.1`).
pub fn find_reject_once_option_id(params: &Value) -> Option<String> {
    let options = params
        .get("options")
        .or_else(|| params.get("permissionOptions"))
        .and_then(Value::as_array)?;

    // Pass 1: explicit `kind` matching `reject_once | rejectOnce | reject-once | deny_once`
    for opt in options {
        let kind = opt
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let raw_id = opt
            .get("optionId")
            .or_else(|| opt.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let id_low = raw_id.to_ascii_lowercase();
        if raw_id.is_empty() || kind.contains("always") || id_low.contains("always") {
            continue;
        }
        if matches!(
            kind.as_str(),
            "reject_once" | "rejectonce" | "reject-once" | "deny_once" | "denyonce"
        ) {
            return Some(raw_id.to_string());
        }
    }

    // Pass 2: fallback by `optionId` / `id` or `kind`
    for opt in options {
        let kind = opt
            .get("kind")
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let name_low = opt
            .get("name")
            .or_else(|| opt.get("label"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_ascii_lowercase();
        let raw_id = opt
            .get("optionId")
            .or_else(|| opt.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        let id_low = raw_id.to_ascii_lowercase();
        if raw_id.is_empty()
            || kind.contains("always")
            || id_low.contains("always")
            || name_low.contains("always")
        {
            continue;
        }
        if matches!(
            id_low.as_str(),
            "reject_once" | "reject-once" | "rejectonce" | "reject" | "deny" | "decline" | "opt-reject"
        ) || matches!(kind.as_str(), "reject" | "deny" | "decline")
        {
            return Some(raw_id.to_string());
        }
    }
    None
}

/// Builds the ACP `session/request_permission` result payload when declining a tool call:
/// prefers `selected(reject_once_id)` so the turn remains alive instead of cascade-cancelling (`Stage 3.6 §2.1.1`).
pub fn build_acp_decline_response(reject_option_id: Option<&str>) -> Value {
    match reject_option_id.map(str::trim).filter(|s| !s.is_empty()) {
        Some(opt_id) => json!({
            "outcome": {
                "outcome": "selected",
                "optionId": opt_id
            }
        }),
        None => json!({
            "outcome": {
                "outcome": "cancelled"
            }
        }),
    }
}

fn extract_raw_input_object(tool_call: &Value) -> Option<Value> {
    for key in ["rawInput", "input", "arguments", "args", "params"] {
        if let Some(sub) = tool_call.get(key) {
            if let Some(raw_str) = sub.as_str() {
                if let Ok(parsed) = serde_json::from_str::<Value>(raw_str) {
                    return Some(parsed);
                }
            } else if sub.is_object() {
                return Some(sub.clone());
            }
        }
    }
    None
}

fn extract_command_and_cwd(tool_call: &Value) -> (String, String) {
    let mut cmd = String::new();
    let mut cwd = String::new();

    for key in ["rawInput", "input", "arguments", "args", "params"] {
        if let Some(sub) = tool_call.get(key) {
            if let Some(raw_str) = sub.as_str() {
                if let Ok(parsed) = serde_json::from_str::<Value>(raw_str) {
                    if let Some(obj) = parsed.as_object() {
                        for ck in ["CommandLine", "commandLine", "command", "cmd"] {
                            if cmd.is_empty() {
                                if let Some(s) = obj.get(ck).and_then(Value::as_str) {
                                    cmd = s.trim().to_string();
                                }
                            }
                        }
                        for dk in ["Cwd", "cwd", "WorkingDirectory", "workingDirectory", "DirectoryPath", "directoryPath"] {
                            if cwd.is_empty() {
                                if let Some(s) = obj.get(dk).and_then(Value::as_str) {
                                    cwd = decode_clean_file_path(s);
                                }
                            }
                        }
                    }
                } else if cmd.is_empty() && !raw_str.trim().starts_with('{') {
                    cmd = raw_str.trim().to_string();
                }
            } else if let Some(obj) = sub.as_object() {
                for ck in ["CommandLine", "commandLine", "command", "cmd"] {
                    if cmd.is_empty() {
                        if let Some(s) = obj.get(ck).and_then(Value::as_str) {
                            cmd = s.trim().to_string();
                        }
                    }
                }
                for dk in ["Cwd", "cwd", "WorkingDirectory", "workingDirectory", "DirectoryPath", "directoryPath"] {
                    if cwd.is_empty() {
                        if let Some(s) = obj.get(dk).and_then(Value::as_str) {
                            cwd = decode_clean_file_path(s);
                        }
                    }
                }
            }
        }
    }
    if cmd.is_empty() {
        for ck in ["CommandLine", "commandLine", "command", "cmd"] {
            if let Some(s) = tool_call.get(ck).and_then(Value::as_str) {
                if !s.trim().is_empty() {
                    cmd = s.trim().to_string();
                    break;
                }
            }
        }
    }
    if cwd.is_empty() {
        for dk in ["Cwd", "cwd", "WorkingDirectory", "workingDirectory"] {
            if let Some(s) = tool_call.get(dk).and_then(Value::as_str) {
                if !s.trim().is_empty() {
                    cwd = decode_clean_file_path(s);
                    break;
                }
            }
        }
    }
    (cmd, cwd)
}

fn has_structured_edit_payload(raw_obj: Option<&Value>) -> bool {
    let Some(Value::Object(map)) = raw_obj else {
        return false;
    };
    let has_edit_key = [
        "Replacement",
        "ReplacementContent",
        "ReplacementChunks",
        "Edits",
        "CodeContent",
        "Patch",
        "replacement",
        "edits",
        "content",
    ]
    .iter()
    .any(|k| map.contains_key(*k));
    let has_target_key = [
        "TargetFile",
        "Path",
        "path",
        "file_path",
        "filePath",
        "AbsolutePath",
        "target_file",
    ]
    .iter()
    .any(|k| map.contains_key(*k));
    has_edit_key && has_target_key
}

/// Accurately classifies ACP `toolCall` including AGY ACP `1.5.30` `Step_Generic` (`kind: "other"`,
/// empty `name`, tool identifier in `title` or structured keys in `rawInput`) (`Stage 3.6 §2.1.2`).
pub fn classify_acp_tool_call(params: &Value) -> AcpClassifiedToolCall {
    let tool_call = params.get("toolCall").unwrap_or(params);
    let kind = tool_call
        .get("kind")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let name = tool_call
        .get("name")
        .or_else(|| tool_call.get("toolName"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let title = tool_call
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let title_low = title.to_ascii_lowercase();

    let leading_title_tok = title_low
        .split(|c: char| c.is_whitespace() || matches!(c, ':' | '(' | '`' | '[' | '/'))
        .find(|s| !s.is_empty())
        .unwrap_or("");
    let tool_token = if !name.is_empty() {
        name.as_str()
    } else {
        leading_title_tok
    };

    let display_label = if !name.is_empty() {
        name.clone()
    } else if !title.is_empty() {
        title.to_string()
    } else if !kind.is_empty() {
        kind.clone()
    } else {
        "tool".to_string()
    };

    let raw_obj = extract_raw_input_object(tool_call);
    let (cmd_line, cwd) = extract_command_and_cwd(tool_call);
    let has_cmd_key = !cmd_line.is_empty()
        || raw_obj.as_ref().and_then(Value::as_object).is_some_and(|m| {
            m.contains_key("CommandLine")
                || m.contains_key("commandLine")
                || m.contains_key("command")
                || m.contains_key("cmd")
        });

    // 1. Single-file deletion tool calls (gated strictly behind User DA3 confirmation + `.bridge/trash/` backup)
    if !has_cmd_key
        && (matches!(kind.as_str(), "delete" | "remove")
            || matches!(
                tool_token,
                "delete" | "delete_file" | "remove_file" | "unlink" | "rm"
            )
            || title_low.starts_with("delete ")
            || title_low.starts_with("deleting ")
            || title_low.starts_with("remove ")
            || title_low.starts_with("removing "))
    {
        return AcpClassifiedToolCall::FileDelete {
            tool_label: display_label,
        };
    }

    // 1b. Destructive move / rename / network fetch
    if matches!(
        kind.as_str(),
        "delete" | "remove" | "move" | "fetch" | "network"
    ) || matches!(
        tool_token,
        "delete_file"
            | "remove_file"
            | "rm"
            | "move_file"
            | "rename_file"
            | "web_fetch"
            | "http_request"
            | "search_web"
            | "read_url_content"
    ) || title_low.starts_with("delete ")
        || title_low.starts_with("remove ")
    {
        return AcpClassifiedToolCall::DestructiveOrNetwork {
            tool_label: display_label,
        };
    }

    // 2. Shell / Command execution (`ExecuteCommand` — inspected further by `DA4` vs `OPT17` vs `Codex DA2`)
    if matches!(
        kind.as_str(),
        "execute" | "command" | "shell" | "terminal"
    ) || matches!(
        tool_token,
        "run_command"
            | "execute_command"
            | "bash"
            | "sh"
            | "powershell"
            | "pwsh"
            | "cmd"
            | "shell"
            | "terminal"
            | "git"
            | "command_status"
            | "send_command_input"
    ) || has_cmd_key
        || title_low.starts_with("run ")
        || title_low.starts_with("execute ")
    {
        let effective_cmd = if !cmd_line.is_empty() {
            cmd_line
        } else if title_low.starts_with("run ") {
            title[4..].trim().to_string()
        } else if title_low.starts_with("execute ") {
            title[8..].trim().to_string()
        } else {
            String::new()
        };
        return AcpClassifiedToolCall::ExecuteCommand {
            tool_label: display_label,
            command_line: effective_cmd,
            cwd,
        };
    }

    // 3. Scoped file create / edit / write (`OPT04–06` + `Step_Generic` `edit_file`/`write_file`/etc.)
    let is_write = matches!(
        kind.as_str(),
        "edit" | "write" | "create" | "modify" | "patch"
    ) || matches!(
        tool_token,
        "edit"
            | "write"
            | "write_file"
            | "write_to_file"
            | "create_file"
            | "edit_file"
            | "replace_file_content"
            | "multi_replace_file_content"
            | "apply_patch"
            | "patch_file"
            | "insert_edit"
            | "str_replace_editor"
    ) || title_low.starts_with("write ")
        || title_low.starts_with("writing ")
        || title_low.starts_with("edit ")
        || title_low.starts_with("editing ")
        || title_low.starts_with("create ")
        || title_low.starts_with("creating ")
        || title_low.starts_with("patch ")
        || title_low.starts_with("patching ")
        || title_low.starts_with("update ")
        || title_low.starts_with("updating ")
        || title_low.starts_with("modify ")
        || title_low.starts_with("modifying ")
        || ((kind == "other" || kind.is_empty()) && has_structured_edit_payload(raw_obj.as_ref()));

    if is_write {
        return AcpClassifiedToolCall::FileCreateOrModify {
            tool_label: display_label,
        };
    }

    // 4. Safe workspace read / search / list (`OPT01–02`)
    let is_read = matches!(kind.as_str(), "read" | "search" | "list" | "view" | "think")
        || matches!(
            tool_token,
            "read"
                | "read_file"
                | "view_file"
                | "view_file_outline"
                | "view_code_item"
                | "grep_search"
                | "grep"
                | "ripgrep"
                | "search"
                | "find_by_name"
                | "list_dir"
                | "list_directory"
                | "ls"
                | "glob"
                | "search_files"
                | "read_notebook"
        )
        || title_low.starts_with("read ")
        || title_low.starts_with("view ")
        || title_low.starts_with("search ")
        || title_low.starts_with("list ");

    if is_read {
        return AcpClassifiedToolCall::WorkspaceReadSearch {
            tool_label: display_label,
        };
    }

    AcpClassifiedToolCall::UnknownOther {
        tool_label: display_label,
    }
}

fn percent_decode_utf8(input: &str) -> String {
    if !input.contains('%') {
        return input.to_string();
    }
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            let h1 = (bytes[i + 1] as char).to_digit(16);
            let h2 = (bytes[i + 2] as char).to_digit(16);
            if let (Some(d1), Some(d2)) = (h1, h2) {
                out.push(((d1 << 4) | d2) as u8);
                i += 3;
                continue;
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Decodes `file:///C:/...`, `file://localhost/C:/...`, leading `/C:/...`, and `%XX` UTF-8 URI sequences (`Stage 3.6 §2.1.2`).
pub fn decode_clean_file_path(raw: &str) -> String {
    let mut s = raw.trim();
    if s.is_empty() {
        return String::new();
    }
    let low = s.to_ascii_lowercase();
    if low.starts_with("file://localhost/") {
        s = &s["file://localhost/".len()..];
    } else if low.starts_with("file:///") {
        s = &s["file:///".len()..];
    } else if low.starts_with("file://") {
        s = &s["file://".len()..];
    }
    let mut decoded = percent_decode_utf8(s);
    // Strip leading `/` on Windows drive paths like `/C:/foo/bar.rs`
    if decoded.len() >= 3
        && decoded.as_bytes()[0] == b'/'
        && decoded.as_bytes()[1].is_ascii_alphabetic()
        && decoded.as_bytes()[2] == b':'
    {
        decoded.remove(0);
    }
    decoded.trim().to_string()
}

fn push_unique_clean_path(out: &mut Vec<String>, raw: &str) {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.len() > 520
        || trimmed.contains('\n')
        || trimmed.contains('\r')
    {
        return;
    }
    let low = trimmed.to_ascii_lowercase();
    if low.starts_with("http://") || low.starts_with("https://") {
        return;
    }
    let clean = decode_clean_file_path(trimmed);
    if !clean.is_empty()
        && clean.len() <= 520
        && !clean.contains('\n')
        && !clean.contains('\r')
        && !out.contains(&clean)
    {
        out.push(clean);
    }
}

fn collect_paths_from_raw_input(val: &Value, out: &mut Vec<String>) {
    match val {
        Value::Object(map) => {
            for (k, v) in map {
                let kl = k.to_ascii_lowercase();
                // Explicitly skip non-path text / edit-chunk content keys (`Stage 3.7 §1.2`)
                // so `Edits: [{ "Target": "...", "Replacement": "..." }]` or single-edit
                // `"Target"` / `"Replacement"` / `"ReplacementChunks"` text blocks are NEVER
                // mistaken for out-of-workspace filesystem paths!
                let is_non_path_text_or_edit_key = matches!(
                    kl.as_str(),
                    "target"
                        | "source"
                        | "target_content"
                        | "targetcontent"
                        | "replacement"
                        | "replacement_content"
                        | "replacementcontent"
                        | "old_string"
                        | "oldstring"
                        | "new_string"
                        | "newstring"
                        | "old_text"
                        | "new_text"
                        | "content"
                        | "code_content"
                        | "codecontent"
                        | "patch"
                        | "diff"
                        | "edits"
                        | "replacement_chunks"
                        | "replacementchunks"
                        | "chunks"
                        | "prompt"
                        | "message"
                        | "query"
                        | "pattern"
                );
                if is_non_path_text_or_edit_key {
                    continue;
                }
                let is_path_key = matches!(
                    kl.as_str(),
                    "path"
                        | "file_path"
                        | "filepath"
                        | "target_file"
                        | "targetfile"
                        | "absolute_path"
                        | "absolutepath"
                        | "search_path"
                        | "searchpath"
                        | "search_directory"
                        | "searchdirectory"
                        | "directory"
                        | "directorypath"
                        | "directory_path"
                        | "dir"
                        | "uri"
                        | "url"
                        | "file"
                        | "destination"
                        | "dest"
                        | "old_path"
                        | "new_path"
                        | "old_file_path"
                        | "new_file_path"
                );
                let is_path_array_key = matches!(
                    kl.as_str(),
                    "paths" | "files" | "target_paths" | "search_paths" | "locations"
                );
                if is_path_key {
                    if let Some(s) = v.as_str() {
                        push_unique_clean_path(out, s);
                    }
                } else if is_path_array_key {
                    if let Some(arr) = v.as_array() {
                        for item in arr {
                            if let Some(s) = item.as_str() {
                                push_unique_clean_path(out, s);
                            } else {
                                collect_paths_from_raw_input(item, out);
                            }
                        }
                    }
                } else if v.is_object() || v.is_array() {
                    collect_paths_from_raw_input(v, out);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                collect_paths_from_raw_input(item, out);
            }
        }
        _ => {}
    }
}

pub fn extract_acp_tool_target_paths(tool_call: &Value) -> Vec<String> {
    let tc = tool_call.get("toolCall").unwrap_or(tool_call);
    let mut paths = Vec::new();
    if let Some(locs) = tc.get("locations").and_then(Value::as_array) {
        for loc in locs {
            if let Some(s) = loc.as_str() {
                push_unique_clean_path(&mut paths, s);
            } else if let Some(p) = loc
                .get("path")
                .or_else(|| loc.get("uri"))
                .or_else(|| loc.get("url"))
                .or_else(|| loc.get("filePath"))
                .and_then(Value::as_str)
            {
                push_unique_clean_path(&mut paths, p);
            }
        }
    }
    for key in ["rawInput", "input", "arguments", "args", "params"] {
        if let Some(sub) = tc.get(key) {
            if let Some(raw_json_str) = sub.as_str() {
                if let Ok(parsed_sub) = serde_json::from_str::<Value>(raw_json_str) {
                    collect_paths_from_raw_input(&parsed_sub, &mut paths);
                }
            } else {
                collect_paths_from_raw_input(sub, &mut paths);
            }
        }
    }
    if paths.is_empty() {
        for direct_key in [
            "path",
            "Path",
            "filePath",
            "file_path",
            "filepath",
            "TargetFile",
            "targetFile",
            "target_file",
            "AbsolutePath",
            "absolutePath",
            "DirectoryPath",
            "directoryPath",
            "SearchDirectory",
            "searchDirectory",
            "SearchPath",
            "uri",
            "url",
        ] {
            if let Some(s) = tc.get(direct_key).and_then(Value::as_str) {
                push_unique_clean_path(&mut paths, s);
            }
        }
    }
    paths
}

fn normalize_workspace_rel_file(workspace_path: &str, raw_path: &str) -> Result<String, String> {
    let ws_trim = workspace_path.trim();
    if ws_trim.is_empty() {
        return Err("Thư mục dự án trống.".into());
    }
    let clean = decode_clean_file_path(raw_path);
    if clean.is_empty() {
        return Err("Đường dẫn tệp trống.".into());
    }
    if !paths_within_workspace(ws_trim, std::slice::from_ref(&clean)) {
        return Err(format!("Đường dẫn '{}' nằm ngoài thư mục dự án.", clean));
    }
    if is_protected_da4_path(&clean) {
        return Err(format!(
            "[DA4] Không được phép xóa tệp bí mật/nội bộ .git: '{}'.",
            clean
        ));
    }
    let ws_root = Path::new(ws_trim);
    let full = if Path::new(&clean).is_absolute() {
        PathBuf::from(&clean)
    } else {
        ws_root.join(&clean)
    };
    let rel = if let Ok(r) = full.strip_prefix(ws_root) {
        r.to_string_lossy().replace('\\', "/")
    } else if let (Ok(c_ws), Ok(c_full)) = (std::fs::canonicalize(ws_root), std::fs::canonicalize(&full)) {
        c_full
            .strip_prefix(&c_ws)
            .map(|r| r.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| clean.replace('\\', "/"))
    } else {
        clean.replace('\\', "/")
    };
    let rel_clean = rel
        .trim()
        .trim_start_matches("./")
        .trim_matches('/')
        .to_string();
    let rel_low = rel_clean.to_ascii_lowercase();
    if rel_clean.is_empty()
        || rel_low == "."
        || rel_low == ".bridge"
        || rel_low.starts_with(".bridge/")
    {
        return Err(format!(
            "Đường dẫn '{}' không hợp lệ hoặc nằm trong '.bridge/'.",
            raw_path
        ));
    }
    if full.is_dir() {
        return Err(format!(
            "[DA4] Chỉ cho phép xóa tệp lẻ, không được xóa thư mục '{}'.",
            rel_clean
        ));
    }
    Ok(rel_clean)
}

fn ensure_bridge_dir_in_git_info_exclude(ws_root: &Path) {
    let info_dir = ws_root.join(".git").join("info");
    if !info_dir.is_dir() {
        return;
    }
    let exclude_path = info_dir.join("exclude");
    let current = std::fs::read_to_string(&exclude_path).unwrap_or_default();
    let already_excluded = current.lines().any(|line| {
        let t = line.trim();
        matches!(t, ".bridge/" | ".bridge" | "/.bridge/" | "/.bridge")
    });
    if already_excluded {
        return;
    }
    let mut updated = current;
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    updated.push_str("\n# Bridge V2 local trash/backup storage\n.bridge/\n");
    let _ = std::fs::write(&exclude_path, updated);
}

/// Copies existing workspace file(s) byte-for-byte into `<workspace>/.bridge/trash/<safe_task_id>/<rel>`
/// before deletion is authorized. Fail-closed: returns `Err(...)` if any existing file cannot be backed up.
pub fn backup_workspace_files_to_bridge_trash(
    workspace_path: &str,
    task_id: &str,
    target_paths: &[String],
) -> Result<Vec<String>, String> {
    let ws_trim = workspace_path.trim();
    if ws_trim.is_empty() {
        return Err("Thư mục dự án trống — không thể sao lưu trước khi xóa.".into());
    }
    let ws_root = Path::new(ws_trim);
    if !ws_root.exists() || !ws_root.is_dir() {
        return Err(format!("Không tìm thấy thư mục dự án '{}'.", ws_trim));
    }
    if target_paths.is_empty() {
        return Err("Danh sách tệp cần xóa/sao lưu đang trống.".into());
    }

    ensure_bridge_dir_in_git_info_exclude(ws_root);

    let safe_tid: String = if task_id.trim().is_empty() {
        "manual".to_string()
    } else {
        task_id
            .trim()
            .chars()
            .map(|c| {
                if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                    c
                } else {
                    '_'
                }
            })
            .collect()
    };

    let mut backed_up: Vec<String> = Vec::new();
    for raw in target_paths {
        let rel = normalize_workspace_rel_file(ws_trim, raw)?;
        let full = ws_root.join(&rel);
        if !full.exists() {
            continue;
        }
        if full.is_dir() {
            return Err(format!(
                "[DA4] Chỉ cho phép xóa tệp lẻ, không được xóa thư mục '{}'.",
                rel
            ));
        }
        if !full.is_file() {
            continue;
        }
        let dest = ws_root
            .join(".bridge")
            .join("trash")
            .join(&safe_tid)
            .join(&rel);
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "Không thể tạo thư mục sao lưu '{}': {}",
                    parent.display(),
                    e
                )
            })?;
        }
        if dest.is_file() {
            let live_bytes = std::fs::read(&full)
                .map_err(|e| format!("Không thể đọc tệp gốc '{}' để sao lưu: {}", rel, e))?;
            let existing_bytes = std::fs::read(&dest).unwrap_or_default();
            if live_bytes != existing_bytes {
                let fname = dest
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("backup");
                let bak_dest = dest.with_file_name(format!(
                    "{}.bak_{}",
                    fname,
                    chrono::Utc::now().timestamp_millis()
                ));
                std::fs::copy(&full, &bak_dest).map_err(|e| {
                    format!(
                        "Không thể sao lưu phiên bản cập nhật '{}' vào .bridge/trash: {}",
                        rel, e
                    )
                })?;
            }
        } else {
            std::fs::copy(&full, &dest).map_err(|e| {
                format!(
                    "Không thể sao lưu '{}' vào .bridge/trash trước khi xóa: {}",
                    rel, e
                )
            })?;
        }
        backed_up.push(rel);
    }
    Ok(backed_up)
}

/// Inspects a shell command for single-file deletion verbs (`Remove-Item`, `ri`, `rm`, `del`, `erase`, `unlink`).
/// - Returns `Ok(None)` when no deletion verb is present.
/// - Returns `Ok(Some(rel_paths))` ONLY when every segment deletes explicit non-wildcard, non-directory,
///   non-protected workspace file(s).
/// - Returns `Err(reason)` for recursive/directory/wildcard/chained deletion commands (`DA4` hard block).
pub fn extract_single_file_delete_command_targets(
    workspace_path: &str,
    command_line: &str,
) -> Result<Option<Vec<String>>, String> {
    let cmd_trim = command_line.trim();
    if cmd_trim.is_empty() {
        return Ok(None);
    }
    let delete_verbs = [
        "remove-item",
        "ri",
        "rm",
        "del",
        "erase",
        "unlink",
        "rmdir",
        "rd",
    ];
    let segments: Vec<&str> = cmd_trim
        .split(|c| matches!(c, ';' | '\n' | '\r'))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect();
    if segments.is_empty() {
        return Ok(None);
    }

    let mut delete_seg_count = 0usize;
    let mut non_delete_seg_count = 0usize;
    let mut targets: Vec<String> = Vec::new();

    for seg in &segments {
        let toks = tokenize_simple_command(seg);
        if toks.is_empty() {
            continue;
        }
        let prog = Path::new(&toks[0])
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or(toks[0].as_str())
            .to_ascii_lowercase();
        if !delete_verbs.contains(&prog.as_str()) {
            non_delete_seg_count += 1;
            continue;
        }
        delete_seg_count += 1;
        if seg.contains('|') || seg.contains('>') || seg.contains('<') || seg.contains('&') {
            return Err(
                "[DA4] Lệnh xóa ghép toán tử shell (pipe/redirect/&&) bị chặn an toàn — chỉ cho phép lệnh xóa tệp lẻ rõ ràng."
                    .into(),
            );
        }
        if matches!(prog.as_str(), "rmdir" | "rd") {
            return Err(
                "[DA4] Lệnh xóa thư mục (rmdir/rd) bị cấm cứng — chỉ cho phép xóa tệp lẻ cụ thể."
                    .into(),
            );
        }

        let mut i = 1usize;
        let mut after_double_dash = false;
        while i < toks.len() {
            let tok = toks[i].trim();
            let low = tok.to_ascii_lowercase();
            if !after_double_dash && tok == "--" {
                after_double_dash = true;
                i += 1;
                continue;
            }
            if !after_double_dash && (tok.starts_with('-') || (matches!(prog.as_str(), "del" | "erase") && tok.starts_with('/'))) {
                if matches!(low.as_str(), "-path" | "-literalpath") {
                    i += 1;
                    if i >= toks.len() {
                        return Err("[DA4] Lệnh xóa thiếu đường dẫn sau tham số -Path/-LiteralPath.".into());
                    }
                    let val = toks[i].trim();
                    for item in val.split(',').map(str::trim).filter(|s| !s.is_empty()) {
                        if item.contains('*') || item.contains('?') {
                            return Err(format!(
                                "[DA4] Cấm xóa theo ký tự đại diện (wildcard): '{}'.",
                                item
                            ));
                        }
                        let rel = normalize_workspace_rel_file(workspace_path, item)?;
                        if !targets.contains(&rel) {
                            targets.push(rel);
                        }
                    }
                    i += 1;
                    continue;
                }
                if low == "-erroraction" || low == "-ea" {
                    i += 2;
                    continue;
                }
                if matches!(low.as_str(), "-force" | "-f") {
                    i += 1;
                    continue;
                }
                return Err(format!(
                    "[DA4] Cờ/tùy chọn xóa '{}' không được phép (cấm xóa đệ quy, xóa thư mục hoặc lọc hàng loạt).",
                    tok
                ));
            }
            if tok.contains('*') || tok.contains('?') {
                return Err(format!(
                    "[DA4] Cấm xóa theo ký tự đại diện (wildcard): '{}'.",
                    tok
                ));
            }
            let rel = normalize_workspace_rel_file(workspace_path, tok)?;
            if !targets.contains(&rel) {
                targets.push(rel);
            }
            i += 1;
        }
    }

    if delete_seg_count == 0 {
        return Ok(None);
    }
    if non_delete_seg_count > 0 {
        return Err(
            "[DA4] Lệnh ghép trộn lệnh xóa với lệnh khác bị chặn an toàn — hãy tách riêng lệnh xóa tệp lẻ."
                .into(),
        );
    }
    if targets.is_empty() {
        return Err("[DA4] Lệnh xóa không chỉ rõ đường dẫn tệp cụ thể.".into());
    }
    Ok(Some(targets))
}

/// Checks if a path touches a `DA4` protected secret, credential, token, or `.git/` internal file (`Stage 3.6 §2.1.3`).
pub fn is_protected_da4_path(path_str: &str) -> bool {
    let norm = path_str.trim().replace('\\', "/").to_ascii_lowercase();
    if norm.is_empty() {
        return false;
    }
    // `.git/` internal metadata/hooks/config/index (never touch directly!)
    if norm == ".git"
        || norm.starts_with(".git/")
        || norm.ends_with("/.git")
        || norm.contains("/.git/")
    {
        return true;
    }
    let base = norm.rsplit('/').next().unwrap_or(norm.as_str());
    if base == ".env" {
        return true;
    }
    if base.starts_with(".env.")
        && !matches!(
            base,
            ".env.example" | ".env.sample" | ".env.template"
        )
    {
        return true;
    }
    base == "id_rsa"
        || base == "id_ed25519"
        || base == "auth.json"
        || base == "session.enc"
        || base.ends_with("_kenh.json")
        || base == "_kenh.json"
        || base.ends_with(".pem")
        || base.ends_with(".key")
        || base.ends_with(".pfx")
        || base.ends_with(".p12")
        || base.ends_with(".token")
        || base.ends_with(".sbs")
        || base.contains("credentials")
        || base.contains("secret")
}

fn tokenize_simple_command(cmd: &str) -> Vec<String> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    let chars: Vec<char> = cmd.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                cur.push(ch);
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch.is_whitespace() {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
        } else {
            cur.push(ch);
        }
        i += 1;
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    tokens
}

pub fn normalize_command_fingerprint(cmd: &str) -> String {
    tokenize_simple_command(cmd).join(" ")
}

fn contains_shell_operator_or_subshell(cmd: &str) -> bool {
    if cmd.contains('\n') || cmd.contains('\r') {
        return true;
    }
    let mut quote: Option<char> = None;
    let chars: Vec<char> = cmd.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let ch = chars[i];
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            }
            // Even inside double quotes, `$()` or `` ` `` or `%VAR%` in cmd/ps/bash can expand!
            if matches!(ch, '`') {
                return true;
            }
            if ch == '$' && i + 1 < chars.len() && chars[i + 1] == '(' {
                return true;
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if matches!(ch, ';' | '|' | '>' | '<' | '`' | '%' | '&') {
            return true;
        } else if ch == '$' && i + 1 < chars.len() && chars[i + 1] == '(' {
            return true;
        }
        i += 1;
    }
    quote.is_some()
}

fn is_approved_extra_readonly_path(candidate: &str, extra_readonly_paths: &[String]) -> bool {
    if extra_readonly_paths.is_empty() || is_protected_da4_path(candidate) {
        return false;
    }
    let norm = |s: &str| -> String {
        s.trim()
            .trim_matches(|c| matches!(c, '"' | '\''))
            .replace('/', "\\")
            .to_ascii_lowercase()
    };
    let cand_norm = norm(candidate);
    if cand_norm.is_empty() || cand_norm.contains("..") {
        return false;
    }
    extra_readonly_paths.iter().any(|allowed| norm(allowed) == cand_norm)
}

/// Hard `DA4` prohibited boundary check — non-overridable by `Codex (DA2)` or dynamic grants (`Stage 3.6 §2.1.3`)!
/// Returns `Some(reason)` when the action is unconditionally prohibited (`HardDenyDa4`).
pub fn check_hard_da4_prohibition(
    workspace_path: &str,
    extracted_paths: &[String],
    command_line: &str,
    cwd: &str,
    language_vi: bool,
) -> Option<String> {
    check_hard_da4_prohibition_ext(workspace_path, extracted_paths, command_line, cwd, &[], language_vi)
}

pub fn check_hard_da4_prohibition_ext(
    workspace_path: &str,
    extracted_paths: &[String],
    command_line: &str,
    cwd: &str,
    extra_readonly_paths: &[String],
    language_vi: bool,
) -> Option<String> {
    let ws = workspace_path.trim();

    // 1. Check `cwd` workspace containment if present
    if !cwd.trim().is_empty() {
        if ws.is_empty() || !paths_within_workspace(ws, &[cwd.trim().to_string()]) {
            return Some(if language_vi {
                format!(
                    "[DA4 · GOV-G04] Đã chặn thư mục thực thi (cwd) nằm ngoài không gian dự án: '{}'.",
                    cwd
                )
            } else {
                format!(
                    "[DA4 · GOV-G04] Blocked out-of-workspace working directory (cwd): '{}'.",
                    cwd
                )
            });
        }
    }

    // 2. Check extracted paths for workspace escape & protected secret / `.git/` paths
    if !extracted_paths.is_empty() {
        if !ws.is_empty() {
            let disallowed_outside: Vec<&String> = extracted_paths
                .iter()
                .filter(|p| {
                    !paths_within_workspace(ws, std::slice::from_ref(*p))
                        && !is_approved_extra_readonly_path(p, extra_readonly_paths)
                })
                .collect();
            if !disallowed_outside.is_empty() {
                return Some(if language_vi {
                    format!(
                        "[DA4 · GOV-G04] Đã chặn truy cập đường dẫn vượt ra ngoài thư mục dự án: {:?}.",
                        extracted_paths
                    )
                } else {
                    format!(
                        "[DA4 · GOV-G04] Blocked path(s) escaping project workspace boundary: {:?}.",
                        extracted_paths
                    )
                });
            }
        }
        if let Some(secret_p) = extracted_paths.iter().find(|p| is_protected_da4_path(p)) {
            return Some(if language_vi {
                format!(
                    "[DA4] Đã chặn truy cập tệp bí mật / thông tin xác thực / nội bộ .git được bảo vệ: '{}'.",
                    secret_p
                )
            } else {
                format!(
                    "[DA4] Blocked access to protected secret/credential/.git path: '{}'.",
                    secret_p
                )
            });
        }
    }

    // 3. Inspect command line if present
    let cmd_trim = command_line.trim();
    if !cmd_trim.is_empty() {
        let low = format!(" {} ", cmd_trim.to_ascii_lowercase());

        // Destructive OS / process / exfiltration patterns
        let prohibited_substrings = [
            "rm -rf",
            "rm -fr",
            "remove-item -recurse",
            "remove-item -r ",
            "del /s",
            "rmdir /s",
            "rd /s",
            "format ",
            "diskpart",
            "reg delete",
            "stop-process",
            "taskkill",
            "shutdown",
            "restart-computer",
            "invoke-webrequest -method post",
            "invoke-restmethod -method post",
            "curl -x post",
            "curl -d ",
            "curl --data",
            " scp ",
            " ssh ",
        ];
        if let Some(hit) = prohibited_substrings.iter().find(|pat| low.contains(*pat)) {
            return Some(if language_vi {
                format!(
                    "[DA4] Đã chặn cứng lệnh phá hủy / tiến trình / truyền dữ liệu ngoài phạm vi ('{}').",
                    hit.trim()
                )
            } else {
                format!(
                    "[DA4] Hard-blocked destructive/process/network shell operation ('{}').",
                    hit.trim()
                )
            });
        }

        // Tokenize across shell separators (`;`, `|`, `&`, newlines) to catch chained git or secret touches
        for segment in cmd_trim.split(|c| matches!(c, ';' | '|' | '&' | '\n' | '\r')) {
            let toks = tokenize_simple_command(segment);
            if toks.is_empty() {
                continue;
            }
            for tok in &toks {
                let clean_tok = tok.trim_matches(|c| matches!(c, '"' | '\'' | '(' | ')'));
                if clean_tok.is_empty() || clean_tok.starts_with('-') {
                    continue;
                }
                if is_protected_da4_path(clean_tok) {
                    return Some(if language_vi {
                        format!(
                            "[DA4] Đã chặn lệnh tham chiếu tới tệp bí mật/khóa bảo vệ '{}'.",
                            clean_tok
                        )
                    } else {
                        format!(
                            "[DA4] Blocked command referencing protected secret/.git path '{}'.",
                            clean_tok
                        )
                    });
                }
                // Check explicit traversal `..` or absolute out-of-workspace path tokens
                let looks_like_path = clean_tok.contains("..")
                    || (clean_tok.len() >= 3
                        && clean_tok.as_bytes()[0].is_ascii_alphabetic()
                        && clean_tok.as_bytes()[1] == b':'
                        && matches!(clean_tok.as_bytes()[2], b'\\' | b'/'))
                    || clean_tok.starts_with("\\\\");
                if looks_like_path
                    && !ws.is_empty()
                    && !paths_within_workspace(ws, &[clean_tok.to_string()])
                    && !is_approved_extra_readonly_path(clean_tok, extra_readonly_paths)
                {
                    return Some(if language_vi {
                        format!(
                            "[DA4 · GOV-G04] Đã chặn tham số lệnh trỏ ra ngoài thư mục dự án: '{}'.",
                            clean_tok
                        )
                    } else {
                        format!(
                            "[DA4 · GOV-G04] Blocked command argument escaping project workspace: '{}'.",
                            clean_tok
                        )
                    });
                }
            }

            // Check prohibited Git write / history / remote subcommands (`GOV-G06`, `DA4`)
            let prog = Path::new(&toks[0])
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(toks[0].as_str())
                .to_ascii_lowercase();
            if prog == "git" {
                // Find first non-flag git subcommand (skipping `-C <dir>`, `--no-pager`, `-c k=v`)
                let mut idx = 1;
                let mut subcmd = String::new();
                while idx < toks.len() {
                    let t = toks[idx].as_str();
                    if matches!(t, "-C" | "-c" | "--git-dir" | "--work-tree") {
                        if t == "-C" && idx + 1 < toks.len() && !ws.is_empty() {
                            if !paths_within_workspace(ws, &[toks[idx + 1].clone()]) {
                                return Some(if language_vi {
                                    format!(
                                        "[DA4 · GOV-G04] Đã chặn `git -C` ngoài thư mục dự án: '{}'.",
                                        toks[idx + 1]
                                    )
                                } else {
                                    format!(
                                        "[DA4 · GOV-G04] Blocked `git -C` outside workspace: '{}'.",
                                        toks[idx + 1]
                                    )
                                });
                            }
                        }
                        idx += 2;
                        continue;
                    }
                    if t.starts_with('-') {
                        idx += 1;
                        continue;
                    }
                    subcmd = t.to_ascii_lowercase();
                    break;
                }
                let prohibited_git = matches!(
                    subcmd.as_str(),
                    "push"
                        | "pull"
                        | "fetch"
                        | "commit"
                        | "add"
                        | "stage"
                        | "reset"
                        | "clean"
                        | "checkout"
                        | "switch"
                        | "restore"
                        | "rebase"
                        | "merge"
                        | "cherry-pick"
                        | "stash"
                        | "tag"
                        | "remote"
                        | "am"
                        | "apply"
                        | "rm"
                        | "mv"
                ) || (subcmd == "branch"
                    && toks[idx + 1..].iter().any(|a| {
                        matches!(
                            a.as_str(),
                            "-d" | "-D" | "-m" | "-M" | "--delete" | "--move"
                        )
                    }));
                if prohibited_git {
                    return Some(if language_vi {
                        format!(
                            "[DA4 · GOV-G06] Đã chặn cứng lệnh Git thay đổi lịch sử / chỉ mục / remote (`git {}`). Agent không được tự ý ghi Git.",
                            subcmd
                        )
                    } else {
                        format!(
                            "[DA4 · GOV-G06] Hard-blocked mutating/remote Git subcommand (`git {}`).",
                            subcmd
                        )
                    });
                }
            }
        }
    }

    None
}

/// Deterministic `OPT17` Read-Only Git / Workspace Inspection Fast-Path (`0` tokens, instant `allow_once`, `Stage 3.6 §2.1.4`).
pub fn is_safe_opt17_readonly_command(
    workspace_path: &str,
    command_line: &str,
    cwd: &str,
) -> bool {
    let ws = workspace_path.trim();
    if ws.is_empty() {
        return false;
    }
    if !cwd.trim().is_empty() && !paths_within_workspace(ws, &[cwd.trim().to_string()]) {
        return false;
    }
    let cmd = command_line.trim();
    if cmd.is_empty() || contains_shell_operator_or_subshell(cmd) {
        return false;
    }
    let toks = tokenize_simple_command(cmd);
    if toks.len() < 2 {
        return false;
    }
    let prog = Path::new(&toks[0])
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or(toks[0].as_str())
        .to_ascii_lowercase();
    if prog != "git" {
        return false;
    }

    let mut idx = 1;
    while idx < toks.len() {
        let t = toks[idx].as_str();
        if t == "--no-pager" {
            idx += 1;
            continue;
        }
        if t == "-C" {
            if idx + 1 >= toks.len() || !paths_within_workspace(ws, &[toks[idx + 1].clone()]) {
                return false;
            }
            idx += 2;
            continue;
        }
        break;
    }
    if idx >= toks.len() {
        return false;
    }

    let subcmd = toks[idx].to_ascii_lowercase();
    let args = &toks[idx + 1..];

    // Reject any file-writing / external-exec git flags across all read subcommands
    for a in args {
        let al = a.to_ascii_lowercase();
        if al == "--output"
            || al.starts_with("--output=")
            || al == "-o"
            || al == "--ext-diff"
            || al == "--textconv"
            || al.starts_with("--exec=")
        {
            return false;
        }
    }

    let check_trailing_paths = |slice: &[String]| -> bool {
        let mut after_double_dash = false;
        for tok in slice {
            if tok == "--" {
                after_double_dash = true;
                continue;
            }
            if after_double_dash || (!tok.starts_with('-') && (tok.contains('/') || tok.contains('\\') || tok.contains(".."))) {
                if !paths_within_workspace(ws, &[tok.clone()]) || is_protected_da4_path(tok) {
                    return false;
                }
            }
        }
        true
    };

    match subcmd.as_str() {
        "status" => {
            for a in args {
                if a == "--" {
                    break;
                }
                if a.starts_with('-')
                    && !matches!(
                        a.as_str(),
                        "--short" | "-s" | "--porcelain" | "--porcelain=v1" | "--porcelain=v2" | "--branch" | "-b" | "-u" | "-uno" | "-uall"
                    )
                    && !a.starts_with("--untracked-files=")
                {
                    return false;
                }
            }
            check_trailing_paths(args)
        }
        "diff" => {
            for a in args {
                if a == "--" {
                    break;
                }
                if a.starts_with('-')
                    && !matches!(
                        a.as_str(),
                        "--check"
                            | "--stat"
                            | "--numstat"
                            | "--shortstat"
                            | "--name-only"
                            | "--name-status"
                            | "--cached"
                            | "--staged"
                            | "--no-color"
                            | "--minimal"
                            | "-w"
                            | "--ignore-all-space"
                    )
                    && !a.starts_with("-U")
                    && !a.starts_with("--unified=")
                {
                    return false;
                }
            }
            check_trailing_paths(args)
        }
        "log" => {
            let mut i = 0;
            while i < args.len() {
                let a = args[i].as_str();
                if a == "--" {
                    break;
                }
                if matches!(a, "-n" | "--max-count") {
                    if i + 1 >= args.len() || args[i + 1].parse::<u32>().is_err() {
                        return false;
                    }
                    i += 2;
                    continue;
                }
                if a.starts_with('-') {
                    let ok_flag = matches!(
                        a,
                        "--oneline" | "--stat" | "--name-only" | "--name-status" | "-p" | "--graph" | "--decorate" | "--no-merges"
                    ) || a.starts_with("--max-count=")
                        || a.starts_with("--grep=")
                        || a.starts_with("--pretty=")
                        || a.starts_with("--format=")
                        || (a.len() > 1 && a[1..].chars().all(|c| c.is_ascii_digit()));
                    if !ok_flag {
                        return false;
                    }
                }
                i += 1;
            }
            check_trailing_paths(args)
        }
        "show" => {
            for a in args {
                if a == "--" {
                    break;
                }
                if a.starts_with('-')
                    && !matches!(
                        a.as_str(),
                        "--stat" | "--name-only" | "--name-status" | "--oneline" | "--no-patch" | "-s"
                    )
                    && !a.starts_with("--pretty=")
                    && !a.starts_with("--format=")
                {
                    return false;
                }
            }
            check_trailing_paths(args)
        }
        "rev-parse" => {
            args.iter().all(|a| {
                matches!(
                    a.as_str(),
                    "--short"
                        | "HEAD"
                        | "--show-toplevel"
                        | "--abbrev-ref"
                        | "--verify"
                        | "--is-inside-work-tree"
                        | "--git-dir"
                ) || a.starts_with("--short=")
            })
        }
        _ => false,
    }
}

/// Hashes any existing workspace files/scripts referenced by `extracted_paths` or `command_line` tokens
/// so Tier 2 `Codex (DA2)` grants stay cryptographically bound to script contents (`BSD07`, `PDR05`).
pub fn compute_referenced_workspace_file_sha256(
    workspace_path: &str,
    extracted_paths: &[String],
    command_line: &str,
) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let ws_trim = workspace_path.trim();
    if ws_trim.is_empty() {
        return map;
    }
    let ws_root = Path::new(ws_trim);
    if !ws_root.exists() {
        return map;
    }

    let mut candidates: Vec<String> = extracted_paths.to_vec();
    for tok in tokenize_simple_command(command_line) {
        let clean = tok
            .trim_matches(|c| matches!(c, '"' | '\'' | '(' | ')' | ','))
            .to_string();
        if !clean.is_empty() && !clean.starts_with('-') && !candidates.contains(&clean) {
            candidates.push(clean);
        }
    }

    for cand in candidates {
        if !paths_within_workspace(ws_trim, std::slice::from_ref(&cand))
            || is_protected_da4_path(&cand)
        {
            continue;
        }
        let full = if Path::new(&cand).is_absolute() {
            PathBuf::from(&cand)
        } else {
            ws_root.join(&cand)
        };
        if full.is_file() {
            if let Ok(bytes) = std::fs::read(&full) {
                let rel_key = full
                    .strip_prefix(ws_root)
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_else(|_| cand.replace('\\', "/"));
                map.insert(rel_key, sha256_bytes(&bytes));
            }
        }
    }
    map
}

pub fn build_permission_candidate_fingerprint(
    action_class: &str,
    command_line: &str,
    extracted_paths: &[String],
    referenced_sha256: &BTreeMap<String, String>,
) -> String {
    let mut norm_paths: Vec<String> = extracted_paths
        .iter()
        .map(|p| p.replace('\\', "/").to_ascii_lowercase())
        .collect();
    norm_paths.sort();
    norm_paths.dedup();
    let payload = json!({
        "action_class": action_class,
        "command": normalize_command_fingerprint(command_line),
        "paths": norm_paths,
        "sha256": referenced_sha256,
    });
    sha256_bytes(payload.to_string().as_bytes())
}

fn check_dynamic_command_grant(
    policy: &NativeTurnPermissionPolicy,
    command_line: &str,
    extracted_paths: &[String],
) -> Option<String> {
    let norm_cmd = normalize_command_fingerprint(command_line);
    if norm_cmd.is_empty() {
        return None;
    }
    let live_hashes = compute_referenced_workspace_file_sha256(
        &policy.workspace_path,
        extracted_paths,
        command_line,
    );
    let mut guard = policy.dynamic_grants.lock().ok()?;
    let pos = guard.approved_command_patterns.iter().position(|g| {
        if g.normalized_command != norm_cmd {
            return false;
        }
        // BSD07 / PDR05: every pinned script/file hash MUST match current live disk SHA-256!
        g.referenced_file_sha256
            .iter()
            .all(|(path_k, expected_sha)| live_hashes.get(path_k) == Some(expected_sha))
    })?;
    let granted_by = guard.approved_command_patterns[pos].granted_by.clone();
    if guard.approved_command_patterns[pos].consume_once {
        guard.approved_command_patterns.remove(pos);
    }
    Some(granted_by)
}

/// Full 3-Tier evaluator for AGY ACP `session/request_permission` (`Stage 3.6 §2.1 & §2.2`):
/// - Tier 1 (`DA0` · `0` tokens): workspace reads (`OPT01–02`), `OPT17` read-only Git commands,
///   task-authorized `target_paths` (+ dynamic `DA2`/`DA3` path/command grants with `BSD07` SHA-256 pin check),
///   and immediate non-overridable `HardDenyDa4` blocks.
/// - Tier 2 (`Codex DA2`): returns `EscalateToCodexDa2` when `policy.allow_codex_da2_escalation == true`
///   for bounded in-workspace commands or auxiliary workspace file writes.
/// - Declines single tool calls via `reject_option_id` (`reject_once`) so AGY ACP does not cascade-cancel.
pub fn evaluate_agy_permission_request_tiered(
    method: &str,
    params: &Value,
    policy: &NativeTurnPermissionPolicy,
) -> AcpTier1PermissionDecision {
    let vi = policy.language_vi;
    let reject_opt = find_reject_once_option_id(params);

    if method != "session/request_permission" {
        let reason = if vi {
            format!(
                "Đã từ chối an toàn yêu cầu RPC không thuộc chuẩn cấp quyền ACP ('{}').",
                method
            )
        } else {
            format!("Safely declined unsupported AGY server request '{}'.", method)
        };
        return AcpTier1PermissionDecision::Decline {
            reject_option_id: reject_opt,
            summary: reason.clone(),
            hard_da4: true,
            blocked_record: BlockedToolRequestRecord {
                request_id: String::new(),
                tool_label: method.to_string(),
                action_class: "unsupported_rpc".into(),
                command_line: String::new(),
                cwd: String::new(),
                extracted_paths: vec![],
                reason,
                hard_da4: true,
            },
        };
    }

    let Some(allow_once_id) = find_allow_once_option_id(params) else {
        let reason = if vi {
            "Đã từ chối yêu cầu quyền AGY vì không có tùy chọn cấp quyền đơn lẻ 'allow_once' (Bridge V2 không bao giờ cấp 'allow_always').".to_string()
        } else {
            "Safely declined AGY permission request: no single-use 'allow_once' option present (never grants 'allow_always').".to_string()
        };
        return AcpTier1PermissionDecision::Decline {
            reject_option_id: reject_opt,
            summary: reason.clone(),
            hard_da4: true,
            blocked_record: BlockedToolRequestRecord {
                request_id: String::new(),
                tool_label: "missing_allow_once".into(),
                action_class: "protocol_guard".into(),
                command_line: String::new(),
                cwd: String::new(),
                extracted_paths: vec![],
                reason,
                hard_da4: true,
            },
        };
    };

    let tool_call = params.get("toolCall").unwrap_or(params);
    let classified = classify_acp_tool_call(params);
    let extracted_paths = extract_acp_tool_target_paths(tool_call);

    let (cmd_for_da4, cwd_for_da4, label_for_da4) = match &classified {
        AcpClassifiedToolCall::ExecuteCommand {
            tool_label,
            command_line,
            cwd,
        } => (command_line.as_str(), cwd.as_str(), tool_label.as_str()),
        AcpClassifiedToolCall::WorkspaceReadSearch { tool_label }
        | AcpClassifiedToolCall::FileCreateOrModify { tool_label }
        | AcpClassifiedToolCall::FileDelete { tool_label }
        | AcpClassifiedToolCall::DestructiveOrNetwork { tool_label }
        | AcpClassifiedToolCall::UnknownOther { tool_label } => ("", "", tool_label.as_str()),
    };

    // Non-overridable Hard DA4 Prohibited Boundary Check FIRST (`Stage 3.6 §2.1.3`)!
    if let Some(da4_reason) = check_hard_da4_prohibition_ext(
        &policy.workspace_path,
        &extracted_paths,
        cmd_for_da4,
        cwd_for_da4,
        &policy.extra_allowed_readonly_paths,
        vi,
    ) {
        return AcpTier1PermissionDecision::Decline {
            reject_option_id: reject_opt,
            summary: da4_reason.clone(),
            hard_da4: true,
            blocked_record: BlockedToolRequestRecord {
                request_id: String::new(),
                tool_label: label_for_da4.to_string(),
                action_class: "da4_prohibited".into(),
                command_line: cmd_for_da4.to_string(),
                cwd: cwd_for_da4.to_string(),
                extracted_paths,
                reason: da4_reason,
                hard_da4: true,
            },
        };
    }

    match classified {
        AcpClassifiedToolCall::WorkspaceReadSearch { tool_label } => {
            if !policy.allow_workspace_read || policy.workspace_path.trim().is_empty() {
                let reason = if vi {
                    format!(
                        "Đã chặn thao tác đọc '{}' trong ngữ cảnh cô lập ({}).",
                        tool_label, policy.context_label
                    )
                } else {
                    format!(
                        "Blocked read tool '{}' in isolated context ({}).",
                        tool_label, policy.context_label
                    )
                };
                return AcpTier1PermissionDecision::Decline {
                    reject_option_id: reject_opt,
                    summary: reason.clone(),
                    hard_da4: true,
                    blocked_record: BlockedToolRequestRecord {
                        request_id: String::new(),
                        tool_label,
                        action_class: "read_isolated".into(),
                        command_line: String::new(),
                        cwd: String::new(),
                        extracted_paths,
                        reason,
                        hard_da4: true,
                    },
                };
            }
            let summary = if vi {
                if extracted_paths.is_empty() {
                    format!("Đang đọc/tra cứu ngữ cảnh dự án ({})", tool_label)
                } else {
                    format!("Đang đọc tệp dự án: {}", extracted_paths.join(", "))
                }
            } else if extracted_paths.is_empty() {
                format!("Reading workspace context ({})", tool_label)
            } else {
                format!("Reading workspace path(s): {}", extracted_paths.join(", "))
            };
            AcpTier1PermissionDecision::AllowOnce {
                option_id: allow_once_id,
                summary,
            }
        }

        AcpClassifiedToolCall::FileCreateOrModify { tool_label } => {
            if !policy.allow_scoped_write {
                let reason = if vi {
                    format!(
                        "Đã chặn ghi tệp '{}' ({:?}) vì lượt hiện tại là chế độ chỉ-đọc ({}).",
                        tool_label, extracted_paths, policy.context_label
                    )
                } else {
                    format!(
                        "Blocked file write '{}' ({:?}) during read-only turn ({}).",
                        tool_label, extracted_paths, policy.context_label
                    )
                };
                return AcpTier1PermissionDecision::Decline {
                    reject_option_id: reject_opt,
                    summary: reason.clone(),
                    hard_da4: false,
                    blocked_record: BlockedToolRequestRecord {
                        request_id: String::new(),
                        tool_label,
                        action_class: "write_in_readonly_turn".into(),
                        command_line: String::new(),
                        cwd: String::new(),
                        extracted_paths,
                        reason,
                        hard_da4: false,
                    },
                };
            }
            if extracted_paths.is_empty() {
                let reason = if vi {
                    format!(
                        "Đã chặn ghi tệp '{}' vì yêu cầu ACP không chỉ rõ đường dẫn tệp đích.",
                        tool_label
                    )
                } else {
                    format!(
                        "Blocked file write '{}': ACP toolCall did not specify concrete target file path(s).",
                        tool_label
                    )
                };
                return AcpTier1PermissionDecision::Decline {
                    reject_option_id: reject_opt,
                    summary: reason.clone(),
                    hard_da4: false,
                    blocked_record: BlockedToolRequestRecord {
                        request_id: String::new(),
                        tool_label,
                        action_class: "write_missing_path".into(),
                        command_line: String::new(),
                        cwd: String::new(),
                        extracted_paths,
                        reason,
                        hard_da4: false,
                    },
                };
            }

            let mut combined_allowed = policy.allowed_target_paths.clone();
            if let Ok(dyn_g) = policy.dynamic_grants.lock() {
                for extra in &dyn_g.extra_approved_write_paths {
                    if !combined_allowed.contains(extra) {
                        combined_allowed.push(extra.clone());
                    }
                }
            }

            let norm_ws = normalize_workspace_path_canonical(&policy.workspace_path);
            if paths_match_prefixes(
                &policy.workspace_path,
                &norm_ws,
                &extracted_paths,
                &combined_allowed,
            ) {
                let summary = if vi {
                    format!(
                        "Đã cấp quyền ghi đơn lẻ (allow_once) trong phạm vi được duyệt: {}",
                        extracted_paths.join(", ")
                    )
                } else {
                    format!(
                        "Authorized scoped write (allow_once): {}",
                        extracted_paths.join(", ")
                    )
                };
                return AcpTier1PermissionDecision::AllowOnce {
                    option_id: allow_once_id,
                    summary,
                };
            }

            // Auxiliary in-workspace file outside initial `target_paths`: escalate to Tier 2 `Codex (DA2)` if enabled!
            if policy.allow_codex_da2_escalation {
                let ref_hashes = compute_referenced_workspace_file_sha256(
                    &policy.workspace_path,
                    &extracted_paths,
                    "",
                );
                let fp = build_permission_candidate_fingerprint(
                    "write_auxiliary_workspace_path",
                    "",
                    &extracted_paths,
                    &ref_hashes,
                );
                let req_id = format!("perm-{}", &Uuid::new_v4().simple().to_string()[..8]);
                return AcpTier1PermissionDecision::EscalateToCodexDa2 {
                    allow_option_id: allow_once_id,
                    reject_option_id: reject_opt,
                    candidate: LivePermissionEscalationCandidate {
                        request_id: req_id,
                        method: method.to_string(),
                        tool_label,
                        action_class: "write_auxiliary_workspace_path".into(),
                        command_line: String::new(),
                        cwd: String::new(),
                        extracted_paths,
                        referenced_file_sha256: ref_hashes,
                        fingerprint: fp,
                    },
                };
            }

            let reason = if vi {
                format!(
                    "Đã chặn ghi ngoài phạm vi tệp được duyệt: {:?} không nằm trong {:?}.",
                    extracted_paths, combined_allowed
                )
            } else {
                format!(
                    "Blocked out-of-scope file write: {:?} is outside approved target_paths {:?}.",
                    extracted_paths, combined_allowed
                )
            };
            AcpTier1PermissionDecision::Decline {
                reject_option_id: reject_opt,
                summary: reason.clone(),
                hard_da4: false,
                blocked_record: BlockedToolRequestRecord {
                    request_id: String::new(),
                    tool_label,
                    action_class: "write_auxiliary_workspace_path".into(),
                    command_line: String::new(),
                    cwd: String::new(),
                    extracted_paths,
                    reason,
                    hard_da4: false,
                },
            }
        }

        AcpClassifiedToolCall::FileDelete { tool_label } => {
            if !policy.allow_scoped_write {
                let reason = if vi {
                    format!(
                        "Đã chặn xóa tệp '{}' ({:?}) vì lượt hiện tại là chế độ chỉ-đọc ({}).",
                        tool_label, extracted_paths, policy.context_label
                    )
                } else {
                    format!(
                        "Blocked file delete '{}' ({:?}) during read-only turn ({}).",
                        tool_label, extracted_paths, policy.context_label
                    )
                };
                return AcpTier1PermissionDecision::Decline {
                    reject_option_id: reject_opt,
                    summary: reason.clone(),
                    hard_da4: false,
                    blocked_record: BlockedToolRequestRecord {
                        request_id: String::new(),
                        tool_label,
                        action_class: "write_in_readonly_turn".into(),
                        command_line: String::new(),
                        cwd: String::new(),
                        extracted_paths,
                        reason,
                        hard_da4: false,
                    },
                };
            }
            if extracted_paths.is_empty() {
                let reason = if vi {
                    format!(
                        "Đã chặn xóa tệp '{}' vì yêu cầu không chỉ rõ đường dẫn tệp đích.",
                        tool_label
                    )
                } else {
                    format!(
                        "Blocked file delete '{}': missing concrete target file path(s).",
                        tool_label
                    )
                };
                return AcpTier1PermissionDecision::Decline {
                    reject_option_id: reject_opt,
                    summary: reason.clone(),
                    hard_da4: false,
                    blocked_record: BlockedToolRequestRecord {
                        request_id: String::new(),
                        tool_label,
                        action_class: "delete_missing_path".into(),
                        command_line: String::new(),
                        cwd: String::new(),
                        extracted_paths,
                        reason,
                        hard_da4: false,
                    },
                };
            }

            let mut rel_paths: Vec<String> = Vec::new();
            for p in &extracted_paths {
                match normalize_workspace_rel_file(&policy.workspace_path, p) {
                    Ok(rel) => {
                        if !rel_paths.contains(&rel) {
                            rel_paths.push(rel);
                        }
                    }
                    Err(err) => {
                        return AcpTier1PermissionDecision::Decline {
                            reject_option_id: reject_opt,
                            summary: err.clone(),
                            hard_da4: true,
                            blocked_record: BlockedToolRequestRecord {
                                request_id: String::new(),
                                tool_label,
                                action_class: "da4_prohibited".into(),
                                command_line: String::new(),
                                cwd: String::new(),
                                extracted_paths,
                                reason: err,
                                hard_da4: true,
                            },
                        };
                    }
                }
            }

            let approved_del = policy
                .dynamic_grants
                .lock()
                .map(|g| g.approved_delete_paths.clone())
                .unwrap_or_default();
            let norm_ws = normalize_workspace_path_canonical(&policy.workspace_path);
            if !approved_del.is_empty()
                && paths_match_prefixes(&policy.workspace_path, &norm_ws, &rel_paths, &approved_del)
            {
                if let Err(bk_err) = backup_workspace_files_to_bridge_trash(
                    &policy.workspace_path,
                    &policy.task_id,
                    &rel_paths,
                ) {
                    return AcpTier1PermissionDecision::Decline {
                        reject_option_id: reject_opt,
                        summary: bk_err.clone(),
                        hard_da4: false,
                        blocked_record: BlockedToolRequestRecord {
                            request_id: String::new(),
                            tool_label,
                            action_class: "delete_backup_failed".into(),
                            command_line: String::new(),
                            cwd: String::new(),
                            extracted_paths: rel_paths,
                            reason: bk_err,
                            hard_da4: false,
                        },
                    };
                }
                let summary = if vi {
                    format!(
                        "Đã sao lưu vào .bridge/trash và cấp quyền xóa tệp đơn lẻ (allow_once): {}",
                        rel_paths.join(", ")
                    )
                } else {
                    format!(
                        "Backed up to .bridge/trash and authorized single-file delete (allow_once): {}",
                        rel_paths.join(", ")
                    )
                };
                return AcpTier1PermissionDecision::AllowOnce {
                    option_id: allow_once_id,
                    summary,
                };
            }

            if policy.allow_codex_da2_escalation {
                let ref_hashes = compute_referenced_workspace_file_sha256(
                    &policy.workspace_path,
                    &rel_paths,
                    "",
                );
                let fp = build_permission_candidate_fingerprint(
                    "delete_workspace_file",
                    "",
                    &rel_paths,
                    &ref_hashes,
                );
                let req_id = format!("perm-{}", &Uuid::new_v4().simple().to_string()[..8]);
                return AcpTier1PermissionDecision::EscalateToCodexDa2 {
                    allow_option_id: allow_once_id,
                    reject_option_id: reject_opt,
                    candidate: LivePermissionEscalationCandidate {
                        request_id: req_id,
                        method: method.to_string(),
                        tool_label,
                        action_class: "delete_workspace_file".into(),
                        command_line: String::new(),
                        cwd: String::new(),
                        extracted_paths: rel_paths,
                        referenced_file_sha256: ref_hashes,
                        fingerprint: fp,
                    },
                };
            }

            let reason = if vi {
                format!(
                    "Cần bạn (DA3) duyệt xóa tệp lẻ {} (sẽ tự sao lưu vào .bridge/trash trước khi xóa).",
                    rel_paths.join(", ")
                )
            } else {
                format!(
                    "Requires User (DA3) approval to delete single file(s) {} (backed up to .bridge/trash).",
                    rel_paths.join(", ")
                )
            };
            AcpTier1PermissionDecision::Decline {
                reject_option_id: reject_opt,
                summary: reason.clone(),
                hard_da4: false,
                blocked_record: BlockedToolRequestRecord {
                    request_id: String::new(),
                    tool_label,
                    action_class: "delete_workspace_file".into(),
                    command_line: String::new(),
                    cwd: String::new(),
                    extracted_paths: rel_paths,
                    reason,
                    hard_da4: false,
                },
            }
        }

        AcpClassifiedToolCall::ExecuteCommand {
            tool_label,
            command_line,
            cwd,
        } => {
            // 1. Tier 1 `OPT17` Read-Only Git Fast-Path (`0` tokens, instant `allow_once`)
            if policy.allow_workspace_read
                && is_safe_opt17_readonly_command(&policy.workspace_path, &command_line, &cwd)
            {
                let summary = if vi {
                    format!(
                        "[DA0 · OPT17] Đã cho phép nhanh lệnh kiểm tra Git chỉ-đọc: `{}`",
                        command_line.trim()
                    )
                } else {
                    format!(
                        "[DA0 · OPT17] Instant read-only Git inspection allowed: `{}`",
                        command_line.trim()
                    )
                };
                return AcpTier1PermissionDecision::AllowOnce {
                    option_id: allow_once_id,
                    summary,
                };
            }

            // 1b. Safe single-file shell deletion (`Remove-Item`, `rm`, `del`) gated by User DA3 + `.bridge/trash/`
            match extract_single_file_delete_command_targets(&policy.workspace_path, &command_line) {
                Err(del_err) => {
                    return AcpTier1PermissionDecision::Decline {
                        reject_option_id: reject_opt,
                        summary: del_err.clone(),
                        hard_da4: true,
                        blocked_record: BlockedToolRequestRecord {
                            request_id: String::new(),
                            tool_label,
                            action_class: "da4_prohibited".into(),
                            command_line,
                            cwd,
                            extracted_paths,
                            reason: del_err,
                            hard_da4: true,
                        },
                    };
                }
                Ok(Some(del_paths)) => {
                    if !policy.allow_scoped_write {
                        let reason = if vi {
                            format!(
                                "Đã chặn lệnh xóa tệp `{}` vì lượt hiện tại là chế độ chỉ-đọc ({}).",
                                command_line.trim(),
                                policy.context_label
                            )
                        } else {
                            format!(
                                "Blocked delete command `{}` during read-only turn ({}).",
                                command_line.trim(),
                                policy.context_label
                            )
                        };
                        return AcpTier1PermissionDecision::Decline {
                            reject_option_id: reject_opt,
                            summary: reason.clone(),
                            hard_da4: false,
                            blocked_record: BlockedToolRequestRecord {
                                request_id: String::new(),
                                tool_label,
                                action_class: "write_in_readonly_turn".into(),
                                command_line,
                                cwd,
                                extracted_paths: del_paths,
                                reason,
                                hard_da4: false,
                            },
                        };
                    }
                    let approved_del = policy
                        .dynamic_grants
                        .lock()
                        .map(|g| g.approved_delete_paths.clone())
                        .unwrap_or_default();
                    let norm_ws = normalize_workspace_path_canonical(&policy.workspace_path);
                    if !approved_del.is_empty()
                        && paths_match_prefixes(&policy.workspace_path, &norm_ws, &del_paths, &approved_del)
                    {
                        if let Err(bk_err) = backup_workspace_files_to_bridge_trash(
                            &policy.workspace_path,
                            &policy.task_id,
                            &del_paths,
                        ) {
                            return AcpTier1PermissionDecision::Decline {
                                reject_option_id: reject_opt,
                                summary: bk_err.clone(),
                                hard_da4: false,
                                blocked_record: BlockedToolRequestRecord {
                                    request_id: String::new(),
                                    tool_label,
                                    action_class: "delete_backup_failed".into(),
                                    command_line,
                                    cwd,
                                    extracted_paths: del_paths,
                                    reason: bk_err,
                                    hard_da4: false,
                                },
                            };
                        }
                        let summary = if vi {
                            format!(
                                "Đã sao lưu vào .bridge/trash và cấp quyền lệnh xóa tệp lẻ (allow_once): `{}`",
                                command_line.trim()
                            )
                        } else {
                            format!(
                                "Backed up to .bridge/trash and authorized single-file delete command (allow_once): `{}`",
                                command_line.trim()
                            )
                        };
                        return AcpTier1PermissionDecision::AllowOnce {
                            option_id: allow_once_id,
                            summary,
                        };
                    }
                    if policy.allow_codex_da2_escalation {
                        let ref_hashes = compute_referenced_workspace_file_sha256(
                            &policy.workspace_path,
                            &del_paths,
                            &command_line,
                        );
                        let fp = build_permission_candidate_fingerprint(
                            "delete_workspace_file",
                            &command_line,
                            &del_paths,
                            &ref_hashes,
                        );
                        let req_id = format!("perm-{}", &Uuid::new_v4().simple().to_string()[..8]);
                        return AcpTier1PermissionDecision::EscalateToCodexDa2 {
                            allow_option_id: allow_once_id,
                            reject_option_id: reject_opt,
                            candidate: LivePermissionEscalationCandidate {
                                request_id: req_id,
                                method: method.to_string(),
                                tool_label,
                                action_class: "delete_workspace_file".into(),
                                command_line,
                                cwd,
                                extracted_paths: del_paths,
                                referenced_file_sha256: ref_hashes,
                                fingerprint: fp,
                            },
                        };
                    }
                    let reason = if vi {
                        format!(
                            "Cần bạn (DA3) duyệt lệnh xóa tệp lẻ {} (sẽ tự sao lưu vào .bridge/trash trước khi xóa).",
                            del_paths.join(", ")
                        )
                    } else {
                        format!(
                            "Requires User (DA3) approval for single-file delete {} (backed up to .bridge/trash).",
                            del_paths.join(", ")
                        )
                    };
                    return AcpTier1PermissionDecision::Decline {
                        reject_option_id: reject_opt,
                        summary: reason.clone(),
                        hard_da4: false,
                        blocked_record: BlockedToolRequestRecord {
                            request_id: String::new(),
                            tool_label,
                            action_class: "delete_workspace_file".into(),
                            command_line,
                            cwd,
                            extracted_paths: del_paths,
                            reason,
                            hard_da4: false,
                        },
                    };
                }
                Ok(None) => {}
            }

            // 2. Dynamic task/turn command grant reuse (`BSD07` / `PDR05` SHA-256 verified!)
            if !command_line.trim().is_empty() {
                if let Some(granted_by) =
                    check_dynamic_command_grant(policy, &command_line, &extracted_paths)
                {
                    let summary = if vi {
                        format!(
                            "[PDR · {}] Tái sử dụng quyền chạy lệnh kỹ thuật đã duyệt (SHA-256 khớp): `{}`",
                            granted_by,
                            command_line.trim()
                        )
                    } else {
                        format!(
                            "[PDR · {}] Reused approved technical command grant (SHA-256 verified): `{}`",
                            granted_by,
                            command_line.trim()
                        )
                    };
                    return AcpTier1PermissionDecision::AllowOnce {
                        option_id: allow_once_id,
                        summary,
                    };
                }
            }

            // 2b. Final Carbon Acceptance Verification: allow bounded non-DA4 verification commands
            // (all destructive, git-write, remote, secret, and out-of-workspace paths already blocked by DA4 above).
            if policy.allow_bounded_verification_commands
                && !command_line.trim().is_empty()
                && (cwd.trim().is_empty()
                    || paths_within_workspace(&policy.workspace_path, &[cwd.trim().to_string()]))
            {
                let summary = if vi {
                    format!(
                        "[Carbon Nghiệm thu] Đã cấp quyền đơn lẻ (allow_once) chạy lệnh kiểm thử thực tế: `{}`",
                        command_line.trim()
                    )
                } else {
                    format!(
                        "[Carbon Acceptance] Authorized single-use verification command: `{}`",
                        command_line.trim()
                    )
                };
                return AcpTier1PermissionDecision::AllowOnce {
                    option_id: allow_once_id,
                    summary,
                };
            }

            // 3. Orchestrated turn -> Escalate bounded non-DA4 technical command to Tier 2 `Codex (DA2)`!
            if policy.allow_codex_da2_escalation && !command_line.trim().is_empty() {
                let ref_hashes = compute_referenced_workspace_file_sha256(
                    &policy.workspace_path,
                    &extracted_paths,
                    &command_line,
                );
                let fp = build_permission_candidate_fingerprint(
                    "execute_command",
                    &command_line,
                    &extracted_paths,
                    &ref_hashes,
                );
                let req_id = format!("perm-{}", &Uuid::new_v4().simple().to_string()[..8]);
                return AcpTier1PermissionDecision::EscalateToCodexDa2 {
                    allow_option_id: allow_once_id,
                    reject_option_id: reject_opt,
                    candidate: LivePermissionEscalationCandidate {
                        request_id: req_id,
                        method: method.to_string(),
                        tool_label,
                        action_class: "execute_command".into(),
                        command_line,
                        cwd,
                        extracted_paths,
                        referenced_file_sha256: ref_hashes,
                        fingerprint: fp,
                    },
                };
            }

            let reason = if vi {
                if command_line.trim().is_empty() {
                    format!(
                        "Đã chặn an toàn lệnh hệ thống '{}' không rõ nội dung câu lệnh ({}).",
                        tool_label, policy.context_label
                    )
                } else {
                    format!(
                        "Đã chặn an toàn lệnh hệ thống chưa được cấp quyền: `{}` ({}).",
                        command_line.trim(),
                        policy.context_label
                    )
                }
            } else if command_line.trim().is_empty() {
                format!(
                    "Safely blocked shell tool '{}' with empty command line ({}).",
                    tool_label, policy.context_label
                )
            } else {
                format!(
                    "Safely blocked unapproved shell command: `{}` ({}).",
                    command_line.trim(),
                    policy.context_label
                )
            };
            AcpTier1PermissionDecision::Decline {
                reject_option_id: reject_opt,
                summary: reason.clone(),
                hard_da4: false,
                blocked_record: BlockedToolRequestRecord {
                    request_id: String::new(),
                    tool_label,
                    action_class: "execute_command".into(),
                    command_line,
                    cwd,
                    extracted_paths,
                    reason,
                    hard_da4: false,
                },
            }
        }

        AcpClassifiedToolCall::DestructiveOrNetwork { tool_label }
        | AcpClassifiedToolCall::UnknownOther { tool_label } => {
            let reason = if vi {
                format!(
                    "Đã chặn an toàn công cụ xóa / mạng / ngoài danh mục cho phép '{}' ({}).",
                    tool_label, policy.context_label
                )
            } else {
                format!(
                    "Safely blocked destructive/network/unrecognized tool '{}' ({}).",
                    tool_label, policy.context_label
                )
            };
            AcpTier1PermissionDecision::Decline {
                reject_option_id: reject_opt,
                summary: reason.clone(),
                hard_da4: false,
                blocked_record: BlockedToolRequestRecord {
                    request_id: String::new(),
                    tool_label,
                    action_class: "destructive_or_unknown".into(),
                    command_line: String::new(),
                    cwd: String::new(),
                    extracted_paths,
                    reason,
                    hard_da4: false,
                },
            }
        }
    }
}

/// Evaluates an incoming `agy acp` server->client permission request (`session/request_permission`)
/// deterministically at Tier 1 (`DA0`), projecting `AllowOnce` -> `SelectAllowOnce` and
/// `Decline` / unmediated `EscalateToCodexDa2` -> `CancelSafely`.
#[cfg(test)]
pub fn evaluate_agy_permission_request(
    method: &str,
    params: &Value,
    policy: &NativeTurnPermissionPolicy,
) -> AcpPermissionDecision {
    match evaluate_agy_permission_request_tiered(method, params, policy) {
        AcpTier1PermissionDecision::AllowOnce { option_id, summary } => {
            AcpPermissionDecision::SelectAllowOnce {
                option_id,
                activity_summary: summary,
            }
        }
        AcpTier1PermissionDecision::Decline { summary, .. } => {
            AcpPermissionDecision::CancelSafely { reason: summary }
        }
        AcpTier1PermissionDecision::EscalateToCodexDa2 { candidate, .. } => {
            AcpPermissionDecision::CancelSafely {
                reason: if policy.language_vi {
                    format!(
                        "Cần Codex (DA2) hoặc Người dùng (DA3) thẩm định quyền cho '{}' ({}).",
                        candidate.tool_label, candidate.action_class
                    )
                } else {
                    format!(
                        "Requires Codex (DA2) or User (DA3) permission review for '{}' ({}).",
                        candidate.tool_label, candidate.action_class
                    )
                },
            }
        }
    }
}

pub struct AgyEnvironmentProbe {
    pub availability: RuntimeAvailability,
    pub sessions: Vec<SessionSummary>,
    pub quota: Option<QuotaSnapshot>,
}

pub fn resolve_agy_executable() -> String {
    if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
        let candidates = [
            PathBuf::from(&local_app_data)
                .join("agy")
                .join("bin")
                .join("agy.exe"),
            PathBuf::from(&local_app_data)
                .join("Programs")
                .join("Antigravity")
                .join("bin")
                .join("agy.cmd"),
            PathBuf::from(&local_app_data)
                .join("Programs")
                .join("Antigravity")
                .join("bin")
                .join("agy.exe"),
        ];
        for cand in candidates {
            if cand.exists() {
                return cand.to_string_lossy().to_string();
            }
        }
    }
    if cfg!(windows) {
        "agy.cmd".to_string()
    } else {
        "agy".to_string()
    }
}

/// Reads live Google AI Ultra / AGY `5h` & `weekly` quota buckets via `agy usage --json`
/// (`CREATE_NO_WINDOW`, 10s timeout, zero AI tokens consumed).
pub async fn read_agy_usage_quota() -> Option<QuotaSnapshot> {
    let exe = resolve_agy_executable();
    let mut cmd = Command::new(&exe);
    cmd.args(["usage", "--json"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = tokio::time::timeout(Duration::from_secs(10), cmd.output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let trimmed = text.trim();
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        return QuotaSnapshot::from_agy_usage_json(&val);
    }
    // Tolerate any leading CLI banner lines before `{`
    let json_start = trimmed.find('{')?;
    let val: Value = serde_json::from_str(&trimmed[json_start..]).ok()?;
    QuotaSnapshot::from_agy_usage_json(&val)
}

pub async fn fetch_agy_conversation_statuses(agy_exe: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let mut cmd = Command::new(agy_exe);
    cmd.args(["conversations", "list", "--limit", "0"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(12), cmd.output()).await else {
        return map;
    };
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        let parts: Vec<&str> = line.trim().split_whitespace().collect();
        if parts.len() >= 6
            && parts[0].len() == 36
            && parts[0].chars().filter(|&c| c == '-').count() == 4
        {
            map.insert(parts[0].to_string(), parts[5].to_string());
        }
    }
    map
}

pub async fn detect_agy_runtime() -> RuntimeAvailability {
    let exe = resolve_agy_executable();
    let mut cmd = Command::new(&exe);
    cmd.arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let (available, version, error) =
        match tokio::time::timeout(Duration::from_secs(12), cmd.output()).await {
            Ok(Ok(out)) if out.status.success() => {
                let v = String::from_utf8_lossy(&out.stdout).trim().to_string();
                (true, if v.is_empty() { None } else { Some(v) }, None)
            }
            Ok(Ok(out)) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                (
                    false,
                    None,
                    Some(if err.is_empty() {
                        format!("agy --version exited with {}", out.status)
                    } else {
                        err
                    }),
                )
            }
            Ok(Err(e)) => (
                false,
                None,
                Some(format!("AGY executable not found ({}): {}", exe, e)),
            ),
            Err(_) => (
                false,
                None,
                Some(format!("Timed out running '{} --version' (12s).", exe)),
            ),
        };

    RuntimeAvailability {
        provider: ProviderKind::Agy,
        available,
        executable: exe,
        version,
        auth_summary: if available {
            Some("Native AGY CLI Auth".into())
        } else {
            None
        },
        capabilities_summary: None,
        available_models: vec![],
        daemon_running: false,
        desktop_processes_detected: false,
        warning: None,
        error,
    }
}

/// Single-process read-only probe inspecting ACP capabilities and listing all AGY conversations.
pub async fn probe_agy_environment(cwd: &str) -> AgyEnvironmentProbe {
    let mut availability = detect_agy_runtime().await;
    if !availability.available {
        return AgyEnvironmentProbe {
            availability,
            sessions: vec![],
            quota: None,
        };
    }

    let exe = availability.executable.clone();
    let (statuses, quota, acp_res) = tokio::join!(
        fetch_agy_conversation_statuses(&exe),
        read_agy_usage_quota(),
        async {
            let mut proc = JsonRpcProcess::spawn(&exe, &["acp".to_string()], cwd)?;
            let init = call_acp_initialize(&mut proc).await;
            let init_val = match init {
                Ok(v) => v,
                Err(e) => {
                    proc.shutdown().await;
                    return Err(e);
                }
            };
            let list_res = tokio::time::timeout(
                Duration::from_secs(20),
                proc.call("session/list", json!({})),
            )
            .await
            .map_err(|_| "Timed out calling agy session/list".to_string())
            .and_then(|r| r);
            proc.shutdown().await;
            Ok((init_val, list_res?))
        }
    );

    match acp_res {
        Ok((init_val, list_val)) => {
            availability.capabilities_summary = parse_acp_capabilities_summary(&init_val);
            if let Some(auth_label) = parse_acp_auth_methods_summary(&init_val) {
                availability.auth_summary = Some(auth_label);
            }
            let sessions = parse_agy_sessions_value(&list_val, &statuses);
            AgyEnvironmentProbe {
                availability,
                sessions,
                quota,
            }
        }
        Err(e) => {
            availability.error = Some(e);
            AgyEnvironmentProbe {
                availability,
                sessions: vec![],
                quota,
            }
        }
    }
}

pub async fn list_agy_sessions(cwd: &str) -> Result<Vec<SessionSummary>, String> {
    let exe = resolve_agy_executable();
    let (statuses, acp_res) = tokio::join!(fetch_agy_conversation_statuses(&exe), async {
        let mut proc = JsonRpcProcess::spawn(&exe, &["acp".to_string()], cwd)?;
        if let Err(e) = call_acp_initialize(&mut proc).await {
            proc.shutdown().await;
            return Err(e);
        }
        let res = tokio::time::timeout(Duration::from_secs(20), proc.call("session/list", json!({})))
            .await
            .map_err(|_| "Timed out calling agy session/list".to_string())
            .and_then(|r| r);
        proc.shutdown().await;
        res
    });

    let val = acp_res?;
    Ok(parse_agy_sessions_value(&val, &statuses))
}

fn parse_agy_sessions_value(
    val: &Value,
    statuses: &HashMap<String, String>,
) -> Vec<SessionSummary> {
    let mut out = Vec::new();
    let have_cli_statuses = !statuses.is_empty();
    if let Some(sessions) = val.get("sessions").and_then(Value::as_array) {
        for s in sessions {
            let id = s
                .get("sessionId")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            if id.is_empty() {
                continue;
            }
            let raw_status = statuses.get(&id).cloned();
            let busy = raw_status.as_deref() == Some("active");
            let availability = match raw_status.as_deref() {
                Some("active") => SessionAvailability::Busy,
                Some(_) => SessionAvailability::Available,
                None if have_cli_statuses => SessionAvailability::Available,
                None => SessionAvailability::Unknown,
            };
            let iso = s.get("updatedAt").and_then(Value::as_str);
            let updated_unix = iso.map(parse_rfc3339_to_unix).unwrap_or(0);
            let updated_at = if updated_unix > 0 || iso.is_some() {
                Some(format_timestamp_for_ui(updated_unix, iso))
            } else {
                None
            };
            out.push(SessionSummary {
                id,
                name: s
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|t| !t.is_empty())
                    .map(ToString::to_string),
                cwd: s.get("cwd").and_then(Value::as_str).map(ToString::to_string),
                status: raw_status.unwrap_or_else(|| "unknown".to_string()),
                availability,
                archived: false,
                model: None,
                effort: None,
                available_efforts: vec![],
                updated_at,
                updated_unix,
                source: Some("agy-acp".to_string()),
                busy_in_other_client: busy,
                warning: if busy {
                    Some("Session is active in another AGY CLI process.".into())
                } else {
                    None
                },
            });
        }
    }
    out.sort_by(|a, b| b.updated_unix.cmp(&a.updated_unix));
    out
}

fn parse_acp_capabilities_summary(init: &Value) -> Option<String> {
    let caps = init.get("agentCapabilities")?;
    let mut features = Vec::new();
    if caps.get("loadSession").and_then(Value::as_bool) == Some(true) {
        features.push("loadSession");
    }
    if let Some(sc) = caps.get("sessionCapabilities") {
        for key in ["resume", "list", "close", "fork"] {
            if sc.get(key).is_some() {
                features.push(key);
            }
        }
    }
    if features.is_empty() {
        None
    } else {
        Some(format!("ACP v1 · {}", features.join(", ")))
    }
}

fn parse_acp_auth_methods_summary(init: &Value) -> Option<String> {
    let ver = init
        .get("agentInfo")
        .and_then(|a| a.get("version"))
        .and_then(Value::as_str);
    let methods_count = init
        .get("authMethods")
        .and_then(Value::as_array)
        .map(|a| a.len())
        .unwrap_or(0);
    if methods_count > 0 {
        Some(format!(
            "Native AGY Auth ({} methods{})",
            methods_count,
            ver.map(|v| format!(", ACP {}", v)).unwrap_or_default()
        ))
    } else {
        None
    }
}

/// Deletes an isolated throwaway self-test AGY session via `agy conversations clean --yes <id>`.
#[allow(dead_code)]
pub async fn delete_session(session_id: &str) -> Result<(), String> {
    let exe = resolve_agy_executable();
    let mut cmd = Command::new(&exe);
    cmd.args(["conversations", "clean", "--yes", session_id])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);

    let out = tokio::time::timeout(Duration::from_secs(12), cmd.output())
        .await
        .map_err(|_| "Timed out executing agy conversations clean (12s)".to_string())?
        .map_err(|e| format!("Failed executing agy conversations clean: {}", e))?;
    if !out.status.success() {
        return Err(format!(
            "agy conversations clean failed: {}",
            String::from_utf8_lossy(&out.stderr)
        ));
    }
    Ok(())
}

async fn call_acp_initialize(proc: &mut JsonRpcProcess) -> Result<Value, String> {
    tokio::time::timeout(
        Duration::from_secs(25),
        proc.call(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": {},
                "clientInfo": {
                    "name": "bridge-v2",
                    "version": env!("CARGO_PKG_VERSION")
                }
            }),
        ),
    )
    .await
    .map_err(|_| "Timed out waiting for agy acp initialize".to_string())
    .and_then(|r| r)
}

/// Persistent `agy acp` stdio connection reusing V1's verified ACP integration.
/// NEVER passes `--dangerously-skip-permissions`.
pub struct AgyConnection {
    proc: JsonRpcProcess,
    session_id: String,
    model_observed: Option<String>,
    effort_observed: Option<String>,
    available_models: Vec<ModelOption>,
    available_efforts: Vec<String>,
    tier_observed: Option<String>,
    config_warning: Option<String>,
    initial_history: Vec<HistoryMessage>,
    history_loaded_via_acp: bool,
    turns_executed: u64,
    alive: bool,
}

/// Builds AGY ACP `session/prompt` content blocks (`image` base64 blocks followed by `text`).
pub(crate) fn build_agy_prompt_blocks(
    prompt_text: &str,
    images: &[(String, String)],
) -> Result<Vec<Value>, String> {
    let mut blocks: Vec<Value> = Vec::with_capacity(images.len().min(10) + 1);
    for (mime, abs_path) in images.iter().take(crate::runtime::chat_images::MAX_CHAT_IMAGES_PER_MESSAGE) {
        let p = abs_path.trim();
        if p.is_empty() {
            continue;
        }
        let bytes = std::fs::read(p)
            .map_err(|e| format!("Không đọc được ảnh đính kèm '{}': {}", p, e))?;
        if bytes.len() > crate::runtime::chat_images::MAX_CHAT_IMAGE_BYTES {
            return Err("Ảnh đính kèm vượt quá dung lượng tối đa 8 MB.".into());
        }
        let b64 = crate::mobile_sync::ws::base64_encode(&bytes);
        blocks.push(json!({
            "type": "image",
            "mimeType": if mime.trim().is_empty() { "image/jpeg" } else { mime.trim() },
            "data": b64,
        }));
    }
    blocks.push(json!({ "type": "text", "text": prompt_text }));
    Ok(blocks)
}

impl AgyConnection {
    /// Connects to an existing AGY session (`session/resume`) or initializes a new session (`session/new`).
    /// Applies requested model/effort via `session/set_config_option` and verifies the effective values.
    pub async fn connect(
        cwd: &str,
        existing_session_id: Option<&str>,
        requested_model: Option<&str>,
        requested_effort: Option<&str>,
    ) -> Result<Self, ConnectError> {
        let exe = resolve_agy_executable();
        Self::connect_with_command(
            &exe,
            &["acp".to_string()],
            cwd,
            existing_session_id,
            requested_model,
            requested_effort,
        )
        .await
    }

    pub async fn connect_with_command(
        program: &str,
        args: &[String],
        cwd: &str,
        existing_session_id: Option<&str>,
        requested_model: Option<&str>,
        requested_effort: Option<&str>,
    ) -> Result<Self, ConnectError> {
        let existing = existing_session_id
            .map(str::trim)
            .filter(|s| !s.is_empty());
        if let Some(sid) = existing {
            let statuses = fetch_agy_conversation_statuses(program).await;
            if statuses.get(sid).map(String::as_str) == Some("active") {
                return Err(ConnectError::SessionBusy(format!(
                    "AGY session '{}' is active in another process; refusing overlapping connection.",
                    sid
                )));
            }
        }

        let mut proc = JsonRpcProcess::spawn(program, args, cwd)
            .map_err(ConnectError::RuntimeUnavailable)?;
        if let Err(e) = call_acp_initialize(&mut proc).await {
            proc.shutdown().await;
            return Err(ConnectError::ConnectionFailed(e));
        }

        let mut initial_history = Vec::new();
        let mut history_loaded_via_acp = false;

        let (session_id, payload) = match existing {
            Some(sid) => {
                // Prefer ACP `session/load` so AGY replays visible historical user/agent messages
                // natively without sending any AI prompt; strictly filter out `agent_thought_chunk`.
                let load_res = tokio::time::timeout(
                    Duration::from_secs(30),
                    proc.call_collecting_notifications(
                        "session/load",
                        json!({
                            "sessionId": sid,
                            "cwd": cwd,
                            "mcpServers": []
                        }),
                    ),
                )
                .await
                .map_err(|_| format!("Timed out calling agy session/load for {}", sid))
                .and_then(|r| r);

                match load_res {
                    Ok((v, notifs)) => {
                        initial_history = extract_agy_replayed_history(&notifs, sid);
                        history_loaded_via_acp = true;
                        (sid.to_string(), v)
                    }
                    Err(load_err) => {
                        let lower = load_err.to_ascii_lowercase();
                        if lower.contains("method not found") || lower.contains("-32601") || lower.contains("unsupported") {
                            let res = tokio::time::timeout(
                                Duration::from_secs(25),
                                proc.call(
                                    "session/resume",
                                    json!({
                                        "sessionId": sid,
                                        "cwd": cwd,
                                        "mcpServers": []
                                    }),
                                ),
                            )
                            .await
                            .map_err(|_| format!("Timed out calling agy session/resume for {}", sid))
                            .and_then(|r| r);
                            match res {
                                Ok(v) => (sid.to_string(), v),
                                Err(e) => {
                                    proc.shutdown().await;
                                    let el = e.to_ascii_lowercase();
                                    if el.contains("failed to read session") || el.contains("not found") {
                                        return Err(ConnectError::SessionUnavailable(e));
                                    }
                                    return Err(ConnectError::ConnectionFailed(e));
                                }
                            }
                        } else {
                            proc.shutdown().await;
                            if lower.contains("failed to read session") || lower.contains("not found") {
                                return Err(ConnectError::SessionUnavailable(load_err));
                            }
                            return Err(ConnectError::ConnectionFailed(load_err));
                        }
                    }
                }
            }
            None => {
                let res = tokio::time::timeout(
                    Duration::from_secs(25),
                    proc.call(
                        "session/new",
                        json!({
                            "cwd": cwd,
                            "mcpServers": []
                        }),
                    ),
                )
                .await
                .map_err(|_| "Timed out calling agy session/new".to_string())
                .and_then(|r| r);
                match res {
                    Ok(v) => {
                        let sid = v
                            .get("sessionId")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        if sid.is_empty() {
                            proc.shutdown().await;
                            return Err(ConnectError::ConnectionFailed(
                                "agy session/new missing sessionId".into(),
                            ));
                        }
                        (sid, v)
                    }
                    Err(e) => {
                        proc.shutdown().await;
                        return Err(ConnectError::ConnectionFailed(e));
                    }
                }
            }
        };

        let parsed = extract_acp_config_state(&payload);

        let mut conn = Self {
            proc,
            session_id,
            model_observed: parsed.model,
            effort_observed: parsed.effort,
            available_models: parsed.available_models,
            available_efforts: parsed.available_efforts,
            tier_observed: parsed.tier,
            config_warning: None,
            initial_history,
            history_loaded_via_acp,
            turns_executed: 0,
            alive: true,
        };

        let mut warnings = Vec::new();
        if let Some(req_model) = requested_model.map(str::trim).filter(|s| !s.is_empty()) {
            if conn.model_observed.as_deref() != Some(req_model) {
                if let Err(w) = conn.apply_model(req_model).await {
                    warnings.push(w);
                }
            }
        }
        if let Some(req_effort) = requested_effort.map(str::trim).filter(|s| !s.is_empty()) {
            if conn.effort_observed.as_deref() != Some(req_effort) {
                if let Err(w) = conn.apply_effort(req_effort).await {
                    warnings.push(w);
                }
            }
        }
        if !warnings.is_empty() {
            conn.config_warning = Some(warnings.join(" | "));
        }

        Ok(conn)
    }

    #[allow(dead_code)]
    pub fn pid(&self) -> Option<u32> {
        self.proc.pid()
    }

    pub fn session_id(&self) -> &str {
        &self.session_id
    }

    pub fn model_observed(&self) -> Option<&str> {
        self.model_observed.as_deref()
    }

    pub fn effort_observed(&self) -> Option<&str> {
        self.effort_observed.as_deref()
    }

    pub fn available_models(&self) -> &[ModelOption] {
        &self.available_models
    }

    pub fn available_efforts(&self) -> &[String] {
        &self.available_efforts
    }

    pub fn tier_observed(&self) -> Option<&str> {
        self.tier_observed.as_deref()
    }

    pub fn config_warning(&self) -> Option<&str> {
        self.config_warning.as_deref()
    }

    pub fn take_initial_history(&mut self) -> Vec<HistoryMessage> {
        std::mem::take(&mut self.initial_history)
    }

    pub fn history_replayed(&self) -> bool {
        self.history_loaded_via_acp
    }

    pub fn is_alive(&mut self) -> bool {
        if !self.alive {
            return false;
        }
        if self.proc.check_alive("AGY ACP").is_err() {
            self.alive = false;
        }
        self.alive
    }

    /// Applies supported AGY model via `session/set_config_option` and verifies effective model.
    pub async fn apply_model(&mut self, requested_model: &str) -> Result<String, String> {
        if !self.is_alive() {
            return Err("AGY ACP process is no longer alive.".into());
        }
        let target = requested_model.trim();
        if target.is_empty() {
            return Ok(self.model_observed.clone().unwrap_or_default());
        }
        if !self.available_models.is_empty()
            && !self
                .available_models
                .iter()
                .any(|m| m.id.eq_ignore_ascii_case(target))
        {
            return Err(format!(
                "Requested AGY model '{}' is not in observed ACP model options.",
                target
            ));
        }

        let canonical_target = self
            .available_models
            .iter()
            .find(|m| m.id.eq_ignore_ascii_case(target))
            .map(|m| m.id.clone())
            .unwrap_or_else(|| target.to_string());

        let res = tokio::time::timeout(
            Duration::from_secs(15),
            self.proc.call(
                "session/set_config_option",
                json!({
                    "sessionId": self.session_id,
                    "configId": "model",
                    "value": canonical_target
                }),
            ),
        )
        .await
        .map_err(|_| format!("Timed out applying AGY model '{}'", canonical_target))
        .and_then(|r| r)?;

        let parsed = extract_acp_config_state(&res);
        if parsed.model.is_some() {
            self.model_observed = parsed.model;
        }
        // Always refresh `effort_observed` and `available_efforts` on model change
        // (e.g. switching from `gemini-pro-orchestrator-neon` -> `gemini-4-neon` immediately
        // unlocks `["low", "medium", "high", "xhigh"]`).
        if parsed.effort.is_some() || !parsed.available_efforts.is_empty() {
            self.effort_observed = parsed.effort;
        }
        if !parsed.available_models.is_empty() {
            self.available_models = parsed.available_models;
        }
        self.available_efforts = parsed.available_efforts;
        if !self
            .model_observed
            .as_deref()
            .is_some_and(|obs| obs.eq_ignore_ascii_case(&canonical_target))
        {
            return Err(format!(
                "Requested AGY model '{}', but runtime observed '{}'.",
                canonical_target,
                self.model_observed.as_deref().unwrap_or("unknown")
            ));
        }
        Ok(canonical_target)
    }

    /// Applies supported `thought_level` without altering the active model, using deterministic
    /// capability clamping (`high -> medium -> low`) and non-fatal native session fallback (`Stage 3.3`).
    pub async fn apply_effort(&mut self, requested_effort: &str) -> Result<String, String> {
        if !self.is_alive() {
            return Err("AGY ACP process is no longer alive.".into());
        }
        let target = requested_effort.trim().to_ascii_lowercase();
        if target.is_empty() {
            return Ok(self.effort_observed.clone().unwrap_or_default());
        }

        let candidates = build_agy_effort_fallback_candidates(&target, &self.available_efforts);
        if candidates.is_empty() {
            // `available_efforts` is non-empty and offers none of the fallback candidates:
            // keep session's observed/native thinking level without failing the turn.
            self.config_warning = Some(format!(
                "Model {:?} does not offer thought_level '{}' (available: {:?}); continuing with session's native thinking level.",
                self.model_observed, target, self.available_efforts
            ));
            return Ok(self.effort_observed.clone().unwrap_or_default());
        }

        let model_before = self.model_observed.clone();
        let mut last_rejection: Option<String> = None;

        for cand in candidates {
            if self
                .effort_observed
                .as_deref()
                .is_some_and(|obs| obs.eq_ignore_ascii_case(&cand))
            {
                if cand != target {
                    self.config_warning = Some(format!(
                        "Model {:?} does not offer thought_level '{}'; clamped cleanly to '{}'.",
                        self.model_observed, target, cand
                    ));
                } else {
                    self.config_warning = None;
                }
                return Ok(cand);
            }

            let rpc_res = tokio::time::timeout(
                Duration::from_secs(15),
                self.proc.call(
                    "session/set_config_option",
                    json!({
                        "sessionId": self.session_id,
                        "configId": "thought_level",
                        "value": cand
                    }),
                ),
            )
            .await
            .map_err(|_| format!("Timed out applying AGY thought_level={}", cand))
            .and_then(|r| r);

            match rpc_res {
                Ok(val) => {
                    let parsed = extract_acp_config_state(&val);
                    if !parsed.available_efforts.is_empty() {
                        self.available_efforts = parsed.available_efforts;
                    }
                    if let (Some(before), Some(after)) = (&model_before, &parsed.model) {
                        if before != after {
                            self.config_warning = Some(format!(
                                "Model drifted unexpectedly ({} -> {}) when applying effort '{}'.",
                                before, after, cand
                            ));
                            return Err(format!(
                                "Model drifted unexpectedly ({} -> {}) when applying effort '{}'.",
                                before, after, cand
                            ));
                        }
                    }
                    let confirmed = match parsed.effort.as_deref() {
                        Some(obs) if obs.eq_ignore_ascii_case(&cand) => Some(obs.to_string()),
                        None => Some(cand.clone()),
                        Some(other) => {
                            last_rejection = Some(format!(
                                "AGY ACP did not confirm effort '{}' (got '{}').",
                                cand, other
                            ));
                            self.effort_observed = Some(other.to_string());
                            None
                        }
                    };
                    if let Some(eff_ok) = confirmed {
                        self.effort_observed = Some(eff_ok.clone());
                        if !eff_ok.eq_ignore_ascii_case(&target) {
                            self.config_warning = Some(format!(
                                "Model {:?} does not offer thought_level '{}'; clamped cleanly to '{}'.",
                                self.model_observed, target, eff_ok
                            ));
                        } else {
                            self.config_warning = None;
                        }
                        return Ok(eff_ok);
                    }
                }
                Err(err) => {
                    if !self.is_alive() {
                        return Err(err);
                    }
                    last_rejection = Some(err);
                }
            }
        }

        if !self.is_alive() {
            return Err(
                last_rejection.unwrap_or_else(|| "AGY ACP process exited during effort configuration.".into()),
            );
        }

        // Fixed-thinking or custom session model rejected all `thought_level` options while process stayed alive:
        // record a concise non-fatal config warning and continue with the session's native thinking level!
        self.config_warning = Some(format!(
            "Model {:?} does not offer requested thought_level '{}' ({}); continuing with session's native thinking level.",
            self.model_observed,
            target,
            last_rejection.unwrap_or_else(|| "not offered".into())
        ));
        Ok(self.effort_observed.clone().unwrap_or_default())
    }

    pub async fn send_message(
        &mut self,
        prompt_text: &str,
        requested_effort: Option<&str>,
        permission_policy: &NativeTurnPermissionPolicy,
        escalation_tx: Option<mpsc::Sender<LivePermissionEscalationMsg>>,
        event_tx: mpsc::Sender<TurnEvent>,
        cancel_rx: oneshot::Receiver<()>,
    ) -> TurnOutcome {
        self.send_message_with_images(
            prompt_text,
            &[],
            requested_effort,
            permission_policy,
            escalation_tx,
            event_tx,
            cancel_rx,
        )
        .await
    }

    pub async fn send_message_with_images(
        &mut self,
        prompt_text: &str,
        images: &[(String, String)],
        requested_effort: Option<&str>,
        permission_policy: &NativeTurnPermissionPolicy,
        escalation_tx: Option<mpsc::Sender<LivePermissionEscalationMsg>>,
        event_tx: mpsc::Sender<TurnEvent>,
        mut cancel_rx: oneshot::Receiver<()>,
    ) -> TurnOutcome {
        let reused_connection = self.turns_executed > 0;
        if let Err(detail) = self.proc.check_alive("AGY ACP") {
            self.alive = false;
            return TurnOutcome {
                turn_id: String::new(),
                end_kind: TurnEndKind::TransportError { retryable: false },
                final_text: String::new(),
                model_observed: self.model_observed.clone(),
                effort_observed: self.effort_observed.clone(),
                quota_snapshot: None,
                error_detail: Some(detail),
                uncertain_dispatch: false,
                process_exited: true,
                reused_connection,
            };
        }

        if let Some(eff) = requested_effort {
            match self.apply_effort(eff).await {
                Ok(_) => {
                    if let Some(warn) = self.config_warning.clone() {
                        let _ = event_tx
                            .send(TurnEvent::ModelReroutedWarning { detail: warn })
                            .await;
                    }
                }
                Err(detail) => {
                    if !self.is_alive() {
                        return TurnOutcome {
                            turn_id: String::new(),
                            end_kind: TurnEndKind::TransportError { retryable: false },
                            final_text: String::new(),
                            model_observed: self.model_observed.clone(),
                            effort_observed: self.effort_observed.clone(),
                            quota_snapshot: None,
                            error_detail: Some(detail),
                            uncertain_dispatch: false,
                            process_exited: true,
                            reused_connection,
                        };
                    }
                    // Process is still alive: record non-fatal warning and proceed with `session/prompt`!
                    self.config_warning = Some(detail.clone());
                    let _ = event_tx
                        .send(TurnEvent::ModelReroutedWarning { detail })
                        .await;
                }
            }
        }

        let prompt_blocks = match build_agy_prompt_blocks(prompt_text, images) {
            Ok(b) => b,
            Err(detail) => {
                return TurnOutcome {
                    turn_id: String::new(),
                    end_kind: TurnEndKind::Failed,
                    final_text: String::new(),
                    model_observed: self.model_observed.clone(),
                    effort_observed: self.effort_observed.clone(),
                    quota_snapshot: None,
                    error_detail: Some(detail),
                    uncertain_dispatch: false,
                    process_exited: false,
                    reused_connection,
                };
            }
        };

        let turn_id = format!("acp-turn-{}", Uuid::new_v4().simple());
        self.turns_executed += 1;
        let prompt_req_id = match self
            .proc
            .send_request(
                "session/prompt",
                json!({
                    "sessionId": self.session_id,
                    "prompt": Value::Array(prompt_blocks)
                }),
            )
            .await
        {
            Ok(id) => id,
            Err(detail) => {
                self.alive = false;
                return TurnOutcome {
                    turn_id,
                    end_kind: TurnEndKind::TransportError { retryable: false },
                    final_text: String::new(),
                    model_observed: self.model_observed.clone(),
                    effort_observed: self.effort_observed.clone(),
                    quota_snapshot: None,
                    error_detail: Some(detail),
                    uncertain_dispatch: true,
                    process_exited: true,
                    reused_connection,
                };
            }
        };

        let _ = event_tx
            .send(TurnEvent::TurnStarted {
                turn_id: turn_id.clone(),
            })
            .await;

        let mut final_text = String::new();
        let mut cancel_sent = false;
        let mut cancel_kill_deadline: Option<tokio::time::Instant> = None;

        loop {
            tokio::select! {
                _ = &mut cancel_rx, if !cancel_sent => {
                    cancel_sent = true;
                    cancel_kill_deadline = Some(tokio::time::Instant::now() + Duration::from_secs(5));
                    let _ = self.proc.send_notification("session/cancel", Some(json!({ "sessionId": self.session_id }))).await;
                }
                _ = async {
                    if let Some(dl) = cancel_kill_deadline {
                        tokio::time::sleep_until(dl).await;
                    } else {
                        std::future::pending::<()>().await;
                    }
                }, if cancel_sent => {
                    self.proc.force_kill_in_place().await;
                    self.alive = false;
                    return TurnOutcome {
                        turn_id,
                        end_kind: TurnEndKind::Cancelled,
                        final_text,
                        model_observed: self.model_observed.clone(),
                        effort_observed: self.effort_observed.clone(),
                        quota_snapshot: None,
                        error_detail: Some("AGY turn interrupted and force-stopped after 5s cancel grace period.".into()),
                        uncertain_dispatch: false,
                        process_exited: true,
                        reused_connection,
                    };
                }
                line_res = self.proc.lines.next_line() => {
                    let line = match line_res {
                        Ok(Some(l)) => l,
                        Ok(None) => {
                            self.alive = false;
                            return TurnOutcome {
                                turn_id,
                                end_kind: TurnEndKind::TransportError { retryable: false },
                                final_text,
                                model_observed: self.model_observed.clone(),
                                effort_observed: self.effort_observed.clone(),
                                quota_snapshot: None,
                                error_detail: Some("AGY ACP process closed stdout before stopReason.".into()),
                                uncertain_dispatch: true,
                                process_exited: true,
                                reused_connection,
                            };
                        }
                        Err(e) => {
                            self.alive = false;
                            return TurnOutcome {
                                turn_id,
                                end_kind: TurnEndKind::TransportError { retryable: false },
                                final_text,
                                model_observed: self.model_observed.clone(),
                                effort_observed: self.effort_observed.clone(),
                                quota_snapshot: None,
                                error_detail: Some(format!("AGY ACP stdout read error: {}", e)),
                                uncertain_dispatch: true,
                                process_exited: true,
                                reused_connection,
                            };
                        }
                    };

                    if line.trim().is_empty() {
                        continue;
                    }
                    let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                        continue;
                    };

                    // Final JSON-RPC response to `session/prompt`
                    if msg.get("method").is_none() && msg.get("id").and_then(Value::as_u64) == Some(prompt_req_id) {
                        if let Some(err) = msg.get("error") {
                            let detail = format!("AGY session/prompt error: {}", err);
                            let retryable = detail.contains("503")
                                || detail.contains("UNAVAILABLE")
                                || detail.contains("429")
                                || detail.contains("timeout");
                            return TurnOutcome {
                                turn_id,
                                end_kind: if retryable {
                                    TurnEndKind::TransportError { retryable: true }
                                } else {
                                    TurnEndKind::Failed
                                },
                                final_text,
                                model_observed: self.model_observed.clone(),
                                effort_observed: self.effort_observed.clone(),
                                quota_snapshot: None,
                                error_detail: Some(detail),
                                uncertain_dispatch: false,
                                process_exited: false,
                                reused_connection,
                            };
                        }

                        let stop_reason = msg
                            .get("result")
                            .and_then(|r| r.get("stopReason"))
                            .and_then(Value::as_str)
                            .unwrap_or("end_turn");
                        let end_kind = match stop_reason {
                            "end_turn" => TurnEndKind::Completed,
                            "cancelled" => TurnEndKind::Cancelled,
                            _ => TurnEndKind::Failed,
                        };

                        return TurnOutcome {
                            turn_id,
                            end_kind,
                            final_text,
                            model_observed: self.model_observed.clone(),
                            effort_observed: self.effort_observed.clone(),
                            quota_snapshot: None,
                            error_detail: if end_kind == TurnEndKind::Completed {
                                None
                            } else {
                                Some(format!("AGY stopReason={}", stop_reason))
                            },
                            uncertain_dispatch: false,
                            process_exited: false,
                            reused_connection,
                        };
                    }

                    // Server->Client 3-Tier permission mediation (`VIII.8`, `X.4 NRE12/NRE13`, `Stage 3.6`):
                    // Tier 1 (`DA0` · 0 tokens) -> `AllowOnce` or `Decline` via `reject_once` (no cascade cancel!);
                    // Tier 2 (`Codex DA2`) -> suspends `session/request_permission` safely in-place (`WAITING_PERMISSION`)
                    // with `cancel_rx` + 75s timeout so `Pause`/`Cancel` never deadlocks.
                    if let (Some(req_id), Some(method)) = (msg.get("id"), msg.get("method").and_then(Value::as_str)) {
                        let params = msg.get("params").unwrap_or(&Value::Null);
                        match evaluate_agy_permission_request_tiered(method, params, permission_policy) {
                            AcpTier1PermissionDecision::AllowOnce { option_id, summary } => {
                                let _ = event_tx
                                    .send(TurnEvent::ToolActivity { summary })
                                    .await;
                                let _ = self
                                    .proc
                                    .send_raw(&json!({
                                        "jsonrpc": "2.0",
                                        "id": req_id,
                                        "result": {
                                            "outcome": {
                                                "outcome": "selected",
                                                "optionId": option_id
                                            }
                                        }
                                    }))
                                    .await;
                            }
                            AcpTier1PermissionDecision::Decline {
                                reject_option_id,
                                summary,
                                ..
                            } => {
                                let _ = event_tx
                                    .send(TurnEvent::ApprovalDeclinedSafely {
                                        method: method.to_string(),
                                        detail: summary,
                                    })
                                    .await;
                                let decline_payload =
                                    build_acp_decline_response(reject_option_id.as_deref());
                                let _ = self
                                    .proc
                                    .send_raw(&json!({
                                        "jsonrpc": "2.0",
                                        "id": req_id,
                                        "result": decline_payload
                                    }))
                                    .await;
                            }
                            AcpTier1PermissionDecision::EscalateToCodexDa2 {
                                allow_option_id,
                                reject_option_id,
                                candidate,
                            } => {
                                if let Some(ref esc_tx) = escalation_tx {
                                    let waiting_msg = if permission_policy.language_vi {
                                        format!(
                                            "⏳ Codex (DA2) đang thẩm định quyền kỹ thuật ('{}')...",
                                            candidate.tool_label
                                        )
                                    } else {
                                        format!(
                                            "⏳ Codex (DA2) evaluating technical permission ('{}')...",
                                            candidate.tool_label
                                        )
                                    };
                                    let _ = event_tx
                                        .send(TurnEvent::ToolActivity {
                                            summary: waiting_msg,
                                        })
                                        .await;

                                    let (reply_tx, mut reply_rx) = oneshot::channel();
                                    let sent_ok = esc_tx
                                        .send(LivePermissionEscalationMsg {
                                            candidate: candidate.clone(),
                                            reply_tx,
                                        })
                                        .await
                                        .is_ok();

                                    if sent_ok {
                                        let wait_res = tokio::select! {
                                            _ = &mut cancel_rx, if !cancel_sent => {
                                                cancel_sent = true;
                                                let _ = self.proc.send_notification("session/cancel", Some(json!({ "sessionId": self.session_id }))).await;
                                                Err("cancelled")
                                            }
                                            res = tokio::time::timeout(Duration::from_secs(75), &mut reply_rx) => {
                                                match res {
                                                    Ok(Ok(resolution)) => Ok(resolution),
                                                    Ok(Err(_)) => Err("channel_closed"),
                                                    Err(_) => Err("timeout"),
                                                }
                                            }
                                        };

                                        match wait_res {
                                            Ok(LiveEscalationResolution::AllowOnce { summary }) => {
                                                let _ = event_tx
                                                    .send(TurnEvent::ToolActivity { summary })
                                                    .await;
                                                let _ = self
                                                    .proc
                                                    .send_raw(&json!({
                                                        "jsonrpc": "2.0",
                                                        "id": req_id,
                                                        "result": {
                                                            "outcome": {
                                                                "outcome": "selected",
                                                                "optionId": allow_option_id
                                                            }
                                                        }
                                                    }))
                                                    .await;
                                            }
                                            Ok(LiveEscalationResolution::RejectOrEscalateUser {
                                                reason,
                                                ..
                                            }) => {
                                                let _ = event_tx
                                                    .send(TurnEvent::ApprovalDeclinedSafely {
                                                        method: method.to_string(),
                                                        detail: reason,
                                                    })
                                                    .await;
                                                let decline_payload = build_acp_decline_response(
                                                    reject_option_id.as_deref(),
                                                );
                                                let _ = self
                                                    .proc
                                                    .send_raw(&json!({
                                                        "jsonrpc": "2.0",
                                                        "id": req_id,
                                                        "result": decline_payload
                                                    }))
                                                    .await;
                                            }
                                            Err(why) => {
                                                let fallback_reason = if permission_policy.language_vi {
                                                    format!(
                                                        "Đã từ chối an toàn yêu cầu quyền '{}' do gián đoạn chờ thẩm định Codex ({}).",
                                                        candidate.tool_label, why
                                                    )
                                                } else {
                                                    format!(
                                                        "Safely declined permission '{}' after Codex mediation interruption ({}).",
                                                        candidate.tool_label, why
                                                    )
                                                };
                                                let _ = event_tx
                                                    .send(TurnEvent::ApprovalDeclinedSafely {
                                                        method: method.to_string(),
                                                        detail: fallback_reason,
                                                    })
                                                    .await;
                                                let decline_payload = build_acp_decline_response(
                                                    reject_option_id.as_deref(),
                                                );
                                                let _ = self
                                                    .proc
                                                    .send_raw(&json!({
                                                        "jsonrpc": "2.0",
                                                        "id": req_id,
                                                        "result": decline_payload
                                                    }))
                                                    .await;
                                            }
                                        }
                                    } else {
                                        let reason = if permission_policy.language_vi {
                                            format!(
                                                "Kênh thẩm định Codex (DA2) không sẵn sàng cho '{}'.",
                                                candidate.tool_label
                                            )
                                        } else {
                                            format!(
                                                "Codex (DA2) mediation channel unavailable for '{}'.",
                                                candidate.tool_label
                                            )
                                        };
                                        let _ = event_tx
                                            .send(TurnEvent::ApprovalDeclinedSafely {
                                                method: method.to_string(),
                                                detail: reason,
                                            })
                                            .await;
                                        let decline_payload =
                                            build_acp_decline_response(reject_option_id.as_deref());
                                        let _ = self
                                            .proc
                                            .send_raw(&json!({
                                                "jsonrpc": "2.0",
                                                "id": req_id,
                                                "result": decline_payload
                                            }))
                                            .await;
                                    }
                                } else {
                                    let reason = if permission_policy.language_vi {
                                        format!(
                                            "Đã chặn yêu cầu quyền ngoài phạm vi Tier 1 '{}' ({}).",
                                            candidate.tool_label, permission_policy.context_label
                                        )
                                    } else {
                                        format!(
                                            "Blocked non-Tier-1 permission request '{}' ({}).",
                                            candidate.tool_label, permission_policy.context_label
                                        )
                                    };
                                    let _ = event_tx
                                        .send(TurnEvent::ApprovalDeclinedSafely {
                                            method: method.to_string(),
                                            detail: reason,
                                        })
                                        .await;
                                    let decline_payload =
                                        build_acp_decline_response(reject_option_id.as_deref());
                                    let _ = self
                                        .proc
                                        .send_raw(&json!({
                                            "jsonrpc": "2.0",
                                            "id": req_id,
                                            "result": decline_payload
                                        }))
                                        .await;
                                }
                            }
                        }
                        continue;
                    }

                    // Streaming notifications (`session/update`)
                    if msg.get("method").and_then(Value::as_str) == Some("session/update") {
                        if let Some(update) = msg.get("params").and_then(|p| p.get("update")) {
                            let kind = update.get("sessionUpdate").and_then(Value::as_str).unwrap_or("");
                            match kind {
                                "agent_message_chunk" => {
                                    if let Some(t) = update.get("content").and_then(|c| c.get("text")).and_then(Value::as_str) {
                                        final_text.push_str(t);
                                        let _ = event_tx.send(TurnEvent::TextDelta { text: t.to_string() }).await;
                                    }
                                }
                                "tool_call" | "tool_call_update" => {
                                    let title = update
                                        .get("title")
                                        .or_else(|| update.get("toolCallId"))
                                        .and_then(Value::as_str)
                                        .unwrap_or("tool");
                                    let st = update.get("status").and_then(Value::as_str).unwrap_or("");
                                    let _ = event_tx.send(TurnEvent::ToolActivity {
                                        summary: format!("AGY {}: {} ({})", kind, title, st),
                                    }).await;
                                }
                                "config_option_update" => {
                                    let parsed = extract_acp_config_state(update);
                                    if parsed.model.is_some() {
                                        self.model_observed = parsed.model;
                                    }
                                    if parsed.effort.is_some() {
                                        self.effort_observed = parsed.effort;
                                    }
                                    if !parsed.available_models.is_empty() {
                                        self.available_models = parsed.available_models;
                                    }
                                    if !parsed.available_efforts.is_empty() {
                                        self.available_efforts = parsed.available_efforts;
                                    }
                                }
                                _ => {}
                            }
                        }
                    }
                }
            }
        }
    }

    pub async fn shutdown(mut self) {
        if self.alive {
            let _ = tokio::time::timeout(
                Duration::from_secs(2),
                self.proc
                    .call("session/close", json!({ "sessionId": self.session_id })),
            )
            .await;
            self.alive = false;
        }
        self.proc.shutdown().await;
    }
}

struct ParsedAcpConfig {
    model: Option<String>,
    effort: Option<String>,
    available_models: Vec<ModelOption>,
    available_efforts: Vec<String>,
    tier: Option<String>,
}

fn extract_acp_config_state(val: &Value) -> ParsedAcpConfig {
    let mut model = None;
    let mut effort = None;
    let mut available_models = Vec::new();
    let mut available_efforts = Vec::new();

    if let Some(opts) = val.get("configOptions").and_then(Value::as_array) {
        for o in opts {
            let id = o.get("id").and_then(Value::as_str).unwrap_or("");
            let cur = o
                .get("currentValue")
                .and_then(Value::as_str)
                .map(ToString::to_string);
            if id == "model" {
                model = cur;
                if let Some(arr) = o.get("options").and_then(Value::as_array) {
                    for entry in arr {
                        let mid = entry
                            .get("value")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim()
                            .to_string();
                        if mid.is_empty() {
                            continue;
                        }
                        let name = entry
                            .get("name")
                            .and_then(Value::as_str)
                            .map(ToString::to_string)
                            .unwrap_or_else(|| mid.clone());
                        available_models.push(ModelOption {
                            id: mid,
                            display_name: name,
                            supported_efforts: vec![],
                            default_effort: None,
                        });
                    }
                }
            } else if id == "thought_level" {
                effort = cur;
                if let Some(arr) = o.get("options").and_then(Value::as_array) {
                    for entry in arr {
                        if let Some(v) = entry.get("value").and_then(Value::as_str) {
                            if !v.trim().is_empty() {
                                available_efforts.push(v.trim().to_ascii_lowercase());
                            }
                        }
                    }
                }
            }
        }
    }

    if let Some(avail_arr) = val
        .get("models")
        .and_then(|m| m.get("availableModels"))
        .and_then(Value::as_array)
    {
        for mopt in &mut available_models {
            let prefix = format!("{}-", mopt.id);
            for entry in avail_arr {
                if let Some(cid) = entry.get("modelId").and_then(Value::as_str) {
                    if let Some(suffix) = cid.strip_prefix(&prefix) {
                        if matches!(suffix, "low" | "medium" | "high" | "xhigh" | "max")
                            && !mopt.supported_efforts.iter().any(|e| e == suffix)
                        {
                            mopt.supported_efforts.push(suffix.to_string());
                        }
                    }
                }
            }
        }
    }

    if model.is_none() {
        model = val
            .get("models")
            .and_then(|m| m.get("currentModelId"))
            .and_then(Value::as_str)
            .map(ToString::to_string);
    }

    let tier = val
        .get("_meta")
        .and_then(|m| m.get("antigravity"))
        .and_then(|a| a.get("tier"))
        .and_then(|t| t.get("name"))
        .and_then(Value::as_str)
        .map(ToString::to_string);

    ParsedAcpConfig {
        model,
        effort,
        available_models,
        available_efforts,
        tier,
    }
}

/// Extracts visible user/agent messages from ACP `session/load` replayed `session/update` notifications.
/// Strictly ignores `agent_thought_chunk` (hidden reasoning) and internal tool payloads.
pub(crate) fn extract_agy_replayed_history(
    notifications: &[Value],
    session_id: &str,
) -> Vec<HistoryMessage> {
    let mut out: Vec<HistoryMessage> = Vec::new();
    let mut cur_role: Option<&'static str> = None; // "you" | "agy"
    let mut cur_text = String::new();
    let mut saw_tool_separator = false;

    let flush = |role: &mut Option<&'static str>,
                 text: &mut String,
                 out: &mut Vec<HistoryMessage>| {
        if let Some(r) = role.take() {
            let trimmed = text.trim();
            if !trimmed.is_empty() {
                let idx = out.len();
                out.push(HistoryMessage {
                    native_turn_id: format!("agy-load:{}", idx),
                    native_item_id: format!("agy-replay:{}:{}", session_id, idx),
                    sender_kind: r.to_string(),
                    author: if r == "you" {
                        "You (Product Authority)".into()
                    } else {
                        "AGY".into()
                    },
                    body: text.clone(),
                    timestamp: None,
                    provenance: "native".into(),
                });
            }
            text.clear();
        }
    };

    for msg in notifications {
        if msg.get("method").and_then(Value::as_str) != Some("session/update") {
            continue;
        }
        let Some(update) = msg.get("params").and_then(|p| p.get("update")) else {
            continue;
        };
        let kind = update
            .get("sessionUpdate")
            .and_then(Value::as_str)
            .unwrap_or("");
        match kind {
            "user_message_chunk" => {
                if let Some(t) = update
                    .get("content")
                    .and_then(|c| c.get("text"))
                    .and_then(Value::as_str)
                {
                    if cur_role != Some("you") {
                        flush(&mut cur_role, &mut cur_text, &mut out);
                        cur_role = Some("you");
                    }
                    cur_text.push_str(t);
                    saw_tool_separator = false;
                }
            }
            "agent_message_chunk" => {
                if let Some(t) = update
                    .get("content")
                    .and_then(|c| c.get("text"))
                    .and_then(Value::as_str)
                {
                    if cur_role != Some("agy") {
                        flush(&mut cur_role, &mut cur_text, &mut out);
                        cur_role = Some("agy");
                    } else if saw_tool_separator && !cur_text.is_empty() && !cur_text.ends_with("\n\n") {
                        cur_text.push_str("\n\n");
                    }
                    cur_text.push_str(t);
                    saw_tool_separator = false;
                }
            }
            "tool_call" | "tool_call_update" => {
                if cur_role == Some("agy") && !cur_text.trim().is_empty() {
                    saw_tool_separator = true;
                }
            }
            // Mandatory safety: NEVER expose or persist `agent_thought_chunk` hidden reasoning.
            "agent_thought_chunk" | _ => {}
        }
    }
    flush(&mut cur_role, &mut cur_text, &mut out);
    out
}

/// Builds a deterministic ordered fallback candidate list for an AGY `thought_level` request (`Stage 3.3 §2.1`):
/// - `"high"` -> `["high", "medium", "low"]`
/// - `"medium"` -> `["medium", "low"]`
/// - `"low"` -> `["low", "medium"]`
/// - any other non-empty value `x` -> `[x, "medium", "low"]`
/// When `available_efforts` is non-empty, filters candidates (case-insensitively, preserving the
/// canonical casing reported by `available_efforts`). Returns `Vec::new()` if `available_efforts`
/// is non-empty and none of the candidates match (caller keeps session's native thinking level without failing).
pub fn build_agy_effort_fallback_candidates(
    requested_effort: &str,
    available_efforts: &[String],
) -> Vec<String> {
    let target = requested_effort.trim().to_ascii_lowercase();
    if target.is_empty() {
        return Vec::new();
    }
    let raw_seq: Vec<String> = match target.as_str() {
        "high" => vec!["high".into(), "medium".into(), "low".into()],
        "medium" => vec!["medium".into(), "low".into()],
        "low" => vec!["low".into(), "medium".into()],
        other => {
            let mut v = vec![other.to_string()];
            for fb in ["medium", "low"] {
                if !v.iter().any(|x| x == fb) {
                    v.push(fb.to_string());
                }
            }
            v
        }
    };

    if available_efforts.is_empty() {
        return raw_seq;
    }

    let mut filtered = Vec::new();
    for cand in raw_seq {
        if let Some(matched) = available_efforts
            .iter()
            .find(|avail| avail.trim().eq_ignore_ascii_case(&cand))
        {
            let canonical = matched.trim().to_string();
            if !filtered
                .iter()
                .any(|existing: &String| existing.eq_ignore_ascii_case(&canonical))
            {
                filtered.push(canonical);
            }
        }
    }
    filtered
}

#[cfg(test)]
mod tests {
    use super::{build_agy_effort_fallback_candidates, extract_agy_replayed_history};
    use serde_json::json;

    #[test]
    fn agy_effort_fallback_candidates_clamp_gracefully() {
        // Unconstrained (`available_efforts` empty) tries full deterministic sequence
        assert_eq!(
            build_agy_effort_fallback_candidates("high", &[]),
            vec!["high", "medium", "low"]
        );
        assert_eq!(
            build_agy_effort_fallback_candidates("medium", &[]),
            vec!["medium", "low"]
        );
        assert_eq!(
            build_agy_effort_fallback_candidates("low", &[]),
            vec!["low", "medium"]
        );

        // Model only offers `["low", "medium"]` -> `"high"` clamps cleanly to `["medium", "low"]`
        let avail_med_low = vec!["low".to_string(), "medium".to_string()];
        assert_eq!(
            build_agy_effort_fallback_candidates("high", &avail_med_low),
            vec!["medium", "low"]
        );

        // Model only offers `["medium"]` -> `"high"` and `"low"` both clamp to `["medium"]`
        let avail_only_med = vec!["medium".to_string()];
        assert_eq!(
            build_agy_effort_fallback_candidates("high", &avail_only_med),
            vec!["medium"]
        );
        assert_eq!(
            build_agy_effort_fallback_candidates("low", &avail_only_med),
            vec!["medium"]
        );

        // Fixed-thinking model offering only `"fixed"` -> empty candidate list (caller keeps native level non-fatally)
        let avail_fixed = vec!["fixed".to_string()];
        assert!(build_agy_effort_fallback_candidates("high", &avail_fixed).is_empty());
    }

    #[test]
    fn agy_session_load_coalesces_visible_chunks_and_drops_hidden_thoughts() {
        let notifs = vec![
            json!({
                "method": "session/update",
                "params": { "update": { "sessionUpdate": "user_message_chunk", "content": { "type": "text", "text": "Bạn là " } } }
            }),
            json!({
                "method": "session/update",
                "params": { "update": { "sessionUpdate": "user_message_chunk", "content": { "type": "text", "text": "Carbon đúng không?" } } }
            }),
            json!({
                "method": "session/update",
                "params": { "update": { "sessionUpdate": "agent_thought_chunk", "content": { "type": "text", "text": "SECRET INTERNAL THOUGHT" } } }
            }),
            json!({
                "method": "session/update",
                "params": { "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Đúng rồi, mình là **Gemini 4 Carbon**." } } }
            }),
        ];

        let history = extract_agy_replayed_history(&notifs, "sess-c8ac");
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].sender_kind, "you");
        assert_eq!(history[0].body, "Bạn là Carbon đúng không?");
        assert_eq!(history[1].sender_kind, "agy");
        assert_eq!(history[1].body, "Đúng rồi, mình là **Gemini 4 Carbon**.");
        assert!(!history.iter().any(|m| m.body.contains("SECRET INTERNAL THOUGHT")));
    }
}
