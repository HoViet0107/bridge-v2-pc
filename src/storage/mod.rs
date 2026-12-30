use crate::governance::{
    baseline_approved_rules, AgentRole, ApprovalCondition, ApprovalRecord, ApprovalScope,
    ApprovalStatus, AuthorityTier, AutonomyDecisionClass, EnforcementBoundary,
    GovernanceDecisionRecord, GovernanceRule, OwnershipMode, OwnershipState, PermissionOutcome,
    VerificationReferenceRecord, WorkspaceOwnershipRecord,
};
use crate::orchestration::{
    BudgetReservation, BudgetReservationState, ExecutionAttempt, ExecutionMode,
    FlexibleSlotContextState, OperationKind, OperationState, OrchestratedTask,
    OrchestrationControlRecord, OrchestrationControlState, ParticipationRecord, ParticipationRole,
    RuntimeOperation, TaskAssignment, TaskState, WaitingReason,
};
use crate::runtime::SlotId;
use chrono::Utc;
use rusqlite::{params, Connection};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::Duration;
use uuid::Uuid;

pub const CURRENT_SCHEMA_VERSION: i64 = 12;
pub const DEFAULT_MAX_RETAINED_JOURNAL_ROWS: usize = 2000;
#[allow(dead_code)]
pub const MAX_RETAINED_JOURNAL_ROWS: usize = DEFAULT_MAX_RETAINED_JOURNAL_ROWS;

pub const DEFAULT_EVIDENCE_HANDOVER_MAX_BYTES: usize = 3_600;
pub const MIN_EVIDENCE_HANDOVER_MAX_BYTES: usize = 600;
pub const MAX_EVIDENCE_HANDOVER_MAX_BYTES: usize = 24_000;

pub const DEFAULT_REASSESSMENT_FAILURE_THRESHOLD: u32 = 2;
pub const MIN_REASSESSMENT_FAILURE_THRESHOLD: u32 = 1;
pub const MAX_REASSESSMENT_FAILURE_THRESHOLD: u32 = 6;

pub const DEFAULT_TRANSLATOR_IDLE_TIMEOUT_SECS: u64 = 180;
pub const MIN_TRANSLATOR_IDLE_TIMEOUT_SECS: u64 = 30;
pub const MAX_TRANSLATOR_IDLE_TIMEOUT_SECS: u64 = 1_800;

pub const DEFAULT_TOAST_DURATION_SECS: u64 = 6;
pub const MIN_TOAST_DURATION_SECS: u64 = 2;
pub const MAX_TOAST_DURATION_SECS: u64 = 30;

pub const MIN_RETAINED_JOURNAL_ROWS: usize = 200;
pub const UPPER_MAX_RETAINED_JOURNAL_ROWS: usize = 20_000;

pub const MIN_SHARED_BUDGET_LIMIT: i32 = 1;
pub const MAX_SHARED_BUDGET_LIMIT: i32 = 50;

pub const DEFAULT_MOBILE_SYNC_PORT: u16 = 47_821;
pub const MIN_MOBILE_SYNC_PORT: u16 = 1_024;
pub const MAX_MOBILE_SYNC_PORT: u16 = 65_535;
pub const DEFAULT_MOBILE_NTFY_SERVER: &str = "https://ntfy.sh";

pub fn clamp_mobile_sync_port(port: u16) -> u16 {
    port.clamp(MIN_MOBILE_SYNC_PORT, MAX_MOBILE_SYNC_PORT)
}

pub fn generate_random_ntfy_topic() -> String {
    let hex = Uuid::new_v4().simple().to_string();
    format!("bridge_v2_{}", &hex[..16])
}

pub fn sanitize_mobile_ntfy_server(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty()
        || trimmed.chars().any(|c| c.is_control() || c.is_whitespace())
        || !(trimmed.starts_with("https://") || trimmed.starts_with("http://"))
    {
        return DEFAULT_MOBILE_NTFY_SERVER.to_string();
    }
    trimmed.to_string()
}

pub fn sanitize_mobile_ntfy_topic(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .take(64)
        .collect();
    if cleaned.len() < 6 {
        generate_random_ntfy_topic()
    } else {
        cleaned
    }
}

pub fn sanitize_mobile_sync_mode(raw: &str) -> String {
    if raw.trim().eq_ignore_ascii_case("tailscale") {
        "tailscale".to_string()
    } else {
        "cloudflare".to_string()
    }
}

pub fn generate_random_tunnel_key() -> String {
    let a = uuid::Uuid::new_v4().simple().to_string();
    let b = uuid::Uuid::new_v4().simple().to_string();
    let mut combined = a;
    combined.push_str(&b[..16]);
    combined.to_ascii_lowercase()
}

pub fn sanitize_mobile_tunnel_key(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_hexdigit())
        .map(|c| c.to_ascii_lowercase())
        .take(64)
        .collect();
    if cleaned.len() < 32 {
        generate_random_tunnel_key()
    } else {
        cleaned
    }
}

pub fn generate_random_discovery_topic() -> String {
    format!("bmdisc_{}", uuid::Uuid::new_v4().simple())
}

pub fn sanitize_mobile_discovery_topic(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-'))
        .take(64)
        .collect();
    if cleaned.len() < 12 {
        generate_random_discovery_topic()
    } else {
        cleaned
    }
}

pub fn generate_default_web_pc_id() -> String {
    let host_part: String = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .unwrap_or_else(|_| "pc".to_string())
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(12)
        .collect();
    let base = if host_part.is_empty() {
        "pc".to_string()
    } else {
        host_part
    };
    let suffix = uuid::Uuid::new_v4().simple().to_string();
    format!("{}-{}", base, &suffix[..4])
}

pub fn sanitize_mobile_web_pc_id(raw: &str) -> String {
    raw.trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(32)
        .collect()
}

pub fn sanitize_hhmm_time(raw: &str, fallback: &str) -> String {
    let trimmed = raw.trim();
    if let Some((hh, mm)) = trimmed.split_once(':') {
        if let (Ok(h), Ok(m)) = (hh.parse::<u32>(), mm.parse::<u32>()) {
            if h < 24 && m < 60 {
                return format!("{:02}:{:02}", h, m);
            }
        }
    }
    fallback.to_string()
}

fn parse_hhmm_minutes(raw: &str) -> Option<u32> {
    let (hh, mm) = raw.trim().split_once(':')?;
    let h = hh.parse::<u32>().ok()?;
    let m = mm.parse::<u32>().ok()?;
    if h < 24 && m < 60 {
        Some(h * 60 + m)
    } else {
        None
    }
}

/// Evaluates whether local time `(local_hour, local_minute)` falls within the user's Quiet Hours window.
/// Supports cross-midnight spans such as `23:00` -> `07:00` cleanly.
pub fn is_quiet_hours_active(settings: &AppSettingsRecord, local_hour: u32, local_minute: u32) -> bool {
    if !settings.quiet_hours_enabled || local_hour >= 24 || local_minute >= 60 {
        return false;
    }
    let Some(start) = parse_hhmm_minutes(&settings.quiet_hours_start) else {
        return false;
    };
    let Some(end) = parse_hhmm_minutes(&settings.quiet_hours_end) else {
        return false;
    };
    if start == end {
        return false;
    }
    let now_min = local_hour * 60 + local_minute;
    if start < end {
        now_min >= start && now_min < end
    } else {
        now_min >= start || now_min < end
    }
}

/// Single source of truth for PC sound/toast & ntfy push gating during Quiet Hours:
/// - `N0` is never pushed or chimed.
/// - During Quiet Hours, only `N4` alerts can bypass when `quiet_hours_allow_n4` is enabled.
pub fn should_allow_notification_now(
    settings: &AppSettingsRecord,
    level: &str,
    local_hour: u32,
    local_minute: u32,
) -> bool {
    if level == "N0" {
        return settings.notify_internal_n0;
    }
    if is_quiet_hours_active(settings, local_hour, local_minute) {
        return level == "N4" && settings.quiet_hours_allow_n4;
    }
    true
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationRecord {
    pub id: String,
    pub level: String,             // N0 | N1 | N2 | N3 | N4
    pub category: String,          // agent_reply | plan_review | permission_request | scope_expansion | user_acceptance | workflow_blocked | workflow_completed | budget_exhausted | connection_issue | system
    pub title: String,
    pub body: String,
    pub detail_md: String,
    pub project_id: String,
    pub task_id: String,
    pub step_number: i32,
    pub operation_id: String,
    pub channel: String,
    pub plan_uid: String,
    pub cta_kind: String,          // open_plan | open_permission | open_scope_expansion | open_acceptance | open_workflow | open_interaction | open_settings | ""
    pub cta_label: String,
    pub is_read: bool,
    pub resolution_state: String,  // none | pending | resolved_on_pc | resolved_on_mobile | unavailable
    pub unavailable_reason: String,
    pub dedupe_key: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PairedMobileDevice {
    pub device_id: String,
    pub device_name: String,
    pub token_sha256: String,
    pub paired_at: String,
    pub last_seen_at: String,
}

pub const DEFAULT_SHARED_BUDGETS: [(&str, &str, i32); 5] = [
    ("planning_revision", "Planning Revision", 5),
    ("implementation_revision", "Implementation Revision", 5),
    ("dynamic_replanning", "Dynamic Replanning", 3),
    ("transport_retry", "Transport Retry", 3),
    ("reassessment", "Reassessment", 2),
];

pub fn clamp_evidence_handover_bytes(val: usize) -> usize {
    val.clamp(MIN_EVIDENCE_HANDOVER_MAX_BYTES, MAX_EVIDENCE_HANDOVER_MAX_BYTES)
}

pub fn clamp_reassessment_threshold(val: u32) -> u32 {
    val.clamp(MIN_REASSESSMENT_FAILURE_THRESHOLD, MAX_REASSESSMENT_FAILURE_THRESHOLD)
}

pub fn clamp_translator_timeout_secs(val: u64) -> u64 {
    val.clamp(MIN_TRANSLATOR_IDLE_TIMEOUT_SECS, MAX_TRANSLATOR_IDLE_TIMEOUT_SECS)
}

pub fn clamp_toast_duration_secs(val: u64) -> u64 {
    val.clamp(MIN_TOAST_DURATION_SECS, MAX_TOAST_DURATION_SECS)
}

pub fn clamp_max_journal_rows(val: usize) -> usize {
    val.clamp(MIN_RETAINED_JOURNAL_ROWS, UPPER_MAX_RETAINED_JOURNAL_ROWS)
}

pub fn clamp_shared_budget_limit(limit: i32) -> i32 {
    limit.clamp(MIN_SHARED_BUDGET_LIMIT, MAX_SHARED_BUDGET_LIMIT)
}

pub fn default_shared_budget_limit(budget_key: &str) -> Option<i32> {
    DEFAULT_SHARED_BUDGETS
        .iter()
        .find(|(k, _, _)| *k == budget_key)
        .map(|(_, _, lim)| *lim)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactRegistryRecord {
    pub artifact_id: String,
    pub project_id: String,
    pub workspace_path: String,
    pub task_id: String,
    pub operation_id: String,
    pub category: String,      // "Plan" | "Implementation" | "Verification" | "Governance"
    pub artifact_type: String, // "plan" | "research" | "implementation" | "verification" | "review" | "vcp_commit"
    pub title: String,
    pub producer_slot: String,
    pub validity_status: String, // "Verified" | "VCP Verified" | "Superseded" | "Recorded"
    pub location_ref: String,
    pub content_hash: String,
    pub summary_md: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MessageTranslationRecord {
    pub source_key: String,
    pub source_hash: String,
    pub translated_vi: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegisteredProjectRecord {
    pub project_id: String,
    pub name: String,
    pub workspace_path: String,
    pub is_selected: bool,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppSettingsRecord {
    pub language: String,                   // "en" | "vi"
    pub startup_behavior: String,           // "restore" | "interaction" | "workflows"
    pub last_active_page: i32,              // 0..=4
    pub auto_save_layout: bool,
    pub inspector_collapsed: bool,
    pub notifications_enabled: bool,
    pub sound_notifications_enabled: bool,
    pub default_workspace_path: String,
    pub keep_logs_days: String,             // "7d" | "30d" | "90d"
    pub workflow_layout_style: String,      // "horizontal" | "compact"
    pub auto_sequence_highlight: bool,
    pub notify_on_handoff: bool,
    pub confirm_external_commands: bool,
    pub confirm_dependency_changes: bool,
    pub vcp_local_commit_enabled: bool,
    pub diagnostics_level: String,          // "minimal" | "standard" | "verbose"
    pub bridge_docs_enabled: bool,
    pub bridge_docs_folder: String,         // relative folder inside active workspace, default ".bridge"
    pub bridge_docs_auto_gitignore: bool,
    // Stage 3.10 durable user-configurable operational constants
    pub evidence_handover_max_bytes: usize,   // default 3600, clamped 600..=24000
    pub reassessment_failure_threshold: u32,  // default 2, clamped 1..=6
    pub translator_idle_timeout_secs: u64,    // default 180, clamped 30..=1800
    pub toast_duration_secs: u64,             // default 6, clamped 2..=30
    pub max_retained_journal_rows: usize,     // default 2000, clamped 200..=20000
    // Stage M1 Tailscale Mobile Sync & < 0.5s ntfy Push settings (Off-by-Default security)
    pub mobile_sync_enabled: bool,            // default false
    pub mobile_sync_port: u16,                // default 47821, clamped 1024..=65535
    pub mobile_ntfy_enabled: bool,            // default false
    pub mobile_ntfy_server: String,           // default "https://ntfy.sh"
    pub mobile_ntfy_topic: String,            // auto-seeded bridge_v2_<16hex>
    // Cloudflare Quick Tunnel + Encrypted Silent Discovery (No VPN, No Domain)
    pub mobile_sync_mode: String,             // "cloudflare" | "tailscale"
    pub mobile_tunnel_key: String,            // auto-seeded 48 hex chars (192-bit)
    pub mobile_discovery_topic: String,       // auto-seeded bmdisc_<32hex>
    // Fixed Web Login (PC ID + Password derived via PBKDF2-HMAC-SHA256; never stores plaintext password)
    pub mobile_web_pc_id: String,
    pub mobile_web_pass_topic: String,
    pub mobile_web_pass_btun_key: String,
    pub mobile_web_pass_proof_sha256: String,
    // Bridge V2 PC/Mobile Notification Center & Quiet Hours (`PC-NOTIF-08 / PC-NOTIF-09`)
    pub desktop_banner_enabled: bool,
    pub quiet_hours_enabled: bool,
    pub quiet_hours_start: String,            // "23:00"
    pub quiet_hours_end: String,              // "07:00"
    pub quiet_hours_allow_n4: bool,
    pub notify_agent_reply: bool,
    pub notify_plan_ready: bool,
    pub notify_permission_wait: bool,
    pub notify_scope_expansion: bool,
    pub notify_user_acceptance: bool,
    pub notify_workflow_done_or_blocked: bool,
    pub notify_connection_issue: bool,
    pub notify_internal_n0: bool,
    // Configurable primary coordinator agent: "codex" (default) | "carbon"
    pub coordinator_agent: String,
}

impl Default for AppSettingsRecord {
    fn default() -> Self {
        Self {
            language: "vi".to_string(),
            startup_behavior: "restore".to_string(),
            last_active_page: 0,
            auto_save_layout: true,
            inspector_collapsed: false,
            notifications_enabled: true,
            sound_notifications_enabled: true,
            default_workspace_path: "C:\\Users\\ADMIN\\Videos\\window-app".to_string(),
            keep_logs_days: "30d".to_string(),
            workflow_layout_style: "horizontal".to_string(),
            auto_sequence_highlight: true,
            notify_on_handoff: true,
            confirm_external_commands: true,
            confirm_dependency_changes: true,
            vcp_local_commit_enabled: false,
            diagnostics_level: "standard".to_string(),
            bridge_docs_enabled: true,
            bridge_docs_folder: ".bridge".to_string(),
            bridge_docs_auto_gitignore: true,
            evidence_handover_max_bytes: DEFAULT_EVIDENCE_HANDOVER_MAX_BYTES,
            reassessment_failure_threshold: DEFAULT_REASSESSMENT_FAILURE_THRESHOLD,
            translator_idle_timeout_secs: DEFAULT_TRANSLATOR_IDLE_TIMEOUT_SECS,
            toast_duration_secs: DEFAULT_TOAST_DURATION_SECS,
            max_retained_journal_rows: DEFAULT_MAX_RETAINED_JOURNAL_ROWS,
            mobile_sync_enabled: false,
            mobile_sync_port: DEFAULT_MOBILE_SYNC_PORT,
            mobile_ntfy_enabled: false,
            mobile_ntfy_server: DEFAULT_MOBILE_NTFY_SERVER.to_string(),
            mobile_ntfy_topic: String::new(),
            mobile_sync_mode: "cloudflare".to_string(),
            mobile_tunnel_key: String::new(),
            mobile_discovery_topic: String::new(),
            mobile_web_pc_id: String::new(),
            mobile_web_pass_topic: String::new(),
            mobile_web_pass_btun_key: String::new(),
            mobile_web_pass_proof_sha256: String::new(),
            desktop_banner_enabled: true,
            quiet_hours_enabled: false,
            quiet_hours_start: "23:00".to_string(),
            quiet_hours_end: "07:00".to_string(),
            quiet_hours_allow_n4: true,
            notify_agent_reply: true,
            notify_plan_ready: true,
            notify_permission_wait: true,
            notify_scope_expansion: true,
            notify_user_acceptance: true,
            notify_workflow_done_or_blocked: true,
            notify_connection_issue: true,
            notify_internal_n0: false,
            coordinator_agent: "codex".to_string(),
        }
    }
}

/// Normalizes persisted coordinator agent identifier to `"carbon"` or `"codex"` (default).
pub fn normalize_coordinator_agent(raw: &str) -> &'static str {
    if raw.trim().eq_ignore_ascii_case("carbon") {
        "carbon"
    } else {
        "codex"
    }
}

/// Sanitizes a user-configured `.bridge` workspace storage relative folder (`Stage 3.2 Req A`):
/// - Trims whitespace and leading/trailing `/` or `\`.
/// - Normalizes internal `\` to `/`.
/// - Rejects empty, `.`, `..`, drive prefixes (`:`), absolute paths, control characters,
///   or any path segment equal to `..`, `.`, or `.git`, falling back safely to `".bridge"`.
pub fn sanitize_bridge_docs_folder(raw: &str) -> String {
    let trimmed = raw
        .trim()
        .trim_matches(|c| c == '/' || c == '\\');
    if trimmed.is_empty()
        || trimmed == "."
        || trimmed == ".."
        || trimmed.contains(':')
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.chars().any(|c| c.is_control() || matches!(c, '<' | '>' | '"' | '|' | '?' | '*'))
    {
        return ".bridge".to_string();
    }
    let normalized = trimmed.replace('\\', "/");
    let mut clean_segments: Vec<&str> = Vec::new();
    for seg in normalized.split('/') {
        let s = seg.trim();
        if s.is_empty() || s == "." || s == ".." || s.eq_ignore_ascii_case(".git") {
            return ".bridge".to_string();
        }
        clean_segments.push(s);
    }
    if clean_segments.is_empty() {
        ".bridge".to_string()
    } else {
        clean_segments.join("/")
    }
}

pub fn normalize_canonical_directory_path(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("Folder path cannot be empty.".to_string());
    }
    let path = Path::new(trimmed);
    if !path.exists() {
        return Err(format!("Directory does not exist on disk: '{}'.", trimmed));
    }
    if !path.is_dir() {
        return Err(format!("Path is not a directory: '{}'.", trimmed));
    }
    let canon = std::fs::canonicalize(path)
        .map_err(|e| format!("Failed resolving canonical directory path '{}': {}", trimmed, e))?;
    let mut s = canon.to_string_lossy().to_string();
    if let Some(stripped) = s.strip_prefix(r"\\?\UNC\") {
        s = format!(r"\\{}", stripped);
    } else if let Some(stripped) = s.strip_prefix(r"\\?\") {
        s = stripped.to_string();
    }
    while s.len() > 3 && (s.ends_with('\\') || s.ends_with('/')) {
        s.pop();
    }
    Ok(s)
}

pub fn inspect_project_workspace_status(workspace_path: &str) -> &'static str {
    let p = Path::new(workspace_path.trim());
    if !p.exists() || !p.is_dir() {
        "Missing"
    } else if p.join(".git").exists() {
        "Git Repo"
    } else {
        "Local Folder"
    }
}

fn slugify_project_id(name: &str) -> String {
    let mut slug = String::new();
    let mut prev_dash = false;
    for ch in name.trim().chars() {
        if ch.is_ascii_alphanumeric() {
            slug.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !slug.is_empty() {
            slug.push('-');
            prev_dash = true;
        }
    }
    while slug.ends_with('-') {
        slug.pop();
    }
    if slug.is_empty() {
        "project".to_string()
    } else {
        slug
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedSlotRecord {
    pub slot_id: String,
    pub provider: String,
    pub selected_session_id: String,
    pub selected_session_title: String,
    pub requested_model: String,
    pub requested_effort: String,
    pub observed_model: String,
    pub observed_effort: String,
    pub workspace_path: String,
    pub session_generation: i64,
    pub current_assignment: String,
    pub assigned_role: String,
    pub operation_state: String, // "idle" | "sending" | "cancelling" | "unknown"
    pub last_operation_id: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FavoriteSessionRecord {
    pub provider: String,
    pub session_id: String,
    pub title: String,
    pub cwd: String,
    pub last_updated_at: String,
    pub starred_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionLabelRecord {
    pub provider: String,
    pub session_id: String,
    pub slot_tag: String,
    pub initial_title: String,
    pub created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedBudgetRecord {
    pub key: String,
    pub label: String,
    pub used: i32,
    pub limit: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PersistedMessageRecord {
    pub provider: String,
    pub native_session_id: String,
    pub slot_id: String,
    pub message_uid: String,
    pub native_turn_id: String,
    pub native_item_id: String,
    pub operation_id: String,
    pub role: String,       // "you" | "agent" | "bridge" | "error"
    pub author: String,
    pub meta: String,
    pub content_md: String,
    pub seq_order: i64,
    pub status: String,     // "completed" | "interrupted" | "cancelled" | "failed" | "unknown"
    pub provenance: String, // "native" | "bridge_local"
    pub created_at: String,
}

#[derive(Clone)]
pub struct StateStore {
    db_path: PathBuf,
    conn: Arc<Mutex<Connection>>,
}

impl std::fmt::Debug for StateStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StateStore")
            .field("db_path", &self.db_path)
            .finish()
    }
}

impl StateStore {
    pub fn default_db_path() -> PathBuf {
        if let Ok(override_path) = std::env::var("BRIDGE_V2_DB_PATH") {
            let trimmed = override_path.trim();
            if !trimmed.is_empty() {
                return PathBuf::from(trimmed);
            }
        }
        if let Ok(local_app_data) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local_app_data)
                .join("BridgeV2")
                .join("state")
                .join("bridge-v2.sqlite");
        }
        PathBuf::from("bridge-v2.sqlite")
    }

    pub fn open_default() -> Result<Self, String> {
        Self::open_at(Self::default_db_path())
    }

    pub fn open_at(db_path: PathBuf) -> Result<Self, String> {
        if let Some(parent) = db_path.parent() {
            if !parent.as_os_str().is_empty() {
                std::fs::create_dir_all(parent).map_err(|e| {
                    format!(
                        "Failed creating Bridge V2 state directory '{}': {}",
                        parent.display(),
                        e
                    )
                })?;
            }
        }

        let conn = Connection::open(&db_path)
            .map_err(|e| format!("Failed opening SQLite store '{}': {}", db_path.display(), e))?;
        conn.busy_timeout(Duration::from_millis(5000))
            .map_err(|e| format!("Failed setting SQLite busy_timeout: {}", e))?;
        let _ = conn.pragma_update(None, "journal_mode", "WAL");
        let _ = conn.pragma_update(None, "synchronous", "NORMAL");
        let _ = conn.pragma_update(None, "foreign_keys", "ON");

        let store = Self {
            db_path,
            conn: Arc::new(Mutex::new(conn)),
        };
        store.init_schema()?;
        Ok(store)
    }

    pub fn db_path(&self) -> &Path {
        &self.db_path
    }

    /// Acquires the persistent `WAL` SQLite connection (`Stage 4B AUD-14`).
    /// Recovers cleanly if another thread panicked while holding the mutex so the store never poison-panics.
    fn connect(&self) -> Result<MutexGuard<'_, Connection>, String> {
        Ok(self.conn.lock().unwrap_or_else(|e| e.into_inner()))
    }

    fn init_schema(&self) -> Result<(), String> {
        let mut conn = self.connect()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting schema transaction: {}", e))?;

        tx.execute_batch(
            "
            CREATE TABLE IF NOT EXISTS schema_meta (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS agent_slots (
                slot_id TEXT PRIMARY KEY,
                provider TEXT NOT NULL,
                selected_session_id TEXT NOT NULL DEFAULT '',
                selected_session_title TEXT NOT NULL DEFAULT '',
                requested_model TEXT NOT NULL DEFAULT '',
                requested_effort TEXT NOT NULL DEFAULT '',
                observed_model TEXT NOT NULL DEFAULT '',
                observed_effort TEXT NOT NULL DEFAULT '',
                workspace_path TEXT NOT NULL DEFAULT '',
                session_generation INTEGER NOT NULL DEFAULT 0,
                current_assignment TEXT NOT NULL DEFAULT '',
                assigned_role TEXT NOT NULL DEFAULT '',
                operation_state TEXT NOT NULL DEFAULT 'idle',
                last_operation_id TEXT NOT NULL DEFAULT '',
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS favorite_sessions (
                provider TEXT NOT NULL,
                session_id TEXT NOT NULL,
                title TEXT NOT NULL DEFAULT '',
                cwd TEXT NOT NULL DEFAULT '',
                last_updated_at TEXT NOT NULL DEFAULT '',
                starred_at TEXT NOT NULL,
                PRIMARY KEY (provider, session_id)
            );

            CREATE TABLE IF NOT EXISTS shared_budgets (
                budget_key TEXT PRIMARY KEY,
                label TEXT NOT NULL,
                used INTEGER NOT NULL DEFAULT 0,
                max_limit INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS slot_journal (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                slot_id TEXT NOT NULL,
                event_code TEXT NOT NULL,
                detail TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS conversation_messages (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                provider TEXT NOT NULL,
                native_session_id TEXT NOT NULL,
                slot_id TEXT NOT NULL DEFAULT '',
                message_uid TEXT NOT NULL UNIQUE,
                native_turn_id TEXT NOT NULL DEFAULT '',
                native_item_id TEXT NOT NULL DEFAULT '',
                operation_id TEXT NOT NULL DEFAULT '',
                role TEXT NOT NULL,
                author TEXT NOT NULL,
                meta TEXT NOT NULL DEFAULT '',
                content_md TEXT NOT NULL,
                seq_order INTEGER NOT NULL,
                status TEXT NOT NULL DEFAULT 'completed',
                provenance TEXT NOT NULL DEFAULT 'bridge_local',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_conv_messages_session
                ON conversation_messages (provider, native_session_id, seq_order, id);

            CREATE TABLE IF NOT EXISTS governance_rule_versions (
                rule_id TEXT PRIMARY KEY,
                version TEXT NOT NULL,
                layer TEXT NOT NULL,
                effect TEXT NOT NULL,
                source_decisions TEXT NOT NULL DEFAULT '',
                summary TEXT NOT NULL DEFAULT '',
                active INTEGER NOT NULL DEFAULT 1,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS governance_approvals (
                approval_id TEXT PRIMARY KEY,
                action_kind TEXT NOT NULL,
                target_slot_id TEXT NOT NULL,
                project_id TEXT NOT NULL DEFAULT '',
                workspace_path TEXT NOT NULL DEFAULT '',
                task_id TEXT NOT NULL DEFAULT '',
                session_generation INTEGER NOT NULL DEFAULT 0,
                scope TEXT NOT NULL,
                status TEXT NOT NULL,
                granted_by TEXT NOT NULL DEFAULT '',
                requested_reason TEXT NOT NULL DEFAULT '',
                decision_note TEXT NOT NULL DEFAULT '',
                conditions_json TEXT NOT NULL DEFAULT '[]',
                created_at TEXT NOT NULL,
                decided_at TEXT NOT NULL DEFAULT '',
                revoked_at TEXT NOT NULL DEFAULT ''
            );

            CREATE INDEX IF NOT EXISTS idx_gov_approvals_slot
                ON governance_approvals (target_slot_id, status, created_at DESC);

            CREATE TABLE IF NOT EXISTS governance_ownership (
                ownership_id TEXT PRIMARY KEY,
                workspace_path TEXT NOT NULL,
                path_scope_json TEXT NOT NULL DEFAULT '[]',
                holder_slot TEXT NOT NULL,
                holder_role TEXT NOT NULL,
                session_generation INTEGER NOT NULL DEFAULT 0,
                task_id TEXT NOT NULL DEFAULT '',
                mode TEXT NOT NULL,
                state TEXT NOT NULL,
                acquired_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_gov_ownership_ws
                ON governance_ownership (workspace_path, state);

            CREATE TABLE IF NOT EXISTS governance_decisions (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                slot_id TEXT NOT NULL,
                role TEXT NOT NULL,
                action_kind TEXT NOT NULL,
                workspace_path TEXT NOT NULL DEFAULT '',
                outcome TEXT NOT NULL,
                required_authority TEXT NOT NULL,
                autonomy_class TEXT NOT NULL,
                enforcement_boundary TEXT NOT NULL,
                rule_refs_json TEXT NOT NULL DEFAULT '[]',
                approval_id TEXT NOT NULL DEFAULT '',
                explanation TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_gov_decisions_created
                ON governance_decisions (id DESC);

            CREATE TABLE IF NOT EXISTS governance_verification_refs (
                ref_id TEXT PRIMARY KEY,
                candidate_id TEXT NOT NULL,
                workspace_path TEXT NOT NULL DEFAULT '',
                author_slot TEXT NOT NULL,
                verifier_slot TEXT NOT NULL DEFAULT '',
                vcp_eligible INTEGER NOT NULL DEFAULT 0,
                codex_accepted INTEGER NOT NULL DEFAULT 0,
                summary TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS orchestration_control (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                control_state TEXT NOT NULL DEFAULT 'idle',
                manual_pause_active INTEGER NOT NULL DEFAULT 0,
                execution_mode TEXT NOT NULL DEFAULT 'manual_task',
                active_task_id TEXT NOT NULL DEFAULT '',
                active_execution_owner_slot TEXT NOT NULL DEFAULT '',
                active_execution_op_id TEXT NOT NULL DEFAULT '',
                flexible_context_state TEXT NOT NULL DEFAULT 'clean',
                flexible_last_task_id TEXT NOT NULL DEFAULT '',
                last_feedback TEXT NOT NULL DEFAULT '',
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS orchestrated_tasks (
                task_id TEXT PRIMARY KEY,
                title TEXT NOT NULL,
                objective TEXT NOT NULL DEFAULT '',
                project_id TEXT NOT NULL DEFAULT '',
                workspace_path TEXT NOT NULL DEFAULT '',
                target_paths_json TEXT NOT NULL DEFAULT '[]',
                depends_on_json TEXT NOT NULL DEFAULT '[]',
                supervisor_slot TEXT NOT NULL DEFAULT 'codex',
                executor_slot TEXT NOT NULL DEFAULT 'hydrogen',
                verifier_slot TEXT NOT NULL DEFAULT 'carbon',
                state TEXT NOT NULL DEFAULT 'draft',
                technical_accepted INTEGER NOT NULL DEFAULT 0,
                user_accepted INTEGER NOT NULL DEFAULT 0,
                consecutive_revision_failures INTEGER NOT NULL DEFAULT 0,
                reassessment_required INTEGER NOT NULL DEFAULT 0,
                reassessment_completed INTEGER NOT NULL DEFAULT 0,
                blocker_reason TEXT NOT NULL DEFAULT '',
                verified_digest_json TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS orchestration_assignments (
                assignment_id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL,
                role TEXT NOT NULL,
                slot_id TEXT NOT NULL,
                native_session_id TEXT NOT NULL DEFAULT '',
                session_generation INTEGER NOT NULL DEFAULT 0,
                scope_paths_json TEXT NOT NULL DEFAULT '[]',
                authority_tier TEXT NOT NULL DEFAULT 'DA1',
                active INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_orch_assignments_slot
                ON orchestration_assignments (slot_id, active);

            CREATE TABLE IF NOT EXISTS orchestration_participation (
                record_id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL,
                slot_id TEXT NOT NULL,
                native_session_id TEXT NOT NULL DEFAULT '',
                session_generation INTEGER NOT NULL DEFAULT 0,
                participation_role TEXT NOT NULL,
                operation_id TEXT NOT NULL DEFAULT '',
                recorded_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_orch_participation_task
                ON orchestration_participation (task_id, slot_id);

            CREATE TABLE IF NOT EXISTS orchestration_operations (
                operation_id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL,
                assignment_id TEXT NOT NULL DEFAULT '',
                kind TEXT NOT NULL,
                slot_id TEXT NOT NULL,
                role TEXT NOT NULL,
                state TEXT NOT NULL DEFAULT 'created',
                waiting_reason TEXT NOT NULL DEFAULT '',
                depends_on_ops_json TEXT NOT NULL DEFAULT '[]',
                sequence_order INTEGER NOT NULL DEFAULT 0,
                transport_retries_used INTEGER NOT NULL DEFAULT 0,
                transport_retry_limit INTEGER NOT NULL DEFAULT 3,
                quota_reset_at TEXT NOT NULL DEFAULT '',
                blocker_reason TEXT NOT NULL DEFAULT '',
                evidence_summary TEXT NOT NULL DEFAULT '',
                pre_snapshot_json TEXT NOT NULL DEFAULT '',
                post_snapshot_json TEXT NOT NULL DEFAULT '',
                stop_confirmed INTEGER NOT NULL DEFAULT 1,
                complexity_level TEXT NOT NULL DEFAULT 'CX2',
                target_model TEXT NOT NULL DEFAULT '',
                target_effort TEXT NOT NULL DEFAULT '',
                routing_rationale TEXT NOT NULL DEFAULT '',
                assembly_mode TEXT NOT NULL DEFAULT '',
                dispatched_prompt TEXT NOT NULL DEFAULT '',
                candidate_fingerprint_json TEXT NOT NULL DEFAULT '',
                step_objective TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_orch_ops_task
                ON orchestration_operations (task_id, sequence_order);

            CREATE TABLE IF NOT EXISTS orchestration_attempts (
                attempt_id TEXT PRIMARY KEY,
                operation_id TEXT NOT NULL,
                attempt_index INTEGER NOT NULL,
                slot_id TEXT NOT NULL,
                native_session_id TEXT NOT NULL DEFAULT '',
                session_generation INTEGER NOT NULL DEFAULT 0,
                native_turn_id TEXT NOT NULL DEFAULT '',
                state TEXT NOT NULL,
                prompt_digest TEXT NOT NULL DEFAULT '',
                outcome_summary TEXT NOT NULL DEFAULT '',
                error_detail TEXT NOT NULL DEFAULT '',
                stop_confirmed INTEGER NOT NULL DEFAULT 0,
                started_at TEXT NOT NULL,
                ended_at TEXT NOT NULL DEFAULT ''
            );

            CREATE INDEX IF NOT EXISTS idx_orch_attempts_op
                ON orchestration_attempts (operation_id, attempt_index);

            CREATE TABLE IF NOT EXISTS orchestration_budget_reservations (
                reservation_id TEXT PRIMARY KEY,
                budget_key TEXT NOT NULL,
                operation_id TEXT NOT NULL,
                attempt_id TEXT NOT NULL DEFAULT '',
                state TEXT NOT NULL DEFAULT 'reserved',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS registered_projects (
                project_id TEXT PRIMARY KEY,
                name TEXT NOT NULL,
                workspace_path TEXT NOT NULL UNIQUE,
                is_selected INTEGER NOT NULL DEFAULT 0,
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS app_settings (
                key TEXT PRIMARY KEY,
                value TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS message_translations (
                source_key TEXT PRIMARY KEY,
                source_hash TEXT NOT NULL,
                translated_vi TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS session_labels (
                provider TEXT NOT NULL,
                session_id TEXT NOT NULL,
                slot_tag TEXT NOT NULL DEFAULT '',
                initial_title TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                PRIMARY KEY (provider, session_id)
            );

            CREATE TABLE IF NOT EXISTS artifacts_registry (
                artifact_id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL,
                workspace_path TEXT NOT NULL,
                task_id TEXT NOT NULL DEFAULT '',
                operation_id TEXT NOT NULL DEFAULT '',
                category TEXT NOT NULL,
                artifact_type TEXT NOT NULL,
                title TEXT NOT NULL,
                producer_slot TEXT NOT NULL,
                validity_status TEXT NOT NULL,
                location_ref TEXT NOT NULL,
                content_hash TEXT NOT NULL DEFAULT '',
                summary_md TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_artifacts_registry_task
                ON artifacts_registry (project_id, task_id, updated_at DESC);

            CREATE TABLE IF NOT EXISTS notifications (
                id TEXT PRIMARY KEY,
                level TEXT NOT NULL,
                category TEXT NOT NULL,
                title TEXT NOT NULL,
                body TEXT NOT NULL,
                detail_md TEXT NOT NULL DEFAULT '',
                project_id TEXT NOT NULL DEFAULT '',
                task_id TEXT NOT NULL DEFAULT '',
                step_number INTEGER NOT NULL DEFAULT 0,
                operation_id TEXT NOT NULL DEFAULT '',
                channel TEXT NOT NULL DEFAULT '',
                plan_uid TEXT NOT NULL DEFAULT '',
                cta_kind TEXT NOT NULL DEFAULT '',
                cta_label TEXT NOT NULL DEFAULT '',
                is_read INTEGER NOT NULL DEFAULT 0,
                resolution_state TEXT NOT NULL DEFAULT 'none',
                unavailable_reason TEXT NOT NULL DEFAULT '',
                dedupe_key TEXT NOT NULL DEFAULT '',
                created_at TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            CREATE INDEX IF NOT EXISTS idx_notifications_created
                ON notifications (created_at DESC);

            CREATE INDEX IF NOT EXISTS idx_notifications_dedupe
                ON notifications (dedupe_key);

            CREATE INDEX IF NOT EXISTS idx_notifications_status
                ON notifications (resolution_state, is_read);

            -- V3.1 Hardening additive tables (schema v10; preserves 100% of v1..v9 tables & rows)
            CREATE TABLE IF NOT EXISTS v31_workflow_stages (
                stage_id TEXT PRIMARY KEY,
                workflow_id TEXT NOT NULL,
                title TEXT NOT NULL,
                order_index INTEGER NOT NULL DEFAULT 0,
                step_ids_json TEXT NOT NULL DEFAULT '[]'
            );

            CREATE TABLE IF NOT EXISTS v31_plan_versions (
                workflow_id TEXT NOT NULL,
                version INTEGER NOT NULL,
                summary TEXT NOT NULL DEFAULT '',
                created_at_ms INTEGER NOT NULL,
                PRIMARY KEY (workflow_id, version)
            );

            CREATE TABLE IF NOT EXISTS v31_acceptance_history (
                acceptance_id TEXT PRIMARY KEY,
                workflow_id TEXT NOT NULL,
                plan_version INTEGER NOT NULL,
                accepted_at_ms INTEGER NOT NULL,
                accepted_by TEXT NOT NULL,
                note TEXT NOT NULL DEFAULT ''
            );

            CREATE TABLE IF NOT EXISTS v31_grants (
                grant_id TEXT PRIMARY KEY,
                host_id TEXT NOT NULL,
                workspace_root TEXT NOT NULL,
                workflow_id TEXT NOT NULL,
                stage_id TEXT NOT NULL DEFAULT '',
                step_id TEXT NOT NULL DEFAULT '',
                recovery_session_id TEXT NOT NULL DEFAULT '',
                grantee_agent TEXT NOT NULL,
                grant_kind TEXT NOT NULL,
                file_scope_json TEXT NOT NULL DEFAULT '[]',
                allowed_operations_json TEXT NOT NULL DEFAULT '[]',
                command_spec TEXT,
                expires_at_ms INTEGER NOT NULL,
                status TEXT NOT NULL,
                audit_history_json TEXT NOT NULL DEFAULT '[]'
            );

            CREATE TABLE IF NOT EXISTS v31_evidence_ledger (
                evidence_id TEXT PRIMARY KEY,
                workflow_id TEXT NOT NULL,
                stage_id TEXT NOT NULL DEFAULT '',
                step_id TEXT NOT NULL DEFAULT '',
                attempt_no INTEGER NOT NULL DEFAULT 0,
                operation_id TEXT NOT NULL DEFAULT '',
                agent TEXT NOT NULL,
                plan_version INTEGER NOT NULL DEFAULT 1,
                kind TEXT NOT NULL,
                title TEXT NOT NULL,
                source_digests_json TEXT NOT NULL DEFAULT '{}',
                content_ref TEXT NOT NULL DEFAULT '',
                created_at_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS v31_open_defects (
                defect_code TEXT NOT NULL,
                workflow_id TEXT NOT NULL,
                step_id TEXT NOT NULL,
                path TEXT NOT NULL,
                detected_at_sha TEXT NOT NULL,
                message TEXT NOT NULL,
                detected_at_ms INTEGER NOT NULL,
                PRIMARY KEY (workflow_id, step_id, defect_code)
            );

            CREATE TABLE IF NOT EXISTS v31_commit_candidates (
                candidate_id TEXT PRIMARY KEY,
                workflow_id TEXT NOT NULL,
                plan_version INTEGER NOT NULL,
                acceptance_id TEXT NOT NULL,
                base_head_sha TEXT NOT NULL,
                commit_message TEXT NOT NULL,
                candidate_fingerprint TEXT NOT NULL,
                candidate_digest TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                status TEXT NOT NULL DEFAULT 'review_ready',
                created_at_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS v31_commit_journal (
                commit_hash TEXT PRIMARY KEY,
                workflow_id TEXT NOT NULL,
                candidate_id TEXT NOT NULL,
                candidate_fingerprint TEXT NOT NULL UNIQUE,
                request_id TEXT NOT NULL UNIQUE,
                origin TEXT NOT NULL,
                committed_at_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS v31_sync_commands (
                command_id TEXT PRIMARY KEY,
                device_id TEXT NOT NULL,
                domain TEXT NOT NULL,
                status TEXT NOT NULL,
                response_json TEXT NOT NULL,
                server_seq INTEGER NOT NULL,
                domain_revision INTEGER NOT NULL,
                created_at_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS v31_domain_revisions (
                domain TEXT PRIMARY KEY,
                revision INTEGER NOT NULL DEFAULT 1,
                server_seq INTEGER NOT NULL DEFAULT 1
            );

            CREATE TABLE IF NOT EXISTS v31_permission_requests (
                request_id TEXT PRIMARY KEY,
                workflow_id TEXT NOT NULL,
                stage_id TEXT NOT NULL DEFAULT '',
                step_id TEXT NOT NULL DEFAULT '',
                orchestrator_slot_id TEXT NOT NULL,
                orchestrator_agent TEXT NOT NULL,
                required_op TEXT NOT NULL,
                file_scope_json TEXT NOT NULL DEFAULT '[]',
                command_spec TEXT NOT NULL DEFAULT '',
                gui_required INTEGER NOT NULL DEFAULT 0,
                ttl_minutes INTEGER NOT NULL DEFAULT 30,
                reason TEXT NOT NULL DEFAULT '',
                status TEXT NOT NULL DEFAULT 'pending',
                grant_id TEXT NOT NULL DEFAULT '',
                created_at_ms INTEGER NOT NULL,
                decided_at_ms INTEGER,
                meta_json TEXT NOT NULL DEFAULT '{}'
            );

            CREATE TABLE IF NOT EXISTS v31_codex_proposals (
                proposal_id TEXT PRIMARY KEY,
                workflow_id TEXT NOT NULL,
                step_id TEXT NOT NULL DEFAULT '',
                status TEXT NOT NULL DEFAULT 'pending',
                payload_json TEXT NOT NULL,
                created_at_ms INTEGER NOT NULL,
                updated_at_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS v31_quality_reports (
                report_id TEXT PRIMARY KEY,
                workflow_id TEXT NOT NULL DEFAULT '',
                step_id TEXT NOT NULL DEFAULT '',
                scope TEXT NOT NULL,
                verdict TEXT NOT NULL,
                needs_reverify INTEGER NOT NULL DEFAULT 0,
                payload_json TEXT NOT NULL,
                created_at_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS v31_recovery_sessions (
                recovery_session_id TEXT PRIMARY KEY,
                workflow_id TEXT NOT NULL,
                step_id TEXT NOT NULL DEFAULT '',
                status TEXT NOT NULL DEFAULT 'running',
                payload_json TEXT NOT NULL,
                started_at_ms INTEGER NOT NULL,
                finished_at_ms INTEGER
            );

            CREATE TABLE IF NOT EXISTS v31_project_context_ledger (
                seq INTEGER PRIMARY KEY,
                project_key TEXT NOT NULL,
                epoch INTEGER NOT NULL DEFAULT 1,
                source_mode TEXT NOT NULL,
                source_slot_id TEXT NOT NULL,
                source_session_id TEXT NOT NULL DEFAULT '',
                actor_label TEXT NOT NULL,
                user_prompt TEXT NOT NULL DEFAULT '',
                summary_body TEXT NOT NULL,
                git_head TEXT NOT NULL DEFAULT '',
                workflow_id TEXT NOT NULL DEFAULT '',
                settled INTEGER NOT NULL DEFAULT 0,
                created_at_ms INTEGER NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_v31_ctx_ledger_proj_seq
                ON v31_project_context_ledger(project_key, seq DESC);

            CREATE TABLE IF NOT EXISTS v31_context_watermarks (
                watermark_key TEXT PRIMARY KEY,
                acked_seq INTEGER NOT NULL DEFAULT 0,
                updated_at_ms INTEGER NOT NULL
            );

            CREATE TABLE IF NOT EXISTS v31_blocker_checkpoints (
                workflow_id TEXT PRIMARY KEY,
                checkpoint_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );

            -- ================================================================
            -- V4.0 Autonomous IT Department (Additive Schema v11)
            -- ================================================================
            CREATE TABLE IF NOT EXISTS v4_delegations (
                delegation_id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL,
                project_id TEXT NOT NULL,
                status TEXT NOT NULL,
                revision INTEGER NOT NULL DEFAULT 1,
                payload_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_v4_delegations_task
                ON v4_delegations(task_id, updated_at DESC);

            CREATE TABLE IF NOT EXISTS v4_requirements (
                req_id TEXT PRIMARY KEY,
                project_id TEXT NOT NULL,
                workflow_id TEXT NOT NULL,
                version INTEGER NOT NULL,
                payload_json TEXT NOT NULL,
                created_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_v4_requirements_wf_ver
                ON v4_requirements(workflow_id, version DESC);

            CREATE TABLE IF NOT EXISTS v4_context_packages (
                context_id TEXT PRIMARY KEY,
                workflow_id TEXT NOT NULL,
                actor TEXT NOT NULL,
                context_revision INTEGER NOT NULL,
                payload_json TEXT NOT NULL,
                created_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_v4_ctx_pkg_wf_actor_rev
                ON v4_context_packages(workflow_id, actor, context_revision DESC);

            CREATE TABLE IF NOT EXISTS v4_context_acks (
                ack_key TEXT PRIMARY KEY,
                workflow_id TEXT NOT NULL,
                actor TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                acked_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS v4_context_conflicts (
                conflict_id TEXT PRIMARY KEY,
                workflow_id TEXT NOT NULL,
                resolved INTEGER NOT NULL DEFAULT 0,
                payload_json TEXT NOT NULL,
                created_at TEXT NOT NULL
            );

            CREATE TABLE IF NOT EXISTS v4_agent_messages (
                message_id TEXT PRIMARY KEY,
                idempotency_key TEXT NOT NULL UNIQUE,
                project_id TEXT NOT NULL,
                task_id TEXT NOT NULL DEFAULT '',
                step_id TEXT NOT NULL DEFAULT '',
                sender TEXT NOT NULL,
                recipient TEXT NOT NULL,
                kind TEXT NOT NULL,
                delivery_state TEXT NOT NULL,
                context_revision INTEGER NOT NULL DEFAULT 0,
                payload_json TEXT NOT NULL,
                sent_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_v4_agent_msg_task_time
                ON v4_agent_messages(task_id, sent_at DESC);
            CREATE INDEX IF NOT EXISTS idx_v4_agent_msg_recipient_state
                ON v4_agent_messages(recipient, delivery_state, sent_at ASC);

            CREATE TABLE IF NOT EXISTS v4_attachment_manifests (
                task_id TEXT NOT NULL DEFAULT '',
                attachment_id TEXT NOT NULL,
                sha256 TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                created_at TEXT NOT NULL,
                PRIMARY KEY (task_id, attachment_id)
            );
            CREATE INDEX IF NOT EXISTS idx_v4_attach_task
                ON v4_attachment_manifests(task_id, created_at DESC);

            -- V4.0 Final Hardening (Schema v12 — 100% additive): Durable Execution Checkpoints
            -- & Structured Verification/Security Reports for crash recovery, handoff & QA audit.
            CREATE TABLE IF NOT EXISTS v4_checkpoints (
                checkpoint_id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL,
                step_id TEXT NOT NULL,
                attempt_id TEXT NOT NULL DEFAULT '',
                actor TEXT NOT NULL,
                context_revision INTEGER NOT NULL,
                payload_json TEXT NOT NULL,
                updated_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_v4_checkpoints_task_updated
                ON v4_checkpoints(task_id, updated_at DESC);

            CREATE TABLE IF NOT EXISTS v4_verification_reports (
                report_id TEXT PRIMARY KEY,
                task_id TEXT NOT NULL,
                step_id TEXT NOT NULL,
                verifier TEXT NOT NULL,
                overall_verdict TEXT NOT NULL,
                payload_json TEXT NOT NULL,
                created_at TEXT NOT NULL
            );
            CREATE INDEX IF NOT EXISTS idx_v4_verif_reports_task
                ON v4_verification_reports(task_id, created_at DESC);

            -- Performance indexes on hot tables (non-destructive, additive)
            CREATE INDEX IF NOT EXISTS idx_conv_msg_slot_id
                ON conversation_messages(slot_id, id DESC);
            CREATE INDEX IF NOT EXISTS idx_orch_ops_task_idx
                ON orchestration_operations(task_id, sequence_order);
            CREATE INDEX IF NOT EXISTS idx_orch_attempts_op_start
                ON orchestration_attempts(operation_id, started_at DESC);
            CREATE INDEX IF NOT EXISTS idx_notif_created
                ON notifications(created_at DESC);
            ",
        )
        .map_err(|e| format!("Failed initializing Bridge V2 SQLite schema: {}", e))?;

        // Additive non-destructive column check for `v31_permission_requests.meta_json`
        // (keeps `CURRENT_SCHEMA_VERSION = 10` so rollback to RC3 remains 100% safe!).
        let has_perm_meta: bool = {
            let mut stmt = tx
                .prepare("PRAGMA table_info(v31_permission_requests)")
                .map_err(|e| format!("Failed inspecting v31_permission_requests columns: {}", e))?;
            let cols: Vec<String> = stmt
                .query_map([], |row| row.get::<_, String>(1))
                .map_err(|e| format!("Failed reading v31_permission_requests columns: {}", e))?
                .filter_map(Result::ok)
                .collect();
            cols.iter().any(|c| c == "meta_json")
        };
        if !has_perm_meta {
            tx.execute(
                "ALTER TABLE v31_permission_requests ADD COLUMN meta_json TEXT NOT NULL DEFAULT '{}'",
                [],
            )
            .map_err(|e| format!("Failed migrating v31_permission_requests.meta_json: {}", e))?;
        }

        // V4.0 P2-01: Transactional idempotent upgrade of `v4_attachment_manifests` from legacy
        // single-column `attachment_id TEXT PRIMARY KEY` to composite `PRIMARY KEY (task_id, attachment_id)`
        // so multiple tasks can reference the same physical attachment independently without clobbering.
        let attach_needs_composite_pk: bool = {
            let mut stmt = tx
                .prepare("PRAGMA table_info(v4_attachment_manifests)")
                .map_err(|e| format!("Failed inspecting v4_attachment_manifests PK: {}", e))?;
            let cols: Vec<(String, i64)> = stmt
                .query_map([], |row| Ok((row.get::<_, String>(1)?, row.get::<_, i64>(5)?)))
                .map_err(|e| format!("Failed reading v4_attachment_manifests PK: {}", e))?
                .filter_map(Result::ok)
                .collect();
            !cols.is_empty() && cols.iter().any(|(name, pk)| name == "task_id" && *pk == 0)
        };
        if attach_needs_composite_pk {
            tx.execute_batch(
                "
                CREATE TABLE v4_attachment_manifests_new (
                    task_id TEXT NOT NULL DEFAULT '',
                    attachment_id TEXT NOT NULL,
                    sha256 TEXT NOT NULL,
                    payload_json TEXT NOT NULL,
                    created_at TEXT NOT NULL,
                    PRIMARY KEY (task_id, attachment_id)
                );
                INSERT OR REPLACE INTO v4_attachment_manifests_new (task_id, attachment_id, sha256, payload_json, created_at)
                SELECT task_id, attachment_id, sha256, payload_json, created_at FROM v4_attachment_manifests;
                DROP TABLE v4_attachment_manifests;
                ALTER TABLE v4_attachment_manifests_new RENAME TO v4_attachment_manifests;
                CREATE INDEX IF NOT EXISTS idx_v4_attach_task
                    ON v4_attachment_manifests(task_id, created_at DESC);
                ",
            )
            .map_err(|e| format!("Failed migrating v4_attachment_manifests to composite PK: {}", e))?;
        }

        // Additive non-destructive column check for `v31_commit_candidates.approval_json`
        // (persists CommitApproval across restarts while preserving `CURRENT_SCHEMA_VERSION = 10` rollback safety).
        let has_cand_approval: bool = {
            let mut stmt = tx
                .prepare("PRAGMA table_info(v31_commit_candidates)")
                .map_err(|e| format!("Failed inspecting v31_commit_candidates columns: {}", e))?;
            let cols: Vec<String> = stmt
                .query_map([], |row| row.get::<_, String>(1))
                .map_err(|e| format!("Failed reading v31_commit_candidates columns: {}", e))?
                .filter_map(Result::ok)
                .collect();
            cols.iter().any(|c| c == "approval_json")
        };
        if !has_cand_approval {
            tx.execute(
                "ALTER TABLE v31_commit_candidates ADD COLUMN approval_json TEXT NOT NULL DEFAULT ''",
                [],
            )
            .map_err(|e| format!("Failed migrating v31_commit_candidates.approval_json: {}", e))?;
        }

        // Ensure v4 column `assigned_role` exists on migrated v1/v2/v3 databases without touching existing rows.
        let has_assigned_role: bool = {
            let mut stmt = tx
                .prepare("PRAGMA table_info(agent_slots)")
                .map_err(|e| format!("Failed inspecting agent_slots columns: {}", e))?;
            let cols: Vec<String> = stmt
                .query_map([], |row| row.get::<_, String>(1))
                .map_err(|e| format!("Failed reading agent_slots columns: {}", e))?
                .filter_map(Result::ok)
                .collect();
            cols.iter().any(|c| c == "assigned_role")
        };
        if !has_assigned_role {
            tx.execute(
                "ALTER TABLE agent_slots ADD COLUMN assigned_role TEXT NOT NULL DEFAULT ''",
                [],
            )
            .map_err(|e| format!("Failed migrating agent_slots.assigned_role: {}", e))?;
        }

        // Ensure v8 `verified_digest_json` column exists on `orchestrated_tasks` for migrated < v8 databases.
        let has_verified_digest: bool = {
            let mut stmt = tx
                .prepare("PRAGMA table_info(orchestrated_tasks)")
                .map_err(|e| format!("Failed inspecting orchestrated_tasks columns: {}", e))?;
            let cols: Vec<String> = stmt
                .query_map([], |row| row.get::<_, String>(1))
                .map_err(|e| format!("Failed reading orchestrated_tasks columns: {}", e))?
                .filter_map(Result::ok)
                .collect();
            cols.iter().any(|c| c == "verified_digest_json")
        };
        if !has_verified_digest {
            tx.execute(
                "ALTER TABLE orchestrated_tasks ADD COLUMN verified_digest_json TEXT NOT NULL DEFAULT ''",
                [],
            )
            .map_err(|e| format!("Failed migrating orchestrated_tasks.verified_digest_json: {}", e))?;
        }

        // Ensure v7/v8 adaptive routing + prompt assembly columns exist on `orchestration_operations`.
        let op_cols: Vec<String> = {
            let mut stmt = tx
                .prepare("PRAGMA table_info(orchestration_operations)")
                .map_err(|e| format!("Failed inspecting orchestration_operations columns: {}", e))?;
            let cols: Vec<String> = stmt
                .query_map([], |row| row.get::<_, String>(1))
                .map_err(|e| format!("Failed reading orchestration_operations columns: {}", e))?
                .filter_map(Result::ok)
                .collect();
            cols
        };
        for (col_name, col_ddl) in [
            ("complexity_level", "TEXT NOT NULL DEFAULT 'CX2'"),
            ("target_model", "TEXT NOT NULL DEFAULT ''"),
            ("target_effort", "TEXT NOT NULL DEFAULT ''"),
            ("routing_rationale", "TEXT NOT NULL DEFAULT ''"),
            ("assembly_mode", "TEXT NOT NULL DEFAULT ''"),
            ("dispatched_prompt", "TEXT NOT NULL DEFAULT ''"),
            ("candidate_fingerprint_json", "TEXT NOT NULL DEFAULT ''"),
            ("step_objective", "TEXT NOT NULL DEFAULT ''"),
        ] {
            if !op_cols.iter().any(|c| c == col_name) {
                tx.execute(
                    &format!(
                        "ALTER TABLE orchestration_operations ADD COLUMN {} {}",
                        col_name, col_ddl
                    ),
                    [],
                )
                .map_err(|e| {
                    format!(
                        "Failed migrating orchestration_operations.{}: {}",
                        col_name, e
                    )
                })?;
            }
        }

        let existing_version: Option<String> = tx
            .query_row(
                "SELECT value FROM schema_meta WHERE key = 'schema_version'",
                [],
                |row| row.get(0),
            )
            .ok();

        match existing_version {
            None => {
                tx.execute(
                    "INSERT INTO schema_meta (key, value) VALUES ('schema_version', ?1)",
                    params![CURRENT_SCHEMA_VERSION.to_string()],
                )
                .map_err(|e| format!("Failed inserting schema_version: {}", e))?;
                tx.execute(
                    "INSERT OR REPLACE INTO schema_meta (key, value) VALUES ('app_version', ?1)",
                    params![env!("CARGO_PKG_VERSION")],
                )
                .map_err(|e| format!("Failed inserting app_version: {}", e))?;
            }
            Some(v) => {
                let parsed = v.parse::<i64>().unwrap_or(-1);
                if parsed > CURRENT_SCHEMA_VERSION || parsed < 1 {
                    return Err(format!(
                        "Unsupported Bridge V2 database schema version '{}' (expected <= {}). Preserving database untouched.",
                        v, CURRENT_SCHEMA_VERSION
                    ));
                }
                if parsed < CURRENT_SCHEMA_VERSION {
                    // Safe in-place migration v1..v6 -> v7:
                    // Normalize Slot 5 · Flexible to AGY provider (`PAS05`) and migrate the prior
                    // seeded default language `"en"` -> `"vi"` once on `< 7` -> `7` upgrade.
                    if parsed < 7 {
                        let migrate_now = Utc::now().to_rfc3339();
                        let _ = tx.execute(
                            "UPDATE agent_slots SET provider = 'agy', updated_at = ?1 WHERE slot_id = 'flexible' AND provider != 'agy'",
                            params![migrate_now],
                        );
                        let _ = tx.execute(
                            "UPDATE app_settings SET value = 'vi', updated_at = ?1 WHERE key = 'language' AND value = 'en'",
                            params![migrate_now],
                        );
                    }
                    tx.execute(
                        "INSERT OR REPLACE INTO schema_meta (key, value) VALUES ('schema_version', ?1)",
                        params![CURRENT_SCHEMA_VERSION.to_string()],
                    )
                    .map_err(|e| format!("Failed updating schema_version to v{}: {}", CURRENT_SCHEMA_VERSION, e))?;
                    tx.execute(
                        "INSERT OR REPLACE INTO schema_meta (key, value) VALUES ('app_version', ?1)",
                        params![env!("CARGO_PKG_VERSION")],
                    )
                    .map_err(|e| format!("Failed updating app_version on migration: {}", e))?;
                }
            }
        }

        // Seed approved 5/5/3/3/2 shared budgets if missing (never resets existing counters or custom limits!)
        for (key, label, limit) in DEFAULT_SHARED_BUDGETS {
            tx.execute(
                "INSERT OR IGNORE INTO shared_budgets (budget_key, label, used, max_limit) VALUES (?1, ?2, 0, ?3)",
                params![key, label, limit],
            )
            .map_err(|e| format!("Failed seeding shared budget '{}': {}", key, e))?;
        }

        // Seed persistent Agent Slots (5 workflow slots + Agent 6 ad-hoc Hydrogen) if missing
        let now = Utc::now().to_rfc3339();
        let default_slots = [
            ("codex", "codex", "gpt-6.2-sol", "low", "Điều phối viên chính (GPT-6.2 Sol)"),
            ("hydrogen", "agy", "gemini-4-hydrogen", "high", "Thực thi & Sửa lỗi (Hydragon)"),
            ("neon", "agy", "gemini-4-neon", "medium", "Thực thi & Kiến trúc chính (Neon)"),
            ("carbon", "agy", "gemini-4-carbon", "low", "Kiểm chứng QA/QC độc lập (Carbon)"),
            ("flexible", "agy", "gemini-4-neon", "", "Linh hoạt (xóa ngữ cảnh khi đổi vai)"),
            ("agent6", "agy", "gemini-helium", "medium", "Khảo sát & Nghiên cứu chỉ đọc (Helium)"),
            ("neon_orchestrator", "agy", "gemini-pro-orchestrator-neon", "", "Phục hồi môi trường/build/triển khai"),
            ("carbon_orchestrator", "agy", "gemini-pro-orchestrator", "", "Kiểm chứng thực tế GUI/WAV/bằng chứng"),
        ];
        for (slot_id, provider, req_model, req_effort, assignment) in default_slots {
            tx.execute(
                "INSERT OR IGNORE INTO agent_slots
                 (slot_id, provider, requested_model, requested_effort, current_assignment, operation_state, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, 'idle', ?6)",
                params![slot_id, provider, req_model, req_effort, assignment, now],
            )
            .map_err(|e| format!("Failed seeding slot '{}': {}", slot_id, e))?;
        }

        // Seed approved baseline governance rule versions (idempotent)
        for rule in baseline_approved_rules() {
            tx.execute(
                "INSERT INTO governance_rule_versions
                 (rule_id, version, layer, effect, source_decisions, summary, active, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                 ON CONFLICT(rule_id) DO UPDATE SET
                    version = excluded.version,
                    layer = excluded.layer,
                    effect = excluded.effect,
                    source_decisions = excluded.source_decisions,
                    summary = excluded.summary,
                    active = excluded.active,
                    updated_at = excluded.updated_at",
                params![
                    rule.rule_id,
                    rule.version,
                    rule.layer.as_str(),
                    rule.effect.as_str(),
                    rule.source_decisions,
                    rule.summary,
                    if rule.active { 1 } else { 0 },
                    now
                ],
            )
            .map_err(|e| format!("Failed seeding governance rule '{}': {}", rule.rule_id, e))?;
        }

        // Seed singleton Phase 5 orchestration_control row if missing (never resets manual pause or mode!)
        tx.execute(
            "INSERT OR IGNORE INTO orchestration_control
             (id, control_state, manual_pause_active, execution_mode, active_task_id,
              active_execution_owner_slot, active_execution_op_id, flexible_context_state,
              flexible_last_task_id, last_feedback, updated_at)
             VALUES (1, 'idle', 0, 'manual_task', '', '', '', 'clean', '', 'Orchestration idle — ready for bounded task execution.', ?1)",
            params![now],
        )
        .map_err(|e| format!("Failed seeding orchestration_control: {}", e))?;

        // Seed real local projects in `registered_projects` ONLY when empty (X.7 — NEVER seed fake D:\Bridge\Workspaces\AI-Trader!)
        let project_count: i64 = tx
            .query_row("SELECT COUNT(*) FROM registered_projects", [], |row| row.get(0))
            .unwrap_or(0);
        if project_count == 0 {
            let candidates = [
                ("vidisub", "VidiSub", r"C:\Users\ADMIN\Videos\window-app\auto-vidisub"),
                ("bridge-v2", "Bridge V2", r"C:\Users\ADMIN\Videos\window-app\auto-vidisub\.future\codex-agy-bridge"),
            ];
            let mut seeded_any = false;
            for (pid, pname, raw_path) in candidates {
                if let Ok(canon_path) = normalize_canonical_directory_path(raw_path) {
                    let is_sel = if !seeded_any { 1 } else { 0 };
                    let _ = tx.execute(
                        "INSERT OR IGNORE INTO registered_projects
                         (project_id, name, workspace_path, is_selected, created_at, updated_at)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                        params![pid, pname, canon_path, is_sel, now, now],
                    );
                    seeded_any = true;
                }
            }
            if !seeded_any {
                if let Ok(cwd) = std::env::current_dir() {
                    if let Ok(canon_cwd) = normalize_canonical_directory_path(&cwd.to_string_lossy()) {
                        let fallback_name = Path::new(&canon_cwd)
                            .file_name()
                            .map(|n| n.to_string_lossy().to_string())
                            .filter(|s| !s.trim().is_empty())
                            .unwrap_or_else(|| "Local Workspace".to_string());
                        let fallback_id = slugify_project_id(&fallback_name);
                        let _ = tx.execute(
                            "INSERT OR IGNORE INTO registered_projects
                             (project_id, name, workspace_path, is_selected, created_at, updated_at)
                             VALUES (?1, ?2, ?3, 1, ?4, ?5)",
                            params![fallback_id, fallback_name, canon_cwd, now, now],
                        );
                    }
                }
            }
        }

        // Seed durable `app_settings` defaults if missing (INSERT OR IGNORE never overwrites user settings!)
        let defaults = AppSettingsRecord::default();
        let default_ev_bytes = defaults.evidence_handover_max_bytes.to_string();
        let default_reassess_thresh = defaults.reassessment_failure_threshold.to_string();
        let default_tr_timeout = defaults.translator_idle_timeout_secs.to_string();
        let default_toast_secs = defaults.toast_duration_secs.to_string();
        let default_journal_rows = defaults.max_retained_journal_rows.to_string();
        let default_mobile_port = defaults.mobile_sync_port.to_string();
        let seeded_ntfy_topic = generate_random_ntfy_topic();
        let seeded_tunnel_key = generate_random_tunnel_key();
        let seeded_discovery_topic = generate_random_discovery_topic();
        let default_kv = [
            ("language", defaults.language.as_str()),
            ("startup_behavior", defaults.startup_behavior.as_str()),
            ("last_active_page", "0"),
            ("auto_save_layout", "true"),
            ("inspector_collapsed", "false"),
            ("notifications_enabled", "true"),
            ("sound_notifications_enabled", "true"),
            ("default_workspace_path", defaults.default_workspace_path.as_str()),
            ("keep_logs_days", defaults.keep_logs_days.as_str()),
            ("workflow_layout_style", defaults.workflow_layout_style.as_str()),
            ("auto_sequence_highlight", "true"),
            ("notify_on_handoff", "true"),
            ("confirm_external_commands", "true"),
            ("confirm_dependency_changes", "true"),
            ("vcp_local_commit_enabled", "false"),
            ("diagnostics_level", defaults.diagnostics_level.as_str()),
            ("bridge_docs_enabled", "true"),
            ("bridge_docs_folder", defaults.bridge_docs_folder.as_str()),
            ("bridge_docs_auto_gitignore", "true"),
            ("evidence_handover_max_bytes", default_ev_bytes.as_str()),
            ("reassessment_failure_threshold", default_reassess_thresh.as_str()),
            ("translator_idle_timeout_secs", default_tr_timeout.as_str()),
            ("toast_duration_secs", default_toast_secs.as_str()),
            ("max_retained_journal_rows", default_journal_rows.as_str()),
            ("mobile_sync_enabled", "false"),
            ("mobile_sync_port", default_mobile_port.as_str()),
            ("mobile_ntfy_enabled", "false"),
            ("mobile_ntfy_server", defaults.mobile_ntfy_server.as_str()),
            ("mobile_ntfy_topic", seeded_ntfy_topic.as_str()),
            ("mobile_sync_mode", "cloudflare"),
            ("mobile_tunnel_key", seeded_tunnel_key.as_str()),
            ("mobile_discovery_topic", seeded_discovery_topic.as_str()),
            ("mobile_paired_devices_json", "[]"),
            ("desktop_banner_enabled", "true"),
            ("quiet_hours_enabled", "false"),
            ("quiet_hours_start", defaults.quiet_hours_start.as_str()),
            ("quiet_hours_end", defaults.quiet_hours_end.as_str()),
            ("quiet_hours_allow_n4", "true"),
            ("notify_agent_reply", "true"),
            ("notify_plan_ready", "true"),
            ("notify_permission_wait", "true"),
            ("notify_scope_expansion", "true"),
            ("notify_user_acceptance", "true"),
            ("notify_workflow_done_or_blocked", "true"),
            ("notify_connection_issue", "true"),
            ("notify_internal_n0", "false"),
        ];
        for (k, v) in default_kv {
            tx.execute(
                "INSERT OR IGNORE INTO app_settings (key, value, updated_at) VALUES (?1, ?2, ?3)",
                params![k, v, now],
            )
            .map_err(|e| format!("Failed seeding app_settings '{}': {}", k, e))?;
        }

        // Bounded operational journal retention hygiene on startup (`X.16 §28`: uses persisted `max_retained_journal_rows`, default 2,000)
        let retained_journal_rows: usize = tx
            .query_row(
                "SELECT value FROM app_settings WHERE key = 'max_retained_journal_rows'",
                [],
                |row| row.get::<_, String>(0),
            )
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .map(clamp_max_journal_rows)
            .unwrap_or(DEFAULT_MAX_RETAINED_JOURNAL_ROWS);
        let max_journal_id: Option<i64> = tx
            .query_row("SELECT MAX(id) FROM slot_journal", [], |row| row.get(0))
            .ok()
            .flatten();
        if let Some(last_id) = max_journal_id {
            if last_id > retained_journal_rows as i64 {
                let cutoff = last_id.saturating_sub(retained_journal_rows as i64);
                let _ = tx.execute("DELETE FROM slot_journal WHERE id <= ?1", params![cutoff]);
            }
        }

        tx.commit()
            .map_err(|e| format!("Failed committing schema initialization: {}", e))
    }

    pub fn load_slots(&self) -> Result<Vec<PersistedSlotRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT slot_id, provider, selected_session_id, selected_session_title,
                        requested_model, requested_effort, observed_model, observed_effort,
                        workspace_path, session_generation, current_assignment, assigned_role,
                        operation_state, last_operation_id, updated_at
                 FROM agent_slots",
            )
            .map_err(|e| format!("Failed querying agent_slots: {}", e))?;

        let rows = stmt
            .query_map([], |row| {
                Ok(PersistedSlotRecord {
                    slot_id: row.get(0)?,
                    provider: row.get(1)?,
                    selected_session_id: row.get(2)?,
                    selected_session_title: row.get(3)?,
                    requested_model: row.get(4)?,
                    requested_effort: row.get(5)?,
                    observed_model: row.get(6)?,
                    observed_effort: row.get(7)?,
                    workspace_path: row.get(8)?,
                    session_generation: row.get(9)?,
                    current_assignment: row.get(10)?,
                    assigned_role: row.get(11)?,
                    operation_state: row.get(12)?,
                    last_operation_id: row.get(13)?,
                    updated_at: row.get(14)?,
                })
            })
            .map_err(|e| format!("Failed mapping agent_slots: {}", e))?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| format!("Failed reading agent_slot row: {}", e))?);
        }
        Ok(out)
    }

    pub fn upsert_slot(&self, rec: &PersistedSlotRecord) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO agent_slots (
                slot_id, provider, selected_session_id, selected_session_title,
                requested_model, requested_effort, observed_model, observed_effort,
                workspace_path, session_generation, current_assignment, assigned_role,
                operation_state, last_operation_id, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
             ON CONFLICT(slot_id) DO UPDATE SET
                provider = excluded.provider,
                selected_session_id = excluded.selected_session_id,
                selected_session_title = excluded.selected_session_title,
                requested_model = excluded.requested_model,
                requested_effort = excluded.requested_effort,
                observed_model = excluded.observed_model,
                observed_effort = excluded.observed_effort,
                workspace_path = excluded.workspace_path,
                session_generation = excluded.session_generation,
                current_assignment = excluded.current_assignment,
                assigned_role = excluded.assigned_role,
                operation_state = excluded.operation_state,
                last_operation_id = excluded.last_operation_id,
                updated_at = excluded.updated_at",
            params![
                rec.slot_id,
                rec.provider,
                rec.selected_session_id,
                rec.selected_session_title,
                rec.requested_model,
                rec.requested_effort,
                rec.observed_model,
                rec.observed_effort,
                rec.workspace_path,
                rec.session_generation,
                rec.current_assignment,
                rec.assigned_role,
                rec.operation_state,
                rec.last_operation_id,
                Utc::now().to_rfc3339(),
            ],
        )
        .map_err(|e| format!("Failed saving slot '{}': {}", rec.slot_id, e))?;
        Ok(())
    }

    /// Reconciles any in-flight operation states left behind by an unexpected shutdown/crash
    /// into durable `unknown` state so Bridge NEVER blindly replays or drops ownership on restart.
    pub fn mark_inflight_operations_unknown_on_startup(&self) -> Result<Vec<String>, String> {
        let mut conn = self.connect()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting startup reconciliation tx: {}", e))?;

        let mut affected = Vec::new();
        {
            let mut stmt = tx
                .prepare("SELECT slot_id FROM agent_slots WHERE operation_state IN ('sending', 'cancelling')")
                .map_err(|e| format!("Failed querying inflight slots: {}", e))?;
            let rows = stmt
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(|e| format!("Failed reading inflight slots: {}", e))?;
            for r in rows {
                affected.push(r.map_err(|e| e.to_string())?);
            }
        }

        let now = Utc::now().to_rfc3339();
        for slot_id in &affected {
            tx.execute(
                "UPDATE agent_slots SET operation_state = 'unknown', updated_at = ?1 WHERE slot_id = ?2",
                params![now, slot_id],
            )
            .map_err(|e| format!("Failed marking slot '{}' unknown: {}", slot_id, e))?;
            tx.execute(
                "INSERT INTO slot_journal (slot_id, event_code, detail, created_at) VALUES (?1, 'RECOVERY-UNKNOWN', 'Previous in-flight operation interrupted before terminal confirmation; reconciliation required.', ?2)",
                params![slot_id, now],
            )
            .map_err(|e| format!("Failed journaling recovery for '{}': {}", slot_id, e))?;
        }

        tx.commit()
            .map_err(|e| format!("Failed committing startup reconciliation: {}", e))?;
        Ok(affected)
    }

    pub fn load_favorites(&self) -> Result<Vec<FavoriteSessionRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT provider, session_id, title, cwd, last_updated_at, starred_at
                 FROM favorite_sessions
                 ORDER BY starred_at DESC",
            )
            .map_err(|e| format!("Failed querying favorite_sessions: {}", e))?;

        let rows = stmt
            .query_map([], |row| {
                Ok(FavoriteSessionRecord {
                    provider: row.get(0)?,
                    session_id: row.get(1)?,
                    title: row.get(2)?,
                    cwd: row.get(3)?,
                    last_updated_at: row.get(4)?,
                    starred_at: row.get(5)?,
                })
            })
            .map_err(|e| format!("Failed mapping favorites: {}", e))?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn set_favorite(
        &self,
        provider: &str,
        session_id: &str,
        title: &str,
        cwd: &str,
        last_updated_at: &str,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO favorite_sessions (provider, session_id, title, cwd, last_updated_at, starred_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(provider, session_id) DO UPDATE SET
                title = CASE WHEN excluded.title != '' THEN excluded.title ELSE favorite_sessions.title END,
                cwd = CASE WHEN excluded.cwd != '' THEN excluded.cwd ELSE favorite_sessions.cwd END,
                last_updated_at = CASE WHEN excluded.last_updated_at != '' THEN excluded.last_updated_at ELSE favorite_sessions.last_updated_at END",
            params![
                provider,
                session_id,
                title,
                cwd,
                last_updated_at,
                Utc::now().to_rfc3339()
            ],
        )
        .map_err(|e| format!("Failed saving favorite ({}, {}): {}", provider, session_id, e))?;
        Ok(())
    }

    pub fn remove_favorite(&self, provider: &str, session_id: &str) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "DELETE FROM favorite_sessions WHERE provider = ?1 AND session_id = ?2",
            params![provider, session_id],
        )
        .map_err(|e| format!("Failed removing favorite ({}, {}): {}", provider, session_id, e))?;
        Ok(())
    }

    fn load_budgets_with_conn(conn: &Connection) -> Result<Vec<PersistedBudgetRecord>, String> {
        let mut stmt = conn
            .prepare("SELECT budget_key, label, used, max_limit FROM shared_budgets")
            .map_err(|e| format!("Failed querying shared_budgets: {}", e))?;

        let order = [
            "planning_revision",
            "implementation_revision",
            "dynamic_replanning",
            "transport_retry",
            "reassessment",
        ];
        let rows = stmt
            .query_map([], |row| {
                Ok(PersistedBudgetRecord {
                    key: row.get(0)?,
                    label: row.get(1)?,
                    used: row.get(2)?,
                    limit: row.get(3)?,
                })
            })
            .map_err(|e| format!("Failed mapping shared_budgets: {}", e))?;

        let mut map = std::collections::HashMap::new();
        for r in rows {
            let rec = r.map_err(|e| e.to_string())?;
            map.insert(rec.key.clone(), rec);
        }
        let mut out = Vec::new();
        for k in order {
            if let Some(mut rec) = map.remove(k) {
                rec.limit = clamp_shared_budget_limit(rec.limit);
                out.push(rec);
            }
        }
        Ok(out)
    }

    pub fn load_budgets(&self) -> Result<Vec<PersistedBudgetRecord>, String> {
        let conn = self.connect()?;
        Self::load_budgets_with_conn(&conn)
    }

    /// Updates a single shared execution budget `max_limit` durably (`1..=50`, never `0` or unlimited; `Stage 3.10 §3.1`).
    pub fn update_budget_limit(&self, budget_key: &str, max_limit: i32) -> Result<(), String> {
        let key = budget_key.trim();
        if default_shared_budget_limit(key).is_none() {
            return Err(format!("Unknown shared budget key '{}'.", key));
        }
        let clamped = clamp_shared_budget_limit(max_limit);
        let conn = self.connect()?;
        let affected = conn
            .execute(
                "UPDATE shared_budgets SET max_limit = ?1 WHERE budget_key = ?2",
                params![clamped, key],
            )
            .map_err(|e| format!("Failed updating shared_budgets '{}' max_limit: {}", key, e))?;
        if affected == 0 {
            let label = DEFAULT_SHARED_BUDGETS
                .iter()
                .find(|(k, _, _)| *k == key)
                .map(|(_, lbl, _)| *lbl)
                .unwrap_or(key);
            conn.execute(
                "INSERT INTO shared_budgets (budget_key, label, used, max_limit) VALUES (?1, ?2, 0, ?3)",
                params![key, label, clamped],
            )
            .map_err(|e| format!("Failed inserting shared_budgets '{}': {}", key, e))?;
        }
        Ok(())
    }

    /// Restores the 5 `shared_budgets` `max_limit` caps to approved defaults (`5 / 5 / 3 / 3 / 2`) while preserving `used` (`Stage 3.10 §3.1`).
    pub fn reset_shared_budget_limits_to_default(&self) -> Result<Vec<PersistedBudgetRecord>, String> {
        let mut conn = self.connect()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting reset_shared_budget_limits tx: {}", e))?;
        for (key, label, default_limit) in DEFAULT_SHARED_BUDGETS {
            let affected = tx
                .execute(
                    "UPDATE shared_budgets SET max_limit = ?1 WHERE budget_key = ?2",
                    params![default_limit, key],
                )
                .map_err(|e| format!("Failed resetting shared budget '{}': {}", key, e))?;
            if affected == 0 {
                tx.execute(
                    "INSERT INTO shared_budgets (budget_key, label, used, max_limit) VALUES (?1, ?2, 0, ?3)",
                    params![key, label, default_limit],
                )
                .map_err(|e| format!("Failed seeding default shared budget '{}': {}", key, e))?;
            }
        }
        tx.commit()
            .map_err(|e| format!("Failed committing reset_shared_budget_limits tx: {}", e))?;
        Self::load_budgets_with_conn(&conn)
    }

    /// Resets `used = 0` across all 5 shared execution budgets (caller enforces Idle + zero active reservations; `Stage 3.10 §3.1`).
    pub fn reset_shared_budgets_used_counters(&self) -> Result<Vec<PersistedBudgetRecord>, String> {
        let conn = self.connect()?;
        conn.execute("UPDATE shared_budgets SET used = 0", [])
            .map_err(|e| format!("Failed resetting shared_budgets used counters: {}", e))?;
        Self::load_budgets_with_conn(&conn)
    }

    /// $O(1)$ primary-key range pruning on `slot_journal` (`Stage 4B AUD-15`).
    fn prune_slot_journal_o1_with_conn(conn: &Connection, max_rows: usize) -> Result<usize, String> {
        let clamped = clamp_max_journal_rows(max_rows);
        let max_id: Option<i64> = conn
            .query_row("SELECT MAX(id) FROM slot_journal", [], |row| row.get(0))
            .ok()
            .flatten();
        if let Some(last_id) = max_id {
            if last_id > clamped as i64 {
                let cutoff = last_id.saturating_sub(clamped as i64);
                let deleted = conn
                    .execute("DELETE FROM slot_journal WHERE id <= ?1", params![cutoff])
                    .map_err(|e| format!("Failed O(1) pruning slot_journal: {}", e))?;
                return Ok(deleted);
            }
        }
        Ok(0)
    }

    pub fn append_journal(&self, slot_id: &str, event_code: &str, detail: &str) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO slot_journal (slot_id, event_code, detail, created_at) VALUES (?1, ?2, ?3, ?4)",
            params![slot_id, event_code, detail, Utc::now().to_rfc3339()],
        )
        .map_err(|e| format!("Failed appending slot journal: {}", e))?;
        let last_id = conn.last_insert_rowid();
        let retained_journal_rows: usize = conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = 'max_retained_journal_rows'",
                [],
                |row| row.get::<_, String>(0),
            )
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .map(clamp_max_journal_rows)
            .unwrap_or(DEFAULT_MAX_RETAINED_JOURNAL_ROWS);
        if last_id > retained_journal_rows as i64 {
            let cutoff = last_id.saturating_sub(retained_journal_rows as i64);
            let _ = conn.execute("DELETE FROM slot_journal WHERE id <= ?1", params![cutoff]);
        }
        Ok(())
    }

    pub fn upsert_session_label(&self, rec: &SessionLabelRecord) -> Result<(), String> {
        let conn = self.connect()?;
        let created = if rec.created_at.trim().is_empty() {
            Utc::now().to_rfc3339()
        } else {
            rec.created_at.clone()
        };
        conn.execute(
            "INSERT INTO session_labels (provider, session_id, slot_tag, initial_title, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(provider, session_id) DO UPDATE SET
                slot_tag = excluded.slot_tag,
                initial_title = excluded.initial_title",
            params![
                rec.provider,
                rec.session_id,
                rec.slot_tag,
                rec.initial_title,
                created,
            ],
        )
        .map_err(|e| {
            format!(
                "Failed saving session_label ({}, {}): {}",
                rec.provider, rec.session_id, e
            )
        })?;
        Ok(())
    }

    pub fn load_session_labels(
        &self,
    ) -> Result<std::collections::HashMap<(String, String), SessionLabelRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT provider, session_id, slot_tag, initial_title, created_at
                 FROM session_labels",
            )
            .map_err(|e| format!("Failed querying session_labels: {}", e))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(SessionLabelRecord {
                    provider: row.get(0)?,
                    session_id: row.get(1)?,
                    slot_tag: row.get(2)?,
                    initial_title: row.get(3)?,
                    created_at: row.get(4)?,
                })
            })
            .map_err(|e| format!("Failed mapping session_labels: {}", e))?;

        let mut map = std::collections::HashMap::new();
        for r in rows {
            let rec = r.map_err(|e| e.to_string())?;
            map.insert((rec.provider.clone(), rec.session_id.clone()), rec);
        }
        Ok(map)
    }

    pub fn next_conversation_seq(&self, provider: &str, native_session_id: &str) -> Result<i64, String> {
        let conn = self.connect()?;
        let max_seq: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(seq_order), 0) FROM conversation_messages WHERE provider = ?1 AND native_session_id = ?2",
                params![provider, native_session_id],
                |row| row.get(0),
            )
            .map_err(|e| format!("Failed reading max seq_order: {}", e))?;
        Ok(max_seq + 10)
    }

    /// Loads up to `limit` most recent persisted messages for `(provider, native_session_id)` in chronological order.
    pub fn load_conversation_messages(
        &self,
        provider: &str,
        native_session_id: &str,
        limit: usize,
    ) -> Result<Vec<PersistedMessageRecord>, String> {
        if native_session_id.trim().is_empty() {
            return Ok(vec![]);
        }
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT provider, native_session_id, slot_id, message_uid,
                        native_turn_id, native_item_id, operation_id,
                        role, author, meta, content_md, seq_order,
                        status, provenance, created_at
                 FROM (
                     SELECT * FROM conversation_messages
                     WHERE provider = ?1 AND native_session_id = ?2
                     ORDER BY seq_order DESC, id DESC
                     LIMIT ?3
                 ) sub
                 ORDER BY seq_order ASC, id ASC",
            )
            .map_err(|e| format!("Failed querying conversation_messages: {}", e))?;

        let rows = stmt
            .query_map(params![provider, native_session_id, limit as i64], |row| {
                Ok(PersistedMessageRecord {
                    provider: row.get(0)?,
                    native_session_id: row.get(1)?,
                    slot_id: row.get(2)?,
                    message_uid: row.get(3)?,
                    native_turn_id: row.get(4)?,
                    native_item_id: row.get(5)?,
                    operation_id: row.get(6)?,
                    role: row.get(7)?,
                    author: row.get(8)?,
                    meta: row.get(9)?,
                    content_md: row.get(10)?,
                    seq_order: row.get(11)?,
                    status: row.get(12)?,
                    provenance: row.get(13)?,
                    created_at: row.get(14)?,
                })
            })
            .map_err(|e| format!("Failed mapping conversation_messages: {}", e))?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    /// Durable checkpoint upsert for a single message (user send or terminal/interrupted assistant outcome).
    /// Never called per streamed token!
    pub fn upsert_conversation_message(&self, rec: &PersistedMessageRecord) -> Result<(), String> {
        if rec.native_session_id.trim().is_empty() || rec.message_uid.trim().is_empty() {
            return Ok(());
        }
        let conn = self.connect()?;
        let now = Utc::now().to_rfc3339();
        let created = if rec.created_at.trim().is_empty() {
            now.as_str()
        } else {
            rec.created_at.as_str()
        };
        conn.execute(
            "INSERT INTO conversation_messages (
                provider, native_session_id, slot_id, message_uid,
                native_turn_id, native_item_id, operation_id,
                role, author, meta, content_md, seq_order,
                status, provenance, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
             ON CONFLICT(message_uid) DO UPDATE SET
                slot_id = CASE WHEN excluded.slot_id != '' THEN excluded.slot_id ELSE conversation_messages.slot_id END,
                native_turn_id = CASE WHEN excluded.native_turn_id != '' THEN excluded.native_turn_id ELSE conversation_messages.native_turn_id END,
                native_item_id = CASE WHEN excluded.native_item_id != '' THEN excluded.native_item_id ELSE conversation_messages.native_item_id END,
                author = CASE WHEN excluded.author != '' THEN excluded.author ELSE conversation_messages.author END,
                meta = CASE WHEN excluded.meta != '' THEN excluded.meta ELSE conversation_messages.meta END,
                content_md = excluded.content_md,
                status = excluded.status,
                provenance = excluded.provenance,
                updated_at = excluded.updated_at",
            params![
                rec.provider,
                rec.native_session_id,
                rec.slot_id,
                rec.message_uid,
                rec.native_turn_id,
                rec.native_item_id,
                rec.operation_id,
                rec.role,
                rec.author,
                rec.meta,
                rec.content_md,
                rec.seq_order,
                rec.status,
                rec.provenance,
                created,
                now,
            ],
        )
        .map_err(|e| format!("Failed saving conversation message '{}': {}", rec.message_uid, e))?;
        Ok(())
    }

    pub fn upsert_conversation_messages_batch(
        &self,
        records: &[PersistedMessageRecord],
    ) -> Result<(), String> {
        if records.is_empty() {
            return Ok(());
        }
        let mut conn = self.connect()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting message batch tx: {}", e))?;
        let now = Utc::now().to_rfc3339();
        for rec in records {
            if rec.native_session_id.trim().is_empty() || rec.message_uid.trim().is_empty() {
                continue;
            }
            let created = if rec.created_at.trim().is_empty() {
                now.as_str()
            } else {
                rec.created_at.as_str()
            };
            tx.execute(
                "INSERT INTO conversation_messages (
                    provider, native_session_id, slot_id, message_uid,
                    native_turn_id, native_item_id, operation_id,
                    role, author, meta, content_md, seq_order,
                    status, provenance, created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
                 ON CONFLICT(message_uid) DO UPDATE SET
                    slot_id = CASE WHEN excluded.slot_id != '' THEN excluded.slot_id ELSE conversation_messages.slot_id END,
                    native_turn_id = CASE WHEN excluded.native_turn_id != '' THEN excluded.native_turn_id ELSE conversation_messages.native_turn_id END,
                    native_item_id = CASE WHEN excluded.native_item_id != '' THEN excluded.native_item_id ELSE conversation_messages.native_item_id END,
                    author = CASE WHEN excluded.author != '' THEN excluded.author ELSE conversation_messages.author END,
                    meta = CASE WHEN excluded.meta != '' THEN excluded.meta ELSE conversation_messages.meta END,
                    content_md = excluded.content_md,
                    status = excluded.status,
                    provenance = excluded.provenance,
                    updated_at = excluded.updated_at",
                params![
                    rec.provider,
                    rec.native_session_id,
                    rec.slot_id,
                    rec.message_uid,
                    rec.native_turn_id,
                    rec.native_item_id,
                    rec.operation_id,
                    rec.role,
                    rec.author,
                    rec.meta,
                    rec.content_md,
                    rec.seq_order,
                    rec.status,
                    rec.provenance,
                    created,
                    now,
                ],
            )
            .map_err(|e| format!("Failed batch saving message '{}': {}", rec.message_uid, e))?;
        }
        tx.commit()
            .map_err(|e| format!("Failed committing message batch: {}", e))
    }

    // --- Phase 4 Governance Persistence (Schema v3) ---

    #[allow(dead_code)]
    pub fn schema_version(&self) -> Result<i64, String> {
        let conn = self.connect()?;
        let v: String = conn
            .query_row(
                "SELECT value FROM schema_meta WHERE key = 'schema_version'",
                [],
                |row| row.get(0),
            )
            .map_err(|e| format!("Failed reading schema_version: {}", e))?;
        v.parse::<i64>()
            .map_err(|e| format!("Invalid schema_version '{}': {}", v, e))
    }

    #[allow(dead_code)]
    pub fn upsert_governance_rule_version(&self, rule: &GovernanceRule) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO governance_rule_versions
             (rule_id, version, layer, effect, source_decisions, summary, active, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(rule_id) DO UPDATE SET
                version = excluded.version,
                layer = excluded.layer,
                effect = excluded.effect,
                source_decisions = excluded.source_decisions,
                summary = excluded.summary,
                active = excluded.active,
                updated_at = excluded.updated_at",
            params![
                rule.rule_id,
                rule.version,
                rule.layer.as_str(),
                rule.effect.as_str(),
                rule.source_decisions,
                rule.summary,
                if rule.active { 1 } else { 0 },
                Utc::now().to_rfc3339()
            ],
        )
        .map_err(|e| format!("Failed saving governance rule '{}': {}", rule.rule_id, e))?;
        Ok(())
    }

    pub fn load_governance_approvals(&self) -> Result<Vec<ApprovalRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT approval_id, action_kind, target_slot_id, project_id, workspace_path,
                        task_id, session_generation, scope, status, granted_by,
                        requested_reason, decision_note, conditions_json,
                        created_at, decided_at, revoked_at
                 FROM governance_approvals
                 ORDER BY created_at DESC
                 LIMIT 200",
            )
            .map_err(|e| format!("Failed querying governance_approvals: {}", e))?;

        let rows = stmt
            .query_map([], |row| {
                let scope_s: String = row.get(7)?;
                let status_s: String = row.get(8)?;
                let cond_json: String = row.get(12)?;
                let conditions: Vec<ApprovalCondition> =
                    serde_json::from_str(&cond_json).unwrap_or_default();
                Ok(ApprovalRecord {
                    approval_id: row.get(0)?,
                    action_kind: row.get(1)?,
                    target_slot_id: row.get(2)?,
                    project_id: row.get(3)?,
                    workspace_path: row.get(4)?,
                    task_id: row.get(5)?,
                    session_generation: row.get(6)?,
                    scope: ApprovalScope::from_str(&scope_s).unwrap_or(ApprovalScope::Once),
                    status: ApprovalStatus::from_str(&status_s),
                    granted_by: row.get(9)?,
                    requested_reason: row.get(10)?,
                    decision_note: row.get(11)?,
                    conditions,
                    created_at: row.get(13)?,
                    decided_at: row.get(14)?,
                    revoked_at: row.get(15)?,
                })
            })
            .map_err(|e| format!("Failed mapping governance_approvals: {}", e))?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    fn exec_upsert_approval_on_tx(
        tx: &rusqlite::Transaction<'_>,
        rec: &ApprovalRecord,
    ) -> Result<(), String> {
        let cond_json =
            serde_json::to_string(&rec.conditions).unwrap_or_else(|_| "[]".to_string());
        tx.execute(
            "INSERT INTO governance_approvals (
                approval_id, action_kind, target_slot_id, project_id, workspace_path,
                task_id, session_generation, scope, status, granted_by,
                requested_reason, decision_note, conditions_json,
                created_at, decided_at, revoked_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
             ON CONFLICT(approval_id) DO UPDATE SET
                status = excluded.status,
                granted_by = excluded.granted_by,
                decision_note = excluded.decision_note,
                conditions_json = excluded.conditions_json,
                decided_at = excluded.decided_at,
                revoked_at = excluded.revoked_at",
            params![
                rec.approval_id,
                rec.action_kind,
                rec.target_slot_id,
                rec.project_id,
                rec.workspace_path,
                rec.task_id,
                rec.session_generation,
                rec.scope.as_str(),
                rec.status.as_str(),
                rec.granted_by,
                rec.requested_reason,
                rec.decision_note,
                cond_json,
                rec.created_at,
                rec.decided_at,
                rec.revoked_at,
            ],
        )
        .map_err(|e| format!("Failed saving governance approval '{}': {}", rec.approval_id, e))?;
        Ok(())
    }

    pub fn upsert_governance_approval(&self, rec: &ApprovalRecord) -> Result<(), String> {
        let mut conn = self.connect()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting governance approval tx: {}", e))?;
        Self::exec_upsert_approval_on_tx(&tx, rec)?;
        tx.commit()
            .map_err(|e| format!("Failed committing governance approval '{}': {}", rec.approval_id, e))
    }

    /// Atomically persists an optional `orchestrated_tasks` update (e.g., expanded `target_paths`)
    /// together with the DA3 `governance_approvals` decision inside a single SQLite transaction.
    /// Zero schema change; if either write fails (or `fail_after_task_for_test` triggers), SQLite
    /// rolls back both tables cleanly.
    pub fn persist_scope_expansion_decision_atomic(
        &self,
        task: Option<&OrchestratedTask>,
        approval: &ApprovalRecord,
        fail_after_task_for_test: bool,
    ) -> Result<(), String> {
        self.persist_scope_expansion_decisions_batch_atomic(
            task,
            std::slice::from_ref(approval),
            fail_after_task_for_test,
        )
    }

    pub fn persist_scope_expansion_decisions_batch_atomic(
        &self,
        task: Option<&OrchestratedTask>,
        approvals: &[ApprovalRecord],
        fail_after_task_for_test: bool,
    ) -> Result<(), String> {
        let mut conn = self.connect()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting scope expansion decision tx: {}", e))?;
        if let Some(t) = task {
            Self::exec_upsert_task_on_tx(&tx, t)?;
        }
        if fail_after_task_for_test {
            return Err("Injected DB transaction failure after task target_paths write".to_string());
        }
        for approval in approvals {
            Self::exec_upsert_approval_on_tx(&tx, approval)?;
        }
        tx.commit()
            .map_err(|e| format!("Failed committing scope expansion decision tx: {}", e))
    }

    pub fn load_governance_ownerships(&self) -> Result<Vec<WorkspaceOwnershipRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT ownership_id, workspace_path, path_scope_json, holder_slot, holder_role,
                        session_generation, task_id, mode, state, acquired_at, updated_at
                 FROM governance_ownership
                 ORDER BY updated_at DESC
                 LIMIT 200",
            )
            .map_err(|e| format!("Failed querying governance_ownership: {}", e))?;

        let rows = stmt
            .query_map([], |row| {
                let paths_json: String = row.get(2)?;
                let mode_s: String = row.get(7)?;
                let state_s: String = row.get(8)?;
                Ok(WorkspaceOwnershipRecord {
                    ownership_id: row.get(0)?,
                    workspace_path: row.get(1)?,
                    path_scope: serde_json::from_str(&paths_json).unwrap_or_default(),
                    holder_slot: row.get(3)?,
                    holder_role: row.get(4)?,
                    session_generation: row.get(5)?,
                    task_id: row.get(6)?,
                    mode: OwnershipMode::from_str(&mode_s),
                    state: OwnershipState::from_str(&state_s),
                    acquired_at: row.get(9)?,
                    updated_at: row.get(10)?,
                })
            })
            .map_err(|e| format!("Failed mapping governance_ownership: {}", e))?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn upsert_governance_ownership(&self, rec: &WorkspaceOwnershipRecord) -> Result<(), String> {
        let conn = self.connect()?;
        let paths_json =
            serde_json::to_string(&rec.path_scope).unwrap_or_else(|_| "[]".to_string());
        conn.execute(
            "INSERT INTO governance_ownership (
                ownership_id, workspace_path, path_scope_json, holder_slot, holder_role,
                session_generation, task_id, mode, state, acquired_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(ownership_id) DO UPDATE SET
                path_scope_json = excluded.path_scope_json,
                state = excluded.state,
                updated_at = excluded.updated_at",
            params![
                rec.ownership_id,
                rec.workspace_path,
                paths_json,
                rec.holder_slot,
                rec.holder_role,
                rec.session_generation,
                rec.task_id,
                rec.mode.as_str(),
                rec.state.as_str(),
                rec.acquired_at,
                rec.updated_at,
            ],
        )
        .map_err(|e| {
            format!(
                "Failed saving governance ownership '{}': {}",
                rec.ownership_id, e
            )
        })?;
        Ok(())
    }

    /// On startup, any active ExclusiveWriter ownership left from a previous process
    /// transitions into `uncertain_reconciliation` so Bridge NEVER blindly drops write protection
    /// or assumes an interrupted writer completed cleanly (`DEC-142`, `C05-R04`).
    pub fn reconcile_startup_ownerships(&self) -> Result<Vec<String>, String> {
        let mut conn = self.connect()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting ownership reconciliation tx: {}", e))?;

        let mut affected = Vec::new();
        {
            let mut stmt = tx
                .prepare(
                    "SELECT ownership_id, holder_slot, workspace_path
                     FROM governance_ownership
                     WHERE mode = 'exclusive_writer' AND state = 'active'",
                )
                .map_err(|e| format!("Failed querying active exclusive writers: {}", e))?;
            let rows = stmt
                .query_map([], |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                    ))
                })
                .map_err(|e| format!("Failed reading active exclusive writers: {}", e))?;
            for r in rows {
                affected.push(r.map_err(|e| e.to_string())?);
            }
        }

        let now = Utc::now().to_rfc3339();
        let mut ids = Vec::new();
        for (own_id, slot_id, ws) in affected {
            tx.execute(
                "UPDATE governance_ownership
                 SET state = 'uncertain_reconciliation', updated_at = ?1
                 WHERE ownership_id = ?2",
                params![now, own_id],
            )
            .map_err(|e| format!("Failed marking ownership '{}' uncertain: {}", own_id, e))?;
            tx.execute(
                "INSERT INTO slot_journal (slot_id, event_code, detail, created_at)
                 VALUES (?1, 'GOV-OWNERSHIP-UNKNOWN', ?2, ?3)",
                params![
                    slot_id,
                    format!(
                        "ExclusiveWriter ownership '{}' on '{}' was active before restart; reconciliation required before new writes.",
                        own_id, ws
                    ),
                    now
                ],
            )
            .map_err(|e| format!("Failed journaling ownership reconciliation: {}", e))?;
            ids.push(own_id);
        }

        tx.commit()
            .map_err(|e| format!("Failed committing ownership reconciliation: {}", e))?;
        Ok(ids)
    }

    pub fn append_governance_decision(&self, rec: &GovernanceDecisionRecord) -> Result<i64, String> {
        let conn = self.connect()?;
        let refs_json = serde_json::to_string(&rec.rule_refs).unwrap_or_else(|_| "[]".to_string());
        let outcome_s = serde_json::to_string(&rec.outcome)
            .unwrap_or_else(|_| format!("\"{}\"", rec.outcome.as_str()));
        let auth_s = serde_json::to_string(&rec.required_authority)
            .unwrap_or_else(|_| format!("\"{}\"", rec.required_authority.as_str()));
        let auto_s = serde_json::to_string(&rec.autonomy_class)
            .unwrap_or_else(|_| format!("\"{}\"", rec.autonomy_class.as_str()));
        let bound_s = serde_json::to_string(&rec.enforcement_boundary)
            .unwrap_or_else(|_| format!("\"{}\"", rec.enforcement_boundary.as_str()));
        let created = if rec.created_at.is_empty() {
            Utc::now().to_rfc3339()
        } else {
            rec.created_at.clone()
        };

        conn.execute(
            "INSERT INTO governance_decisions (
                slot_id, role, action_kind, workspace_path, outcome,
                required_authority, autonomy_class, enforcement_boundary,
                rule_refs_json, approval_id, explanation, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                rec.slot_id,
                rec.role,
                rec.action_kind,
                rec.workspace_path,
                outcome_s,
                auth_s,
                auto_s,
                bound_s,
                refs_json,
                rec.approval_id,
                rec.explanation,
                created,
            ],
        )
        .map_err(|e| format!("Failed appending governance decision: {}", e))?;
        let id = conn.last_insert_rowid();
        if id > 300 {
            let _ = conn.execute(
                "DELETE FROM governance_decisions WHERE id <= ?1",
                params![id.saturating_sub(300)],
            );
        }
        Ok(id)
    }

    pub fn load_recent_governance_decisions(
        &self,
        limit: usize,
    ) -> Result<Vec<GovernanceDecisionRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, slot_id, role, action_kind, workspace_path, outcome,
                        required_authority, autonomy_class, enforcement_boundary,
                        rule_refs_json, approval_id, explanation, created_at
                 FROM governance_decisions
                 ORDER BY id DESC
                 LIMIT ?1",
            )
            .map_err(|e| format!("Failed querying governance_decisions: {}", e))?;

        let rows = stmt
            .query_map(params![limit as i64], |row| {
                let outcome_s: String = row.get(5)?;
                let auth_s: String = row.get(6)?;
                let auto_s: String = row.get(7)?;
                let bound_s: String = row.get(8)?;
                let refs_json: String = row.get(9)?;
                Ok(GovernanceDecisionRecord {
                    id: row.get(0)?,
                    slot_id: row.get(1)?,
                    role: row.get(2)?,
                    action_kind: row.get(3)?,
                    workspace_path: row.get(4)?,
                    outcome: serde_json::from_str(&outcome_s)
                        .unwrap_or(PermissionOutcome::Uncertain),
                    required_authority: serde_json::from_str(&auth_s)
                        .unwrap_or(AuthorityTier::Da3ProductAuthority),
                    autonomy_class: serde_json::from_str(&auto_s)
                        .unwrap_or(AutonomyDecisionClass::ProductAuthorityRequired),
                    enforcement_boundary: serde_json::from_str(&bound_s)
                        .unwrap_or(EnforcementBoundary::PreventiveBridgeEnforced),
                    rule_refs: serde_json::from_str(&refs_json).unwrap_or_default(),
                    approval_id: row.get(10)?,
                    explanation: row.get(11)?,
                    created_at: row.get(12)?,
                })
            })
            .map_err(|e| format!("Failed mapping governance_decisions: {}", e))?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn upsert_verification_ref(&self, rec: &VerificationReferenceRecord) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO governance_verification_refs (
                ref_id, candidate_id, workspace_path, author_slot, verifier_slot,
                vcp_eligible, codex_accepted, summary, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
             ON CONFLICT(ref_id) DO UPDATE SET
                verifier_slot = excluded.verifier_slot,
                vcp_eligible = excluded.vcp_eligible,
                codex_accepted = excluded.codex_accepted,
                summary = excluded.summary",
            params![
                rec.ref_id,
                rec.candidate_id,
                rec.workspace_path,
                rec.author_slot,
                rec.verifier_slot,
                if rec.vcp_eligible { 1 } else { 0 },
                if rec.codex_accepted { 1 } else { 0 },
                rec.summary,
                rec.created_at,
            ],
        )
        .map_err(|e| format!("Failed saving verification ref '{}': {}", rec.ref_id, e))?;
        Ok(())
    }

    pub fn load_verification_refs(&self) -> Result<Vec<VerificationReferenceRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT ref_id, candidate_id, workspace_path, author_slot, verifier_slot,
                        vcp_eligible, codex_accepted, summary, created_at
                 FROM governance_verification_refs
                 ORDER BY created_at DESC
                 LIMIT 100",
            )
            .map_err(|e| format!("Failed querying governance_verification_refs: {}", e))?;

        let rows = stmt
            .query_map([], |row| {
                let elig: i64 = row.get(5)?;
                let accepted: i64 = row.get(6)?;
                Ok(VerificationReferenceRecord {
                    ref_id: row.get(0)?,
                    candidate_id: row.get(1)?,
                    workspace_path: row.get(2)?,
                    author_slot: row.get(3)?,
                    verifier_slot: row.get(4)?,
                    vcp_eligible: elig != 0,
                    codex_accepted: accepted != 0,
                    summary: row.get(7)?,
                    created_at: row.get(8)?,
                })
            })
            .map_err(|e| format!("Failed mapping governance_verification_refs: {}", e))?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    // --- Phase 5 Runtime Orchestration Persistence (Schema v5) ---

    #[allow(dead_code)]
    pub fn update_budget_used(&self, budget_key: &str, used: i32) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "UPDATE shared_budgets SET used = ?1 WHERE budget_key = ?2",
            params![used, budget_key],
        )
        .map_err(|e| format!("Failed updating shared budget '{}': {}", budget_key, e))?;
        Ok(())
    }

    pub fn load_orchestration_control(&self) -> Result<OrchestrationControlRecord, String> {
        let conn = self.connect()?;
        let res = conn.query_row(
            "SELECT control_state, manual_pause_active, execution_mode, active_task_id,
                    active_execution_owner_slot, active_execution_op_id, flexible_context_state,
                    flexible_last_task_id, last_feedback, updated_at
             FROM orchestration_control WHERE id = 1",
            [],
            |row| {
                let cs: String = row.get(0)?;
                let pause_i: i64 = row.get(1)?;
                let mode_s: String = row.get(2)?;
                let owner_s: String = row.get(4)?;
                let op_s: String = row.get(5)?;
                let flex_s: String = row.get(6)?;
                Ok(OrchestrationControlRecord {
                    control_state: OrchestrationControlState::from_str(&cs),
                    manual_pause_active: pause_i != 0,
                    execution_mode: ExecutionMode::from_str(&mode_s),
                    active_task_id: row.get(3)?,
                    active_execution_owner_slot: SlotId::from_id_str(owner_s.trim()),
                    active_execution_op_id: if op_s.trim().is_empty() {
                        None
                    } else {
                        Some(op_s)
                    },
                    flexible_context_state: FlexibleSlotContextState::from_str(&flex_s),
                    flexible_last_task_id: row.get(7)?,
                    last_feedback: row.get(8)?,
                    updated_at: row.get(9)?,
                })
            },
        );
        match res {
            Ok(rec) => Ok(rec),
            Err(_) => Ok(OrchestrationControlRecord::default()),
        }
    }

    pub fn save_orchestration_control(&self, rec: &OrchestrationControlRecord) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO orchestration_control (
                id, control_state, manual_pause_active, execution_mode, active_task_id,
                active_execution_owner_slot, active_execution_op_id, flexible_context_state,
                flexible_last_task_id, last_feedback, updated_at
             ) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
                control_state = excluded.control_state,
                manual_pause_active = excluded.manual_pause_active,
                execution_mode = excluded.execution_mode,
                active_task_id = excluded.active_task_id,
                active_execution_owner_slot = excluded.active_execution_owner_slot,
                active_execution_op_id = excluded.active_execution_op_id,
                flexible_context_state = excluded.flexible_context_state,
                flexible_last_task_id = excluded.flexible_last_task_id,
                last_feedback = excluded.last_feedback,
                updated_at = excluded.updated_at",
            params![
                rec.control_state.as_str(),
                if rec.manual_pause_active { 1 } else { 0 },
                rec.execution_mode.as_str(),
                rec.active_task_id,
                rec.active_execution_owner_slot
                    .map(|s| s.id_str())
                    .unwrap_or(""),
                rec.active_execution_op_id.as_deref().unwrap_or(""),
                rec.flexible_context_state.as_str(),
                rec.flexible_last_task_id,
                rec.last_feedback,
                Utc::now().to_rfc3339(),
            ],
        )
        .map_err(|e| format!("Failed saving orchestration_control: {}", e))?;
        Ok(())
    }

    pub fn load_orchestrated_tasks(&self) -> Result<Vec<OrchestratedTask>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT task_id, title, objective, project_id, workspace_path,
                        target_paths_json, depends_on_json, supervisor_slot, executor_slot,
                        verifier_slot, state, technical_accepted, user_accepted,
                        consecutive_revision_failures, reassessment_required, reassessment_completed,
                        blocker_reason, verified_digest_json, created_at, updated_at
                 FROM orchestrated_tasks
                 ORDER BY created_at DESC
                 LIMIT 100",
            )
            .map_err(|e| format!("Failed querying orchestrated_tasks: {}", e))?;
        let rows = stmt
            .query_map([], |row| {
                let paths_json: String = row.get(5)?;
                let deps_json: String = row.get(6)?;
                let sup_s: String = row.get(7)?;
                let exec_s: String = row.get(8)?;
                let ver_s: String = row.get(9)?;
                let st_s: String = row.get(10)?;
                let tech_i: i64 = row.get(11)?;
                let user_i: i64 = row.get(12)?;
                let fail_c: i64 = row.get(13)?;
                let reass_req: i64 = row.get(14)?;
                let reass_done: i64 = row.get(15)?;
                Ok(OrchestratedTask {
                    task_id: row.get(0)?,
                    title: row.get(1)?,
                    objective: row.get(2)?,
                    project_id: row.get(3)?,
                    workspace_path: row.get(4)?,
                    target_paths: serde_json::from_str(&paths_json).unwrap_or_default(),
                    depends_on: serde_json::from_str(&deps_json).unwrap_or_default(),
                    supervisor_slot: SlotId::from_id_str(&sup_s).unwrap_or(SlotId::Codex),
                    executor_slot: SlotId::from_id_str(&exec_s).unwrap_or(SlotId::Hydrogen),
                    verifier_slot: SlotId::from_id_str(&ver_s).unwrap_or(SlotId::Carbon),
                    state: TaskState::from_str(&st_s),
                    technical_accepted: tech_i != 0,
                    user_accepted: user_i != 0,
                    consecutive_revision_failures: fail_c.max(0) as u32,
                    reassessment_required: reass_req != 0,
                    reassessment_completed: reass_done != 0,
                    blocker_reason: row.get(16)?,
                    verified_digest_json: row.get(17)?,
                    created_at: row.get(18)?,
                    updated_at: row.get(19)?,
                })
            })
            .map_err(|e| format!("Failed mapping orchestrated_tasks: {}", e))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn load_orchestrated_task_by_id(&self, task_id: &str) -> Result<Option<OrchestratedTask>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT task_id, title, objective, project_id, workspace_path,
                        target_paths_json, depends_on_json, supervisor_slot, executor_slot,
                        verifier_slot, state, technical_accepted, user_accepted,
                        consecutive_revision_failures, reassessment_required, reassessment_completed,
                        blocker_reason, verified_digest_json, created_at, updated_at
                 FROM orchestrated_tasks
                 WHERE task_id = ?1
                 LIMIT 1",
            )
            .map_err(|e| format!("Failed preparing orchestrated_task lookup '{}': {}", task_id, e))?;
        let res = stmt.query_row(params![task_id], |row| {
            let paths_json: String = row.get(5)?;
            let deps_json: String = row.get(6)?;
            let sup_s: String = row.get(7)?;
            let exec_s: String = row.get(8)?;
            let ver_s: String = row.get(9)?;
            let st_s: String = row.get(10)?;
            let tech_i: i64 = row.get(11)?;
            let user_i: i64 = row.get(12)?;
            let fail_c: i64 = row.get(13)?;
            let reass_req: i64 = row.get(14)?;
            let reass_done: i64 = row.get(15)?;
            Ok(OrchestratedTask {
                task_id: row.get(0)?,
                title: row.get(1)?,
                objective: row.get(2)?,
                project_id: row.get(3)?,
                workspace_path: row.get(4)?,
                target_paths: serde_json::from_str(&paths_json).unwrap_or_default(),
                depends_on: serde_json::from_str(&deps_json).unwrap_or_default(),
                supervisor_slot: SlotId::from_id_str(&sup_s).unwrap_or(SlotId::Codex),
                executor_slot: SlotId::from_id_str(&exec_s).unwrap_or(SlotId::Hydrogen),
                verifier_slot: SlotId::from_id_str(&ver_s).unwrap_or(SlotId::Carbon),
                state: TaskState::from_str(&st_s),
                technical_accepted: tech_i != 0,
                user_accepted: user_i != 0,
                consecutive_revision_failures: fail_c.max(0) as u32,
                reassessment_required: reass_req != 0,
                reassessment_completed: reass_done != 0,
                blocker_reason: row.get(16)?,
                verified_digest_json: row.get(17)?,
                created_at: row.get(18)?,
                updated_at: row.get(19)?,
            })
        });
        match res {
            Ok(task) => Ok(Some(task)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(format!("Failed loading orchestrated_task '{}': {}", task_id, e)),
        }
    }

    pub fn upsert_orchestrated_task(&self, task: &OrchestratedTask) -> Result<(), String> {
        let conn = self.connect()?;
        let paths_json = serde_json::to_string(&task.target_paths).unwrap_or_else(|_| "[]".into());
        let deps_json = serde_json::to_string(&task.depends_on).unwrap_or_else(|_| "[]".into());
        conn.execute(
            "INSERT INTO orchestrated_tasks (
                task_id, title, objective, project_id, workspace_path,
                target_paths_json, depends_on_json, supervisor_slot, executor_slot,
                verifier_slot, state, technical_accepted, user_accepted,
                consecutive_revision_failures, reassessment_required, reassessment_completed,
                blocker_reason, verified_digest_json, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
             ON CONFLICT(task_id) DO UPDATE SET
                title = excluded.title,
                objective = excluded.objective,
                target_paths_json = excluded.target_paths_json,
                depends_on_json = excluded.depends_on_json,
                executor_slot = excluded.executor_slot,
                verifier_slot = excluded.verifier_slot,
                state = excluded.state,
                technical_accepted = excluded.technical_accepted,
                user_accepted = excluded.user_accepted,
                consecutive_revision_failures = excluded.consecutive_revision_failures,
                reassessment_required = excluded.reassessment_required,
                reassessment_completed = excluded.reassessment_completed,
                blocker_reason = excluded.blocker_reason,
                verified_digest_json = excluded.verified_digest_json,
                updated_at = excluded.updated_at",
            params![
                task.task_id,
                task.title,
                task.objective,
                task.project_id,
                task.workspace_path,
                paths_json,
                deps_json,
                task.supervisor_slot.id_str(),
                task.executor_slot.id_str(),
                task.verifier_slot.id_str(),
                task.state.as_str(),
                if task.technical_accepted { 1 } else { 0 },
                if task.user_accepted { 1 } else { 0 },
                task.consecutive_revision_failures as i64,
                if task.reassessment_required { 1 } else { 0 },
                if task.reassessment_completed { 1 } else { 0 },
                task.blocker_reason,
                task.verified_digest_json,
                task.created_at,
                task.updated_at,
            ],
        )
        .map_err(|e| format!("Failed saving orchestrated_task '{}': {}", task.task_id, e))?;
        Ok(())
    }

    pub fn load_orchestration_assignments(&self) -> Result<Vec<TaskAssignment>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT assignment_id, task_id, role, slot_id, native_session_id,
                        session_generation, scope_paths_json, authority_tier, active,
                        created_at, updated_at
                 FROM orchestration_assignments
                 ORDER BY created_at DESC
                 LIMIT 200",
            )
            .map_err(|e| format!("Failed querying orchestration_assignments: {}", e))?;
        let rows = stmt
            .query_map([], |row| {
                let role_s: String = row.get(2)?;
                let slot_s: String = row.get(3)?;
                let scope_json: String = row.get(6)?;
                let auth_s: String = row.get(7)?;
                let active_i: i64 = row.get(8)?;
                Ok(TaskAssignment {
                    assignment_id: row.get(0)?,
                    task_id: row.get(1)?,
                    role: AgentRole::from_str(&role_s),
                    slot_id: SlotId::from_id_str(&slot_s).unwrap_or(SlotId::Hydrogen),
                    native_session_id: row.get(4)?,
                    session_generation: row.get(5)?,
                    scope_paths: serde_json::from_str(&scope_json).unwrap_or_default(),
                    authority_tier: match auth_s.as_str() {
                        "DA0" => AuthorityTier::Da0BridgeDeterministic,
                        "DA2" => AuthorityTier::Da2CodexSupervisor,
                        "DA3" => AuthorityTier::Da3ProductAuthority,
                        "DA4" => AuthorityTier::Da4Prohibited,
                        _ => AuthorityTier::Da1DelegatedAgent,
                    },
                    active: active_i != 0,
                    created_at: row.get(9)?,
                    updated_at: row.get(10)?,
                })
            })
            .map_err(|e| format!("Failed mapping orchestration_assignments: {}", e))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    #[allow(dead_code)]
    pub fn upsert_orchestration_assignment(&self, rec: &TaskAssignment) -> Result<(), String> {
        let conn = self.connect()?;
        let scope_json = serde_json::to_string(&rec.scope_paths).unwrap_or_else(|_| "[]".into());
        conn.execute(
            "INSERT INTO orchestration_assignments (
                assignment_id, task_id, role, slot_id, native_session_id,
                session_generation, scope_paths_json, authority_tier, active,
                created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(assignment_id) DO UPDATE SET
                active = excluded.active,
                native_session_id = excluded.native_session_id,
                session_generation = excluded.session_generation,
                updated_at = excluded.updated_at",
            params![
                rec.assignment_id,
                rec.task_id,
                rec.role.as_str(),
                rec.slot_id.id_str(),
                rec.native_session_id,
                rec.session_generation,
                scope_json,
                rec.authority_tier.as_str(),
                if rec.active { 1 } else { 0 },
                rec.created_at,
                rec.updated_at,
            ],
        )
        .map_err(|e| format!("Failed saving assignment '{}': {}", rec.assignment_id, e))?;
        Ok(())
    }

    pub fn load_orchestration_participations(&self) -> Result<Vec<ParticipationRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT record_id, task_id, slot_id, native_session_id, session_generation,
                        participation_role, operation_id, recorded_at
                 FROM orchestration_participation
                 ORDER BY recorded_at DESC
                 LIMIT 400",
            )
            .map_err(|e| format!("Failed querying orchestration_participation: {}", e))?;
        let rows = stmt
            .query_map([], |row| {
                let slot_s: String = row.get(2)?;
                let role_s: String = row.get(5)?;
                Ok(ParticipationRecord {
                    record_id: row.get(0)?,
                    task_id: row.get(1)?,
                    slot_id: SlotId::from_id_str(&slot_s).unwrap_or(SlotId::Hydrogen),
                    native_session_id: row.get(3)?,
                    session_generation: row.get(4)?,
                    participation_role: ParticipationRole::from_str(&role_s),
                    operation_id: row.get(6)?,
                    recorded_at: row.get(7)?,
                })
            })
            .map_err(|e| format!("Failed mapping orchestration_participation: {}", e))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    #[allow(dead_code)]
    pub fn insert_orchestration_participation(
        &self,
        rec: &ParticipationRecord,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT OR IGNORE INTO orchestration_participation (
                record_id, task_id, slot_id, native_session_id, session_generation,
                participation_role, operation_id, recorded_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                rec.record_id,
                rec.task_id,
                rec.slot_id.id_str(),
                rec.native_session_id,
                rec.session_generation,
                rec.participation_role.as_str(),
                rec.operation_id,
                rec.recorded_at,
            ],
        )
        .map_err(|e| format!("Failed saving participation '{}': {}", rec.record_id, e))?;
        Ok(())
    }

    pub fn load_orchestration_operations(&self) -> Result<Vec<RuntimeOperation>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT operation_id, task_id, assignment_id, kind, slot_id, role, state,
                        waiting_reason, depends_on_ops_json, sequence_order,
                        transport_retries_used, transport_retry_limit, quota_reset_at,
                        blocker_reason, evidence_summary, pre_snapshot_json, post_snapshot_json,
                        stop_confirmed, complexity_level, target_model, target_effort,
                        routing_rationale, assembly_mode, dispatched_prompt,
                        candidate_fingerprint_json, step_objective, created_at, updated_at
                 FROM orchestration_operations
                 ORDER BY sequence_order ASC, created_at ASC
                 LIMIT 400",
            )
            .map_err(|e| format!("Failed querying orchestration_operations: {}", e))?;
        let rows = stmt
            .query_map([], |row| {
                let kind_s: String = row.get(3)?;
                let slot_s: String = row.get(4)?;
                let role_s: String = row.get(5)?;
                let state_s: String = row.get(6)?;
                let wait_s: String = row.get(7)?;
                let deps_json: String = row.get(8)?;
                let stop_i: i64 = row.get(17)?;
                Ok(RuntimeOperation {
                    operation_id: row.get(0)?,
                    task_id: row.get(1)?,
                    assignment_id: row.get(2)?,
                    kind: OperationKind::from_str(&kind_s),
                    slot_id: SlotId::from_id_str(&slot_s).unwrap_or(SlotId::Codex),
                    role: AgentRole::from_str(&role_s),
                    state: OperationState::from_str(&state_s),
                    waiting_reason: WaitingReason::from_str(&wait_s),
                    depends_on_ops: serde_json::from_str(&deps_json).unwrap_or_default(),
                    sequence_order: row.get(9)?,
                    transport_retries_used: row.get(10)?,
                    transport_retry_limit: row.get(11)?,
                    quota_reset_at: row.get(12)?,
                    blocker_reason: row.get(13)?,
                    evidence_summary: row.get(14)?,
                    pre_snapshot_json: row.get(15)?,
                    post_snapshot_json: row.get(16)?,
                    stop_confirmed: stop_i != 0,
                    complexity_level: row.get(18)?,
                    target_model: row.get(19)?,
                    target_effort: row.get(20)?,
                    routing_rationale: row.get(21)?,
                    assembly_mode: row.get(22)?,
                    dispatched_prompt: row.get(23)?,
                    candidate_fingerprint_json: row.get(24)?,
                    step_objective: row.get(25)?,
                    created_at: row.get(26)?,
                    updated_at: row.get(27)?,
                })
            })
            .map_err(|e| format!("Failed mapping orchestration_operations: {}", e))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn upsert_orchestration_operation(&self, op: &RuntimeOperation) -> Result<(), String> {
        let conn = self.connect()?;
        let deps_json = serde_json::to_string(&op.depends_on_ops).unwrap_or_else(|_| "[]".into());
        conn.execute(
            "INSERT INTO orchestration_operations (
                operation_id, task_id, assignment_id, kind, slot_id, role, state,
                waiting_reason, depends_on_ops_json, sequence_order,
                transport_retries_used, transport_retry_limit, quota_reset_at,
                blocker_reason, evidence_summary, pre_snapshot_json, post_snapshot_json,
                stop_confirmed, complexity_level, target_model, target_effort,
                routing_rationale, assembly_mode, dispatched_prompt,
                candidate_fingerprint_json, step_objective, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28)
             ON CONFLICT(operation_id) DO UPDATE SET
                assignment_id = excluded.assignment_id,
                slot_id = excluded.slot_id,
                role = excluded.role,
                state = excluded.state,
                waiting_reason = excluded.waiting_reason,
                transport_retries_used = excluded.transport_retries_used,
                quota_reset_at = excluded.quota_reset_at,
                blocker_reason = excluded.blocker_reason,
                evidence_summary = excluded.evidence_summary,
                pre_snapshot_json = excluded.pre_snapshot_json,
                post_snapshot_json = excluded.post_snapshot_json,
                stop_confirmed = excluded.stop_confirmed,
                complexity_level = excluded.complexity_level,
                target_model = excluded.target_model,
                target_effort = excluded.target_effort,
                routing_rationale = excluded.routing_rationale,
                assembly_mode = excluded.assembly_mode,
                dispatched_prompt = excluded.dispatched_prompt,
                candidate_fingerprint_json = excluded.candidate_fingerprint_json,
                step_objective = excluded.step_objective,
                updated_at = excluded.updated_at",
            params![
                op.operation_id,
                op.task_id,
                op.assignment_id,
                op.kind.as_str(),
                op.slot_id.id_str(),
                op.role.as_str(),
                op.state.as_str(),
                op.waiting_reason.map(|w| w.as_str()).unwrap_or(""),
                deps_json,
                op.sequence_order,
                op.transport_retries_used,
                op.transport_retry_limit,
                op.quota_reset_at,
                op.blocker_reason,
                op.evidence_summary,
                op.pre_snapshot_json,
                op.post_snapshot_json,
                if op.stop_confirmed { 1 } else { 0 },
                op.complexity_level,
                op.target_model,
                op.target_effort,
                op.routing_rationale,
                op.assembly_mode,
                op.dispatched_prompt,
                op.candidate_fingerprint_json,
                op.step_objective,
                op.created_at,
                op.updated_at,
            ],
        )
        .map_err(|e| format!("Failed saving operation '{}': {}", op.operation_id, e))?;
        Ok(())
    }

    pub fn load_orchestration_attempts(&self) -> Result<Vec<ExecutionAttempt>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT attempt_id, operation_id, attempt_index, slot_id, native_session_id,
                        session_generation, native_turn_id, state, prompt_digest, outcome_summary,
                        error_detail, stop_confirmed, started_at, ended_at
                 FROM orchestration_attempts
                 ORDER BY started_at DESC
                 LIMIT 500",
            )
            .map_err(|e| format!("Failed querying orchestration_attempts: {}", e))?;
        let rows = stmt
            .query_map([], |row| {
                let slot_s: String = row.get(3)?;
                let st_s: String = row.get(7)?;
                let stop_i: i64 = row.get(11)?;
                Ok(ExecutionAttempt {
                    attempt_id: row.get(0)?,
                    operation_id: row.get(1)?,
                    attempt_index: row.get(2)?,
                    slot_id: SlotId::from_id_str(&slot_s).unwrap_or(SlotId::Codex),
                    native_session_id: row.get(4)?,
                    session_generation: row.get(5)?,
                    native_turn_id: row.get(6)?,
                    state: OperationState::from_str(&st_s),
                    prompt_digest: row.get(8)?,
                    outcome_summary: row.get(9)?,
                    error_detail: row.get(10)?,
                    stop_confirmed: stop_i != 0,
                    started_at: row.get(12)?,
                    ended_at: row.get(13)?,
                })
            })
            .map_err(|e| format!("Failed mapping orchestration_attempts: {}", e))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    #[allow(dead_code)]
    pub fn upsert_orchestration_attempt(&self, att: &ExecutionAttempt) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO orchestration_attempts (
                attempt_id, operation_id, attempt_index, slot_id, native_session_id,
                session_generation, native_turn_id, state, prompt_digest, outcome_summary,
                error_detail, stop_confirmed, started_at, ended_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(attempt_id) DO UPDATE SET
                native_turn_id = excluded.native_turn_id,
                state = excluded.state,
                outcome_summary = excluded.outcome_summary,
                error_detail = excluded.error_detail,
                stop_confirmed = excluded.stop_confirmed,
                ended_at = excluded.ended_at",
            params![
                att.attempt_id,
                att.operation_id,
                att.attempt_index,
                att.slot_id.id_str(),
                att.native_session_id,
                att.session_generation,
                att.native_turn_id,
                att.state.as_str(),
                att.prompt_digest,
                att.outcome_summary,
                att.error_detail,
                if att.stop_confirmed { 1 } else { 0 },
                att.started_at,
                att.ended_at,
            ],
        )
        .map_err(|e| format!("Failed saving attempt '{}': {}", att.attempt_id, e))?;
        Ok(())
    }

    pub fn load_orchestration_budget_reservations(&self) -> Result<Vec<BudgetReservation>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT reservation_id, budget_key, operation_id, attempt_id, state,
                        created_at, updated_at
                 FROM orchestration_budget_reservations
                 ORDER BY created_at DESC
                 LIMIT 300",
            )
            .map_err(|e| format!("Failed querying orchestration_budget_reservations: {}", e))?;
        let rows = stmt
            .query_map([], |row| {
                let st_s: String = row.get(4)?;
                Ok(BudgetReservation {
                    reservation_id: row.get(0)?,
                    budget_key: row.get(1)?,
                    operation_id: row.get(2)?,
                    attempt_id: row.get(3)?,
                    state: BudgetReservationState::from_str(&st_s),
                    created_at: row.get(5)?,
                    updated_at: row.get(6)?,
                })
            })
            .map_err(|e| format!("Failed mapping orchestration_budget_reservations: {}", e))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn upsert_orchestration_budget_reservation(
        &self,
        res: &BudgetReservation,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO orchestration_budget_reservations (
                reservation_id, budget_key, operation_id, attempt_id, state,
                created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(reservation_id) DO UPDATE SET
                state = excluded.state,
                updated_at = excluded.updated_at",
            params![
                res.reservation_id,
                res.budget_key,
                res.operation_id,
                res.attempt_id,
                res.state.as_str(),
                res.created_at,
                res.updated_at,
            ],
        )
        .map_err(|e| format!("Failed saving budget reservation '{}': {}", res.reservation_id, e))?;
        Ok(())
    }

    /// Atomic durable pre-dispatch intent commit (`KL-P4-04`):
    /// Writes control state (`ActiveExecutionOwner`), task state, assignment, operation (`Dispatching`),
    /// execution attempt, participation record, optional `ExclusiveWriter` ownership, optional consumed
    /// `Once` approval, optional budget reservation, and slot state in ONE SQLite transaction
    /// BEFORE invoking any native adapter! If this transaction fails, dispatch MUST abort and roll back.
    #[allow(clippy::too_many_arguments)]
    pub fn persist_dispatch_intent_atomic(
        &self,
        control: &OrchestrationControlRecord,
        task: &OrchestratedTask,
        assignment: &TaskAssignment,
        op: &RuntimeOperation,
        attempt: &ExecutionAttempt,
        participation: Option<&ParticipationRecord>,
        ownership: Option<&WorkspaceOwnershipRecord>,
        consumed_approval: Option<&ApprovalRecord>,
        budget_reservation: Option<&BudgetReservation>,
        slot_record: Option<&PersistedSlotRecord>,
    ) -> Result<(), String> {
        let mut conn = self.connect()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting atomic dispatch intent tx: {}", e))?;

        let now = Utc::now().to_rfc3339();
        tx.execute(
            "INSERT INTO orchestration_control (
                id, control_state, manual_pause_active, execution_mode, active_task_id,
                active_execution_owner_slot, active_execution_op_id, flexible_context_state,
                flexible_last_task_id, last_feedback, updated_at
             ) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
                control_state = excluded.control_state,
                manual_pause_active = excluded.manual_pause_active,
                execution_mode = excluded.execution_mode,
                active_task_id = excluded.active_task_id,
                active_execution_owner_slot = excluded.active_execution_owner_slot,
                active_execution_op_id = excluded.active_execution_op_id,
                flexible_context_state = excluded.flexible_context_state,
                flexible_last_task_id = excluded.flexible_last_task_id,
                last_feedback = excluded.last_feedback,
                updated_at = excluded.updated_at",
            params![
                control.control_state.as_str(),
                if control.manual_pause_active { 1 } else { 0 },
                control.execution_mode.as_str(),
                control.active_task_id,
                control
                    .active_execution_owner_slot
                    .map(|s| s.id_str())
                    .unwrap_or(""),
                control.active_execution_op_id.as_deref().unwrap_or(""),
                control.flexible_context_state.as_str(),
                control.flexible_last_task_id,
                control.last_feedback,
                now,
            ],
        )
        .map_err(|e| format!("Failed persisting control intent: {}", e))?;

        let task_paths = serde_json::to_string(&task.target_paths).unwrap_or_else(|_| "[]".into());
        let task_deps = serde_json::to_string(&task.depends_on).unwrap_or_else(|_| "[]".into());
        tx.execute(
            "INSERT INTO orchestrated_tasks (
                task_id, title, objective, project_id, workspace_path,
                target_paths_json, depends_on_json, supervisor_slot, executor_slot,
                verifier_slot, state, technical_accepted, user_accepted,
                consecutive_revision_failures, reassessment_required, reassessment_completed,
                blocker_reason, verified_digest_json, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
             ON CONFLICT(task_id) DO UPDATE SET
                state = excluded.state,
                blocker_reason = excluded.blocker_reason,
                verified_digest_json = excluded.verified_digest_json,
                updated_at = excluded.updated_at",
            params![
                task.task_id,
                task.title,
                task.objective,
                task.project_id,
                task.workspace_path,
                task_paths,
                task_deps,
                task.supervisor_slot.id_str(),
                task.executor_slot.id_str(),
                task.verifier_slot.id_str(),
                task.state.as_str(),
                if task.technical_accepted { 1 } else { 0 },
                if task.user_accepted { 1 } else { 0 },
                task.consecutive_revision_failures as i64,
                if task.reassessment_required { 1 } else { 0 },
                if task.reassessment_completed { 1 } else { 0 },
                task.blocker_reason,
                task.verified_digest_json,
                task.created_at,
                now,
            ],
        )
        .map_err(|e| format!("Failed persisting task intent: {}", e))?;

        let scope_json =
            serde_json::to_string(&assignment.scope_paths).unwrap_or_else(|_| "[]".into());
        tx.execute(
            "INSERT INTO orchestration_assignments (
                assignment_id, task_id, role, slot_id, native_session_id,
                session_generation, scope_paths_json, authority_tier, active,
                created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(assignment_id) DO UPDATE SET
                active = excluded.active,
                native_session_id = excluded.native_session_id,
                session_generation = excluded.session_generation,
                updated_at = excluded.updated_at",
            params![
                assignment.assignment_id,
                assignment.task_id,
                assignment.role.as_str(),
                assignment.slot_id.id_str(),
                assignment.native_session_id,
                assignment.session_generation,
                scope_json,
                assignment.authority_tier.as_str(),
                if assignment.active { 1 } else { 0 },
                assignment.created_at,
                now,
            ],
        )
        .map_err(|e| format!("Failed persisting assignment intent: {}", e))?;

        let op_deps = serde_json::to_string(&op.depends_on_ops).unwrap_or_else(|_| "[]".into());
        tx.execute(
            "INSERT INTO orchestration_operations (
                operation_id, task_id, assignment_id, kind, slot_id, role, state,
                waiting_reason, depends_on_ops_json, sequence_order,
                transport_retries_used, transport_retry_limit, quota_reset_at,
                blocker_reason, evidence_summary, pre_snapshot_json, post_snapshot_json,
                stop_confirmed, complexity_level, target_model, target_effort,
                routing_rationale, assembly_mode, dispatched_prompt,
                candidate_fingerprint_json, step_objective, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28)
             ON CONFLICT(operation_id) DO UPDATE SET
                assignment_id = excluded.assignment_id,
                state = excluded.state,
                waiting_reason = excluded.waiting_reason,
                transport_retries_used = excluded.transport_retries_used,
                blocker_reason = excluded.blocker_reason,
                pre_snapshot_json = excluded.pre_snapshot_json,
                stop_confirmed = excluded.stop_confirmed,
                complexity_level = excluded.complexity_level,
                target_model = excluded.target_model,
                target_effort = excluded.target_effort,
                routing_rationale = excluded.routing_rationale,
                assembly_mode = excluded.assembly_mode,
                dispatched_prompt = excluded.dispatched_prompt,
                candidate_fingerprint_json = excluded.candidate_fingerprint_json,
                step_objective = excluded.step_objective,
                updated_at = excluded.updated_at",
            params![
                op.operation_id,
                op.task_id,
                op.assignment_id,
                op.kind.as_str(),
                op.slot_id.id_str(),
                op.role.as_str(),
                op.state.as_str(),
                op.waiting_reason.map(|w| w.as_str()).unwrap_or(""),
                op_deps,
                op.sequence_order,
                op.transport_retries_used,
                op.transport_retry_limit,
                op.quota_reset_at,
                op.blocker_reason,
                op.evidence_summary,
                op.pre_snapshot_json,
                op.post_snapshot_json,
                if op.stop_confirmed { 1 } else { 0 },
                op.complexity_level,
                op.target_model,
                op.target_effort,
                op.routing_rationale,
                op.assembly_mode,
                op.dispatched_prompt,
                op.candidate_fingerprint_json,
                op.step_objective,
                op.created_at,
                now,
            ],
        )
        .map_err(|e| format!("Failed persisting operation intent: {}", e))?;

        tx.execute(
            "INSERT INTO orchestration_attempts (
                attempt_id, operation_id, attempt_index, slot_id, native_session_id,
                session_generation, native_turn_id, state, prompt_digest, outcome_summary,
                error_detail, stop_confirmed, started_at, ended_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(attempt_id) DO UPDATE SET
                state = excluded.state,
                stop_confirmed = excluded.stop_confirmed",
            params![
                attempt.attempt_id,
                attempt.operation_id,
                attempt.attempt_index,
                attempt.slot_id.id_str(),
                attempt.native_session_id,
                attempt.session_generation,
                attempt.native_turn_id,
                attempt.state.as_str(),
                attempt.prompt_digest,
                attempt.outcome_summary,
                attempt.error_detail,
                if attempt.stop_confirmed { 1 } else { 0 },
                attempt.started_at,
                attempt.ended_at,
            ],
        )
        .map_err(|e| format!("Failed persisting attempt intent: {}", e))?;

        if let Some(part) = participation {
            tx.execute(
                "INSERT OR IGNORE INTO orchestration_participation (
                    record_id, task_id, slot_id, native_session_id, session_generation,
                    participation_role, operation_id, recorded_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
                params![
                    part.record_id,
                    part.task_id,
                    part.slot_id.id_str(),
                    part.native_session_id,
                    part.session_generation,
                    part.participation_role.as_str(),
                    part.operation_id,
                    part.recorded_at,
                ],
            )
            .map_err(|e| format!("Failed persisting participation intent: {}", e))?;
        }

        if let Some(own) = ownership {
            let own_paths =
                serde_json::to_string(&own.path_scope).unwrap_or_else(|_| "[]".into());
            tx.execute(
                "INSERT INTO governance_ownership (
                    ownership_id, workspace_path, path_scope_json, holder_slot, holder_role,
                    session_generation, task_id, mode, state, acquired_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
                 ON CONFLICT(ownership_id) DO UPDATE SET
                    state = excluded.state,
                    updated_at = excluded.updated_at",
                params![
                    own.ownership_id,
                    own.workspace_path,
                    own_paths,
                    own.holder_slot,
                    own.holder_role,
                    own.session_generation,
                    own.task_id,
                    own.mode.as_str(),
                    own.state.as_str(),
                    own.acquired_at,
                    now,
                ],
            )
            .map_err(|e| format!("Failed persisting ownership intent: {}", e))?;
        }

        if let Some(ap) = consumed_approval {
            let cond_json =
                serde_json::to_string(&ap.conditions).unwrap_or_else(|_| "[]".into());
            tx.execute(
                "INSERT INTO governance_approvals (
                    approval_id, action_kind, target_slot_id, project_id, workspace_path,
                    task_id, session_generation, scope, status, granted_by,
                    requested_reason, decision_note, conditions_json,
                    created_at, decided_at, revoked_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
                 ON CONFLICT(approval_id) DO UPDATE SET
                    status = excluded.status",
                params![
                    ap.approval_id,
                    ap.action_kind,
                    ap.target_slot_id,
                    ap.project_id,
                    ap.workspace_path,
                    ap.task_id,
                    ap.session_generation,
                    ap.scope.as_str(),
                    ap.status.as_str(),
                    ap.granted_by,
                    ap.requested_reason,
                    ap.decision_note,
                    cond_json,
                    ap.created_at,
                    ap.decided_at,
                    ap.revoked_at,
                ],
            )
            .map_err(|e| format!("Failed persisting consumed approval intent: {}", e))?;
        }

        if let Some(bres) = budget_reservation {
            tx.execute(
                "INSERT INTO orchestration_budget_reservations (
                    reservation_id, budget_key, operation_id, attempt_id, state,
                    created_at, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(reservation_id) DO UPDATE SET
                    state = excluded.state,
                    updated_at = excluded.updated_at",
                params![
                    bres.reservation_id,
                    bres.budget_key,
                    bres.operation_id,
                    bres.attempt_id,
                    bres.state.as_str(),
                    bres.created_at,
                    now,
                ],
            )
            .map_err(|e| format!("Failed persisting budget reservation intent: {}", e))?;
        }

        if let Some(srec) = slot_record {
            tx.execute(
                "UPDATE agent_slots
                 SET operation_state = ?1, last_operation_id = ?2, current_assignment = ?3, updated_at = ?4
                 WHERE slot_id = ?5",
                params![
                    srec.operation_state,
                    srec.last_operation_id,
                    srec.current_assignment,
                    now,
                    srec.slot_id,
                ],
            )
            .map_err(|e| format!("Failed persisting slot dispatch state: {}", e))?;
        }

        tx.execute(
            "INSERT INTO slot_journal (slot_id, event_code, detail, created_at)
             VALUES (?1, 'ORCH-DISPATCH-INTENT', ?2, ?3)",
            params![
                op.slot_id.id_str(),
                format!(
                    "op={} attempt={} kind={} task={}",
                    op.operation_id,
                    attempt.attempt_id,
                    op.kind.as_str(),
                    op.task_id
                ),
                now
            ],
        )
        .map_err(|e| format!("Failed journaling dispatch intent: {}", e))?;

        tx.commit()
            .map_err(|e| format!("Failed committing atomic dispatch intent tx: {}", e))
    }

    /// Startup crash recovery for Phase 5 orchestration (`X.6 §14`, `X.13 §12–13`):
    /// 1. Transitions any in-flight operations (`dispatching`/`running`/`interrupting`/`verifying`/`recovering`)
    ///    to `unknown` (`stop_confirmed = 0`) WITHOUT blind replay;
    /// 2. Preserves durable manual `Paused` state (converting `pause_requested` -> `paused`) so
    ///    restarting the app NEVER auto-resumes a manually paused orchestration.
    pub fn reconcile_startup_orchestration(&self) -> Result<Vec<String>, String> {
        let mut conn = self.connect()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting orchestration recovery tx: {}", e))?;

        let mut affected = Vec::new();
        {
            let mut stmt = tx
                .prepare(
                    "SELECT operation_id, slot_id
                     FROM orchestration_operations
                     WHERE state IN ('dispatching', 'running', 'interrupting', 'verifying', 'recovering')",
                )
                .map_err(|e| format!("Failed querying inflight orchestrated ops: {}", e))?;
            let rows = stmt
                .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
                .map_err(|e| format!("Failed reading inflight orchestrated ops: {}", e))?;
            for r in rows {
                affected.push(r.map_err(|e| e.to_string())?);
            }
        }

        let now = Utc::now().to_rfc3339();
        let mut recovered_ids = Vec::new();
        for (op_id, slot_id) in affected {
            tx.execute(
                "UPDATE orchestration_operations
                 SET state = 'unknown',
                     stop_confirmed = 0,
                     blocker_reason = 'Interrupted before terminal confirmation on restart; reconcile before continuing (no blind replay).',
                     updated_at = ?1
                 WHERE operation_id = ?2",
                params![now, op_id],
            )
            .map_err(|e| format!("Failed marking op '{}' unknown: {}", op_id, e))?;
            tx.execute(
                "UPDATE orchestration_attempts
                 SET state = 'unknown',
                     stop_confirmed = 0,
                     error_detail = 'Process restarted before terminal confirmation.',
                     ended_at = ?1
                 WHERE operation_id = ?2
                   AND state IN ('dispatching', 'running', 'interrupting', 'verifying', 'recovering')",
                params![now, op_id],
            )
            .map_err(|e| format!("Failed marking attempts of '{}' unknown: {}", op_id, e))?;
            tx.execute(
                "INSERT INTO slot_journal (slot_id, event_code, detail, created_at)
                 VALUES (?1, 'ORCH-RECOVERY-UNKNOWN', ?2, ?3)",
                params![
                    slot_id,
                    format!(
                        "Orchestrated operation '{}' was in-flight before restart; marked Unknown (ownership retained; zero blind replay).",
                        op_id
                    ),
                    now
                ],
            )
            .map_err(|e| format!("Failed journaling op recovery: {}", e))?;
            recovered_ids.push(op_id);
        }

        // Preserve durable manual pause across restarts; never auto-resume!
        // Also clear stale in-memory ActiveExecutionOwner on cold start (recovered ops remain Unknown
        // and ExclusiveWriter holds remain UncertainReconciliationRequired so HG-02 blocks unsafe writes).
        let (cur_state, manual_pause): (String, i64) = tx
            .query_row(
                "SELECT control_state, manual_pause_active FROM orchestration_control WHERE id = 1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .unwrap_or_else(|_| ("idle".into(), 0));

        // DEF-P5-03: Normalize stale terminal "cancelled" (and cold-start "cancel_requested",
        // where any in-flight op is already marked Unknown so HG-02 blocks unsafe dispatch) to "idle",
        // while strictly preserving durable manual pause (`manual_pause_active = 1`) across restarts!
        let next_state = if manual_pause != 0 || cur_state == "paused" || cur_state == "pause_requested" {
            "paused"
        } else if cur_state == "running" || cur_state == "cancelled" || cur_state == "cancel_requested" {
            "idle"
        } else {
            cur_state.as_str()
        };
        let next_manual_pause = if next_state == "paused" { 1 } else { 0 };
        tx.execute(
            "UPDATE orchestration_control
             SET control_state = ?1,
                 manual_pause_active = ?2,
                 active_execution_owner_slot = '',
                 active_execution_op_id = '',
                 updated_at = ?3
             WHERE id = 1",
            params![next_state, next_manual_pause, now],
        )
        .map_err(|e| format!("Failed reconciling orchestration_control on startup: {}", e))?;

        tx.commit()
            .map_err(|e| format!("Failed committing orchestration recovery tx: {}", e))?;
        Ok(recovered_ids)
    }

    // =========================================================================
    // Schema v6: Registered Projects (`X.7`) & Durable App Settings (`X.14`)
    // =========================================================================

    pub fn load_registered_projects(&self) -> Result<Vec<RegisteredProjectRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT project_id, name, workspace_path, is_selected, created_at, updated_at
                 FROM registered_projects
                 ORDER BY created_at ASC, rowid ASC",
            )
            .map_err(|e| format!("Failed querying registered_projects: {}", e))?;

        let rows = stmt
            .query_map([], |row| {
                Ok(RegisteredProjectRecord {
                    project_id: row.get(0)?,
                    name: row.get(1)?,
                    workspace_path: row.get(2)?,
                    is_selected: row.get::<_, i64>(3)? != 0,
                    created_at: row.get(4)?,
                    updated_at: row.get(5)?,
                })
            })
            .map_err(|e| format!("Failed mapping registered_projects: {}", e))?;

        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| format!("Failed reading registered_project row: {}", e))?);
        }
        if !out.is_empty() && !out.iter().any(|p| p.is_selected) {
            out[0].is_selected = true;
        }
        Ok(out)
    }

    pub fn register_project(
        &self,
        raw_name: &str,
        raw_workspace_path: &str,
        select_immediately: bool,
    ) -> Result<RegisteredProjectRecord, String> {
        let canon_path = normalize_canonical_directory_path(raw_workspace_path)?;
        let derived_name = if !raw_name.trim().is_empty() {
            raw_name.trim().to_string()
        } else {
            Path::new(&canon_path)
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| canon_path.clone())
        };

        let mut conn = self.connect()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting register_project tx: {}", e))?;

        let duplicate: Option<String> = tx
            .query_row(
                "SELECT name FROM registered_projects WHERE LOWER(workspace_path) = LOWER(?1)",
                params![canon_path],
                |row| row.get(0),
            )
            .ok();
        if let Some(existing_name) = duplicate {
            return Err(format!(
                "Directory '{}' is already registered as '{}'.",
                canon_path, existing_name
            ));
        }

        let base_id = slugify_project_id(&derived_name);
        let mut candidate_id = base_id.clone();
        let mut suffix = 2;
        loop {
            let exists: i64 = tx
                .query_row(
                    "SELECT COUNT(*) FROM registered_projects WHERE project_id = ?1",
                    params![candidate_id],
                    |row| row.get(0),
                )
                .unwrap_or(0);
            if exists == 0 {
                break;
            }
            candidate_id = format!("{}-{}", base_id, suffix);
            suffix += 1;
        }

        let now = Utc::now().to_rfc3339();
        if select_immediately {
            tx.execute("UPDATE registered_projects SET is_selected = 0", [])
                .map_err(|e| format!("Failed clearing selected project flag: {}", e))?;
        }
        let existing_count: i64 = tx
            .query_row("SELECT COUNT(*) FROM registered_projects", [], |row| row.get(0))
            .unwrap_or(0);
        let is_selected = select_immediately || existing_count == 0;

        tx.execute(
            "INSERT INTO registered_projects
             (project_id, name, workspace_path, is_selected, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                candidate_id,
                derived_name,
                canon_path,
                if is_selected { 1 } else { 0 },
                now,
                now
            ],
        )
        .map_err(|e| format!("Failed inserting registered project: {}", e))?;

        tx.commit()
            .map_err(|e| format!("Failed committing register_project tx: {}", e))?;

        Ok(RegisteredProjectRecord {
            project_id: candidate_id,
            name: derived_name,
            workspace_path: canon_path,
            is_selected,
            created_at: now.clone(),
            updated_at: now,
        })
    }

    pub fn select_registered_project(&self, project_id: &str) -> Result<RegisteredProjectRecord, String> {
        let pid = project_id.trim();
        if pid.is_empty() {
            return Err("Project ID cannot be empty.".to_string());
        }
        let mut conn = self.connect()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting select_registered_project tx: {}", e))?;

        let existing: RegisteredProjectRecord = tx
            .query_row(
                "SELECT project_id, name, workspace_path, is_selected, created_at, updated_at
                 FROM registered_projects WHERE project_id = ?1",
                params![pid],
                |row| {
                    Ok(RegisteredProjectRecord {
                        project_id: row.get(0)?,
                        name: row.get(1)?,
                        workspace_path: row.get(2)?,
                        is_selected: row.get::<_, i64>(3)? != 0,
                        created_at: row.get(4)?,
                        updated_at: row.get(5)?,
                    })
                },
            )
            .map_err(|_| format!("Registered project '{}' not found.", pid))?;

        let now = Utc::now().to_rfc3339();
        tx.execute("UPDATE registered_projects SET is_selected = 0", [])
            .map_err(|e| format!("Failed clearing project selection: {}", e))?;
        tx.execute(
            "UPDATE registered_projects SET is_selected = 1, updated_at = ?1 WHERE project_id = ?2",
            params![now, pid],
        )
        .map_err(|e| format!("Failed selecting project '{}': {}", pid, e))?;

        tx.commit()
            .map_err(|e| format!("Failed committing select_registered_project tx: {}", e))?;

        Ok(RegisteredProjectRecord {
            is_selected: true,
            updated_at: now,
            ..existing
        })
    }

    pub fn remove_registered_project(&self, project_id: &str) -> Result<(), String> {
        let pid = project_id.trim();
        if pid.is_empty() {
            return Err("Project ID cannot be empty.".to_string());
        }
        let mut conn = self.connect()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting remove_registered_project tx: {}", e))?;

        let total: i64 = tx
            .query_row("SELECT COUNT(*) FROM registered_projects", [], |row| row.get(0))
            .unwrap_or(0);
        if total <= 1 {
            return Err("At least one registered project must remain in Bridge V2.".to_string());
        }

        let is_selected: Option<i64> = tx
            .query_row(
                "SELECT is_selected FROM registered_projects WHERE project_id = ?1",
                params![pid],
                |row| row.get(0),
            )
            .ok();
        match is_selected {
            None => return Err(format!("Registered project '{}' not found.", pid)),
            Some(sel) if sel != 0 => {
                return Err("Cannot unregister the currently active project — switch to another project first.".to_string());
            }
            Some(_) => {}
        }

        tx.execute(
            "DELETE FROM registered_projects WHERE project_id = ?1",
            params![pid],
        )
        .map_err(|e| format!("Failed removing registered project '{}': {}", pid, e))?;

        tx.commit()
            .map_err(|e| format!("Failed committing remove_registered_project tx: {}", e))
    }

    fn load_app_settings_with_conn(conn: &Connection) -> Result<AppSettingsRecord, String> {
        let mut stmt = conn
            .prepare("SELECT key, value FROM app_settings")
            .map_err(|e| format!("Failed querying app_settings: {}", e))?;

        let rows = stmt
            .query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
            .map_err(|e| format!("Failed mapping app_settings: {}", e))?;

        let mut rec = AppSettingsRecord::default();
        for r in rows {
            let (k, v) = r.map_err(|e| format!("Failed reading app_settings row: {}", e))?;
            match k.as_str() {
                "language" => {
                    rec.language = if v == "vi" { "vi".into() } else { "en".into() };
                }
                "startup_behavior" => {
                    rec.startup_behavior = match v.as_str() {
                        "interaction" => "interaction".into(),
                        "workflows" => "workflows".into(),
                        _ => "restore".into(),
                    };
                }
                "last_active_page" => {
                    rec.last_active_page = v.parse::<i32>().unwrap_or(0).clamp(0, 4);
                }
                "auto_save_layout" => rec.auto_save_layout = v != "false" && v != "0",
                "inspector_collapsed" => rec.inspector_collapsed = v == "true" || v == "1",
                "notifications_enabled" => rec.notifications_enabled = v != "false" && v != "0",
                "sound_notifications_enabled" => {
                    rec.sound_notifications_enabled = v != "false" && v != "0";
                }
                "default_workspace_path" => {
                    if !v.trim().is_empty() {
                        rec.default_workspace_path = v;
                    }
                }
                "keep_logs_days" => {
                    rec.keep_logs_days = match v.as_str() {
                        "7d" => "7d".into(),
                        "90d" => "90d".into(),
                        _ => "30d".into(),
                    };
                }
                "workflow_layout_style" => {
                    rec.workflow_layout_style = if v == "compact" {
                        "compact".into()
                    } else {
                        "horizontal".into()
                    };
                }
                "auto_sequence_highlight" => rec.auto_sequence_highlight = v != "false" && v != "0",
                "notify_on_handoff" => rec.notify_on_handoff = v != "false" && v != "0",
                "confirm_external_commands" => rec.confirm_external_commands = v != "false" && v != "0",
                "confirm_dependency_changes" => rec.confirm_dependency_changes = v != "false" && v != "0",
                "vcp_local_commit_enabled" => rec.vcp_local_commit_enabled = v == "true" || v == "1",
                "diagnostics_level" => {
                    rec.diagnostics_level = match v.as_str() {
                        "minimal" => "minimal".into(),
                        "verbose" => "verbose".into(),
                        _ => "standard".into(),
                    };
                }
                "bridge_docs_enabled" => rec.bridge_docs_enabled = v != "false" && v != "0",
                "bridge_docs_folder" => rec.bridge_docs_folder = sanitize_bridge_docs_folder(&v),
                "bridge_docs_auto_gitignore" => {
                    rec.bridge_docs_auto_gitignore = v != "false" && v != "0";
                }
                "evidence_handover_max_bytes" => {
                    if let Ok(parsed) = v.trim().parse::<i64>() {
                        let pos = parsed.max(0) as usize;
                        rec.evidence_handover_max_bytes = clamp_evidence_handover_bytes(pos);
                    }
                }
                "reassessment_failure_threshold" => {
                    if let Ok(parsed) = v.trim().parse::<i64>() {
                        let pos = parsed.max(0) as u32;
                        rec.reassessment_failure_threshold = clamp_reassessment_threshold(pos);
                    }
                }
                "translator_idle_timeout_secs" => {
                    if let Ok(parsed) = v.trim().parse::<i64>() {
                        let pos = parsed.max(0) as u64;
                        rec.translator_idle_timeout_secs = clamp_translator_timeout_secs(pos);
                    }
                }
                "toast_duration_secs" => {
                    if let Ok(parsed) = v.trim().parse::<i64>() {
                        let pos = parsed.max(0) as u64;
                        rec.toast_duration_secs = clamp_toast_duration_secs(pos);
                    }
                }
                "max_retained_journal_rows" => {
                    if let Ok(parsed) = v.trim().parse::<i64>() {
                        let pos = parsed.max(0) as usize;
                        rec.max_retained_journal_rows = clamp_max_journal_rows(pos);
                    }
                }
                "mobile_sync_enabled" => {
                    rec.mobile_sync_enabled = v == "true" || v == "1";
                }
                "mobile_sync_port" => {
                    if let Ok(parsed) = v.trim().parse::<i64>() {
                        let clamped = parsed.clamp(
                            MIN_MOBILE_SYNC_PORT as i64,
                            MAX_MOBILE_SYNC_PORT as i64,
                        ) as u16;
                        rec.mobile_sync_port = clamp_mobile_sync_port(clamped);
                    }
                }
                "mobile_ntfy_enabled" => {
                    rec.mobile_ntfy_enabled = v == "true" || v == "1";
                }
                "mobile_ntfy_server" => {
                    rec.mobile_ntfy_server = sanitize_mobile_ntfy_server(&v);
                }
                "mobile_ntfy_topic" => {
                    if !v.trim().is_empty() {
                        rec.mobile_ntfy_topic = sanitize_mobile_ntfy_topic(&v);
                    }
                }
                "mobile_sync_mode" => {
                    rec.mobile_sync_mode = sanitize_mobile_sync_mode(&v);
                }
                "mobile_tunnel_key" => {
                    if !v.trim().is_empty() {
                        rec.mobile_tunnel_key = sanitize_mobile_tunnel_key(&v);
                    }
                }
                "mobile_discovery_topic" => {
                    if !v.trim().is_empty() {
                        rec.mobile_discovery_topic = sanitize_mobile_discovery_topic(&v);
                    }
                }
                "mobile_web_pc_id" => {
                    let clean = sanitize_mobile_web_pc_id(&v);
                    if clean.len() >= 3 {
                        rec.mobile_web_pc_id = clean;
                    }
                }
                "mobile_web_pass_topic" => {
                    rec.mobile_web_pass_topic = v.trim().to_string();
                }
                "mobile_web_pass_btun_key" => {
                    rec.mobile_web_pass_btun_key = v.trim().to_string();
                }
                "mobile_web_pass_proof_sha256" => {
                    rec.mobile_web_pass_proof_sha256 = v.trim().to_ascii_lowercase();
                }
                "desktop_banner_enabled" => rec.desktop_banner_enabled = v != "false" && v != "0",
                "quiet_hours_enabled" => rec.quiet_hours_enabled = v != "false" && v != "0",
                "quiet_hours_start" => {
                    rec.quiet_hours_start = sanitize_hhmm_time(&v, "23:00");
                }
                "quiet_hours_end" => {
                    rec.quiet_hours_end = sanitize_hhmm_time(&v, "07:00");
                }
                "quiet_hours_allow_n4" => rec.quiet_hours_allow_n4 = v != "false" && v != "0",
                "notify_agent_reply" => rec.notify_agent_reply = v != "false" && v != "0",
                "notify_plan_ready" => rec.notify_plan_ready = v != "false" && v != "0",
                "notify_permission_wait" => rec.notify_permission_wait = v != "false" && v != "0",
                "notify_scope_expansion" => rec.notify_scope_expansion = v != "false" && v != "0",
                "notify_user_acceptance" => rec.notify_user_acceptance = v != "false" && v != "0",
                "notify_workflow_done_or_blocked" => {
                    rec.notify_workflow_done_or_blocked = v != "false" && v != "0"
                }
                "notify_connection_issue" => rec.notify_connection_issue = v != "false" && v != "0",
                "notify_internal_n0" => rec.notify_internal_n0 = v == "true" || v == "1",
                "coordinator_agent" => {
                    rec.coordinator_agent = normalize_coordinator_agent(&v).to_string();
                }
                _ => {}
            }
        }
        if rec.mobile_ntfy_topic.trim().is_empty() {
            let seeded = generate_random_ntfy_topic();
            let _ = conn.execute(
                "INSERT INTO app_settings (key, value, updated_at)
                 VALUES ('mobile_ntfy_topic', ?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET
                    value = excluded.value,
                    updated_at = excluded.updated_at",
                params![seeded, Utc::now().to_rfc3339()],
            );
            rec.mobile_ntfy_topic = seeded;
        }
        if rec.mobile_tunnel_key.trim().len() < 32 {
            let seeded = generate_random_tunnel_key();
            let _ = conn.execute(
                "INSERT INTO app_settings (key, value, updated_at)
                 VALUES ('mobile_tunnel_key', ?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET
                    value = excluded.value,
                    updated_at = excluded.updated_at",
                params![seeded, Utc::now().to_rfc3339()],
            );
            rec.mobile_tunnel_key = seeded;
        }
        if rec.mobile_discovery_topic.trim().len() < 12 {
            let seeded = generate_random_discovery_topic();
            let _ = conn.execute(
                "INSERT INTO app_settings (key, value, updated_at)
                 VALUES ('mobile_discovery_topic', ?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET
                    value = excluded.value,
                    updated_at = excluded.updated_at",
                params![seeded, Utc::now().to_rfc3339()],
            );
            rec.mobile_discovery_topic = seeded;
        }
        if rec.mobile_web_pc_id.trim().len() < 3 {
            let seeded = generate_default_web_pc_id();
            let _ = conn.execute(
                "INSERT INTO app_settings (key, value, updated_at)
                 VALUES ('mobile_web_pc_id', ?1, ?2)
                 ON CONFLICT(key) DO UPDATE SET
                    value = excluded.value,
                    updated_at = excluded.updated_at",
                params![seeded, Utc::now().to_rfc3339()],
            );
            rec.mobile_web_pc_id = seeded;
        }
        rec.mobile_sync_mode = sanitize_mobile_sync_mode(&rec.mobile_sync_mode);
        Ok(rec)
    }

    pub fn load_app_settings(&self) -> Result<AppSettingsRecord, String> {
        let conn = self.connect()?;
        Self::load_app_settings_with_conn(&conn)
    }

    pub fn load_plan_task_links(&self) -> Result<std::collections::HashMap<String, String>, String> {
        let conn = self.connect()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = 'approved_plan_links_json'",
                [],
                |row| row.get(0),
            )
            .ok();
        Ok(raw
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default())
    }

    pub fn save_plan_task_link(&self, plan_uid: &str, task_id: &str) -> Result<(), String> {
        if plan_uid.trim().is_empty() || task_id.trim().is_empty() {
            return Ok(());
        }
        let conn = self.connect()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = 'approved_plan_links_json'",
                [],
                |row| row.get(0),
            )
            .ok();
        let mut map: std::collections::HashMap<String, String> = raw
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        map.insert(plan_uid.trim().to_string(), task_id.trim().to_string());
        let json_str = serde_json::to_string(&map).unwrap_or_else(|_| "{}".to_string());
        conn.execute(
            "INSERT INTO app_settings (key, value, updated_at)
             VALUES ('approved_plan_links_json', ?1, ?2)
             ON CONFLICT(key) DO UPDATE SET
                value = excluded.value,
                updated_at = excluded.updated_at",
            params![json_str, Utc::now().to_rfc3339()],
        )
        .map_err(|e| format!("Failed saving approved_plan_links_json: {}", e))?;
        Ok(())
    }

    pub fn get_app_setting(&self, key: &str) -> Result<Option<String>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare("SELECT value FROM app_settings WHERE key = ?1")
            .map_err(|e| format!("Failed preparing app_setting query: {}", e))?;
        match stmt.query_row(params![key], |r| r.get::<_, String>(0)) {
            Ok(v) => Ok(Some(v)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(format!("Failed reading app_setting '{}': {}", key, e)),
        }
    }

    pub fn set_app_setting(&self, key: &str, value: &str) -> Result<(), String> {
        let normalized_value = match key {
            "bridge_docs_folder" => sanitize_bridge_docs_folder(value),
            "evidence_handover_max_bytes" => {
                let parsed = value
                    .trim()
                    .parse::<i128>()
                    .map_err(|_| format!("Giá trị không hợp lệ cho '{}': '{}'.", key, value.trim()))?;
                let clamped = if parsed <= 0 {
                    MIN_EVIDENCE_HANDOVER_MAX_BYTES
                } else if parsed > MAX_EVIDENCE_HANDOVER_MAX_BYTES as i128 {
                    MAX_EVIDENCE_HANDOVER_MAX_BYTES
                } else {
                    clamp_evidence_handover_bytes(parsed as usize)
                };
                clamped.to_string()
            }
            "reassessment_failure_threshold" => {
                let parsed = value
                    .trim()
                    .parse::<i128>()
                    .map_err(|_| format!("Giá trị không hợp lệ cho '{}': '{}'.", key, value.trim()))?;
                let clamped = if parsed <= 0 {
                    MIN_REASSESSMENT_FAILURE_THRESHOLD
                } else if parsed > MAX_REASSESSMENT_FAILURE_THRESHOLD as i128 {
                    MAX_REASSESSMENT_FAILURE_THRESHOLD
                } else {
                    clamp_reassessment_threshold(parsed as u32)
                };
                clamped.to_string()
            }
            "translator_idle_timeout_secs" => {
                let parsed = value
                    .trim()
                    .parse::<i128>()
                    .map_err(|_| format!("Giá trị không hợp lệ cho '{}': '{}'.", key, value.trim()))?;
                let clamped = if parsed <= 0 {
                    MIN_TRANSLATOR_IDLE_TIMEOUT_SECS
                } else if parsed > MAX_TRANSLATOR_IDLE_TIMEOUT_SECS as i128 {
                    MAX_TRANSLATOR_IDLE_TIMEOUT_SECS
                } else {
                    clamp_translator_timeout_secs(parsed as u64)
                };
                clamped.to_string()
            }
            "toast_duration_secs" => {
                let parsed = value
                    .trim()
                    .parse::<i128>()
                    .map_err(|_| format!("Giá trị không hợp lệ cho '{}': '{}'.", key, value.trim()))?;
                let clamped = if parsed <= 0 {
                    MIN_TOAST_DURATION_SECS
                } else if parsed > MAX_TOAST_DURATION_SECS as i128 {
                    MAX_TOAST_DURATION_SECS
                } else {
                    clamp_toast_duration_secs(parsed as u64)
                };
                clamped.to_string()
            }
            "max_retained_journal_rows" => {
                let parsed = value
                    .trim()
                    .parse::<i128>()
                    .map_err(|_| format!("Giá trị không hợp lệ cho '{}': '{}'.", key, value.trim()))?;
                let clamped = if parsed <= 0 {
                    MIN_RETAINED_JOURNAL_ROWS
                } else if parsed > UPPER_MAX_RETAINED_JOURNAL_ROWS as i128 {
                    UPPER_MAX_RETAINED_JOURNAL_ROWS
                } else {
                    clamp_max_journal_rows(parsed as usize)
                };
                clamped.to_string()
            }
            "mobile_sync_port" => {
                let parsed = value
                    .trim()
                    .parse::<i128>()
                    .map_err(|_| format!("Giá trị cổng không hợp lệ cho '{}': '{}'.", key, value.trim()))?;
                let clamped = if parsed < MIN_MOBILE_SYNC_PORT as i128 {
                    MIN_MOBILE_SYNC_PORT
                } else if parsed > MAX_MOBILE_SYNC_PORT as i128 {
                    MAX_MOBILE_SYNC_PORT
                } else {
                    clamp_mobile_sync_port(parsed as u16)
                };
                clamped.to_string()
            }
            "mobile_ntfy_server" => sanitize_mobile_ntfy_server(value),
            "mobile_ntfy_topic" => sanitize_mobile_ntfy_topic(value),
            "quiet_hours_start" => sanitize_hhmm_time(value, "23:00"),
            "quiet_hours_end" => sanitize_hhmm_time(value, "07:00"),
            "coordinator_agent" => normalize_coordinator_agent(value).to_string(),
            _ => value.to_string(),
        };
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO app_settings (key, value, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO UPDATE SET
                value = excluded.value,
                updated_at = excluded.updated_at",
            params![key, normalized_value, Utc::now().to_rfc3339()],
        )
        .map_err(|e| format!("Failed saving app_setting '{}': {}", key, e))?;
        if key == "max_retained_journal_rows" {
            if let Ok(limit) = normalized_value.parse::<usize>() {
                let _ = Self::prune_slot_journal_o1_with_conn(&conn, clamp_max_journal_rows(limit));
            }
        }
        Ok(())
    }

    fn save_app_settings_with_conn(
        conn: &mut Connection,
        rec: &AppSettingsRecord,
    ) -> Result<(), String> {
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting save_app_settings tx: {}", e))?;
        let now = Utc::now().to_rfc3339();
        let last_page_str = rec.last_active_page.clamp(0, 4).to_string();
        let clean_bridge_folder = sanitize_bridge_docs_folder(&rec.bridge_docs_folder);
        let ev_bytes_str = clamp_evidence_handover_bytes(rec.evidence_handover_max_bytes).to_string();
        let reassess_thresh_str =
            clamp_reassessment_threshold(rec.reassessment_failure_threshold).to_string();
        let tr_timeout_str =
            clamp_translator_timeout_secs(rec.translator_idle_timeout_secs).to_string();
        let toast_secs_str = clamp_toast_duration_secs(rec.toast_duration_secs).to_string();
        let max_journal_rows = clamp_max_journal_rows(rec.max_retained_journal_rows);
        let max_journal_str = max_journal_rows.to_string();
        let mobile_port_str = clamp_mobile_sync_port(rec.mobile_sync_port).to_string();
        let clean_ntfy_server = sanitize_mobile_ntfy_server(&rec.mobile_ntfy_server);
        let clean_ntfy_topic = if rec.mobile_ntfy_topic.trim().is_empty() {
            generate_random_ntfy_topic()
        } else {
            sanitize_mobile_ntfy_topic(&rec.mobile_ntfy_topic)
        };
        let clean_sync_mode = sanitize_mobile_sync_mode(&rec.mobile_sync_mode);
        let clean_tunnel_key = if rec.mobile_tunnel_key.trim().len() < 32 {
            generate_random_tunnel_key()
        } else {
            sanitize_mobile_tunnel_key(&rec.mobile_tunnel_key)
        };
        let clean_discovery_topic = if rec.mobile_discovery_topic.trim().len() < 12 {
            generate_random_discovery_topic()
        } else {
            sanitize_mobile_discovery_topic(&rec.mobile_discovery_topic)
        };
        let clean_web_pc_id = {
            let c = sanitize_mobile_web_pc_id(&rec.mobile_web_pc_id);
            if c.len() >= 3 { c } else { generate_default_web_pc_id() }
        };
        let clean_web_pass_topic = rec.mobile_web_pass_topic.trim().to_string();
        let clean_web_pass_btun_key = rec.mobile_web_pass_btun_key.trim().to_string();
        let clean_web_pass_proof = rec.mobile_web_pass_proof_sha256.trim().to_ascii_lowercase();
        let clean_qh_start = sanitize_hhmm_time(&rec.quiet_hours_start, "23:00");
        let clean_qh_end = sanitize_hhmm_time(&rec.quiet_hours_end, "07:00");
        let clean_coordinator_agent = normalize_coordinator_agent(&rec.coordinator_agent);
        let pairs: [(&str, &str); 50] = [
            ("language", rec.language.as_str()),
            ("startup_behavior", rec.startup_behavior.as_str()),
            ("last_active_page", last_page_str.as_str()),
            ("auto_save_layout", if rec.auto_save_layout { "true" } else { "false" }),
            ("inspector_collapsed", if rec.inspector_collapsed { "true" } else { "false" }),
            ("notifications_enabled", if rec.notifications_enabled { "true" } else { "false" }),
            (
                "sound_notifications_enabled",
                if rec.sound_notifications_enabled { "true" } else { "false" },
            ),
            ("default_workspace_path", rec.default_workspace_path.as_str()),
            ("keep_logs_days", rec.keep_logs_days.as_str()),
            ("workflow_layout_style", rec.workflow_layout_style.as_str()),
            ("auto_sequence_highlight", if rec.auto_sequence_highlight { "true" } else { "false" }),
            ("notify_on_handoff", if rec.notify_on_handoff { "true" } else { "false" }),
            ("confirm_external_commands", if rec.confirm_external_commands { "true" } else { "false" }),
            ("confirm_dependency_changes", if rec.confirm_dependency_changes { "true" } else { "false" }),
            ("vcp_local_commit_enabled", if rec.vcp_local_commit_enabled { "true" } else { "false" }),
            ("diagnostics_level", rec.diagnostics_level.as_str()),
            ("bridge_docs_enabled", if rec.bridge_docs_enabled { "true" } else { "false" }),
            ("bridge_docs_folder", clean_bridge_folder.as_str()),
            (
                "bridge_docs_auto_gitignore",
                if rec.bridge_docs_auto_gitignore { "true" } else { "false" },
            ),
            ("evidence_handover_max_bytes", ev_bytes_str.as_str()),
            ("reassessment_failure_threshold", reassess_thresh_str.as_str()),
            ("translator_idle_timeout_secs", tr_timeout_str.as_str()),
            ("toast_duration_secs", toast_secs_str.as_str()),
            ("max_retained_journal_rows", max_journal_str.as_str()),
            ("mobile_sync_enabled", if rec.mobile_sync_enabled { "true" } else { "false" }),
            ("mobile_sync_port", mobile_port_str.as_str()),
            ("mobile_ntfy_enabled", if rec.mobile_ntfy_enabled { "true" } else { "false" }),
            ("mobile_ntfy_server", clean_ntfy_server.as_str()),
            ("mobile_ntfy_topic", clean_ntfy_topic.as_str()),
            ("mobile_sync_mode", clean_sync_mode.as_str()),
            ("mobile_tunnel_key", clean_tunnel_key.as_str()),
            ("mobile_discovery_topic", clean_discovery_topic.as_str()),
            ("mobile_web_pc_id", clean_web_pc_id.as_str()),
            ("mobile_web_pass_topic", clean_web_pass_topic.as_str()),
            ("mobile_web_pass_btun_key", clean_web_pass_btun_key.as_str()),
            ("mobile_web_pass_proof_sha256", clean_web_pass_proof.as_str()),
            ("desktop_banner_enabled", if rec.desktop_banner_enabled { "true" } else { "false" }),
            ("quiet_hours_enabled", if rec.quiet_hours_enabled { "true" } else { "false" }),
            ("quiet_hours_start", clean_qh_start.as_str()),
            ("quiet_hours_end", clean_qh_end.as_str()),
            ("quiet_hours_allow_n4", if rec.quiet_hours_allow_n4 { "true" } else { "false" }),
            ("notify_agent_reply", if rec.notify_agent_reply { "true" } else { "false" }),
            ("notify_plan_ready", if rec.notify_plan_ready { "true" } else { "false" }),
            ("notify_permission_wait", if rec.notify_permission_wait { "true" } else { "false" }),
            ("notify_scope_expansion", if rec.notify_scope_expansion { "true" } else { "false" }),
            ("notify_user_acceptance", if rec.notify_user_acceptance { "true" } else { "false" }),
            (
                "notify_workflow_done_or_blocked",
                if rec.notify_workflow_done_or_blocked { "true" } else { "false" },
            ),
            ("notify_connection_issue", if rec.notify_connection_issue { "true" } else { "false" }),
            ("notify_internal_n0", if rec.notify_internal_n0 { "true" } else { "false" }),
            ("coordinator_agent", clean_coordinator_agent),
        ];
        for (k, v) in pairs {
            tx.execute(
                "INSERT INTO app_settings (key, value, updated_at)
                 VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET
                    value = excluded.value,
                    updated_at = excluded.updated_at",
                params![k, v, now],
            )
            .map_err(|e| format!("Failed writing app_setting '{}': {}", k, e))?;
        }
        let max_id: Option<i64> = tx
            .query_row("SELECT MAX(id) FROM slot_journal", [], |row| row.get(0))
            .ok()
            .flatten();
        if let Some(last_id) = max_id {
            if last_id > max_journal_rows as i64 {
                let cutoff = last_id.saturating_sub(max_journal_rows as i64);
                let _ = tx.execute("DELETE FROM slot_journal WHERE id <= ?1", params![cutoff]);
            }
        }
        tx.commit()
            .map_err(|e| format!("Failed committing save_app_settings tx: {}", e))
    }

    pub fn save_app_settings(&self, rec: &AppSettingsRecord) -> Result<(), String> {
        let mut conn = self.connect()?;
        Self::save_app_settings_with_conn(&mut conn, rec)
    }

    pub fn reset_app_settings_to_default(&self) -> Result<AppSettingsRecord, String> {
        let mut conn = self.connect()?;
        let mut defaults = AppSettingsRecord::default();
        // Preserve current last_active_page & private mobile_ntfy_topic so Reset to Default doesn't unexpectedly
        // jump pages or orphan the user's subscribed ntfy channel on iPhone (`Stage M1 §2.1`).
        if let Ok(cur) = Self::load_app_settings_with_conn(&conn) {
            defaults.last_active_page = cur.last_active_page;
            if !cur.mobile_ntfy_topic.trim().is_empty() {
                defaults.mobile_ntfy_topic = cur.mobile_ntfy_topic;
            } else {
                defaults.mobile_ntfy_topic = generate_random_ntfy_topic();
            }
            if cur.mobile_tunnel_key.trim().len() >= 32 {
                defaults.mobile_tunnel_key = cur.mobile_tunnel_key;
            } else {
                defaults.mobile_tunnel_key = generate_random_tunnel_key();
            }
            if cur.mobile_discovery_topic.trim().len() >= 12 {
                defaults.mobile_discovery_topic = cur.mobile_discovery_topic;
            } else {
                defaults.mobile_discovery_topic = generate_random_discovery_topic();
            }
            defaults.mobile_web_pc_id = if cur.mobile_web_pc_id.trim().len() >= 3 {
                cur.mobile_web_pc_id
            } else {
                generate_default_web_pc_id()
            };
            defaults.mobile_web_pass_topic = cur.mobile_web_pass_topic;
            defaults.mobile_web_pass_btun_key = cur.mobile_web_pass_btun_key;
            defaults.mobile_web_pass_proof_sha256 = cur.mobile_web_pass_proof_sha256;
        } else {
            defaults.mobile_ntfy_topic = generate_random_ntfy_topic();
            defaults.mobile_tunnel_key = generate_random_tunnel_key();
            defaults.mobile_discovery_topic = generate_random_discovery_topic();
            defaults.mobile_web_pc_id = generate_default_web_pc_id();
        }
        Self::save_app_settings_with_conn(&mut conn, &defaults)?;
        Ok(defaults)
    }

    pub fn load_paired_mobile_devices(&self) -> Result<Vec<PairedMobileDevice>, String> {
        let conn = self.connect()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM app_settings WHERE key = 'mobile_paired_devices_json'",
                [],
                |row| row.get(0),
            )
            .ok();
        Ok(raw
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default())
    }

    pub fn save_paired_mobile_devices(
        &self,
        devices: &[PairedMobileDevice],
    ) -> Result<(), String> {
        let json_str =
            serde_json::to_string(devices).unwrap_or_else(|_| "[]".to_string());
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO app_settings (key, value, updated_at)
             VALUES ('mobile_paired_devices_json', ?1, ?2)
             ON CONFLICT(key) DO UPDATE SET
                value = excluded.value,
                updated_at = excluded.updated_at",
            params![json_str, Utc::now().to_rfc3339()],
        )
        .map_err(|e| format!("Failed saving mobile_paired_devices_json: {}", e))?;
        Ok(())
    }

    pub fn load_message_translations(
        &self,
    ) -> Result<HashMap<String, MessageTranslationRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT source_key, source_hash, translated_vi, updated_at
                 FROM message_translations
                 ORDER BY updated_at DESC
                 LIMIT 2000",
            )
            .map_err(|e| format!("Failed querying message_translations: {}", e))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(MessageTranslationRecord {
                    source_key: row.get(0)?,
                    source_hash: row.get(1)?,
                    translated_vi: row.get(2)?,
                    updated_at: row.get(3)?,
                })
            })
            .map_err(|e| format!("Failed mapping message_translations: {}", e))?;
        let mut out = HashMap::new();
        for r in rows {
            let rec = r.map_err(|e| e.to_string())?;
            out.insert(rec.source_key.clone(), rec);
        }
        Ok(out)
    }

    pub fn get_message_translation(
        &self,
        source_key: &str,
        source_hash: &str,
    ) -> Result<Option<String>, String> {
        let conn = self.connect()?;
        let found: Option<(String, String)> = conn
            .query_row(
                "SELECT source_hash, translated_vi FROM message_translations WHERE source_key = ?1",
                params![source_key],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .ok();
        match found {
            Some((stored_hash, vi)) if stored_hash == source_hash && !vi.trim().is_empty() => {
                Ok(Some(vi))
            }
            _ => Ok(None),
        }
    }

    pub fn upsert_message_translation(
        &self,
        source_key: &str,
        source_hash: &str,
        translated_vi: &str,
    ) -> Result<MessageTranslationRecord, String> {
        let conn = self.connect()?;
        let now = Utc::now().to_rfc3339();
        conn.execute(
            "INSERT INTO message_translations (source_key, source_hash, translated_vi, updated_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(source_key) DO UPDATE SET
                source_hash = excluded.source_hash,
                translated_vi = excluded.translated_vi,
                updated_at = excluded.updated_at",
            params![source_key, source_hash, translated_vi, now],
        )
        .map_err(|e| format!("Failed saving message_translation '{}': {}", source_key, e))?;
        Ok(MessageTranslationRecord {
            source_key: source_key.to_string(),
            source_hash: source_hash.to_string(),
            translated_vi: translated_vi.to_string(),
            updated_at: now,
        })
    }

    pub fn load_artifacts_registry(&self) -> Result<Vec<ArtifactRegistryRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT artifact_id, project_id, workspace_path, task_id, operation_id,
                        category, artifact_type, title, producer_slot, validity_status,
                        location_ref, content_hash, summary_md, created_at, updated_at
                 FROM artifacts_registry
                 ORDER BY updated_at DESC, created_at DESC
                 LIMIT 500",
            )
            .map_err(|e| format!("Failed querying artifacts_registry: {}", e))?;
        let rows = stmt
            .query_map([], |row| {
                Ok(ArtifactRegistryRecord {
                    artifact_id: row.get(0)?,
                    project_id: row.get(1)?,
                    workspace_path: row.get(2)?,
                    task_id: row.get(3)?,
                    operation_id: row.get(4)?,
                    category: row.get(5)?,
                    artifact_type: row.get(6)?,
                    title: row.get(7)?,
                    producer_slot: row.get(8)?,
                    validity_status: row.get(9)?,
                    location_ref: row.get(10)?,
                    content_hash: row.get(11)?,
                    summary_md: row.get(12)?,
                    created_at: row.get(13)?,
                    updated_at: row.get(14)?,
                })
            })
            .map_err(|e| format!("Failed mapping artifacts_registry: {}", e))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| e.to_string())?);
        }
        Ok(out)
    }

    pub fn upsert_artifact_registry_record(
        &self,
        rec: &ArtifactRegistryRecord,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO artifacts_registry (
                artifact_id, project_id, workspace_path, task_id, operation_id,
                category, artifact_type, title, producer_slot, validity_status,
                location_ref, content_hash, summary_md, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
             ON CONFLICT(artifact_id) DO UPDATE SET
                project_id = excluded.project_id,
                workspace_path = excluded.workspace_path,
                task_id = excluded.task_id,
                operation_id = excluded.operation_id,
                category = excluded.category,
                artifact_type = excluded.artifact_type,
                title = excluded.title,
                producer_slot = excluded.producer_slot,
                validity_status = excluded.validity_status,
                location_ref = excluded.location_ref,
                content_hash = excluded.content_hash,
                summary_md = excluded.summary_md,
                updated_at = excluded.updated_at",
            params![
                rec.artifact_id,
                rec.project_id,
                rec.workspace_path,
                rec.task_id,
                rec.operation_id,
                rec.category,
                rec.artifact_type,
                rec.title,
                rec.producer_slot,
                rec.validity_status,
                rec.location_ref,
                rec.content_hash,
                rec.summary_md,
                rec.created_at,
                rec.updated_at,
            ],
        )
        .map_err(|e| format!("Failed saving artifact_registry '{}': {}", rec.artifact_id, e))?;
        Ok(())
    }

    #[allow(dead_code)]
    pub fn mark_task_candidate_artifacts_superseded(&self, task_id: &str) -> Result<(), String> {
        if task_id.trim().is_empty() {
            return Ok(());
        }
        let conn = self.connect()?;
        conn.execute(
            "UPDATE artifacts_registry
             SET validity_status = 'Superseded', updated_at = ?1
             WHERE task_id = ?2
               AND artifact_type IN ('implementation', 'verification', 'review')
               AND validity_status != 'Superseded'",
            params![Utc::now().to_rfc3339(), task_id],
        )
        .map_err(|e| {
            format!(
                "Failed marking superseded candidate artifacts for task '{}': {}",
                task_id, e
            )
        })?;
        Ok(())
    }

    /// Bounded operational journal hygiene (`X.16 §28`, `Stage 4B AUD-15` $O(1)$ PK range delete):
    /// retains only the latest `max_rows` entries.
    pub fn prune_slot_journal(&self, max_rows: usize) -> Result<usize, String> {
        let conn = self.connect()?;
        Self::prune_slot_journal_o1_with_conn(&conn, max_rows)
    }

    #[cfg(test)]
    pub fn count_slot_journal_rows(&self) -> Result<usize, String> {
        let conn = self.connect()?;
        let n: i64 = conn
            .query_row("SELECT COUNT(*) FROM slot_journal", [], |row| row.get(0))
            .map_err(|e| format!("Failed counting slot_journal rows: {}", e))?;
        Ok(n.max(0) as usize)
    }

    fn exec_save_control_on_tx(
        tx: &rusqlite::Transaction<'_>,
        rec: &OrchestrationControlRecord,
        now: &str,
    ) -> Result<(), String> {
        tx.execute(
            "INSERT INTO orchestration_control (
                id, control_state, manual_pause_active, execution_mode, active_task_id,
                active_execution_owner_slot, active_execution_op_id, flexible_context_state,
                flexible_last_task_id, last_feedback, updated_at
             ) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
                control_state = excluded.control_state,
                manual_pause_active = excluded.manual_pause_active,
                execution_mode = excluded.execution_mode,
                active_task_id = excluded.active_task_id,
                active_execution_owner_slot = excluded.active_execution_owner_slot,
                active_execution_op_id = excluded.active_execution_op_id,
                flexible_context_state = excluded.flexible_context_state,
                flexible_last_task_id = excluded.flexible_last_task_id,
                last_feedback = excluded.last_feedback,
                updated_at = excluded.updated_at",
            params![
                rec.control_state.as_str(),
                if rec.manual_pause_active { 1 } else { 0 },
                rec.execution_mode.as_str(),
                rec.active_task_id,
                rec.active_execution_owner_slot
                    .map(|s| s.id_str())
                    .unwrap_or(""),
                rec.active_execution_op_id.as_deref().unwrap_or(""),
                rec.flexible_context_state.as_str(),
                rec.flexible_last_task_id,
                rec.last_feedback,
                now,
            ],
        )
        .map_err(|e| format!("Failed saving orchestration_control: {}", e))?;
        Ok(())
    }

    fn exec_upsert_task_on_tx(
        tx: &rusqlite::Transaction<'_>,
        task: &OrchestratedTask,
    ) -> Result<(), String> {
        let paths_json = serde_json::to_string(&task.target_paths).unwrap_or_else(|_| "[]".into());
        let deps_json = serde_json::to_string(&task.depends_on).unwrap_or_else(|_| "[]".into());
        tx.execute(
            "INSERT INTO orchestrated_tasks (
                task_id, title, objective, project_id, workspace_path,
                target_paths_json, depends_on_json, supervisor_slot, executor_slot,
                verifier_slot, state, technical_accepted, user_accepted,
                consecutive_revision_failures, reassessment_required, reassessment_completed,
                blocker_reason, verified_digest_json, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
             ON CONFLICT(task_id) DO UPDATE SET
                title = excluded.title,
                objective = excluded.objective,
                target_paths_json = excluded.target_paths_json,
                depends_on_json = excluded.depends_on_json,
                executor_slot = excluded.executor_slot,
                verifier_slot = excluded.verifier_slot,
                state = excluded.state,
                technical_accepted = excluded.technical_accepted,
                user_accepted = excluded.user_accepted,
                consecutive_revision_failures = excluded.consecutive_revision_failures,
                reassessment_required = excluded.reassessment_required,
                reassessment_completed = excluded.reassessment_completed,
                blocker_reason = excluded.blocker_reason,
                verified_digest_json = excluded.verified_digest_json,
                updated_at = excluded.updated_at",
            params![
                task.task_id,
                task.title,
                task.objective,
                task.project_id,
                task.workspace_path,
                paths_json,
                deps_json,
                task.supervisor_slot.id_str(),
                task.executor_slot.id_str(),
                task.verifier_slot.id_str(),
                task.state.as_str(),
                if task.technical_accepted { 1 } else { 0 },
                if task.user_accepted { 1 } else { 0 },
                task.consecutive_revision_failures as i64,
                if task.reassessment_required { 1 } else { 0 },
                if task.reassessment_completed { 1 } else { 0 },
                task.blocker_reason,
                task.verified_digest_json,
                task.created_at,
                task.updated_at,
            ],
        )
        .map_err(|e| format!("Failed saving orchestrated_task '{}': {}", task.task_id, e))?;
        Ok(())
    }

    fn exec_upsert_operation_on_tx(
        tx: &rusqlite::Transaction<'_>,
        op: &RuntimeOperation,
    ) -> Result<(), String> {
        let deps_json = serde_json::to_string(&op.depends_on_ops).unwrap_or_else(|_| "[]".into());
        tx.execute(
            "INSERT INTO orchestration_operations (
                operation_id, task_id, assignment_id, kind, slot_id, role, state,
                waiting_reason, depends_on_ops_json, sequence_order,
                transport_retries_used, transport_retry_limit, quota_reset_at,
                blocker_reason, evidence_summary, pre_snapshot_json, post_snapshot_json,
                stop_confirmed, complexity_level, target_model, target_effort,
                routing_rationale, assembly_mode, dispatched_prompt,
                candidate_fingerprint_json, step_objective, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20, ?21, ?22, ?23, ?24, ?25, ?26, ?27, ?28)
             ON CONFLICT(operation_id) DO UPDATE SET
                assignment_id = excluded.assignment_id,
                slot_id = excluded.slot_id,
                role = excluded.role,
                state = excluded.state,
                waiting_reason = excluded.waiting_reason,
                transport_retries_used = excluded.transport_retries_used,
                quota_reset_at = excluded.quota_reset_at,
                blocker_reason = excluded.blocker_reason,
                evidence_summary = excluded.evidence_summary,
                pre_snapshot_json = excluded.pre_snapshot_json,
                post_snapshot_json = excluded.post_snapshot_json,
                stop_confirmed = excluded.stop_confirmed,
                complexity_level = excluded.complexity_level,
                target_model = excluded.target_model,
                target_effort = excluded.target_effort,
                routing_rationale = excluded.routing_rationale,
                assembly_mode = excluded.assembly_mode,
                dispatched_prompt = excluded.dispatched_prompt,
                candidate_fingerprint_json = excluded.candidate_fingerprint_json,
                step_objective = excluded.step_objective,
                updated_at = excluded.updated_at",
            params![
                op.operation_id,
                op.task_id,
                op.assignment_id,
                op.kind.as_str(),
                op.slot_id.id_str(),
                op.role.as_str(),
                op.state.as_str(),
                op.waiting_reason.map(|w| w.as_str()).unwrap_or(""),
                deps_json,
                op.sequence_order,
                op.transport_retries_used,
                op.transport_retry_limit,
                op.quota_reset_at,
                op.blocker_reason,
                op.evidence_summary,
                op.pre_snapshot_json,
                op.post_snapshot_json,
                if op.stop_confirmed { 1 } else { 0 },
                op.complexity_level,
                op.target_model,
                op.target_effort,
                op.routing_rationale,
                op.assembly_mode,
                op.dispatched_prompt,
                op.candidate_fingerprint_json,
                op.step_objective,
                op.created_at,
                op.updated_at,
            ],
        )
        .map_err(|e| format!("Failed saving operation '{}': {}", op.operation_id, e))?;
        Ok(())
    }

    fn exec_upsert_assignment_on_tx(
        tx: &rusqlite::Transaction<'_>,
        rec: &TaskAssignment,
    ) -> Result<(), String> {
        let scope_json =
            serde_json::to_string(&rec.scope_paths).unwrap_or_else(|_| "[]".to_string());
        tx.execute(
            "INSERT INTO orchestration_assignments (
                assignment_id, task_id, role, slot_id, native_session_id,
                session_generation, scope_paths_json, authority_tier, active,
                created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(assignment_id) DO UPDATE SET
                active = excluded.active,
                native_session_id = excluded.native_session_id,
                session_generation = excluded.session_generation,
                updated_at = excluded.updated_at",
            params![
                rec.assignment_id,
                rec.task_id,
                rec.role.as_str(),
                rec.slot_id.id_str(),
                rec.native_session_id,
                rec.session_generation,
                scope_json,
                rec.authority_tier.as_str(),
                if rec.active { 1 } else { 0 },
                rec.created_at,
                rec.updated_at,
            ],
        )
        .map_err(|e| format!("Failed saving assignment '{}': {}", rec.assignment_id, e))?;
        Ok(())
    }

    fn exec_upsert_attempt_on_tx(
        tx: &rusqlite::Transaction<'_>,
        att: &ExecutionAttempt,
    ) -> Result<(), String> {
        tx.execute(
            "INSERT INTO orchestration_attempts (
                attempt_id, operation_id, attempt_index, slot_id, native_session_id,
                session_generation, native_turn_id, state, prompt_digest, outcome_summary,
                error_detail, stop_confirmed, started_at, ended_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)
             ON CONFLICT(attempt_id) DO UPDATE SET
                native_turn_id = excluded.native_turn_id,
                state = excluded.state,
                outcome_summary = excluded.outcome_summary,
                error_detail = excluded.error_detail,
                stop_confirmed = excluded.stop_confirmed,
                ended_at = excluded.ended_at",
            params![
                att.attempt_id,
                att.operation_id,
                att.attempt_index,
                att.slot_id.id_str(),
                att.native_session_id,
                att.session_generation,
                att.native_turn_id,
                att.state.as_str(),
                att.prompt_digest,
                att.outcome_summary,
                att.error_detail,
                if att.stop_confirmed { 1 } else { 0 },
                att.started_at,
                att.ended_at,
            ],
        )
        .map_err(|e| format!("Failed saving attempt '{}': {}", att.attempt_id, e))?;
        Ok(())
    }

    fn exec_upsert_budget_res_on_tx(
        tx: &rusqlite::Transaction<'_>,
        res: &BudgetReservation,
    ) -> Result<(), String> {
        tx.execute(
            "INSERT INTO orchestration_budget_reservations (
                reservation_id, budget_key, operation_id, attempt_id, state,
                created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(reservation_id) DO UPDATE SET
                state = excluded.state,
                updated_at = excluded.updated_at",
            params![
                res.reservation_id,
                res.budget_key,
                res.operation_id,
                res.attempt_id,
                res.state.as_str(),
                res.created_at,
                res.updated_at,
            ],
        )
        .map_err(|e| format!("Failed saving budget reservation '{}': {}", res.reservation_id, e))?;
        Ok(())
    }

    fn exec_upsert_ownership_on_tx(
        tx: &rusqlite::Transaction<'_>,
        rec: &WorkspaceOwnershipRecord,
    ) -> Result<(), String> {
        let paths_json =
            serde_json::to_string(&rec.path_scope).unwrap_or_else(|_| "[]".to_string());
        tx.execute(
            "INSERT INTO governance_ownership (
                ownership_id, workspace_path, path_scope_json, holder_slot, holder_role,
                session_generation, task_id, mode, state, acquired_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
             ON CONFLICT(ownership_id) DO UPDATE SET
                path_scope_json = excluded.path_scope_json,
                state = excluded.state,
                updated_at = excluded.updated_at",
            params![
                rec.ownership_id,
                rec.workspace_path,
                paths_json,
                rec.holder_slot,
                rec.holder_role,
                rec.session_generation,
                rec.task_id,
                rec.mode.as_str(),
                rec.state.as_str(),
                rec.acquired_at,
                rec.updated_at,
            ],
        )
        .map_err(|e| {
            format!(
                "Failed saving governance ownership '{}': {}",
                rec.ownership_id, e
            )
        })?;
        Ok(())
    }

    fn exec_upsert_artifact_on_tx(
        tx: &rusqlite::Transaction<'_>,
        rec: &ArtifactRegistryRecord,
    ) -> Result<(), String> {
        tx.execute(
            "INSERT INTO artifacts_registry (
                artifact_id, project_id, workspace_path, task_id, operation_id,
                category, artifact_type, title, producer_slot, validity_status,
                location_ref, content_hash, summary_md, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
             ON CONFLICT(artifact_id) DO UPDATE SET
                project_id = excluded.project_id,
                workspace_path = excluded.workspace_path,
                task_id = excluded.task_id,
                operation_id = excluded.operation_id,
                category = excluded.category,
                artifact_type = excluded.artifact_type,
                title = excluded.title,
                producer_slot = excluded.producer_slot,
                validity_status = excluded.validity_status,
                location_ref = excluded.location_ref,
                content_hash = excluded.content_hash,
                summary_md = excluded.summary_md,
                updated_at = excluded.updated_at",
            params![
                rec.artifact_id,
                rec.project_id,
                rec.workspace_path,
                rec.task_id,
                rec.operation_id,
                rec.category,
                rec.artifact_type,
                rec.title,
                rec.producer_slot,
                rec.validity_status,
                rec.location_ref,
                rec.content_hash,
                rec.summary_md,
                rec.created_at,
                rec.updated_at,
            ],
        )
        .map_err(|e| format!("Failed saving artifact_registry '{}': {}", rec.artifact_id, e))?;
        Ok(())
    }

    fn exec_append_gov_decision_on_tx(
        tx: &rusqlite::Transaction<'_>,
        rec: &GovernanceDecisionRecord,
    ) -> Result<(), String> {
        let refs_json = serde_json::to_string(&rec.rule_refs).unwrap_or_else(|_| "[]".to_string());
        let outcome_s = serde_json::to_string(&rec.outcome)
            .unwrap_or_else(|_| format!("\"{}\"", rec.outcome.as_str()));
        let auth_s = serde_json::to_string(&rec.required_authority)
            .unwrap_or_else(|_| format!("\"{}\"", rec.required_authority.as_str()));
        let auto_s = serde_json::to_string(&rec.autonomy_class)
            .unwrap_or_else(|_| format!("\"{}\"", rec.autonomy_class.as_str()));
        let bound_s = serde_json::to_string(&rec.enforcement_boundary)
            .unwrap_or_else(|_| format!("\"{}\"", rec.enforcement_boundary.as_str()));
        let created = if rec.created_at.is_empty() {
            Utc::now().to_rfc3339()
        } else {
            rec.created_at.clone()
        };
        tx.execute(
            "INSERT INTO governance_decisions (
                slot_id, role, action_kind, workspace_path, outcome,
                required_authority, autonomy_class, enforcement_boundary,
                rule_refs_json, approval_id, explanation, created_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            params![
                rec.slot_id,
                rec.role,
                rec.action_kind,
                rec.workspace_path,
                outcome_s,
                auth_s,
                auto_s,
                bound_s,
                refs_json,
                rec.approval_id,
                rec.explanation,
                created,
            ],
        )
        .map_err(|e| format!("Failed appending governance decision: {}", e))?;
        let id = tx.last_insert_rowid();
        if id > 300 {
            let _ = tx.execute(
                "DELETE FROM governance_decisions WHERE id <= ?1",
                params![id.saturating_sub(300)],
            );
        }
        Ok(())
    }

    /// Atomic single-transaction persistence for `reassess_orchestrated_task` (`Stage 4B AUD-22`).
    pub fn persist_reassessment_atomic(
        &self,
        task: &OrchestratedTask,
        bres: &BudgetReservation,
        budget: &PersistedBudgetRecord,
    ) -> Result<(), String> {
        let mut conn = self.connect()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting reassessment tx: {}", e))?;
        Self::exec_upsert_task_on_tx(&tx, task)?;
        Self::exec_upsert_budget_res_on_tx(&tx, bres)?;
        tx.execute(
            "UPDATE shared_budgets SET used = ?1 WHERE budget_key = ?2",
            params![budget.used, budget.key],
        )
        .map_err(|e| format!("Failed updating budget '{}' on reassessment: {}", budget.key, e))?;
        tx.commit()
            .map_err(|e| format!("Failed committing reassessment tx: {}", e))
    }

    /// Atomic single-transaction persistence for `requeue_interrupted_operation` / `retry_recoverable_operation` (`Stage 4B AUD-22`).
    pub fn persist_requeue_or_retry_atomic(
        &self,
        op: &RuntimeOperation,
        task: &OrchestratedTask,
        control: &OrchestrationControlRecord,
        journal_entry: Option<(&str, &str, &str)>,
    ) -> Result<(), String> {
        let mut conn = self.connect()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting requeue/retry tx: {}", e))?;
        let now = Utc::now().to_rfc3339();
        Self::exec_upsert_operation_on_tx(&tx, op)?;
        Self::exec_upsert_task_on_tx(&tx, task)?;
        Self::exec_save_control_on_tx(&tx, control, &now)?;
        if let Some((slot_id, code, detail)) = journal_entry {
            tx.execute(
                "INSERT INTO slot_journal (slot_id, event_code, detail, created_at) VALUES (?1, ?2, ?3, ?4)",
                params![slot_id, code, detail, now],
            )
            .map_err(|e| format!("Failed journaling retry/requeue: {}", e))?;
        }
        tx.commit()
            .map_err(|e| format!("Failed committing requeue/retry tx: {}", e))
    }

    /// Atomic single-transaction persistence for `resume_orchestration` (`Stage 4B AUD-22`).
    pub fn persist_resume_atomic(
        &self,
        resumed_ops: &[RuntimeOperation],
        resumed_tasks: &[OrchestratedTask],
        control: &OrchestrationControlRecord,
    ) -> Result<(), String> {
        let mut conn = self.connect()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting resume tx: {}", e))?;
        let now = Utc::now().to_rfc3339();
        for op in resumed_ops {
            Self::exec_upsert_operation_on_tx(&tx, op)?;
        }
        for t in resumed_tasks {
            Self::exec_upsert_task_on_tx(&tx, t)?;
        }
        Self::exec_save_control_on_tx(&tx, control, &now)?;
        tx.commit()
            .map_err(|e| format!("Failed committing resume tx: {}", e))
    }

    /// Atomic single-transaction persistence for `finalize_orchestrated_operation` (`Stage 4B AUD-22`).
    #[allow(clippy::too_many_arguments)]
    pub fn persist_finalized_operation_atomic(
        &self,
        control: &OrchestrationControlRecord,
        task: Option<&OrchestratedTask>,
        op: &RuntimeOperation,
        revision_cycle_ops: &[RuntimeOperation],
        superseded_task_id: Option<&str>,
        artifact: Option<&ArtifactRegistryRecord>,
        attempt: Option<&ExecutionAttempt>,
        assignment: Option<&TaskAssignment>,
        ownerships: &[WorkspaceOwnershipRecord],
        budget_res: Option<&BudgetReservation>,
        budget: Option<&PersistedBudgetRecord>,
        slot_record: &PersistedSlotRecord,
    ) -> Result<(), String> {
        let mut conn = self.connect()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting finalize operation tx: {}", e))?;
        let now = Utc::now().to_rfc3339();
        Self::exec_save_control_on_tx(&tx, control, &now)?;
        if let Some(t) = task {
            Self::exec_upsert_task_on_tx(&tx, t)?;
        }
        Self::exec_upsert_operation_on_tx(&tx, op)?;
        for rev_op in revision_cycle_ops {
            Self::exec_upsert_operation_on_tx(&tx, rev_op)?;
        }
        if let Some(sup_tid) = superseded_task_id {
            if !sup_tid.trim().is_empty() {
                tx.execute(
                    "UPDATE artifacts_registry
                     SET validity_status = 'Superseded', updated_at = ?1
                     WHERE task_id = ?2
                       AND artifact_type IN ('implementation', 'verification', 'review')
                       AND validity_status != 'Superseded'",
                    params![now, sup_tid],
                )
                .map_err(|e| format!("Failed marking superseded candidate artifacts: {}", e))?;
            }
        }
        if let Some(art) = artifact {
            Self::exec_upsert_artifact_on_tx(&tx, art)?;
        }
        if let Some(att) = attempt {
            Self::exec_upsert_attempt_on_tx(&tx, att)?;
        }
        if let Some(asg) = assignment {
            Self::exec_upsert_assignment_on_tx(&tx, asg)?;
        }
        for own in ownerships {
            Self::exec_upsert_ownership_on_tx(&tx, own)?;
        }
        if let Some(bres) = budget_res {
            Self::exec_upsert_budget_res_on_tx(&tx, bres)?;
        }
        if let Some(b) = budget {
            tx.execute(
                "UPDATE shared_budgets SET used = ?1 WHERE budget_key = ?2",
                params![b.used, b.key],
            )
            .map_err(|e| format!("Failed updating budget '{}': {}", b.key, e))?;
        }
        tx.execute(
            "INSERT INTO agent_slots (
                slot_id, provider, selected_session_id, selected_session_title,
                requested_model, requested_effort, observed_model, observed_effort,
                workspace_path, session_generation, current_assignment, assigned_role,
                operation_state, last_operation_id, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)
             ON CONFLICT(slot_id) DO UPDATE SET
                provider = excluded.provider,
                selected_session_id = excluded.selected_session_id,
                selected_session_title = excluded.selected_session_title,
                requested_model = excluded.requested_model,
                requested_effort = excluded.requested_effort,
                observed_model = excluded.observed_model,
                observed_effort = excluded.observed_effort,
                workspace_path = excluded.workspace_path,
                session_generation = excluded.session_generation,
                current_assignment = excluded.current_assignment,
                assigned_role = excluded.assigned_role,
                operation_state = excluded.operation_state,
                last_operation_id = excluded.last_operation_id,
                updated_at = excluded.updated_at",
            params![
                slot_record.slot_id,
                slot_record.provider,
                slot_record.selected_session_id,
                slot_record.selected_session_title,
                slot_record.requested_model,
                slot_record.requested_effort,
                slot_record.observed_model,
                slot_record.observed_effort,
                slot_record.workspace_path,
                slot_record.session_generation,
                slot_record.current_assignment,
                slot_record.assigned_role,
                slot_record.operation_state,
                slot_record.last_operation_id,
                now,
            ],
        )
        .map_err(|e| format!("Failed saving slot '{}' on finalize: {}", slot_record.slot_id, e))?;
        tx.commit()
            .map_err(|e| format!("Failed committing finalize operation tx: {}", e))
    }

    /// Atomic single-transaction persistence for `accept_verified_work_and_skip_queued_revision` (`Stage 4B AUD-22`).
    pub fn persist_fast_accept_atomic(
        &self,
        retired_ops: &[RuntimeOperation],
        deactivated_assigns: &[TaskAssignment],
        released_bres: &[BudgetReservation],
        decision: &GovernanceDecisionRecord,
        task: &OrchestratedTask,
        control: &OrchestrationControlRecord,
    ) -> Result<(), String> {
        let mut conn = self.connect()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting fast-accept tx: {}", e))?;
        let now = Utc::now().to_rfc3339();
        for op in retired_ops {
            Self::exec_upsert_operation_on_tx(&tx, op)?;
        }
        for asg in deactivated_assigns {
            Self::exec_upsert_assignment_on_tx(&tx, asg)?;
        }
        for r in released_bres {
            Self::exec_upsert_budget_res_on_tx(&tx, r)?;
        }
        Self::exec_append_gov_decision_on_tx(&tx, decision)?;
        Self::exec_upsert_task_on_tx(&tx, task)?;
        Self::exec_save_control_on_tx(&tx, control, &now)?;
        tx.commit()
            .map_err(|e| format!("Failed committing fast-accept tx: {}", e))
    }

    /// Atomic single-transaction persistence for `complete_halted_implement_step_as_no_change` (`Stage 4B AUD-22`).
    pub fn persist_no_change_step_completion_atomic(
        &self,
        op: &RuntimeOperation,
        task: &OrchestratedTask,
        control: &OrchestrationControlRecord,
        decision: &GovernanceDecisionRecord,
        artifact: &ArtifactRegistryRecord,
    ) -> Result<(), String> {
        let mut conn = self.connect()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting SDO17 no-change completion tx: {}", e))?;
        let now = Utc::now().to_rfc3339();
        Self::exec_upsert_operation_on_tx(&tx, op)?;
        Self::exec_upsert_task_on_tx(&tx, task)?;
        Self::exec_save_control_on_tx(&tx, control, &now)?;
        Self::exec_append_gov_decision_on_tx(&tx, decision)?;
        Self::exec_upsert_artifact_on_tx(&tx, artifact)?;
        tx.commit()
            .map_err(|e| format!("Failed committing SDO17 no-change completion tx: {}", e))
    }

    /// Atomically removes cleaned finished/cancelled/draft tasks and their closed operations,
    /// attempts, assignments, released budget reservations, and task-scoped approvals (`Stage 3 Deliverable 3`).
    /// Strictly preserves `agent_slots`, `conversation_messages`, `favorite_sessions`,
    /// `registered_projects`, `app_settings`, `message_translations`, and `shared_budgets` (`5/5/3/3/2` never reset!).
    pub fn delete_tasks_and_closed_records_atomic(
        &self,
        task_ids: &[String],
        op_ids: &[String],
        control: &OrchestrationControlRecord,
        remaining_plan_links: &HashMap<String, String>,
    ) -> Result<(), String> {
        if task_ids.is_empty() {
            return Ok(());
        }
        let mut conn = self.connect()?;
        let tx = conn
            .transaction()
            .map_err(|e| format!("Failed starting task cleanup tx: {}", e))?;

        for oid in op_ids {
            tx.execute(
                "DELETE FROM orchestration_attempts WHERE operation_id = ?1",
                params![oid],
            )
            .map_err(|e| format!("Failed deleting attempts for '{}': {}", oid, e))?;
            tx.execute(
                "DELETE FROM orchestration_budget_reservations WHERE operation_id = ?1",
                params![oid],
            )
            .map_err(|e| format!("Failed deleting budget reservations for '{}': {}", oid, e))?;
            tx.execute(
                "DELETE FROM orchestration_operations WHERE operation_id = ?1",
                params![oid],
            )
            .map_err(|e| format!("Failed deleting operation '{}': {}", oid, e))?;
        }

        for tid in task_ids {
            tx.execute(
                "DELETE FROM orchestration_operations WHERE task_id = ?1",
                params![tid],
            )
            .map_err(|e| format!("Failed deleting operations for task '{}': {}", tid, e))?;
            tx.execute(
                "DELETE FROM orchestration_assignments WHERE task_id = ?1",
                params![tid],
            )
            .map_err(|e| format!("Failed deleting assignments for task '{}': {}", tid, e))?;
            tx.execute(
                "DELETE FROM orchestration_participation WHERE task_id = ?1",
                params![tid],
            )
            .map_err(|e| format!("Failed deleting participation for task '{}': {}", tid, e))?;
            tx.execute(
                "DELETE FROM governance_approvals WHERE task_id = ?1",
                params![tid],
            )
            .map_err(|e| format!("Failed deleting task-scoped approvals for '{}': {}", tid, e))?;
            tx.execute(
                "DELETE FROM governance_ownership WHERE task_id = ?1 AND state = 'released'",
                params![tid],
            )
            .map_err(|e| format!("Failed deleting released ownerships for '{}': {}", tid, e))?;
            tx.execute(
                "DELETE FROM artifacts_registry WHERE task_id = ?1 AND artifact_type != 'vcp_commit'",
                params![tid],
            )
            .map_err(|e| format!("Failed deleting closed artifacts for '{}': {}", tid, e))?;
            tx.execute(
                "DELETE FROM orchestrated_tasks WHERE task_id = ?1",
                params![tid],
            )
            .map_err(|e| format!("Failed deleting task '{}': {}", tid, e))?;
        }

        let now = Utc::now().to_rfc3339();
        tx.execute(
            "INSERT INTO orchestration_control (
                id, control_state, manual_pause_active, execution_mode, active_task_id,
                active_execution_owner_slot, active_execution_op_id, flexible_context_state,
                flexible_last_task_id, last_feedback, updated_at
             ) VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
                control_state = excluded.control_state,
                manual_pause_active = excluded.manual_pause_active,
                execution_mode = excluded.execution_mode,
                active_task_id = excluded.active_task_id,
                active_execution_owner_slot = excluded.active_execution_owner_slot,
                active_execution_op_id = excluded.active_execution_op_id,
                flexible_context_state = excluded.flexible_context_state,
                flexible_last_task_id = excluded.flexible_last_task_id,
                last_feedback = excluded.last_feedback,
                updated_at = excluded.updated_at",
            params![
                control.control_state.as_str(),
                if control.manual_pause_active { 1 } else { 0 },
                control.execution_mode.as_str(),
                control.active_task_id,
                control
                    .active_execution_owner_slot
                    .map(|s| s.id_str())
                    .unwrap_or(""),
                control.active_execution_op_id.as_deref().unwrap_or(""),
                control.flexible_context_state.as_str(),
                control.flexible_last_task_id,
                control.last_feedback,
                now,
            ],
        )
        .map_err(|e| format!("Failed updating orchestration_control on cleanup: {}", e))?;

        let links_json =
            serde_json::to_string(remaining_plan_links).unwrap_or_else(|_| "{}".to_string());
        tx.execute(
            "INSERT INTO app_settings (key, value, updated_at)
             VALUES ('approved_plan_links_json', ?1, ?2)
             ON CONFLICT(key) DO UPDATE SET
                value = excluded.value,
                updated_at = excluded.updated_at",
            params![links_json, now],
        )
        .map_err(|e| format!("Failed updating plan_task_links on cleanup: {}", e))?;

        let retained_journal_rows: usize = tx
            .query_row(
                "SELECT value FROM app_settings WHERE key = 'max_retained_journal_rows'",
                [],
                |row| row.get::<_, String>(0),
            )
            .ok()
            .and_then(|s| s.trim().parse::<usize>().ok())
            .map(clamp_max_journal_rows)
            .unwrap_or(DEFAULT_MAX_RETAINED_JOURNAL_ROWS);
        let max_journal_id: Option<i64> = tx
            .query_row("SELECT MAX(id) FROM slot_journal", [], |row| row.get(0))
            .ok()
            .flatten();
        if let Some(last_id) = max_journal_id {
            if last_id > retained_journal_rows as i64 {
                let cutoff = last_id.saturating_sub(retained_journal_rows as i64);
                let _ = tx.execute("DELETE FROM slot_journal WHERE id <= ?1", params![cutoff]);
            }
        }

        tx.commit()
            .map_err(|e| format!("Failed committing task cleanup tx: {}", e))
    }

    pub fn upsert_notification(&self, rec: &NotificationRecord) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO notifications (
                id, level, category, title, body, detail_md, project_id, task_id,
                step_number, operation_id, channel, plan_uid, cta_kind, cta_label,
                is_read, resolution_state, unavailable_reason, dedupe_key, created_at, updated_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19, ?20)
             ON CONFLICT(id) DO UPDATE SET
                level = excluded.level,
                category = excluded.category,
                title = excluded.title,
                body = excluded.body,
                detail_md = excluded.detail_md,
                project_id = excluded.project_id,
                task_id = excluded.task_id,
                step_number = excluded.step_number,
                operation_id = excluded.operation_id,
                channel = excluded.channel,
                plan_uid = excluded.plan_uid,
                cta_kind = excluded.cta_kind,
                cta_label = excluded.cta_label,
                is_read = excluded.is_read,
                resolution_state = excluded.resolution_state,
                unavailable_reason = excluded.unavailable_reason,
                dedupe_key = excluded.dedupe_key,
                updated_at = excluded.updated_at",
            params![
                rec.id,
                rec.level,
                rec.category,
                rec.title,
                rec.body,
                rec.detail_md,
                rec.project_id,
                rec.task_id,
                rec.step_number,
                rec.operation_id,
                rec.channel,
                rec.plan_uid,
                rec.cta_kind,
                rec.cta_label,
                if rec.is_read { 1 } else { 0 },
                rec.resolution_state,
                rec.unavailable_reason,
                rec.dedupe_key,
                rec.created_at,
                rec.updated_at,
            ],
        )
        .map_err(|e| format!("Failed upserting notification '{}': {}", rec.id, e))?;
        Ok(())
    }

    pub fn load_notifications(&self, limit: usize) -> Result<Vec<NotificationRecord>, String> {
        let conn = self.connect()?;
        let capped = limit.clamp(1, 500) as i64;
        let mut stmt = conn
            .prepare(
                "SELECT id, level, category, title, body, detail_md, project_id, task_id,
                        step_number, operation_id, channel, plan_uid, cta_kind, cta_label,
                        is_read, resolution_state, unavailable_reason, dedupe_key, created_at, updated_at
                 FROM notifications
                 ORDER BY created_at DESC, id DESC
                 LIMIT ?1",
            )
            .map_err(|e| format!("Failed preparing notifications query: {}", e))?;
        let rows = stmt
            .query_map(params![capped], |row| {
                Ok(NotificationRecord {
                    id: row.get(0)?,
                    level: row.get(1)?,
                    category: row.get(2)?,
                    title: row.get(3)?,
                    body: row.get(4)?,
                    detail_md: row.get(5)?,
                    project_id: row.get(6)?,
                    task_id: row.get(7)?,
                    step_number: row.get(8)?,
                    operation_id: row.get(9)?,
                    channel: row.get(10)?,
                    plan_uid: row.get(11)?,
                    cta_kind: row.get(12)?,
                    cta_label: row.get(13)?,
                    is_read: row.get::<_, i64>(14)? != 0,
                    resolution_state: row.get(15)?,
                    unavailable_reason: row.get(16)?,
                    dedupe_key: row.get(17)?,
                    created_at: row.get(18)?,
                    updated_at: row.get(19)?,
                })
            })
            .map_err(|e| format!("Failed querying notifications: {}", e))?;
        let mut out = Vec::new();
        for r in rows {
            out.push(r.map_err(|e| format!("Failed reading notification row: {}", e))?);
        }
        Ok(out)
    }

    pub fn mark_notification_read(&self, id: &str) -> Result<bool, String> {
        let conn = self.connect()?;
        let affected = conn
            .execute(
                "UPDATE notifications SET is_read = 1, updated_at = ?2 WHERE id = ?1 AND is_read = 0",
                params![id, Utc::now().to_rfc3339()],
            )
            .map_err(|e| format!("Failed marking notification '{}' read: {}", id, e))?;
        Ok(affected > 0)
    }

    pub fn mark_all_notifications_read(&self) -> Result<usize, String> {
        let conn = self.connect()?;
        let affected = conn
            .execute(
                "UPDATE notifications SET is_read = 1, updated_at = ?1 WHERE is_read = 0",
                params![Utc::now().to_rfc3339()],
            )
            .map_err(|e| format!("Failed marking all notifications read: {}", e))?;
        Ok(affected)
    }

    pub fn resolve_notification(&self, id: &str, resolution_state: &str) -> Result<bool, String> {
        let conn = self.connect()?;
        let affected = conn
            .execute(
                "UPDATE notifications
                 SET resolution_state = ?2, is_read = 1, updated_at = ?3
                 WHERE id = ?1",
                params![id, resolution_state, Utc::now().to_rfc3339()],
            )
            .map_err(|e| format!("Failed resolving notification '{}': {}", id, e))?;
        Ok(affected > 0)
    }

    pub fn resolve_notifications_by_target(
        &self,
        cta_kind: &str,
        task_id: &str,
        plan_uid: &str,
        resolution_state: &str,
    ) -> Result<usize, String> {
        let conn = self.connect()?;
        let affected = conn
            .execute(
                "UPDATE notifications
                 SET resolution_state = ?4, is_read = 1, updated_at = ?5
                 WHERE resolution_state = 'pending'
                   AND cta_kind = ?1
                   AND (?2 = '' OR task_id = ?2)
                   AND (?3 = '' OR plan_uid = ?3)",
                params![
                    cta_kind,
                    task_id,
                    plan_uid,
                    resolution_state,
                    Utc::now().to_rfc3339()
                ],
            )
            .map_err(|e| format!("Failed resolving notifications by target: {}", e))?;
        Ok(affected)
    }

    pub fn count_unread_and_action_notifications(&self) -> Result<(usize, usize), String> {
        let conn = self.connect()?;
        let unread: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM notifications WHERE is_read = 0",
                [],
                |row| row.get(0),
            )
            .map_err(|e| format!("Failed counting unread notifications: {}", e))?;
        let action_pending: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM notifications WHERE resolution_state = 'pending' AND level IN ('N3', 'N4')",
                [],
                |row| row.get(0),
            )
            .map_err(|e| format!("Failed counting action notifications: {}", e))?;
        Ok((unread.max(0) as usize, action_pending.max(0) as usize))
    }

    // -----------------------------------------------------------------------
    // V3.1 Hardening Persistence Helpers (schema v10)
    // -----------------------------------------------------------------------

    pub fn v31_get_domain_revision(&self, domain: &str) -> Result<u64, String> {
        let conn = self.connect()?;
        let val: Option<i64> = conn
            .query_row(
                "SELECT revision FROM v31_domain_revisions WHERE domain = ?1",
                params![domain],
                |row| row.get(0),
            )
            .ok();
        Ok(val.unwrap_or(1).max(1) as u64)
    }

    pub fn v31_bump_domain_revision(&self, domain: &str) -> Result<(u64, u64), String> {
        let conn = self.connect()?;
        let max_seq: i64 = conn
            .query_row(
                "SELECT COALESCE(MAX(server_seq), 1) FROM v31_domain_revisions",
                [],
                |row| row.get(0),
            )
            .unwrap_or(1);
        let cur_rev: i64 = conn
            .query_row(
                "SELECT revision FROM v31_domain_revisions WHERE domain = ?1",
                params![domain],
                |row| row.get(0),
            )
            .unwrap_or(1);
        let next_seq = max_seq + 1;
        let next_rev = cur_rev + 1;
        conn.execute(
            "INSERT OR REPLACE INTO v31_domain_revisions (domain, revision, server_seq) VALUES (?1, ?2, ?3)",
            params![domain, next_rev, next_seq],
        )
        .map_err(|e| format!("Failed bumping v31_domain_revisions: {}", e))?;
        Ok((next_seq as u64, next_rev as u64))
    }

    pub fn v31_record_sync_command(
        &self,
        command_id: &str,
        device_id: &str,
        domain: &str,
        status: &str,
        response_json: &str,
        server_seq: u64,
        domain_revision: u64,
        created_at_ms: i64,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT OR IGNORE INTO v31_sync_commands (command_id, device_id, domain, status, response_json, server_seq, domain_revision, created_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                command_id,
                device_id,
                domain,
                status,
                response_json,
                server_seq as i64,
                domain_revision as i64,
                created_at_ms
            ],
        )
        .map_err(|e| format!("Failed persisting v31_sync_commands: {}", e))?;
        Ok(())
    }

    pub fn v31_lookup_sync_command(&self, command_id: &str) -> Result<Option<String>, String> {
        let conn = self.connect()?;
        Ok(conn
            .query_row(
                "SELECT response_json FROM v31_sync_commands WHERE command_id = ?1",
                params![command_id],
                |row| row.get(0),
            )
            .ok())
    }

    pub fn v31_upsert_grant(
        &self,
        grant: &crate::orchestration::v31_hardening::GrantRecord,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        let scope_json = serde_json::to_string(&grant.file_scope).unwrap_or_else(|_| "[]".into());
        let ops_json =
            serde_json::to_string(&grant.allowed_operations).unwrap_or_else(|_| "[]".into());
        let hist_json =
            serde_json::to_string(&grant.audit_history).unwrap_or_else(|_| "[]".into());
        let kind_str = match grant.grant_kind {
            crate::orchestration::v31_hardening::GrantKind::OrchestratorTempRescue => {
                "orchestrator_temp_rescue"
            }
            crate::orchestration::v31_hardening::GrantKind::StepNormalScope => "step_normal_scope",
        };
        let status_str = match grant.status {
            crate::orchestration::v31_hardening::GrantStatus::Active => "active",
            crate::orchestration::v31_hardening::GrantStatus::Expired => "expired",
            crate::orchestration::v31_hardening::GrantStatus::Revoked => "revoked",
        };
        conn.execute(
            "INSERT INTO v31_grants
             (grant_id, host_id, workspace_root, workflow_id, stage_id, step_id, recovery_session_id, grantee_agent, grant_kind, file_scope_json, allowed_operations_json, command_spec, expires_at_ms, status, audit_history_json)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)
             ON CONFLICT(grant_id) DO UPDATE SET
               status = CASE WHEN v31_grants.status IN ('revoked','expired') THEN v31_grants.status ELSE excluded.status END,
               audit_history_json = excluded.audit_history_json,
               expires_at_ms = CASE WHEN v31_grants.status IN ('revoked','expired') THEN v31_grants.expires_at_ms ELSE excluded.expires_at_ms END",
            params![
                grant.grant_id,
                grant.host_id,
                grant.workspace_root,
                grant.workflow_id,
                grant.stage_id,
                grant.step_id,
                grant.recovery_session_id,
                grant.grantee_agent,
                kind_str,
                scope_json,
                ops_json,
                grant.command_spec,
                grant.expires_at_ms,
                status_str,
                hist_json
            ],
        )
        .map_err(|e| format!("Failed saving v31_grants: {}", e))?;
        Ok(())
    }

    pub fn v31_append_evidence(
        &self,
        ev: &crate::orchestration::v31_hardening::EvidenceLedgerRecord,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        let digests_json =
            serde_json::to_string(&ev.source_digests).unwrap_or_else(|_| "{}".into());
        // Strict append-only: INSERT (never overwrite existing evidence row!)
        conn.execute(
            "INSERT INTO v31_evidence_ledger
             (evidence_id, workflow_id, stage_id, step_id, attempt_no, operation_id, agent, plan_version, kind, title, source_digests_json, content_ref, created_at_ms)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13)",
            params![
                ev.evidence_id,
                ev.workflow_id,
                ev.stage_id,
                ev.step_id,
                ev.attempt_no as i64,
                ev.operation_id,
                ev.agent,
                ev.plan_version as i64,
                ev.kind,
                ev.title,
                digests_json,
                ev.content_ref,
                ev.created_at_ms
            ],
        )
        .map_err(|e| format!("Failed appending immutable v31_evidence_ledger: {}", e))?;
        Ok(())
    }

    pub fn v31_insert_acceptance_history(
        &self,
        rec: &crate::orchestration::v31_hardening::AcceptanceHistoryRecord,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO v31_acceptance_history (acceptance_id, workflow_id, plan_version, accepted_at_ms, accepted_by, note)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                rec.acceptance_id,
                rec.workflow_id,
                rec.plan_version as i64,
                rec.accepted_at_ms,
                rec.accepted_by,
                rec.note
            ],
        )
        .map_err(|e| format!("Failed inserting v31_acceptance_history: {}", e))?;
        Ok(())
    }

    pub fn v31_insert_commit_journal(
        &self,
        commit_hash: &str,
        workflow_id: &str,
        candidate_id: &str,
        candidate_fingerprint: &str,
        request_id: &str,
        origin: &str,
        committed_at_ms: i64,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO v31_commit_journal (commit_hash, workflow_id, candidate_id, candidate_fingerprint, request_id, origin, committed_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                commit_hash,
                workflow_id,
                candidate_id,
                candidate_fingerprint,
                request_id,
                origin,
                committed_at_ms
            ],
        )
        .map_err(|e| format!("Failed inserting v31_commit_journal: {}", e))?;
        Ok(())
    }

    pub fn v31_find_commit_journal(
        &self,
        request_id: &str,
        candidate_fingerprint: &str,
    ) -> Result<Option<String>, String> {
        if request_id.trim().is_empty() && candidate_fingerprint.trim().is_empty() {
            return Ok(None);
        }
        let conn = self.connect()?;
        Ok(conn
            .query_row(
                "SELECT commit_hash FROM v31_commit_journal
                 WHERE (?1 != '' AND request_id = ?1) OR (?2 != '' AND candidate_fingerprint = ?2)
                 LIMIT 1",
                params![request_id.trim(), candidate_fingerprint.trim()],
                |row| row.get(0),
            )
            .ok())
    }

    pub fn v31_get_grant(
        &self,
        grant_id: &str,
    ) -> Result<Option<crate::orchestration::v31_hardening::GrantRecord>, String> {
        let conn = self.connect()?;
        let row_opt = conn
            .query_row(
                "SELECT grant_id, host_id, workspace_root, workflow_id, stage_id, step_id, recovery_session_id,
                        grantee_agent, grant_kind, file_scope_json, allowed_operations_json, command_spec,
                        expires_at_ms, status, audit_history_json
                 FROM v31_grants WHERE grant_id = ?1",
                params![grant_id],
                |r| {
                    let kind_s: String = r.get(8)?;
                    let scope_s: String = r.get(9)?;
                    let ops_s: String = r.get(10)?;
                    let status_s: String = r.get(13)?;
                    let hist_s: String = r.get(14)?;
                    Ok(crate::orchestration::v31_hardening::GrantRecord {
                        grant_id: r.get(0)?,
                        host_id: r.get(1)?,
                        workspace_root: r.get(2)?,
                        workflow_id: r.get(3)?,
                        stage_id: r.get(4)?,
                        step_id: r.get(5)?,
                        recovery_session_id: r.get(6)?,
                        grantee_agent: r.get(7)?,
                        grant_kind: if kind_s == "orchestrator_temp_rescue" {
                            crate::orchestration::v31_hardening::GrantKind::OrchestratorTempRescue
                        } else {
                            crate::orchestration::v31_hardening::GrantKind::StepNormalScope
                        },
                        file_scope: serde_json::from_str(&scope_s).unwrap_or_default(),
                        allowed_operations: serde_json::from_str(&ops_s).unwrap_or_default(),
                        command_spec: r.get(11)?,
                        expires_at_ms: r.get(12)?,
                        status: match status_s.as_str() {
                            "expired" => crate::orchestration::v31_hardening::GrantStatus::Expired,
                            "revoked" => crate::orchestration::v31_hardening::GrantStatus::Revoked,
                            _ => crate::orchestration::v31_hardening::GrantStatus::Active,
                        },
                        audit_history: serde_json::from_str(&hist_s).unwrap_or_default(),
                    })
                },
            )
            .ok();
        Ok(row_opt)
    }

    pub fn v31_upsert_open_defect(
        &self,
        workflow_id: &str,
        step_id: &str,
        defect: &crate::orchestration::v31_hardening::OpenDefectRecord,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT OR IGNORE INTO v31_open_defects
             (defect_code, workflow_id, step_id, path, detected_at_sha, message, detected_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                defect.defect_code,
                workflow_id,
                step_id,
                defect.path,
                defect.detected_at_sha,
                defect.message,
                defect.detected_at_ms
            ],
        )
        .map_err(|e| format!("Failed inserting v31_open_defects: {}", e))?;
        Ok(())
    }

    pub fn v31_list_open_defects(
        &self,
        workflow_id: &str,
        step_id: &str,
    ) -> Result<Vec<crate::orchestration::v31_hardening::OpenDefectRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT defect_code, path, detected_at_sha, message, detected_at_ms
                 FROM v31_open_defects WHERE workflow_id = ?1 AND step_id = ?2",
            )
            .map_err(|e| format!("Failed querying v31_open_defects: {}", e))?;
        let rows = stmt
            .query_map(params![workflow_id, step_id], |r| {
                Ok(crate::orchestration::v31_hardening::OpenDefectRecord {
                    defect_code: r.get(0)?,
                    path: r.get(1)?,
                    detected_at_sha: r.get(2)?,
                    message: r.get(3)?,
                    detected_at_ms: r.get(4)?,
                })
            })
            .map_err(|e| format!("Failed mapping v31_open_defects: {}", e))?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn v31_list_evidence_for_step(
        &self,
        workflow_id: &str,
        step_id: &str,
    ) -> Result<Vec<crate::orchestration::v31_hardening::EvidenceLedgerRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT evidence_id, workflow_id, stage_id, step_id, attempt_no, operation_id,
                        agent, plan_version, kind, title, source_digests_json, content_ref, created_at_ms
                 FROM v31_evidence_ledger WHERE workflow_id = ?1 AND step_id = ?2 ORDER BY created_at_ms ASC",
            )
            .map_err(|e| format!("Failed querying v31_evidence_ledger: {}", e))?;
        let rows = stmt
            .query_map(params![workflow_id, step_id], |r| {
                let d_s: String = r.get(10)?;
                Ok(crate::orchestration::v31_hardening::EvidenceLedgerRecord {
                    evidence_id: r.get(0)?,
                    workflow_id: r.get(1)?,
                    stage_id: r.get(2)?,
                    step_id: r.get(3)?,
                    attempt_no: r.get::<_, i64>(4)? as u32,
                    operation_id: r.get(5)?,
                    agent: r.get(6)?,
                    plan_version: r.get::<_, i64>(7)? as u32,
                    kind: r.get(8)?,
                    title: r.get(9)?,
                    source_digests: serde_json::from_str(&d_s).unwrap_or_default(),
                    content_ref: r.get(11)?,
                    created_at_ms: r.get(12)?,
                })
            })
            .map_err(|e| format!("Failed mapping v31_evidence_ledger: {}", e))?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn v31_save_commit_candidate(
        &self,
        candidate_id: &str,
        workflow_id: &str,
        plan_version: u32,
        acceptance_id: &str,
        base_head_sha: &str,
        commit_message: &str,
        candidate_fingerprint: &str,
        candidate_digest: &str,
        payload_json: &str,
        status: &str,
        created_at_ms: i64,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO v31_commit_candidates
             (candidate_id, workflow_id, plan_version, acceptance_id, base_head_sha, commit_message, candidate_fingerprint, candidate_digest, payload_json, status, created_at_ms)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11)
             ON CONFLICT(candidate_id) DO UPDATE SET status = excluded.status",
            params![
                candidate_id,
                workflow_id,
                plan_version as i64,
                acceptance_id,
                base_head_sha,
                commit_message,
                candidate_fingerprint,
                candidate_digest,
                payload_json,
                status,
                created_at_ms
            ],
        )
        .map_err(|e| format!("Failed saving v31_commit_candidates: {}", e))?;
        Ok(())
    }

    pub fn v31_get_commit_candidate(
        &self,
        candidate_id: &str,
    ) -> Result<Option<(String, String, String)>, String> {
        let conn = self.connect()?;
        Ok(conn
            .query_row(
                "SELECT status, candidate_digest, payload_json FROM v31_commit_candidates WHERE candidate_id = ?1",
                params![candidate_id],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .ok())
    }

    pub fn v31_upsert_stage(
        &self,
        stage: &crate::orchestration::v31_hardening::WorkflowStageRecord,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        let steps_json = serde_json::to_string(&stage.step_ids).unwrap_or_else(|_| "[]".into());
        conn.execute(
            "INSERT OR REPLACE INTO v31_workflow_stages (stage_id, workflow_id, title, order_index, step_ids_json)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![
                stage.stage_id,
                stage.workflow_id,
                stage.title,
                stage.order_index as i64,
                steps_json
            ],
        )
        .map_err(|e| format!("Failed saving v31_workflow_stages: {}", e))?;
        Ok(())
    }

    pub fn v31_save_plan_version(
        &self,
        rec: &crate::orchestration::v31_hardening::PlanVersionRecord,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT OR REPLACE INTO v31_plan_versions (workflow_id, version, summary, created_at_ms)
             VALUES (?1, ?2, ?3, ?4)",
            params![rec.workflow_id, rec.version as i64, rec.summary, rec.created_at_ms],
        )
        .map_err(|e| format!("Failed saving v31_plan_versions: {}", e))?;
        Ok(())
    }

    pub fn v31_list_plan_versions(
        &self,
        workflow_id: &str,
    ) -> Result<Vec<crate::orchestration::v31_hardening::PlanVersionRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT workflow_id, version, summary, created_at_ms
                 FROM v31_plan_versions WHERE workflow_id = ?1 ORDER BY version ASC",
            )
            .map_err(|e| format!("Failed querying v31_plan_versions: {}", e))?;
        let rows = stmt
            .query_map(params![workflow_id], |r| {
                Ok(crate::orchestration::v31_hardening::PlanVersionRecord {
                    workflow_id: r.get(0)?,
                    version: r.get::<_, i64>(1)? as u32,
                    summary: r.get(2)?,
                    created_at_ms: r.get(3)?,
                })
            })
            .map_err(|e| format!("Failed mapping v31_plan_versions: {}", e))?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn v31_list_all_plan_versions(
        &self,
    ) -> Result<Vec<crate::orchestration::v31_hardening::PlanVersionRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT workflow_id, version, summary, created_at_ms
                 FROM v31_plan_versions ORDER BY workflow_id ASC, version ASC",
            )
            .map_err(|e| format!("Failed querying all v31_plan_versions: {}", e))?;
        let rows = stmt
            .query_map([], |r| {
                Ok(crate::orchestration::v31_hardening::PlanVersionRecord {
                    workflow_id: r.get(0)?,
                    version: r.get::<_, i64>(1)? as u32,
                    summary: r.get(2)?,
                    created_at_ms: r.get(3)?,
                })
            })
            .map_err(|e| format!("Failed mapping all v31_plan_versions: {}", e))?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn v31_list_all_acceptance_history(
        &self,
    ) -> Result<Vec<crate::orchestration::v31_hardening::AcceptanceHistoryRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT acceptance_id, workflow_id, plan_version, accepted_at_ms, accepted_by, note
                 FROM v31_acceptance_history ORDER BY accepted_at_ms ASC",
            )
            .map_err(|e| format!("Failed querying v31_acceptance_history: {}", e))?;
        let rows = stmt
            .query_map([], |r| {
                Ok(crate::orchestration::v31_hardening::AcceptanceHistoryRecord {
                    acceptance_id: r.get(0)?,
                    workflow_id: r.get(1)?,
                    plan_version: r.get::<_, i64>(2)? as u32,
                    accepted_at_ms: r.get(3)?,
                    accepted_by: r.get(4)?,
                    note: r.get(5)?,
                })
            })
            .map_err(|e| format!("Failed mapping v31_acceptance_history: {}", e))?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn v31_list_all_stages(
        &self,
    ) -> Result<Vec<crate::orchestration::v31_hardening::WorkflowStageRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT stage_id, workflow_id, title, order_index, step_ids_json
                 FROM v31_workflow_stages ORDER BY workflow_id ASC, order_index ASC",
            )
            .map_err(|e| format!("Failed querying v31_workflow_stages: {}", e))?;
        let rows = stmt
            .query_map([], |r| {
                let steps_s: String = r.get(4)?;
                Ok(crate::orchestration::v31_hardening::WorkflowStageRecord {
                    stage_id: r.get(0)?,
                    workflow_id: r.get(1)?,
                    title: r.get(2)?,
                    order_index: r.get::<_, i64>(3)? as u32,
                    step_ids: serde_json::from_str(&steps_s).unwrap_or_default(),
                })
            })
            .map_err(|e| format!("Failed mapping v31_workflow_stages: {}", e))?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn v31_list_all_grants(
        &self,
    ) -> Result<Vec<crate::orchestration::v31_hardening::GrantRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT grant_id, host_id, workspace_root, workflow_id, stage_id, step_id, recovery_session_id,
                        grantee_agent, grant_kind, file_scope_json, allowed_operations_json, command_spec,
                        expires_at_ms, status, audit_history_json
                 FROM v31_grants ORDER BY expires_at_ms DESC",
            )
            .map_err(|e| format!("Failed querying all v31_grants: {}", e))?;
        let rows = stmt
            .query_map([], |r| {
                let kind_s: String = r.get(8)?;
                let scope_s: String = r.get(9)?;
                let ops_s: String = r.get(10)?;
                let status_s: String = r.get(13)?;
                let hist_s: String = r.get(14)?;
                Ok(crate::orchestration::v31_hardening::GrantRecord {
                    grant_id: r.get(0)?,
                    host_id: r.get(1)?,
                    workspace_root: r.get(2)?,
                    workflow_id: r.get(3)?,
                    stage_id: r.get(4)?,
                    step_id: r.get(5)?,
                    recovery_session_id: r.get(6)?,
                    grantee_agent: r.get(7)?,
                    grant_kind: if kind_s == "orchestrator_temp_rescue" {
                        crate::orchestration::v31_hardening::GrantKind::OrchestratorTempRescue
                    } else {
                        crate::orchestration::v31_hardening::GrantKind::StepNormalScope
                    },
                    file_scope: serde_json::from_str(&scope_s).unwrap_or_default(),
                    allowed_operations: serde_json::from_str(&ops_s).unwrap_or_default(),
                    command_spec: r.get(11)?,
                    expires_at_ms: r.get(12)?,
                    status: match status_s.as_str() {
                        "expired" => crate::orchestration::v31_hardening::GrantStatus::Expired,
                        "revoked" => crate::orchestration::v31_hardening::GrantStatus::Revoked,
                        _ => crate::orchestration::v31_hardening::GrantStatus::Active,
                    },
                    audit_history: serde_json::from_str(&hist_s).unwrap_or_default(),
                })
            })
            .map_err(|e| format!("Failed mapping all v31_grants: {}", e))?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn v31_list_all_evidence(
        &self,
    ) -> Result<Vec<crate::orchestration::v31_hardening::EvidenceLedgerRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT evidence_id, workflow_id, stage_id, step_id, attempt_no, operation_id,
                        agent, plan_version, kind, title, source_digests_json, content_ref, created_at_ms
                 FROM v31_evidence_ledger ORDER BY created_at_ms ASC",
            )
            .map_err(|e| format!("Failed querying all v31_evidence_ledger: {}", e))?;
        let rows = stmt
            .query_map([], |r| {
                let d_s: String = r.get(10)?;
                Ok(crate::orchestration::v31_hardening::EvidenceLedgerRecord {
                    evidence_id: r.get(0)?,
                    workflow_id: r.get(1)?,
                    stage_id: r.get(2)?,
                    step_id: r.get(3)?,
                    attempt_no: r.get::<_, i64>(4)? as u32,
                    operation_id: r.get(5)?,
                    agent: r.get(6)?,
                    plan_version: r.get::<_, i64>(7)? as u32,
                    kind: r.get(8)?,
                    title: r.get(9)?,
                    source_digests: serde_json::from_str(&d_s).unwrap_or_default(),
                    content_ref: r.get(11)?,
                    created_at_ms: r.get(12)?,
                })
            })
            .map_err(|e| format!("Failed mapping all v31_evidence_ledger: {}", e))?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn v31_list_all_open_defects(
        &self,
    ) -> Result<Vec<(String, String, crate::orchestration::v31_hardening::OpenDefectRecord)>, String>
    {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT workflow_id, step_id, defect_code, path, detected_at_sha, message, detected_at_ms
                 FROM v31_open_defects ORDER BY detected_at_ms ASC",
            )
            .map_err(|e| format!("Failed querying all v31_open_defects: {}", e))?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    crate::orchestration::v31_hardening::OpenDefectRecord {
                        defect_code: r.get(2)?,
                        path: r.get(3)?,
                        detected_at_sha: r.get(4)?,
                        message: r.get(5)?,
                        detected_at_ms: r.get(6)?,
                    },
                ))
            })
            .map_err(|e| format!("Failed mapping all v31_open_defects: {}", e))?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn v31_list_all_commit_candidates(
        &self,
    ) -> Result<Vec<(String, String, String, String)>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT candidate_id, status, candidate_digest, payload_json
                 FROM v31_commit_candidates ORDER BY created_at_ms DESC",
            )
            .map_err(|e| format!("Failed querying v31_commit_candidates: {}", e))?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
            .map_err(|e| format!("Failed mapping v31_commit_candidates: {}", e))?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn v31_list_commit_hashes_for_workflow(
        &self,
        workflow_id: &str,
    ) -> Result<Vec<(String, String, i64)>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT commit_hash, candidate_id, committed_at_ms
                 FROM v31_commit_journal WHERE workflow_id = ?1 ORDER BY committed_at_ms DESC",
            )
            .map_err(|e| format!("Failed querying v31_commit_journal: {}", e))?;
        let rows = stmt
            .query_map(params![workflow_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .map_err(|e| format!("Failed mapping v31_commit_journal: {}", e))?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn v31_update_commit_candidate_status(
        &self,
        candidate_id: &str,
        status: &str,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "UPDATE v31_commit_candidates SET status = ?2 WHERE candidate_id = ?1",
            params![candidate_id, status],
        )
        .map_err(|e| format!("Failed updating v31_commit_candidates status: {}", e))?;
        Ok(())
    }

    pub fn v31_save_commit_approval(
        &self,
        candidate_id: &str,
        approval_json: &str,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "UPDATE v31_commit_candidates SET status = 'approved', approval_json = ?2 WHERE candidate_id = ?1",
            params![candidate_id, approval_json],
        )
        .map_err(|e| format!("Failed saving v31_commit_candidates approval_json: {}", e))?;
        Ok(())
    }

    pub fn v31_load_commit_approval(&self, candidate_id: &str) -> Result<Option<String>, String> {
        let conn = self.connect()?;
        let raw: Option<String> = conn
            .query_row(
                "SELECT approval_json FROM v31_commit_candidates WHERE candidate_id = ?1",
                params![candidate_id],
                |r| r.get(0),
            )
            .ok();
        Ok(raw.filter(|s| !s.trim().is_empty()))
    }

    pub fn v31_upsert_permission_request(
        &self,
        req: &crate::runtime::v31_ops::V31PermissionRequest,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        let scope_json = serde_json::to_string(&req.file_scope).unwrap_or_else(|_| "[]".into());
        let meta_json = serde_json::to_string(&req.meta_for_storage()).unwrap_or_else(|_| "{}".into());
        conn.execute(
            "INSERT INTO v31_permission_requests
             (request_id, workflow_id, stage_id, step_id, orchestrator_slot_id, orchestrator_agent,
              required_op, file_scope_json, command_spec, gui_required, ttl_minutes, reason, status,
              grant_id, created_at_ms, decided_at_ms, meta_json)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
             ON CONFLICT(request_id) DO UPDATE SET
               status = excluded.status,
               ttl_minutes = excluded.ttl_minutes,
               grant_id = excluded.grant_id,
               reason = excluded.reason,
               command_spec = excluded.command_spec,
               file_scope_json = excluded.file_scope_json,
               decided_at_ms = excluded.decided_at_ms,
               meta_json = excluded.meta_json",
            params![
                req.request_id,
                req.workflow_id,
                req.stage_id,
                req.step_id,
                req.orchestrator_slot_id,
                req.orchestrator_agent,
                req.required_op,
                scope_json,
                req.command_spec,
                if req.gui_required { 1i64 } else { 0i64 },
                req.ttl_minutes,
                req.reason,
                req.status,
                req.grant_id,
                req.created_at_ms,
                req.decided_at_ms,
                meta_json,
            ],
        )
        .map_err(|e| format!("Failed upserting v31_permission_requests: {}", e))?;
        Ok(())
    }

    pub fn v31_list_all_permission_requests(
        &self,
    ) -> Result<Vec<crate::runtime::v31_ops::V31PermissionRequest>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT request_id, workflow_id, stage_id, step_id, orchestrator_slot_id, orchestrator_agent,
                        required_op, file_scope_json, command_spec, gui_required, ttl_minutes, reason, status,
                        grant_id, created_at_ms, decided_at_ms, COALESCE(meta_json, '{}')
                 FROM v31_permission_requests ORDER BY created_at_ms DESC",
            )
            .map_err(|e| format!("Failed querying v31_permission_requests: {}", e))?;
        let rows = stmt
            .query_map([], |r| {
                let scope_s: String = r.get(7)?;
                let gui_i: i64 = r.get(9)?;
                let meta_s: String = r.get(16)?;
                let meta: crate::runtime::v31_ops::V31PermissionRequestMeta =
                    serde_json::from_str(&meta_s).unwrap_or_default();
                Ok(crate::runtime::v31_ops::V31PermissionRequest {
                    request_id: r.get(0)?,
                    workflow_id: r.get(1)?,
                    stage_id: r.get(2)?,
                    step_id: r.get(3)?,
                    orchestrator_slot_id: r.get(4)?,
                    orchestrator_agent: r.get(5)?,
                    required_op: r.get(6)?,
                    file_scope: serde_json::from_str(&scope_s).unwrap_or_default(),
                    command_spec: r.get(8)?,
                    gui_required: gui_i != 0,
                    ttl_minutes: r.get(10)?,
                    reason: r.get(11)?,
                    status: r.get(12)?,
                    grant_id: r.get(13)?,
                    created_at_ms: r.get(14)?,
                    decided_at_ms: r.get(15)?,
                    work_description: meta.work_description,
                    machine_name: meta.machine_name,
                    workspace_root: meta.workspace_root,
                    file_reasons: meta.file_reasons,
                    approved_files: meta.approved_files,
                    scope_limits: meta.scope_limits,
                    impact_if_denied: meta.impact_if_denied,
                    more_info_note: meta.more_info_note,
                    dedup_key: meta.dedup_key,
                })
            })
            .map_err(|e| format!("Failed mapping v31_permission_requests: {}", e))?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn v31_upsert_codex_proposal(
        &self,
        prop: &crate::orchestration::v31_hardening::CodexProposalRecord,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        let payload_json = serde_json::to_string(prop).unwrap_or_else(|_| "{}".into());
        conn.execute(
            "INSERT INTO v31_codex_proposals
             (proposal_id, workflow_id, step_id, status, payload_json, created_at_ms, updated_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(proposal_id) DO UPDATE SET
               status = excluded.status,
               payload_json = excluded.payload_json,
               updated_at_ms = excluded.updated_at_ms",
            params![
                prop.proposal_id,
                prop.workflow_id,
                prop.step_id,
                prop.status,
                payload_json,
                prop.created_at_ms,
                prop.updated_at_ms,
            ],
        )
        .map_err(|e| format!("Failed upserting v31_codex_proposals: {}", e))?;
        Ok(())
    }

    pub fn v31_list_all_codex_proposals(
        &self,
    ) -> Result<Vec<crate::orchestration::v31_hardening::CodexProposalRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare("SELECT payload_json FROM v31_codex_proposals ORDER BY updated_at_ms DESC")
            .map_err(|e| format!("Failed querying v31_codex_proposals: {}", e))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| format!("Failed mapping v31_codex_proposals: {}", e))?;
        Ok(rows
            .filter_map(Result::ok)
            .filter_map(|s| serde_json::from_str(&s).ok())
            .collect())
    }

    pub fn v31_upsert_quality_report(
        &self,
        rep: &crate::orchestration::v31_hardening::QualityReportRecord,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        let payload_json = serde_json::to_string(rep).unwrap_or_else(|_| "{}".into());
        conn.execute(
            "INSERT INTO v31_quality_reports
             (report_id, workflow_id, step_id, scope, verdict, needs_reverify, payload_json, created_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(report_id) DO UPDATE SET
               verdict = excluded.verdict,
               needs_reverify = excluded.needs_reverify,
               payload_json = excluded.payload_json",
            params![
                rep.report_id,
                rep.workflow_id,
                rep.step_id,
                rep.scope.as_key(),
                rep.verdict.as_key(),
                if rep.needs_reverify { 1i64 } else { 0i64 },
                payload_json,
                rep.created_at_ms,
            ],
        )
        .map_err(|e| format!("Failed upserting v31_quality_reports: {}", e))?;
        Ok(())
    }

    pub fn v31_list_all_quality_reports(
        &self,
    ) -> Result<Vec<crate::orchestration::v31_hardening::QualityReportRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare("SELECT payload_json FROM v31_quality_reports ORDER BY created_at_ms DESC")
            .map_err(|e| format!("Failed querying v31_quality_reports: {}", e))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| format!("Failed mapping v31_quality_reports: {}", e))?;
        Ok(rows
            .filter_map(Result::ok)
            .filter_map(|s| serde_json::from_str(&s).ok())
            .collect())
    }

    pub fn v31_upsert_recovery_session(
        &self,
        rs: &crate::runtime::v31_ops::V31RecoverySession,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        let payload_json = serde_json::to_string(rs).unwrap_or_else(|_| "{}".into());
        conn.execute(
            "INSERT INTO v31_recovery_sessions
             (recovery_session_id, workflow_id, step_id, status, payload_json, started_at_ms, finished_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(recovery_session_id) DO UPDATE SET
               status = excluded.status,
               payload_json = excluded.payload_json,
               finished_at_ms = excluded.finished_at_ms",
            params![
                rs.recovery_session_id,
                rs.workflow_id,
                rs.step_id,
                rs.status,
                payload_json,
                rs.started_at_ms,
                rs.finished_at_ms,
            ],
        )
        .map_err(|e| format!("Failed upserting v31_recovery_sessions: {}", e))?;
        Ok(())
    }

    pub fn v31_list_all_recovery_sessions(
        &self,
    ) -> Result<Vec<crate::runtime::v31_ops::V31RecoverySession>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare("SELECT payload_json FROM v31_recovery_sessions ORDER BY started_at_ms DESC")
            .map_err(|e| format!("Failed querying v31_recovery_sessions: {}", e))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| format!("Failed mapping v31_recovery_sessions: {}", e))?;
        Ok(rows
            .filter_map(Result::ok)
            .filter_map(|s| serde_json::from_str(&s).ok())
            .collect())
    }

    pub fn v31_find_latest_commit_hash(&self, candidate_id: &str) -> Result<Option<String>, String> {
        let conn = self.connect()?;
        Ok(conn
            .query_row(
                "SELECT commit_hash FROM v31_commit_journal WHERE candidate_id = ?1 ORDER BY committed_at_ms DESC LIMIT 1",
                params![candidate_id],
                |r| r.get(0),
            )
            .ok())
    }

    pub fn v31_insert_project_context_entry(
        &self,
        e: &crate::orchestration::v31_hardening::ProjectContextEntry,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT OR REPLACE INTO v31_project_context_ledger
             (seq, project_key, epoch, source_mode, source_slot_id, source_session_id,
              actor_label, user_prompt, summary_body, git_head, workflow_id, settled, created_at_ms)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)",
            params![
                e.seq as i64,
                e.project_key,
                e.epoch as i64,
                e.source_mode,
                e.source_slot_id,
                e.source_session_id,
                e.actor_label,
                e.user_prompt,
                e.summary_body,
                e.git_head,
                e.workflow_id,
                if e.settled { 1i64 } else { 0i64 },
                e.created_at_ms,
            ],
        )
        .map_err(|err| format!("Failed inserting v31_project_context_ledger row: {}", err))?;
        conn.execute(
            "DELETE FROM v31_project_context_ledger
             WHERE project_key = ?1
               AND seq NOT IN (
                   SELECT seq FROM v31_project_context_ledger
                   WHERE project_key = ?1
                   ORDER BY seq DESC
                   LIMIT 32
               )",
            params![e.project_key],
        )
        .map_err(|err| format!("Failed pruning v31_project_context_ledger: {}", err))?;
        Ok(())
    }

    pub fn v31_list_all_project_context_entries(
        &self,
    ) -> Result<Vec<crate::orchestration::v31_hardening::ProjectContextEntry>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT seq, project_key, epoch, source_mode, source_slot_id, source_session_id,
                        actor_label, user_prompt, summary_body, git_head, workflow_id, settled, created_at_ms
                 FROM v31_project_context_ledger
                 ORDER BY seq ASC",
            )
            .map_err(|err| format!("Failed querying v31_project_context_ledger: {}", err))?;
        let rows = stmt
            .query_map([], |r| {
                Ok(crate::orchestration::v31_hardening::ProjectContextEntry {
                    seq: r.get::<_, i64>(0)?.max(0) as u64,
                    project_key: r.get(1)?,
                    epoch: r.get::<_, i64>(2)?.max(1) as u64,
                    source_mode: r.get(3)?,
                    source_slot_id: r.get(4)?,
                    source_session_id: r.get(5)?,
                    actor_label: r.get(6)?,
                    user_prompt: r.get(7)?,
                    summary_body: r.get(8)?,
                    git_head: r.get(9)?,
                    workflow_id: r.get(10)?,
                    settled: r.get::<_, i64>(11)? != 0,
                    created_at_ms: r.get(12)?,
                })
            })
            .map_err(|err| format!("Failed mapping v31_project_context_ledger: {}", err))?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    pub fn v31_upsert_context_watermark(
        &self,
        key: &str,
        acked_seq: u64,
        updated_at_ms: i64,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO v31_context_watermarks (watermark_key, acked_seq, updated_at_ms)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(watermark_key) DO UPDATE SET
               acked_seq = excluded.acked_seq,
               updated_at_ms = excluded.updated_at_ms",
            params![key, acked_seq as i64, updated_at_ms],
        )
        .map_err(|err| format!("Failed upserting v31_context_watermarks: {}", err))?;
        Ok(())
    }

    pub fn v31_list_all_context_watermarks(
        &self,
    ) -> Result<std::collections::HashMap<String, u64>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare("SELECT watermark_key, acked_seq FROM v31_context_watermarks")
            .map_err(|err| format!("Failed querying v31_context_watermarks: {}", err))?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?.max(0) as u64)))
            .map_err(|err| format!("Failed mapping v31_context_watermarks: {}", err))?;
        let mut map = std::collections::HashMap::new();
        for pair in rows.filter_map(Result::ok) {
            map.insert(pair.0, pair.1);
        }
        Ok(map)
    }

    pub fn upsert_v31_blocker_checkpoint(
        &self,
        cp: &crate::orchestration::v31_hardening::ResumeCheckpoint,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        let json = serde_json::to_string(cp)
            .map_err(|e| format!("Failed serializing v31_blocker_checkpoint: {}", e))?;
        let updated_at = if cp.updated_at.trim().is_empty() {
            Utc::now().to_rfc3339()
        } else {
            cp.updated_at.clone()
        };
        conn.execute(
            "INSERT INTO v31_blocker_checkpoints (workflow_id, checkpoint_json, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(workflow_id) DO UPDATE SET
               checkpoint_json = excluded.checkpoint_json,
               updated_at = excluded.updated_at",
            params![cp.workflow_id, json, updated_at],
        )
        .map_err(|e| format!("Failed upserting v31_blocker_checkpoint '{}': {}", cp.workflow_id, e))?;
        Ok(())
    }

    pub fn delete_v31_blocker_checkpoint(&self, workflow_id: &str) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "DELETE FROM v31_blocker_checkpoints WHERE workflow_id = ?1",
            params![workflow_id],
        )
        .map_err(|e| format!("Failed deleting v31_blocker_checkpoint '{}': {}", workflow_id, e))?;
        Ok(())
    }

    pub fn load_v31_blocker_checkpoints(
        &self,
    ) -> Result<Vec<crate::orchestration::v31_hardening::ResumeCheckpoint>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare("SELECT checkpoint_json FROM v31_blocker_checkpoints")
            .map_err(|e| format!("Failed querying v31_blocker_checkpoints: {}", e))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| format!("Failed mapping v31_blocker_checkpoints: {}", e))?;
        let mut out = Vec::new();
        for raw in rows.filter_map(Result::ok) {
            if let Ok(cp) = serde_json::from_str::<crate::orchestration::v31_hardening::ResumeCheckpoint>(&raw) {
                out.push(cp);
            }
        }
        Ok(out)
    }

    // ========================================================================
    // V4.0 Autonomous IT Department Persistence (Schema v11)
    // ========================================================================

    pub fn upsert_v4_delegation(
        &self,
        rec: &crate::orchestration::v4_department::TaskDelegationRecord,
    ) -> Result<(), String> {
        let json = serde_json::to_string(rec)
            .map_err(|e| format!("Failed serializing v4 delegation: {}", e))?;
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO v4_delegations (delegation_id, task_id, project_id, status, revision, payload_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(delegation_id) DO UPDATE SET
                status = excluded.status,
                revision = excluded.revision,
                payload_json = excluded.payload_json,
                updated_at = excluded.updated_at",
            params![
                rec.delegation_id,
                rec.task_id,
                rec.project_id,
                serde_json::to_string(&rec.status).unwrap_or_default().trim_matches('"'),
                rec.revision as i64,
                json,
                rec.updated_at
            ],
        )
        .map_err(|e| format!("Failed upserting v4 delegation: {}", e))?;
        Ok(())
    }

    pub fn load_v4_delegations(
        &self,
    ) -> Result<Vec<crate::orchestration::v4_department::TaskDelegationRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare("SELECT payload_json FROM v4_delegations ORDER BY updated_at DESC")
            .map_err(|e| format!("Failed querying v4_delegations: {}", e))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| format!("Failed mapping v4_delegations: {}", e))?;
        Ok(rows
            .filter_map(Result::ok)
            .filter_map(|raw| serde_json::from_str(&raw).ok())
            .collect())
    }

    pub fn upsert_v4_requirement(
        &self,
        rec: &crate::orchestration::v4_department::RequirementVersionRecord,
    ) -> Result<(), String> {
        let json = serde_json::to_string(rec)
            .map_err(|e| format!("Failed serializing v4 requirement: {}", e))?;
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO v4_requirements (req_id, project_id, workflow_id, version, payload_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)
             ON CONFLICT(req_id) DO UPDATE SET payload_json = excluded.payload_json",
            params![
                rec.req_id,
                rec.project_id,
                rec.workflow_id,
                rec.version as i64,
                json,
                rec.created_at
            ],
        )
        .map_err(|e| format!("Failed upserting v4 requirement: {}", e))?;
        Ok(())
    }

    pub fn load_v4_requirements(
        &self,
    ) -> Result<Vec<crate::orchestration::v4_department::RequirementVersionRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare("SELECT payload_json FROM v4_requirements ORDER BY version ASC, created_at ASC")
            .map_err(|e| format!("Failed querying v4_requirements: {}", e))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| format!("Failed mapping v4_requirements: {}", e))?;
        Ok(rows
            .filter_map(Result::ok)
            .filter_map(|raw| serde_json::from_str(&raw).ok())
            .collect())
    }

    pub fn save_v4_context_package(
        &self,
        pkg: &crate::orchestration::v4_department::ContextPackage,
    ) -> Result<(), String> {
        let json = serde_json::to_string(pkg)
            .map_err(|e| format!("Failed serializing v4 context package: {}", e))?;
        let conn = self.connect()?;
        conn.execute(
            "INSERT OR REPLACE INTO v4_context_packages (context_id, workflow_id, actor, context_revision, payload_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![
                pkg.context_id,
                pkg.workflow_id,
                pkg.actor.as_str(),
                pkg.context_revision as i64,
                json,
                pkg.created_at
            ],
        )
        .map_err(|e| format!("Failed saving v4 context package: {}", e))?;
        Ok(())
    }

    pub fn load_v4_context_packages(
        &self,
        limit: usize,
    ) -> Result<Vec<crate::orchestration::v4_department::ContextPackage>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare("SELECT payload_json FROM v4_context_packages ORDER BY context_revision DESC, created_at DESC LIMIT ?1")
            .map_err(|e| format!("Failed querying v4_context_packages: {}", e))?;
        let rows = stmt
            .query_map(params![limit.max(1) as i64], |r| r.get::<_, String>(0))
            .map_err(|e| format!("Failed mapping v4_context_packages: {}", e))?;
        Ok(rows
            .filter_map(Result::ok)
            .filter_map(|raw| serde_json::from_str(&raw).ok())
            .collect())
    }

    #[allow(dead_code)]
    pub fn upsert_v4_context_ack(
        &self,
        ack: &crate::orchestration::v4_department::ContextAckRecord,
    ) -> Result<(), String> {
        let key = format!("{}|{}|{}", ack.workflow_id, ack.actor.as_str(), ack.session_id);
        let json = serde_json::to_string(ack)
            .map_err(|e| format!("Failed serializing v4 context ack: {}", e))?;
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO v4_context_acks (ack_key, workflow_id, actor, payload_json, acked_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(ack_key) DO UPDATE SET payload_json = excluded.payload_json, acked_at = excluded.acked_at",
            params![key, ack.workflow_id, ack.actor.as_str(), json, ack.acked_at],
        )
        .map_err(|e| format!("Failed upserting v4 context ack: {}", e))?;
        Ok(())
    }

    pub fn load_v4_context_acks(
        &self,
    ) -> Result<Vec<crate::orchestration::v4_department::ContextAckRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare("SELECT payload_json FROM v4_context_acks")
            .map_err(|e| format!("Failed querying v4_context_acks: {}", e))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| format!("Failed mapping v4_context_acks: {}", e))?;
        Ok(rows
            .filter_map(Result::ok)
            .filter_map(|raw| serde_json::from_str(&raw).ok())
            .collect())
    }

    #[allow(dead_code)]
    pub fn upsert_v4_context_conflict(
        &self,
        rec: &crate::orchestration::v4_department::ContextConflictRecord,
    ) -> Result<(), String> {
        let json = serde_json::to_string(rec)
            .map_err(|e| format!("Failed serializing v4 conflict: {}", e))?;
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO v4_context_conflicts (conflict_id, workflow_id, resolved, payload_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(conflict_id) DO UPDATE SET resolved = excluded.resolved, payload_json = excluded.payload_json",
            params![
                rec.conflict_id,
                rec.workflow_id,
                if rec.resolved { 1 } else { 0 },
                json,
                rec.created_at
            ],
        )
        .map_err(|e| format!("Failed upserting v4 conflict: {}", e))?;
        Ok(())
    }

    pub fn load_v4_context_conflicts(
        &self,
    ) -> Result<Vec<crate::orchestration::v4_department::ContextConflictRecord>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare("SELECT payload_json FROM v4_context_conflicts ORDER BY created_at DESC")
            .map_err(|e| format!("Failed querying v4_context_conflicts: {}", e))?;
        let rows = stmt
            .query_map([], |r| r.get::<_, String>(0))
            .map_err(|e| format!("Failed mapping v4_context_conflicts: {}", e))?;
        Ok(rows
            .filter_map(Result::ok)
            .filter_map(|raw| serde_json::from_str(&raw).ok())
            .collect())
    }

    /// Inserts an inter-agent message idempotently by `idempotency_key`.
    /// Returns `Ok(true)` if newly inserted, `Ok(false)` if deduplicated.
    pub fn insert_v4_agent_message_idempotent(
        &self,
        msg: &crate::orchestration::v4_department::AgentMessageEnvelope,
    ) -> Result<bool, String> {
        let json = serde_json::to_string(msg)
            .map_err(|e| format!("Failed serializing v4 agent message: {}", e))?;
        let conn = self.connect()?;
        let rows = conn
            .execute(
                "INSERT OR IGNORE INTO v4_agent_messages
                 (message_id, idempotency_key, project_id, task_id, step_id, sender, recipient, kind, delivery_state, context_revision, payload_json, sent_at)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                params![
                    msg.message_id,
                    msg.idempotency_key,
                    msg.project_id,
                    msg.task_id,
                    msg.step_id,
                    msg.sender.as_str(),
                    msg.recipient.as_str(),
                    msg.kind.as_str(),
                    msg.delivery_state.as_str(),
                    msg.context_revision as i64,
                    json,
                    msg.sent_at
                ],
            )
            .map_err(|e| format!("Failed inserting v4 agent message: {}", e))?;
        Ok(rows > 0)
    }

    pub fn update_v4_agent_message(
        &self,
        msg: &crate::orchestration::v4_department::AgentMessageEnvelope,
    ) -> Result<(), String> {
        let json = serde_json::to_string(msg)
            .map_err(|e| format!("Failed serializing v4 agent message update: {}", e))?;
        let conn = self.connect()?;
        conn.execute(
            "UPDATE v4_agent_messages SET delivery_state = ?1, payload_json = ?2 WHERE message_id = ?3",
            params![msg.delivery_state.as_str(), json, msg.message_id],
        )
        .map_err(|e| format!("Failed updating v4 agent message: {}", e))?;
        Ok(())
    }

    pub fn load_v4_agent_messages(
        &self,
        limit: usize,
    ) -> Result<Vec<crate::orchestration::v4_department::AgentMessageEnvelope>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare("SELECT payload_json FROM v4_agent_messages ORDER BY sent_at DESC LIMIT ?1")
            .map_err(|e| format!("Failed querying v4_agent_messages: {}", e))?;
        let rows = stmt
            .query_map(params![limit.max(1) as i64], |r| r.get::<_, String>(0))
            .map_err(|e| format!("Failed mapping v4_agent_messages: {}", e))?;
        Ok(rows
            .filter_map(Result::ok)
            .filter_map(|raw| serde_json::from_str(&raw).ok())
            .collect())
    }

    pub fn upsert_v4_attachment_manifest_json(
        &self,
        attachment_id: &str,
        task_id: &str,
        sha256: &str,
        payload_json: &str,
        created_at: &str,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        conn.execute(
            "INSERT INTO v4_attachment_manifests (task_id, attachment_id, sha256, payload_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(task_id, attachment_id) DO UPDATE SET sha256 = excluded.sha256, payload_json = excluded.payload_json",
            params![task_id, attachment_id, sha256, payload_json, created_at],
        )
        .map_err(|e| format!("Failed upserting v4 attachment manifest: {}", e))?;
        Ok(())
    }

    pub fn load_v4_attachment_manifest_jsons(&self, limit: usize) -> Result<Vec<String>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare("SELECT payload_json FROM v4_attachment_manifests ORDER BY created_at DESC LIMIT ?1")
            .map_err(|e| format!("Failed querying v4_attachment_manifests: {}", e))?;
        let rows = stmt
            .query_map(params![limit.max(1) as i64], |r| r.get::<_, String>(0))
            .map_err(|e| format!("Failed mapping v4_attachment_manifests: {}", e))?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    #[allow(dead_code)]
    pub fn load_v4_context_packages_for_task(
        &self,
        workflow_id: &str,
        limit: usize,
    ) -> Result<Vec<crate::orchestration::v4_department::ContextPackage>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT payload_json FROM v4_context_packages
                 WHERE workflow_id = ?1
                 ORDER BY context_revision DESC LIMIT ?2",
            )
            .map_err(|e| format!("Failed querying v4_context_packages by task: {}", e))?;
        let rows = stmt
            .query_map(params![workflow_id, limit.max(1) as i64], |r| {
                r.get::<_, String>(0)
            })
            .map_err(|e| format!("Failed mapping v4_context_packages by task: {}", e))?;
        Ok(rows
            .filter_map(Result::ok)
            .filter_map(|j| serde_json::from_str(&j).ok())
            .collect())
    }

    #[allow(dead_code)]
    pub fn load_v4_agent_messages_for_task(
        &self,
        task_id: &str,
        limit: usize,
    ) -> Result<Vec<crate::orchestration::v4_department::AgentMessageEnvelope>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT payload_json FROM v4_agent_messages
                 WHERE task_id = ?1
                 ORDER BY sent_at DESC LIMIT ?2",
            )
            .map_err(|e| format!("Failed querying v4_agent_messages by task: {}", e))?;
        let rows = stmt
            .query_map(params![task_id, limit.max(1) as i64], |r| {
                r.get::<_, String>(0)
            })
            .map_err(|e| format!("Failed mapping v4_agent_messages by task: {}", e))?;
        Ok(rows
            .filter_map(Result::ok)
            .filter_map(|j| serde_json::from_str(&j).ok())
            .collect())
    }

    pub fn upsert_v4_checkpoint(
        &self,
        cp: &crate::orchestration::v4_department::StructuredCheckpoint,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        let json = serde_json::to_string(cp).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO v4_checkpoints
             (checkpoint_id, task_id, step_id, attempt_id, actor, context_revision, payload_json, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
             ON CONFLICT(checkpoint_id) DO UPDATE SET
               attempt_id = excluded.attempt_id,
               context_revision = excluded.context_revision,
               payload_json = excluded.payload_json,
               updated_at = excluded.updated_at",
            params![
                cp.checkpoint_id,
                cp.workflow_id,
                cp.step_id,
                cp.attempt_id,
                cp.actor.as_str(),
                cp.context_revision as i64,
                json,
                cp.updated_at,
            ],
        )
        .map_err(|e| format!("Failed upserting v4_checkpoints: {}", e))?;
        Ok(())
    }

    pub fn load_v4_checkpoints(
        &self,
        limit: usize,
    ) -> Result<Vec<crate::orchestration::v4_department::StructuredCheckpoint>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare("SELECT payload_json FROM v4_checkpoints ORDER BY updated_at DESC LIMIT ?1")
            .map_err(|e| format!("Failed querying v4_checkpoints: {}", e))?;
        let rows = stmt
            .query_map(params![limit.max(1) as i64], |r| r.get::<_, String>(0))
            .map_err(|e| format!("Failed mapping v4_checkpoints: {}", e))?;
        Ok(rows
            .filter_map(Result::ok)
            .filter_map(|j| serde_json::from_str(&j).ok())
            .collect())
    }

    pub fn upsert_v4_verification_report(
        &self,
        rep: &crate::orchestration::v4_department::StructuredVerificationReport,
    ) -> Result<(), String> {
        let conn = self.connect()?;
        let json = serde_json::to_string(rep).map_err(|e| e.to_string())?;
        conn.execute(
            "INSERT INTO v4_verification_reports
             (report_id, task_id, step_id, verifier, overall_verdict, payload_json, created_at)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(report_id) DO UPDATE SET
               overall_verdict = excluded.overall_verdict,
               payload_json = excluded.payload_json",
            params![
                rep.report_id,
                rep.task_id,
                rep.step_id,
                rep.verifier.as_str(),
                format!("{:?}", rep.overall_verdict),
                json,
                rep.created_at,
            ],
        )
        .map_err(|e| format!("Failed upserting v4_verification_reports: {}", e))?;
        Ok(())
    }

    pub fn load_v4_verification_reports(
        &self,
        limit: usize,
    ) -> Result<Vec<crate::orchestration::v4_department::StructuredVerificationReport>, String> {
        let conn = self.connect()?;
        let mut stmt = conn
            .prepare(
                "SELECT payload_json FROM v4_verification_reports ORDER BY created_at DESC LIMIT ?1",
            )
            .map_err(|e| format!("Failed querying v4_verification_reports: {}", e))?;
        let rows = stmt
            .query_map(params![limit.max(1) as i64], |r| r.get::<_, String>(0))
            .map_err(|e| format!("Failed mapping v4_verification_reports: {}", e))?;
        Ok(rows
            .filter_map(Result::ok)
            .filter_map(|j| serde_json::from_str(&j).ok())
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db_path(tag: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "bridge_v2_test_{}_{}.sqlite",
            tag,
            uuid::Uuid::new_v4()
        ))
    }

    #[test]
    fn persistence_seeds_five_slots_and_budgets_and_survives_restart() {
        let path = temp_db_path("restart");
        {
            let store = StateStore::open_at(path.clone()).expect("open store");
            let slots = store.load_slots().expect("load slots");
            assert_eq!(slots.len(), 8);

            let budgets = store.load_budgets().expect("load budgets");
            let limits: Vec<i32> = budgets.iter().map(|b| b.limit).collect();
            assert_eq!(limits, vec![5, 5, 3, 3, 2]);

            // Bind a session to hydrogen and star favorites across both providers with same ID (no collision!)
            let mut h = slots.into_iter().find(|s| s.slot_id == "hydrogen").unwrap();
            h.selected_session_id = "sess-shared-id-1".into();
            h.selected_session_title = "Hydrogen Impl Thread".into();
            h.session_generation = 2;
            store.upsert_slot(&h).expect("save hydrogen");

            store
                .set_favorite("codex", "same-id", "Codex Thread", "C:\\ws", "2026-12-11")
                .expect("star codex");
            store
                .set_favorite("agy", "same-id", "AGY Session", "C:\\ws", "2026-12-11")
                .expect("star agy");
        }

        // Reopen from scratch (simulates full app restart)
        {
            let store = StateStore::open_at(path.clone()).expect("reopen store");
            let slots = store.load_slots().expect("reload slots");
            let h = slots.into_iter().find(|s| s.slot_id == "hydrogen").unwrap();
            assert_eq!(h.selected_session_id, "sess-shared-id-1");
            assert_eq!(h.selected_session_title, "Hydrogen Impl Thread");
            assert_eq!(h.session_generation, 2);

            let favs = store.load_favorites().expect("reload favorites");
            assert_eq!(favs.len(), 2);
            assert!(favs.iter().any(|f| f.provider == "codex" && f.session_id == "same-id"));
            assert!(favs.iter().any(|f| f.provider == "agy" && f.session_id == "same-id"));

            // Unstar codex only; agy favorite must remain intact
            store.remove_favorite("codex", "same-id").expect("unstar codex");
            let favs2 = store.load_favorites().expect("reload favorites after unstar");
            assert_eq!(favs2.len(), 1);
            assert_eq!(favs2[0].provider, "agy");
        }

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn startup_reconciliation_marks_inflight_operations_unknown_without_auto_replay() {
        let path = temp_db_path("reconcile");
        {
            let store = StateStore::open_at(path.clone()).expect("open");
            let mut slots = store.load_slots().expect("load");
            let c = slots.iter_mut().find(|s| s.slot_id == "codex").unwrap();
            c.operation_state = "sending".into();
            c.last_operation_id = "op-999".into();
            store.upsert_slot(c).expect("save sending");
        }

        {
            let store = StateStore::open_at(path.clone()).expect("reopen");
            let affected = store
                .mark_inflight_operations_unknown_on_startup()
                .expect("reconcile");
            assert_eq!(affected, vec!["codex".to_string()]);
            let slots = store.load_slots().expect("reload");
            let c = slots.into_iter().find(|s| s.slot_id == "codex").unwrap();
            assert_eq!(c.operation_state, "unknown");
            assert_eq!(c.last_operation_id, "op-999");
        }

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn schema_v1_migrates_safely_to_v2_preserving_all_existing_rows() {
        let path = temp_db_path("migrate_v1_v2");
        {
            // Create a pure schema v1 database manually with populated user data
            let conn = Connection::open(&path).expect("create v1 db");
            conn.execute_batch(
                "
                CREATE TABLE schema_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                CREATE TABLE agent_slots (
                    slot_id TEXT PRIMARY KEY,
                    provider TEXT NOT NULL,
                    selected_session_id TEXT NOT NULL DEFAULT '',
                    selected_session_title TEXT NOT NULL DEFAULT '',
                    requested_model TEXT NOT NULL DEFAULT '',
                    requested_effort TEXT NOT NULL DEFAULT '',
                    observed_model TEXT NOT NULL DEFAULT '',
                    observed_effort TEXT NOT NULL DEFAULT '',
                    workspace_path TEXT NOT NULL DEFAULT '',
                    session_generation INTEGER NOT NULL DEFAULT 0,
                    current_assignment TEXT NOT NULL DEFAULT '',
                    operation_state TEXT NOT NULL DEFAULT 'idle',
                    last_operation_id TEXT NOT NULL DEFAULT '',
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE favorite_sessions (
                    provider TEXT NOT NULL,
                    session_id TEXT NOT NULL,
                    title TEXT NOT NULL DEFAULT '',
                    cwd TEXT NOT NULL DEFAULT '',
                    last_updated_at TEXT NOT NULL DEFAULT '',
                    starred_at TEXT NOT NULL,
                    PRIMARY KEY (provider, session_id)
                );
                CREATE TABLE shared_budgets (
                    budget_key TEXT PRIMARY KEY,
                    label TEXT NOT NULL,
                    used INTEGER NOT NULL DEFAULT 0,
                    max_limit INTEGER NOT NULL
                );
                CREATE TABLE slot_journal (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    slot_id TEXT NOT NULL,
                    event_code TEXT NOT NULL,
                    detail TEXT NOT NULL,
                    created_at TEXT NOT NULL
                );
                INSERT INTO schema_meta VALUES ('schema_version', '1');
                INSERT INTO agent_slots (slot_id, provider, selected_session_id, selected_session_title, requested_model, requested_effort, updated_at)
                VALUES ('carbon', 'agy', 'c8ac3229-test', 'Asking If AI Is Carbon', 'gemini-4-carbon', 'high', '2026-12-11T00:00:00Z');
                INSERT INTO favorite_sessions VALUES ('codex', '01a00a59-sol', 'Sol', 'C:\\ws', 'Today', '2026-12-11T00:00:00Z');
                INSERT INTO shared_budgets VALUES ('planning_revision', 'Planning Revision', 2, 5);
                ",
            )
            .expect("seed v1 db");
        }

        // Open with StateStore (must migrate v1 -> v2 preserving ALL v1 rows!)
        {
            let store = StateStore::open_at(path.clone()).expect("migrate v1 -> v2");
            let slots = store.load_slots().expect("load migrated slots");
            let carbon = slots.iter().find(|s| s.slot_id == "carbon").unwrap();
            assert_eq!(carbon.selected_session_id, "c8ac3229-test");
            assert_eq!(carbon.selected_session_title, "Asking If AI Is Carbon");

            let favs = store.load_favorites().expect("load migrated favs");
            assert_eq!(favs.len(), 1);
            assert_eq!(favs[0].session_id, "01a00a59-sol");

            let budgets = store.load_budgets().expect("load migrated budgets");
            let pr = budgets.iter().find(|b| b.key == "planning_revision").unwrap();
            assert_eq!(pr.used, 2, "Migration must NEVER reset shared budget counters!");

            // Verify new conversation_messages table works and survives restart
            let msg = PersistedMessageRecord {
                provider: "agy".into(),
                native_session_id: "c8ac3229-test".into(),
                slot_id: "carbon".into(),
                message_uid: "msg-1".into(),
                native_turn_id: "turn-1".into(),
                native_item_id: "".into(),
                operation_id: "op-1".into(),
                role: "agent".into(),
                author: "Carbon".into(),
                meta: "Turn #1 · Completed".into(),
                content_md: "## Đúng rồi\n\nMình là **Gemini 4 Carbon**.".into(),
                seq_order: 10,
                status: "completed".into(),
                provenance: "bridge_local".into(),
                created_at: "2026-12-11T23:14:31Z".into(),
            };
            store.upsert_conversation_message(&msg).expect("save msg");
        }

        // Reopen again to prove full restart persistence and session isolation
        {
            let store = StateStore::open_at(path.clone()).expect("reopen v2");
            let loaded = store
                .load_conversation_messages("agy", "c8ac3229-test", 50)
                .expect("reload msgs");
            assert_eq!(loaded.len(), 1);
            assert_eq!(loaded[0].content_md, "## Đúng rồi\n\nMình là **Gemini 4 Carbon**.");

            let other = store
                .load_conversation_messages("agy", "other-session", 50)
                .expect("other session isolated");
            assert!(other.is_empty());
            assert_eq!(store.schema_version().unwrap(), CURRENT_SCHEMA_VERSION);
        }

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn schema_v2_migrates_safely_to_v3_preserving_all_existing_rows() {
        let path = temp_db_path("migrate_v2_v3");
        {
            let conn = Connection::open(&path).expect("create v2 db");
            conn.execute_batch(
                "
                CREATE TABLE schema_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                CREATE TABLE agent_slots (
                    slot_id TEXT PRIMARY KEY,
                    provider TEXT NOT NULL,
                    selected_session_id TEXT NOT NULL DEFAULT '',
                    selected_session_title TEXT NOT NULL DEFAULT '',
                    requested_model TEXT NOT NULL DEFAULT '',
                    requested_effort TEXT NOT NULL DEFAULT '',
                    observed_model TEXT NOT NULL DEFAULT '',
                    observed_effort TEXT NOT NULL DEFAULT '',
                    workspace_path TEXT NOT NULL DEFAULT '',
                    session_generation INTEGER NOT NULL DEFAULT 0,
                    current_assignment TEXT NOT NULL DEFAULT '',
                    operation_state TEXT NOT NULL DEFAULT 'idle',
                    last_operation_id TEXT NOT NULL DEFAULT '',
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE favorite_sessions (
                    provider TEXT NOT NULL,
                    session_id TEXT NOT NULL,
                    title TEXT NOT NULL DEFAULT '',
                    cwd TEXT NOT NULL DEFAULT '',
                    last_updated_at TEXT NOT NULL DEFAULT '',
                    starred_at TEXT NOT NULL,
                    PRIMARY KEY (provider, session_id)
                );
                CREATE TABLE shared_budgets (
                    budget_key TEXT PRIMARY KEY,
                    label TEXT NOT NULL,
                    used INTEGER NOT NULL DEFAULT 0,
                    max_limit INTEGER NOT NULL
                );
                CREATE TABLE slot_journal (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    slot_id TEXT NOT NULL,
                    event_code TEXT NOT NULL,
                    detail TEXT NOT NULL,
                    created_at TEXT NOT NULL
                );
                CREATE TABLE conversation_messages (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    provider TEXT NOT NULL,
                    native_session_id TEXT NOT NULL,
                    slot_id TEXT NOT NULL DEFAULT '',
                    message_uid TEXT NOT NULL UNIQUE,
                    native_turn_id TEXT NOT NULL DEFAULT '',
                    native_item_id TEXT NOT NULL DEFAULT '',
                    operation_id TEXT NOT NULL DEFAULT '',
                    role TEXT NOT NULL,
                    author TEXT NOT NULL,
                    meta TEXT NOT NULL DEFAULT '',
                    content_md TEXT NOT NULL,
                    seq_order INTEGER NOT NULL,
                    status TEXT NOT NULL DEFAULT 'completed',
                    provenance TEXT NOT NULL DEFAULT 'bridge_local',
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                INSERT INTO schema_meta VALUES ('schema_version', '2');
                INSERT INTO agent_slots (slot_id, provider, selected_session_id, selected_session_title, requested_model, requested_effort, updated_at)
                VALUES ('codex', 'codex', '01a00a59-sol', 'Sol', '', '', '2026-12-12T00:00:00Z');
                INSERT INTO favorite_sessions VALUES ('codex', '01a00a59-sol', 'Sol', 'C:\\ws', 'Today', '2026-12-12T00:00:00Z');
                INSERT INTO shared_budgets VALUES ('implementation_revision', 'Implementation Revision', 1, 5);
                INSERT INTO conversation_messages (provider, native_session_id, slot_id, message_uid, role, author, content_md, seq_order, created_at, updated_at)
                VALUES ('codex', '01a00a59-sol', 'codex', 'uid-sol-1', 'agent', 'Codex', 'Persisted v2 message', 10, '2026-12-12T00:00:00Z', '2026-12-12T00:00:00Z');
                ",
            )
            .expect("seed v2 db");
        }

        {
            let store = StateStore::open_at(path.clone()).expect("migrate v2 -> v4");
            assert_eq!(store.schema_version().unwrap(), CURRENT_SCHEMA_VERSION);
            let slots = store.load_slots().unwrap();
            assert_eq!(slots.len(), 8);
            let codex = slots.iter().find(|s| s.slot_id == "codex").unwrap();
            assert_eq!(codex.selected_session_id, "01a00a59-sol");
            assert_eq!(codex.assigned_role, "");
            let favs = store.load_favorites().unwrap();
            assert_eq!(favs.len(), 1);
            let budgets = store.load_budgets().unwrap();
            let ir = budgets
                .iter()
                .find(|b| b.key == "implementation_revision")
                .unwrap();
            assert_eq!(ir.used, 1);
            let msgs = store
                .load_conversation_messages("codex", "01a00a59-sol", 50)
                .unwrap();
            assert_eq!(msgs.len(), 1);
            assert_eq!(msgs[0].content_md, "Persisted v2 message");
        }

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn schema_v3_migrates_safely_to_v4_preserving_all_existing_rows() {
        let path = temp_db_path("migrate_v3_v4");
        {
            let conn = Connection::open(&path).expect("create v3 db");
            conn.execute_batch(
                "
                CREATE TABLE schema_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                CREATE TABLE agent_slots (
                    slot_id TEXT PRIMARY KEY,
                    provider TEXT NOT NULL,
                    selected_session_id TEXT NOT NULL DEFAULT '',
                    selected_session_title TEXT NOT NULL DEFAULT '',
                    requested_model TEXT NOT NULL DEFAULT '',
                    requested_effort TEXT NOT NULL DEFAULT '',
                    observed_model TEXT NOT NULL DEFAULT '',
                    observed_effort TEXT NOT NULL DEFAULT '',
                    workspace_path TEXT NOT NULL DEFAULT '',
                    session_generation INTEGER NOT NULL DEFAULT 0,
                    current_assignment TEXT NOT NULL DEFAULT '',
                    operation_state TEXT NOT NULL DEFAULT 'idle',
                    last_operation_id TEXT NOT NULL DEFAULT '',
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE favorite_sessions (
                    provider TEXT NOT NULL,
                    session_id TEXT NOT NULL,
                    title TEXT NOT NULL DEFAULT '',
                    cwd TEXT NOT NULL DEFAULT '',
                    last_updated_at TEXT NOT NULL DEFAULT '',
                    starred_at TEXT NOT NULL,
                    PRIMARY KEY (provider, session_id)
                );
                CREATE TABLE shared_budgets (
                    budget_key TEXT PRIMARY KEY,
                    label TEXT NOT NULL,
                    used INTEGER NOT NULL DEFAULT 0,
                    max_limit INTEGER NOT NULL
                );
                CREATE TABLE slot_journal (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    slot_id TEXT NOT NULL,
                    event_code TEXT NOT NULL,
                    detail TEXT NOT NULL,
                    created_at TEXT NOT NULL
                );
                CREATE TABLE conversation_messages (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    provider TEXT NOT NULL,
                    native_session_id TEXT NOT NULL,
                    slot_id TEXT NOT NULL DEFAULT '',
                    message_uid TEXT NOT NULL UNIQUE,
                    native_turn_id TEXT NOT NULL DEFAULT '',
                    native_item_id TEXT NOT NULL DEFAULT '',
                    operation_id TEXT NOT NULL DEFAULT '',
                    role TEXT NOT NULL,
                    author TEXT NOT NULL,
                    meta TEXT NOT NULL DEFAULT '',
                    content_md TEXT NOT NULL,
                    seq_order INTEGER NOT NULL,
                    status TEXT NOT NULL DEFAULT 'completed',
                    provenance TEXT NOT NULL DEFAULT 'bridge_local',
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                INSERT INTO schema_meta VALUES ('schema_version', '3');
                INSERT INTO agent_slots (slot_id, provider, selected_session_id, selected_session_title, requested_model, requested_effort, updated_at)
                VALUES ('carbon', 'agy', 'c8ac3229-carbon', 'Asking If AI Is Carbon', 'gemini-4-carbon', 'low', '2026-12-12T00:00:00Z');
                INSERT INTO favorite_sessions VALUES ('agy', 'c8ac3229-carbon', 'Asking If AI Is Carbon', 'C:\\ws', 'Today', '2026-12-12T00:00:00Z');
                INSERT INTO shared_budgets VALUES ('transport_retry', 'Transport Retry', 2, 3);
                INSERT INTO conversation_messages (provider, native_session_id, slot_id, message_uid, role, author, content_md, seq_order, created_at, updated_at)
                VALUES ('agy', 'c8ac3229-carbon', 'carbon', 'uid-v3-1', 'agent', 'Carbon', 'Persisted v3 message', 10, '2026-12-12T00:00:00Z', '2026-12-12T00:00:00Z');
                ",
            )
            .expect("seed v3 db");
        }

        {
            let store = StateStore::open_at(path.clone()).expect("migrate v3 -> v5");
            assert_eq!(store.schema_version().unwrap(), CURRENT_SCHEMA_VERSION);
            let slots = store.load_slots().unwrap();
            assert_eq!(slots.len(), 8);
            let mut carbon = slots.into_iter().find(|s| s.slot_id == "carbon").unwrap();
            assert_eq!(carbon.selected_session_id, "c8ac3229-carbon");
            assert_eq!(carbon.assigned_role, "");
            carbon.assigned_role = "senior_executor".into();
            store.upsert_slot(&carbon).expect("save assigned_role");

            let budgets = store.load_budgets().unwrap();
            let tr = budgets.iter().find(|b| b.key == "transport_retry").unwrap();
            assert_eq!(tr.used, 2);
            let msgs = store
                .load_conversation_messages("agy", "c8ac3229-carbon", 50)
                .unwrap();
            assert_eq!(msgs.len(), 1);
            assert_eq!(msgs[0].content_md, "Persisted v3 message");
        }

        {
            let store2 = StateStore::open_at(path.clone()).expect("reopen v4");
            let slots = store2.load_slots().unwrap();
            let carbon = slots.into_iter().find(|s| s.slot_id == "carbon").unwrap();
            assert_eq!(carbon.assigned_role, "senior_executor");
        }

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn schema_v4_migrates_safely_to_v5_preserving_all_existing_rows() {
        let path = temp_db_path("migrate_v4_v5");
        {
            let conn = Connection::open(&path).expect("create v4 db");
            conn.execute_batch(
                "
                CREATE TABLE schema_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                CREATE TABLE agent_slots (
                    slot_id TEXT PRIMARY KEY,
                    provider TEXT NOT NULL,
                    selected_session_id TEXT NOT NULL DEFAULT '',
                    selected_session_title TEXT NOT NULL DEFAULT '',
                    requested_model TEXT NOT NULL DEFAULT '',
                    requested_effort TEXT NOT NULL DEFAULT '',
                    observed_model TEXT NOT NULL DEFAULT '',
                    observed_effort TEXT NOT NULL DEFAULT '',
                    workspace_path TEXT NOT NULL DEFAULT '',
                    session_generation INTEGER NOT NULL DEFAULT 0,
                    current_assignment TEXT NOT NULL DEFAULT '',
                    assigned_role TEXT NOT NULL DEFAULT '',
                    operation_state TEXT NOT NULL DEFAULT 'idle',
                    last_operation_id TEXT NOT NULL DEFAULT '',
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE favorite_sessions (
                    provider TEXT NOT NULL,
                    session_id TEXT NOT NULL,
                    title TEXT NOT NULL DEFAULT '',
                    cwd TEXT NOT NULL DEFAULT '',
                    last_updated_at TEXT NOT NULL DEFAULT '',
                    starred_at TEXT NOT NULL,
                    PRIMARY KEY (provider, session_id)
                );
                CREATE TABLE shared_budgets (
                    budget_key TEXT PRIMARY KEY,
                    label TEXT NOT NULL,
                    used INTEGER NOT NULL DEFAULT 0,
                    max_limit INTEGER NOT NULL
                );
                CREATE TABLE slot_journal (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    slot_id TEXT NOT NULL,
                    event_code TEXT NOT NULL,
                    detail TEXT NOT NULL,
                    created_at TEXT NOT NULL
                );
                CREATE TABLE conversation_messages (
                    id INTEGER PRIMARY KEY AUTOINCREMENT,
                    provider TEXT NOT NULL,
                    native_session_id TEXT NOT NULL,
                    slot_id TEXT NOT NULL DEFAULT '',
                    message_uid TEXT NOT NULL UNIQUE,
                    native_turn_id TEXT NOT NULL DEFAULT '',
                    native_item_id TEXT NOT NULL DEFAULT '',
                    operation_id TEXT NOT NULL DEFAULT '',
                    role TEXT NOT NULL,
                    author TEXT NOT NULL,
                    meta TEXT NOT NULL DEFAULT '',
                    content_md TEXT NOT NULL,
                    seq_order INTEGER NOT NULL,
                    status TEXT NOT NULL DEFAULT 'completed',
                    provenance TEXT NOT NULL DEFAULT 'bridge_local',
                    created_at TEXT NOT NULL,
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE governance_approvals (
                    approval_id TEXT PRIMARY KEY,
                    action_kind TEXT NOT NULL,
                    target_slot_id TEXT NOT NULL,
                    project_id TEXT NOT NULL DEFAULT '',
                    workspace_path TEXT NOT NULL DEFAULT '',
                    task_id TEXT NOT NULL DEFAULT '',
                    session_generation INTEGER NOT NULL DEFAULT 0,
                    scope TEXT NOT NULL,
                    status TEXT NOT NULL,
                    granted_by TEXT NOT NULL DEFAULT '',
                    requested_reason TEXT NOT NULL DEFAULT '',
                    decision_note TEXT NOT NULL DEFAULT '',
                    conditions_json TEXT NOT NULL DEFAULT '[]',
                    created_at TEXT NOT NULL,
                    decided_at TEXT NOT NULL DEFAULT '',
                    revoked_at TEXT NOT NULL DEFAULT ''
                );
                INSERT INTO schema_meta VALUES ('schema_version', '4');
                INSERT INTO agent_slots (slot_id, provider, selected_session_id, selected_session_title, requested_model, requested_effort, assigned_role, updated_at)
                VALUES ('codex', 'codex', '01a00a59-sol', 'Sol', '', 'low', 'chief_supervisor', '2026-12-12T00:00:00Z');
                INSERT INTO favorite_sessions VALUES ('codex', '01a00a59-sol', 'Sol', 'C:\\ws', 'Today', '2026-12-12T00:00:00Z');
                INSERT INTO shared_budgets VALUES ('reassessment', 'Reassessment', 1, 2);
                INSERT INTO conversation_messages (provider, native_session_id, slot_id, message_uid, role, author, content_md, seq_order, created_at, updated_at)
                VALUES ('codex', '01a00a59-sol', 'codex', 'uid-v4-1', 'agent', 'Codex', 'Persisted v4 message', 10, '2026-12-12T00:00:00Z', '2026-12-12T00:00:00Z');
                INSERT INTO governance_approvals (approval_id, action_kind, target_slot_id, scope, status, granted_by, created_at)
                VALUES ('apr-v4-keep', 'write_workspace_source', 'neon', 'task', 'approved', 'product_authority_ui', '2026-12-12T00:00:00Z');
                ",
            )
            .expect("seed v4 db");
        }

        {
            let store = StateStore::open_at(path.clone()).expect("migrate v4 -> v6");
            assert_eq!(store.schema_version().unwrap(), CURRENT_SCHEMA_VERSION);
            let slots = store.load_slots().unwrap();
            assert_eq!(slots.len(), 8);
            let codex = slots.iter().find(|s| s.slot_id == "codex").unwrap();
            assert_eq!(codex.selected_session_id, "01a00a59-sol");
            assert_eq!(codex.assigned_role, "chief_supervisor");
            let favs = store.load_favorites().unwrap();
            assert_eq!(favs.len(), 1);
            let budgets = store.load_budgets().unwrap();
            let ra = budgets.iter().find(|b| b.key == "reassessment").unwrap();
            assert_eq!(ra.used, 1, "Migration v4 -> v6 MUST preserve shared budget counters");
            let msgs = store
                .load_conversation_messages("codex", "01a00a59-sol", 50)
                .unwrap();
            assert_eq!(msgs.len(), 1);
            assert_eq!(msgs[0].content_md, "Persisted v4 message");
            let aprs = store.load_governance_approvals().unwrap();
            assert!(aprs.iter().any(|a| a.approval_id == "apr-v4-keep"));

            let ctrl = store.load_orchestration_control().unwrap();
            assert_eq!(ctrl.control_state, OrchestrationControlState::Idle);
            assert_eq!(ctrl.execution_mode, ExecutionMode::ManualTaskExecution);
        }

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn schema_v5_migrates_safely_to_v6_with_real_projects_and_app_settings() {
        let path = temp_db_path("migrate_v5_v6");
        {
            let conn = Connection::open(&path).expect("create v5 db");
            conn.execute_batch(
                "
                CREATE TABLE schema_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                CREATE TABLE agent_slots (
                    slot_id TEXT PRIMARY KEY,
                    provider TEXT NOT NULL,
                    selected_session_id TEXT NOT NULL DEFAULT '',
                    selected_session_title TEXT NOT NULL DEFAULT '',
                    requested_model TEXT NOT NULL DEFAULT '',
                    requested_effort TEXT NOT NULL DEFAULT '',
                    observed_model TEXT NOT NULL DEFAULT '',
                    observed_effort TEXT NOT NULL DEFAULT '',
                    workspace_path TEXT NOT NULL DEFAULT '',
                    session_generation INTEGER NOT NULL DEFAULT 0,
                    current_assignment TEXT NOT NULL DEFAULT '',
                    assigned_role TEXT NOT NULL DEFAULT '',
                    operation_state TEXT NOT NULL DEFAULT 'idle',
                    last_operation_id TEXT NOT NULL DEFAULT '',
                    updated_at TEXT NOT NULL
                );
                CREATE TABLE favorite_sessions (
                    provider TEXT NOT NULL,
                    session_id TEXT NOT NULL,
                    title TEXT NOT NULL DEFAULT '',
                    cwd TEXT NOT NULL DEFAULT '',
                    last_updated_at TEXT NOT NULL DEFAULT '',
                    starred_at TEXT NOT NULL,
                    PRIMARY KEY (provider, session_id)
                );
                CREATE TABLE shared_budgets (
                    budget_key TEXT PRIMARY KEY,
                    label TEXT NOT NULL,
                    used INTEGER NOT NULL DEFAULT 0,
                    max_limit INTEGER NOT NULL
                );
                CREATE TABLE orchestration_control (
                    id INTEGER PRIMARY KEY CHECK (id = 1),
                    control_state TEXT NOT NULL DEFAULT 'idle',
                    manual_pause_active INTEGER NOT NULL DEFAULT 0,
                    execution_mode TEXT NOT NULL DEFAULT 'selected_task_execution',
                    active_task_id TEXT NOT NULL DEFAULT 'WF-500',
                    active_execution_owner_slot TEXT NOT NULL DEFAULT '',
                    active_execution_op_id TEXT NOT NULL DEFAULT '',
                    flexible_context_state TEXT NOT NULL DEFAULT 'clean',
                    flexible_last_task_id TEXT NOT NULL DEFAULT '',
                    last_feedback TEXT NOT NULL DEFAULT 'v5 preserved',
                    updated_at TEXT NOT NULL
                );
                INSERT INTO schema_meta VALUES ('schema_version', '5');
                INSERT INTO agent_slots (slot_id, provider, selected_session_id, selected_session_title, requested_model, requested_effort, assigned_role, updated_at)
                VALUES ('neon', 'agy', 'neon-sess-5', 'Neon Batch A', 'gemini-4-neon', 'medium', 'senior_executor', '2026-12-12T00:00:00Z');
                INSERT INTO shared_budgets VALUES ('dynamic_replanning', 'Dynamic Replanning', 2, 3);
                INSERT INTO orchestration_control (id, control_state, manual_pause_active, execution_mode, active_task_id, last_feedback, updated_at)
                VALUES (1, 'paused', 1, 'selected_task', 'WF-500', 'v5 preserved', '2026-12-12T00:00:00Z');
                ",
            )
            .expect("seed v5 db");
        }

        let tmp_proj_dir = std::env::temp_dir().join(format!("bridge_v2_proj_{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&tmp_proj_dir).expect("mkdir temp project");

        {
            let store = StateStore::open_at(path.clone()).expect("migrate v5 -> v7");
            assert_eq!(store.schema_version().unwrap(), CURRENT_SCHEMA_VERSION);

            // Existing v5 rows preserved 100% intact
            let slots = store.load_slots().unwrap();
            let neon = slots.iter().find(|s| s.slot_id == "neon").unwrap();
            assert_eq!(neon.selected_session_id, "neon-sess-5");
            let budgets = store.load_budgets().unwrap();
            let dr = budgets.iter().find(|b| b.key == "dynamic_replanning").unwrap();
            assert_eq!(dr.used, 2);
            let ctrl = store.load_orchestration_control().unwrap();
            assert!(ctrl.manual_pause_active);
            assert_eq!(ctrl.execution_mode, ExecutionMode::SelectedTaskExecution);
            assert_eq!(ctrl.active_task_id, "WF-500");

            // Registered projects seeded ONLY with real existing paths — NEVER fake AI-Trader!
            let projects = store.load_registered_projects().unwrap();
            assert!(!projects.is_empty());
            for p in &projects {
                assert!(
                    !p.workspace_path.to_ascii_lowercase().contains("ai-trader"),
                    "Must NEVER seed fake D:\\Bridge\\Workspaces\\AI-Trader: {}",
                    p.workspace_path
                );
                assert!(
                    Path::new(&p.workspace_path).is_dir(),
                    "Seeded project path must exist on disk: {}",
                    p.workspace_path
                );
            }

            // Reject non-existent path
            let bad = store.register_project("Fake", r"D:\Bridge\Workspaces\Does-Not-Exist-99999", true);
            assert!(bad.is_err());

            // Register real project directory & select it
            let added = store
                .register_project("", &tmp_proj_dir.to_string_lossy(), true)
                .expect("register real temp dir");
            assert!(added.is_selected);
            assert!(!added.name.is_empty());

            // Duplicate directory registration rejected
            let dup = store.register_project("Dup", &tmp_proj_dir.to_string_lossy(), false);
            assert!(dup.is_err());

            // Modify app_settings and persist (Stage 1 default language is "vi")
            let mut settings = store.load_app_settings().unwrap();
            assert_eq!(settings.language, "vi");
            assert!(!settings.vcp_local_commit_enabled);
            settings.language = "en".into();
            settings.startup_behavior = "workflows".into();
            settings.keep_logs_days = "90d".into();
            settings.vcp_local_commit_enabled = true;
            settings.diagnostics_level = "verbose".into();
            store.save_app_settings(&settings).expect("save settings");
        }

        // Reopen store to verify selection & app_settings survive full app restart
        {
            let store = StateStore::open_at(path.clone()).expect("reopen v7");
            let projects = store.load_registered_projects().unwrap();
            let selected = projects.iter().find(|p| p.is_selected).expect("selected project");
            assert_eq!(
                selected.workspace_path,
                normalize_canonical_directory_path(&tmp_proj_dir.to_string_lossy()).unwrap()
            );

            let loaded_settings = store.load_app_settings().unwrap();
            assert_eq!(loaded_settings.language, "en");
            assert_eq!(loaded_settings.startup_behavior, "workflows");
            assert_eq!(loaded_settings.keep_logs_days, "90d");
            assert!(loaded_settings.vcp_local_commit_enabled);
            assert_eq!(loaded_settings.diagnostics_level, "verbose");

            // Reset to default restores safe defaults (language = "vi")
            let reset = store.reset_app_settings_to_default().expect("reset settings");
            assert_eq!(reset.language, "vi");
            assert_eq!(reset.startup_behavior, "restore");
            assert_eq!(reset.keep_logs_days, "30d");
            assert!(!reset.vcp_local_commit_enabled);
            assert_eq!(reset.diagnostics_level, "standard");

            // Cannot remove currently selected project; switching selection allows removal
            let active_id = selected.project_id.clone();
            assert!(store.remove_registered_project(&active_id).is_err());
            if let Some(other) = projects.iter().find(|p| p.project_id != active_id) {
                store.select_registered_project(&other.project_id).expect("switch project");
                store.remove_registered_project(&active_id).expect("remove non-active project");
            }
        }

        let _ = std::fs::remove_dir_all(&tmp_proj_dir);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn bridge_v2_db_path_override_and_notifications_lifecycle() {
        let base_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("mock_test_tmp");
        let _ = std::fs::create_dir_all(&base_dir);
        let mock_db = base_dir.join(format!("mock_bridge_{}.sqlite", Uuid::new_v4()));
        let prev_env = std::env::var("BRIDGE_V2_DB_PATH").ok();

        std::env::set_var("BRIDGE_V2_DB_PATH", mock_db.to_string_lossy().as_ref());
        assert_eq!(StateStore::default_db_path(), mock_db);
        if let Some(prev) = prev_env {
            std::env::set_var("BRIDGE_V2_DB_PATH", prev);
        } else {
            std::env::remove_var("BRIDGE_V2_DB_PATH");
        }

        let store = StateStore::open_at(mock_db.clone()).expect("open isolated mock db");

        // Quiet Hours cross-midnight window checks (23:00-07:00)
        let mut settings = store.load_app_settings().unwrap();
        assert!(!settings.quiet_hours_enabled);
        settings.quiet_hours_enabled = true;
        settings.quiet_hours_start = "23:00".to_string();
        settings.quiet_hours_end = "07:00".to_string();
        settings.quiet_hours_allow_n4 = true;
        assert!(is_quiet_hours_active(&settings, 23, 30));
        assert!(is_quiet_hours_active(&settings, 6, 59));
        assert!(!is_quiet_hours_active(&settings, 7, 0));
        assert!(!is_quiet_hours_active(&settings, 14, 0));
        assert!(!should_allow_notification_now(&settings, "N3", 23, 30));
        assert!(should_allow_notification_now(&settings, "N4", 23, 30));
        assert!(!should_allow_notification_now(&settings, "N0", 14, 0));

        // Notification CRUD + read vs resolved separation
        let n3 = NotificationRecord {
            id: "ntf-test-scope".to_string(),
            level: "N3".to_string(),
            category: "permission_request".to_string(),
            title: "Chờ duyệt mở rộng phạm vi".to_string(),
            body: "Thêm src/main/ipc/renderProjectVideo.test.ts".to_string(),
            detail_md: "Carbon phát hiện 94/95".to_string(),
            project_id: "vidisub".to_string(),
            task_id: "TASK-9E785D".to_string(),
            step_number: 4,
            operation_id: "op-1".to_string(),
            channel: "slot-4".to_string(),
            plan_uid: String::new(),
            cta_kind: "open_scope_expansion".to_string(),
            cta_label: "Xem và duyệt 1 tệp".to_string(),
            is_read: false,
            resolution_state: "pending".to_string(),
            unavailable_reason: String::new(),
            dedupe_key: "scope:TASK-9E785D".to_string(),
            created_at: Utc::now().to_rfc3339(),
            updated_at: Utc::now().to_rfc3339(),
        };
        store.upsert_notification(&n3).expect("upsert N3");
        assert_eq!(store.count_unread_and_action_notifications().unwrap(), (1, 1));

        // Reading does NOT clear resolution_state == "pending"!
        assert!(store.mark_notification_read("ntf-test-scope").unwrap());
        assert_eq!(store.count_unread_and_action_notifications().unwrap(), (0, 1));

        // Resolving from mobile/PC clears pending action count and sets exact source state
        let updated = store
            .resolve_notifications_by_target(
                "open_scope_expansion",
                "TASK-9E785D",
                "",
                "resolved_on_mobile",
            )
            .unwrap();
        assert_eq!(updated, 1);
        assert_eq!(store.count_unread_and_action_notifications().unwrap(), (0, 0));
        let loaded = store.load_notifications(10).unwrap();
        assert_eq!(loaded[0].resolution_state, "resolved_on_mobile");

        let _ = std::fs::remove_file(&mock_db);
        let _ = std::fs::remove_dir_all(&base_dir);
    }

    #[test]
    fn v31_migration_v9_to_v10_preserves_data_and_enforces_append_only() {
        let db = temp_db_path("v9_to_v10");
        {
            let conn = Connection::open(&db).expect("open v9");
            conn.execute_batch(
                "CREATE TABLE schema_meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
                 INSERT INTO schema_meta VALUES ('schema_version', '9');
                 CREATE TABLE notifications (
                     id TEXT PRIMARY KEY, level TEXT NOT NULL, category TEXT NOT NULL,
                     title TEXT NOT NULL, body TEXT NOT NULL, detail_md TEXT NOT NULL DEFAULT '',
                     project_id TEXT NOT NULL DEFAULT '', task_id TEXT NOT NULL DEFAULT '',
                     step_number INTEGER NOT NULL DEFAULT 0, operation_id TEXT NOT NULL DEFAULT '',
                     channel TEXT NOT NULL DEFAULT '', plan_uid TEXT NOT NULL DEFAULT '',
                     cta_kind TEXT NOT NULL DEFAULT '', cta_label TEXT NOT NULL DEFAULT '',
                     is_read INTEGER NOT NULL DEFAULT 0, resolution_state TEXT NOT NULL DEFAULT 'none',
                     unavailable_reason TEXT NOT NULL DEFAULT '', dedupe_key TEXT NOT NULL DEFAULT '',
                     created_at TEXT NOT NULL, updated_at TEXT NOT NULL
                 );
                 INSERT INTO notifications VALUES ('ntf-keep','N3','perm','Keep','Body','','p','T1',1,'op','c','','','','0','pending','','k','2026-12-19T00:00:00Z','2026-12-19T00:00:00Z');",
            )
            .expect("seed v9");
        }
        let store = StateStore::open_at(db.clone()).expect("migrate v9->v11");
        assert_eq!(store.schema_version().unwrap(), CURRENT_SCHEMA_VERSION);
        let ntfs = store.load_notifications(10).unwrap();
        assert_eq!(ntfs.len(), 1);
        assert_eq!(ntfs[0].id, "ntf-keep");

        // Domain revisions & command journal
        let (seq, rev) = store.v31_bump_domain_revision("workflow").unwrap();
        assert_eq!((seq, rev), (2, 2));
        store
            .v31_record_sync_command("CMD-1", "pc", "workflow", "completed", "{\"ok\":true}", seq, rev, 100)
            .unwrap();
        assert_eq!(
            store.v31_lookup_sync_command("CMD-1").unwrap().as_deref(),
            Some("{\"ok\":true}")
        );

        // Append-only evidence rejects duplicate primary key overwrite
        let ev = crate::orchestration::v31_hardening::EvidenceLedgerRecord {
            evidence_id: "EV-IMMUT-1".into(),
            workflow_id: "WF-209".into(),
            stage_id: "s1".into(),
            step_id: "1.1".into(),
            attempt_no: 1,
            operation_id: "OP-1".into(),
            agent: "Carbon".into(),
            plan_version: 1,
            kind: "log".into(),
            title: "verify.log".into(),
            source_digests: std::collections::BTreeMap::new(),
            content_ref: "ok".into(),
            created_at_ms: 123,
        };
        assert!(store.v31_append_evidence(&ev).is_ok());
        assert!(store.v31_append_evidence(&ev).is_err());

        // Commit journal dedupe by request_id OR candidate_fingerprint
        store
            .v31_insert_commit_journal("abc123", "WF-209", "CAND-1", "fp-1", "req-1", "PC", 999)
            .unwrap();
        assert_eq!(
            store.v31_find_commit_journal("req-DIFFERENT", "fp-1").unwrap().as_deref(),
            Some("abc123")
        );
        let _ = std::fs::remove_file(&db);
    }
}
