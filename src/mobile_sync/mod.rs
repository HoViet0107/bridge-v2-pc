//! Bridge V2 Stage M1 — Tailscale-Isolated Mobile Sync Daemon, One-Time QR/PIN Pairing,
//! Monotonic `seq_id` Ring Buffer, RFC 6455 WebSocket + SSE Push, `< 0.5s` `ntfy` Dispatcher,
//! and Complete 38-Action Bidirectional Command Router.
//!
//! Zero external crates added (`DEC-144`: `std::net::TcpListener`, pure-Rust SHA-1/Base64/QR-SVG,
//! existing `sha256_bytes`, `serde_json`, `uuid`, and `RuntimeManager`).

pub mod dto;
pub mod ntfy;
pub mod presence;
pub mod qr_svg;
pub mod tunnel;
pub mod ws;

#[cfg(test)]
mod tests;

use crate::adapters::ProviderKind;
use crate::governance::{
    paths_within_workspace, ApprovalActor, ApprovalCondition, ApprovalScope, ApprovalStatus,
};
use crate::markdown::MarkdownRenderCache;
use crate::orchestration::plan::{
    append_plan_mode_instruction_with_docs, extract_plan_from_markdown, WorkflowPlanProposal,
};
use crate::orchestration::workspace::sha256_bytes;
use crate::orchestration::ExecutionMode;
use crate::runtime::{RuntimeManager, RuntimeSnapshot, SlotId};
use crate::storage::{
    clamp_mobile_sync_port, clamp_shared_budget_limit, should_allow_notification_now,
    PairedMobileDevice, StateStore,
};
use chrono::{Local, Timelike, Utc};
use dto::{
    project_mobile_sync_state, MobileNotificationDto, MobileSyncEventDto, MobileSyncStateDto,
};
use ntfy::{build_ntfy_push_payload_with_target, send_ntfy_push};
use qr_svg::generate_qr_svg;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, VecDeque};
use std::hash::{Hash, Hasher};
use std::io::{Read, Write};
use std::net::{
    IpAddr, Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket,
};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use uuid::Uuid;
use ws::{
    compute_websocket_accept_key, read_ws_frame, write_ws_close, write_ws_ping, write_ws_pong,
    write_ws_text, WsFrame,
};

pub const PAIRING_TTL_MS: i64 = 5 * 60 * 1_000;
pub const MAX_PAIRING_FAILED_ATTEMPTS: u32 = 5;
pub const RING_BUFFER_CAPACITY: usize = 512;
pub const IDEMPOTENCY_CACHE_CAPACITY: usize = 512;

fn current_probe_epochs() -> (u64, u64, u64, u64) {
    (
        dto::disk_sha_completed_epoch(),
        crate::runtime::streamlined_wf::git_probe_completed_epoch(),
        crate::runtime::streamlined_wf::attachment_probe_completed_epoch(),
        crate::runtime::streamlined_wf::manual_refresh_epoch(),
    )
}

/// Keeps all notification/non-snapshot events and at most the latest 4 bare `"snapshot"` events
/// so catch-up frames never bloat with hundreds of redundant `"Runtime state updated"` entries.
fn compact_sync_events<I>(iter: I) -> Vec<MobileSyncEventDto>
where
    I: IntoIterator<Item = MobileSyncEventDto>,
{
    let mut rev_kept: Vec<MobileSyncEventDto> = Vec::new();
    let mut snapshot_count = 0usize;
    let items: Vec<MobileSyncEventDto> = iter.into_iter().collect();
    for ev in items.into_iter().rev() {
        if ev.notification.is_some() || ev.kind != "snapshot" {
            rev_kept.push(ev);
        } else if snapshot_count < 4 {
            snapshot_count += 1;
            rev_kept.push(ev);
        }
    }
    rev_kept.reverse();
    rev_kept
}

#[cfg(all(windows, not(test)))]
#[link(name = "kernel32")]
extern "system" {
    fn SetThreadExecutionState(es_flags: u32) -> u32;
}

/// Prevents Windows Modern Standby / Sleep from suspending the Bridge V2 daemon while Mobile Sync is enabled,
/// keeping CPU + Wi-Fi/Tailscale reachable over 5G while still allowing the laptop display to turn off normally.
fn apply_windows_mobile_awake_policy(keep_system_awake: bool) {
    #[cfg(all(windows, not(test)))]
    {
        const ES_CONTINUOUS: u32 = 0x8000_0000;
        const ES_SYSTEM_REQUIRED: u32 = 0x0000_0001;
        let flags = if keep_system_awake {
            ES_CONTINUOUS | ES_SYSTEM_REQUIRED
        } else {
            ES_CONTINUOUS
        };
        unsafe {
            let _ = SetThreadExecutionState(flags);
        }
    }
    #[cfg(not(all(windows, not(test))))]
    {
        let _ = keep_system_awake;
    }
}

/// Computes a lightweight fingerprint of all non-token-delta milestone fields in `RuntimeSnapshot`.
/// Whenever this fingerprint changes (e.g. turn completion, plan card arrival, task creation, step state change,
/// approval/ownership change, translation completion/error, settings/project change), WebSocket pushes immediately (`< 15ms`)!
/// During mid-stream token deltas where this fingerprint stays constant, WebSocket coalesces pushes at `1,000ms`.
fn compute_milestone_fingerprint(snap: &RuntimeSnapshot) -> u64 {
    let mut h = DefaultHasher::new();
    for sid in SlotId::ALL {
        let sv = snap.slot(sid);
        format!("{:?}", sv.connection_state).hash(&mut h);
        format!("{:?}", sv.operation_state).hash(&mut h);
        sv.active_session_id.hash(&mut h);
        sv.selected_session_id.hash(&mut h);
        sv.error.hash(&mut h);
        sv.history_loading.hash(&mut h);
        sv.history_has_more.hash(&mut h);
        sv.messages.len().hash(&mut h);
        for m in sv.messages.iter().rev().take(3) {
            m.id.hash(&mut h);
            m.sender_kind.hash(&mut h);
            m.status.hash(&mut h);
            m.streaming.hash(&mut h);
            if !m.streaming {
                m.body.len().hash(&mut h);
            }
        }
    }
    snap.quota_refreshing.hash(&mut h);
    snap.codex_env.refreshing_sessions.hash(&mut h);
    snap.agy_env.refreshing_sessions.hash(&mut h);
    snap.codex_env.discovered_sessions.len().hash(&mut h);
    snap.agy_env.discovered_sessions.len().hash(&mut h);
    snap.v31.next_context_seq.hash(&mut h);
    dto::mobile_history_window_bonus().hash(&mut h);
    let ctrl = &snap.orchestration.control;
    format!("{:?}", ctrl.control_state).hash(&mut h);
    format!("{:?}", ctrl.execution_mode).hash(&mut h);
    ctrl.manual_pause_active.hash(&mut h);
    ctrl.active_task_id.hash(&mut h);
    ctrl.active_execution_op_id.hash(&mut h);
    ctrl.last_feedback.hash(&mut h);
    snap.orch_busy_action.hash(&mut h);
    snap.codex_mediating_permission.hash(&mut h);
    snap.approving_plan_uids.len().hash(&mut h);

    snap.orchestration.tasks.len().hash(&mut h);
    for t in &snap.orchestration.tasks {
        t.task_id.hash(&mut h);
        format!("{:?}", t.state).hash(&mut h);
        t.technical_accepted.hash(&mut h);
        t.user_accepted.hash(&mut h);
        t.reassessment_required.hash(&mut h);
        t.reassessment_completed.hash(&mut h);
        t.consecutive_revision_failures.hash(&mut h);
        t.blocker_reason.hash(&mut h);
    }
    snap.orchestration.operations.len().hash(&mut h);
    for op in &snap.orchestration.operations {
        op.operation_id.hash(&mut h);
        format!("{:?}", op.state).hash(&mut h);
        op.stop_confirmed.hash(&mut h);
        op.blocker_reason.hash(&mut h);
        op.evidence_summary.len().hash(&mut h);
    }
    snap.governance.approvals.len().hash(&mut h);
    for ap in &snap.governance.approvals {
        ap.approval_id.hash(&mut h);
        ap.status.as_str().hash(&mut h);
    }
    snap.governance.ownerships.len().hash(&mut h);
    for own in &snap.governance.ownerships {
        own.ownership_id.hash(&mut h);
        own.state.label().hash(&mut h);
    }
    for b in &snap.budgets {
        b.used.hash(&mut h);
        b.limit.hash(&mut h);
    }
    snap.translations.len().hash(&mut h);
    snap.translating_keys.len().hash(&mut h);
    snap.translation_errors.len().hash(&mut h);
    snap.artifacts_registry.len().hash(&mut h);
    snap.registered_projects.len().hash(&mut h);
    for p in &snap.registered_projects {
        if p.is_selected {
            p.project_id.hash(&mut h);
            p.workspace_path.hash(&mut h);
        }
    }
    snap.app_settings.language.hash(&mut h);
    snap.app_settings.vcp_local_commit_enabled.hash(&mut h);
    snap.app_settings.mobile_ntfy_enabled.hash(&mut h);
    snap.app_settings.mobile_ntfy_topic.hash(&mut h);
    // Include V3.1 authoritative domain state so every permission/proposal/quality/recovery/commit
    // update pushes over WebSocket immediately (<15ms) instead of waiting for 1s coalesce!
    snap.v31.grants.len().hash(&mut h);
    for g in snap.v31.grants.iter().take(16) {
        g.grant_id.hash(&mut h);
        format!("{:?}", g.status).hash(&mut h);
        g.expires_at_ms.hash(&mut h);
    }
    snap.v31.permission_requests.len().hash(&mut h);
    for pr in snap.v31.permission_requests.iter().take(16) {
        pr.request_id.hash(&mut h);
        pr.status.hash(&mut h);
        pr.grant_id.hash(&mut h);
        pr.approved_files.len().hash(&mut h);
    }
    snap.v31.codex_proposals.len().hash(&mut h);
    for cp in snap.v31.codex_proposals.iter().take(12) {
        cp.proposal_id.hash(&mut h);
        cp.status.hash(&mut h);
        cp.selected_option_id.hash(&mut h);
    }
    snap.v31.quality_reports.len().hash(&mut h);
    for qr in snap.v31.quality_reports.iter().take(12) {
        qr.report_id.hash(&mut h);
        qr.verdict.as_key().hash(&mut h);
        qr.needs_reverify.hash(&mut h);
    }
    snap.v31.recovery_sessions.len().hash(&mut h);
    for rs in snap.v31.recovery_sessions.iter().take(12) {
        rs.recovery_session_id.hash(&mut h);
        rs.status.hash(&mut h);
        rs.returned_evidence_id.hash(&mut h);
        rs.progress_summary.len().hash(&mut h);
    }
    snap.v31.evidence_ledger.len().hash(&mut h);
    snap.v31.open_defects.len().hash(&mut h);
    snap.v31.commit_candidates.len().hash(&mut h);
    for (k, v) in &snap.v31.commit_candidates {
        k.hash(&mut h);
        v.status.hash(&mut h);
        v.last_commit_hash.hash(&mut h);
    }
    snap.v31.code_preservation.len().hash(&mut h);
    for (k, v) in &snap.v31.code_preservation {
        k.hash(&mut h);
        v.label_vi().hash(&mut h);
    }
    if let Some(ref ans) = snap.v31.last_flowcard_answer {
        ans.created_at_ms.hash(&mut h);
        ans.verdict.hash(&mut h);
    }
    snap.v31.last_mode_suggestion.map(|m| m.as_str()).hash(&mut h);
    snap.streamlined.codex_explanations.len().hash(&mut h);
    for (k, v) in &snap.streamlined.codex_explanations {
        k.hash(&mut h);
        v.len().hash(&mut h);
    }
    snap.streamlined.forward_replans.len().hash(&mut h);
    for (k, v) in &snap.streamlined.forward_replans {
        k.hash(&mut h);
        v.new_total_steps.hash(&mut h);
    }
    snap.streamlined.committed_hashes.len().hash(&mut h);
    for (k, v) in &snap.streamlined.committed_hashes {
        k.hash(&mut h);
        v.hash(&mut h);
    }
    snap.streamlined.dismissed_commits.len().hash(&mut h);
    snap.streamlined.dismissed_replans.len().hash(&mut h);
    snap.streamlined.light_analyses.len().hash(&mut h);
    for (k, v) in &snap.streamlined.light_analyses {
        k.hash(&mut h);
        v.status.hash(&mut h);
        v.analysis_vi.len().hash(&mut h);
        v.updated_at_label.hash(&mut h);
    }
    snap.streamlined.workflow_acceptances.len().hash(&mut h);
    for (k, v) in &snap.streamlined.workflow_acceptances {
        k.hash(&mut h);
        v.status.hash(&mut h);
        v.selected_video_id.hash(&mut h);
        v.progress_line.hash(&mut h);
        v.verdict_summary_vi.len().hash(&mut h);
        v.report_markdown.len().hash(&mut h);
        v.evidence_files_count.hash(&mut h);
        v.updated_at_label.hash(&mut h);
    }
    snap.streamlined.rejected_permissions.len().hash(&mut h);
    for (k, v) in &snap.streamlined.rejected_permissions {
        k.hash(&mut h);
        v.rejected_items_summary.len().hash(&mut h);
        v.rejected_at_ms.hash(&mut h);
    }
    h.finish()
}

/// Strict Tailscale CGNAT (`100.64.0.0/10`), Tailscale IPv6 ULA (`fd7a:115c:a1e0::/48`),
/// and Local Loopback (`127.0.0.0/8`, `::1`) peer IP firewall (`Stage M1 §2.2`).
///
/// Hard-rejects LAN Wi-Fi (`192.168.x.x`, `10.x.x.x`, `172.16-31.x.x`) and public WAN IPs.
pub fn is_allowed_mobile_peer_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            if v4.is_loopback() {
                return true;
            }
            let oct = v4.octets();
            // Tailscale CGNAT 100.64.0.0/10 => 100.64.0.0 ..= 100.127.255.255
            oct[0] == 100 && (oct[1] & 0xC0) == 64
        }
        IpAddr::V6(v6) => {
            if v6.is_loopback() {
                return true;
            }
            if let Some(mapped_v4) = v6.to_ipv4_mapped() {
                return is_allowed_mobile_peer_ip(IpAddr::V4(mapped_v4));
            }
            let seg = v6.segments();
            // Tailscale ULA IPv6 fd7a:115c:a1e0::/48
            seg[0] == 0xfd7a && seg[1] == 0x115c && seg[2] == 0xa1e0
        }
    }
}

/// Zero-subprocess `< 0.1ms` Tailscale IPv4 interface discovery via UDP routing table probe
/// toward Tailscale Quad100 (`100.100.100.100:80`) with pure-`std` `getaddrinfo(hostname)` fallback
/// when third-party Windows WFP drivers (e.g. Kaspersky `klwtp`) block unbound UDP `connect`.
pub fn detect_tailscale_ipv4() -> Option<Ipv4Addr> {
    if let Ok(sock) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)) {
        if sock.connect((Ipv4Addr::new(100, 100, 100, 100), 80)).is_ok() {
            if let Ok(local) = sock.local_addr() {
                if let IpAddr::V4(v4) = local.ip() {
                    let oct = v4.octets();
                    if oct[0] == 100 && (oct[1] & 0xC0) == 64 {
                        return Some(v4);
                    }
                }
            }
        }
    }
    let host = detect_pc_hostname();
    if let Ok(addrs) = (host.as_str(), 0u16).to_socket_addrs() {
        for sa in addrs {
            if let IpAddr::V4(v4) = sa.ip() {
                let oct = v4.octets();
                if oct[0] == 100 && (oct[1] & 0xC0) == 64 {
                    return Some(v4);
                }
            }
        }
    }
    None
}

pub fn detect_pc_hostname() -> String {
    std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Bridge-PC".to_string())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

#[derive(Debug, Clone)]
pub struct EphemeralPairingSession {
    pub nonce: String,
    pub pin_digits: String,
    pub pin_display: String,
    pub expires_at_ms: i64,
    pub failed_attempts: u32,
}

impl EphemeralPairingSession {
    pub fn generate_new() -> Self {
        let nonce = Uuid::new_v4().simple().to_string();
        let rand_u = Uuid::new_v4();
        let b = rand_u.as_bytes();
        let raw_num = u32::from_le_bytes([b[0], b[1], b[2], b[3]]) % 1_000_000;
        let pin_digits = format!("{:06}", raw_num);
        let pin_display = format!("{}-{}", &pin_digits[0..3], &pin_digits[3..6]);
        let expires_at_ms = Utc::now().timestamp_millis() + PAIRING_TTL_MS;
        Self {
            nonce,
            pin_digits,
            pin_display,
            expires_at_ms,
            failed_attempts: 0,
        }
    }

    pub fn is_expired(&self, now_ms: i64) -> bool {
        now_ms >= self.expires_at_ms
    }

    pub fn is_locked(&self) -> bool {
        self.failed_attempts >= MAX_PAIRING_FAILED_ATTEMPTS
    }

    pub fn pairing_uri(&self, host: &str, port: u16, pc_name: &str) -> String {
        let encoded_pc = url_encode_component(pc_name);
        format!(
            "bridgemobile://pair?host={}&port={}&nonce={}&pin={}&pc={}",
            host, port, self.nonce, self.pin_digits, encoded_pc
        )
    }

    /// Compact Cloudflare Quick Tunnel pairing URI kept strictly `<= 225` bytes (`qr_svg.rs` max is `271` bytes).
    /// `discovery_topic` and `discovery_server` are delivered after TLS authentication in `POST /api/v1/pair`.
    pub fn pairing_uri_cloudflare(&self, cf_host: &str, pc_name: &str, tunnel_key: &str) -> String {
        let safe_pc: String = pc_name
            .chars()
            .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | ' ' | '.'))
            .take(16)
            .collect();
        let encoded_pc = url_encode_component(if safe_pc.trim().is_empty() {
            "Bridge-PC"
        } else {
            safe_pc.trim()
        });
        format!(
            "bridgemobile://pair?m=cf&host={}&port=443&nonce={}&pin={}&pc={}&tk={}",
            cf_host.trim(),
            self.nonce,
            self.pin_digits,
            encoded_pc,
            tunnel_key.trim()
        )
    }
}

pub fn is_cloudflare_proxied_request(headers: &HashMap<String, String>) -> bool {
    headers.contains_key("cf-ray")
        || headers.contains_key("cf-connecting-ip")
        || headers.contains_key("cf-ew-via")
        || headers
            .get("host")
            .is_some_and(|h| h.to_ascii_lowercase().contains(".trycloudflare.com"))
}

/// Validates browser `Origin` header against the strict Bridge V2 Web PWA allowlist.
/// - Absent/empty `Origin` (native iOS Swift app, curl, Rust tests) returns `Ok(None)`.
/// - Allowed origins (`https://hoviet0107.github.io`, localhost, loopback, Tailscale CGNAT,
///   same-host `.trycloudflare.com`) return `Ok(Some(origin))`.
/// - Disallowed third-party origins return `Err(origin)` to block CSWSH/CSRF.
pub fn resolve_allowed_browser_origin(
    headers: &HashMap<String, String>,
) -> Result<Option<String>, String> {
    let Some(raw) = headers.get("origin") else {
        return Ok(None);
    };
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return Ok(None);
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower == "https://hoviet0107.github.io" {
        return Ok(Some(trimmed.to_string()));
    }
    let (scheme, rest) = if let Some(r) = lower.strip_prefix("https://") {
        ("https", r)
    } else if let Some(r) = lower.strip_prefix("http://") {
        ("http", r)
    } else {
        return Err(trimmed.to_string());
    };
    if rest.contains('/') || rest.contains('?') || rest.contains('#') || rest.contains('@') {
        return Err(trimmed.to_string());
    }
    let host_only = match rest.split_once(':') {
        Some((h, port_str)) => {
            if port_str.is_empty() || !port_str.bytes().all(|b| b.is_ascii_digit()) {
                return Err(trimmed.to_string());
            }
            if port_str.parse::<u16>().is_err() {
                return Err(trimmed.to_string());
            }
            h
        }
        None => rest,
    };
    if host_only == "localhost" {
        return Ok(Some(trimmed.to_string()));
    }
    if scheme == "http" {
        if let Ok(ip) = host_only.parse::<IpAddr>() {
            if is_allowed_mobile_peer_ip(ip) {
                return Ok(Some(trimmed.to_string()));
            }
        }
    }
    if scheme == "https" && host_only.ends_with(".trycloudflare.com") {
        if tunnel::is_safe_tunnel_hostname(host_only) {
            if let Some(req_host) = headers.get("host") {
                let req_host_only = req_host
                    .trim()
                    .to_ascii_lowercase()
                    .split(':')
                    .next()
                    .unwrap_or("")
                    .to_string();
                if req_host_only == host_only {
                    return Ok(Some(trimmed.to_string()));
                }
            }
        }
    }
    Err(trimmed.to_string())
}

fn has_web_pwa_paired_device(devices: &[PairedMobileDevice]) -> bool {
    devices.iter().any(|d| {
        let low = d.device_name.to_ascii_lowercase();
        low.contains("web") || low.contains("pwa")
    })
}

fn url_encode_component(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for b in raw.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.') {
            out.push(b as char);
        } else {
            use std::fmt::Write;
            let _ = write!(out, "%{:02X}", b);
        }
    }
    out
}

fn url_decode_component(raw: &str) -> String {
    let bytes = raw.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else if bytes[i] == b'%' && i + 2 < bytes.len() {
            let hi = (bytes[i + 1] as char).to_digit(16);
            let lo = (bytes[i + 2] as char).to_digit(16);
            if let (Some(h), Some(l)) = (hi, lo) {
                out.push(((h << 4) | l) as u8);
                i += 3;
                continue;
            }
            out.push(bytes[i]);
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).to_string()
}

/// Lightweight immutable UI projection of the mobile daemon status for PC `Settings -> 2. Kết nối`.
#[derive(Debug, Clone)]
pub struct MobileSyncUiProjection {
    pub listening: bool,
    #[allow(dead_code)]
    pub bound_port: u16,
    pub tailscale_ip: String,
    pub endpoint_display: String,
    pub pin_display: String,
    pub pairing_locked: bool,
    pub pairing_uri: String,
    pub qr_svg: String,
    pub paired_count: usize,
    pub paired_summary: String,
    pub bind_error: String,
    pub sync_mode: String,
    pub cloudflare_host: String,
    pub cloudflare_status: String,
    pub cloudflare_error: String,
    pub cloudflared_installed: bool,
    pub web_pc_id: String,
    pub web_password_enabled: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct MobileCommandOutcome {
    pub ok: bool,
    pub client_action_id: String,
    pub message: String,
    pub server_boot_id: String,
    pub seq_id: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub artifact_content_md: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub data: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none", serialize_with = "serialize_opt_arc_dto")]
    pub state: Option<Arc<MobileSyncStateDto>>,
}

fn serialize_opt_arc_dto<S>(
    val: &Option<Arc<MobileSyncStateDto>>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    match val {
        Some(arc_dto) => arc_dto.as_ref().serialize(serializer),
        None => serializer.serialize_none(),
    }
}

struct HubState {
    seq_id: u64,
    milestone_fingerprint: u64,
    milestone_seq: u64,
    latest_snap: Arc<RuntimeSnapshot>,
    last_probe_epochs: (u64, u64, u64, u64),
    last_codex_harvest_key: (usize, u64, bool),
    latest_dto: Arc<MobileSyncStateDto>,
    dto_dirty: bool,
    events: VecDeque<MobileSyncEventDto>,
    paired_devices: Vec<PairedMobileDevice>,
    pairing: EphemeralPairingSession,
    cached_qr_uri: String,
    cached_qr_svg: String,
    tailscale_ip: String,
    listening: bool,
    bound_port: u16,
    ephemeral_port_bound: bool,
    bind_error: String,
    sync_mode: String,
    cloudflare_host: String,
    cloudflare_status: String,
    cloudflare_error: String,
    cloudflared_installed: bool,
    idempotency_order: VecDeque<String>,
    idempotency_map: HashMap<String, MobileCommandOutcome>,
    known_plan_proposals: HashMap<String, WorkflowPlanProposal>,
    seen_translation_errors: HashMap<String, String>,
    domain_revisions: std::collections::BTreeMap<String, u64>,
    sync_hub: crate::orchestration::v31_hardening::SyncHubState,
    web_pass_failed_attempts: u32,
    web_pass_locked_until_ms: i64,
}

struct ActiveDaemonInstance {
    port: u16,
    tailscale_ip: String,
    shutdown: Arc<AtomicBool>,
    bound_addrs: Vec<SocketAddr>,
    client_streams: Arc<Mutex<Vec<TcpStream>>>,
    accept_threads: Vec<JoinHandle<()>>,
}

impl ActiveDaemonInstance {
    fn stop(&mut self, condvar: &Condvar) {
        // M-AUD-11: Signal shutdown + notify Condvar FIRST so any parked WebSocket/SSE push thread wakes in < 1ms!
        self.shutdown.store(true, Ordering::SeqCst);
        condvar.notify_all();
        if let Ok(mut clients) = self.client_streams.lock() {
            for s in clients.drain(..) {
                let _ = s.shutdown(Shutdown::Both);
            }
        }
        for addr in &self.bound_addrs {
            let _ = TcpStream::connect_timeout(addr, Duration::from_millis(40));
        }
        for jh in self.accept_threads.drain(..) {
            let _ = jh.join();
        }
    }
}

/// Central Stage M1 controller managing the Tailscale/Loopback HTTP + RFC 6455 WebSocket + SSE listener,
/// `seq_id` ring buffer, QR/PIN pairing, paired device persistence, and `< 0.5s` `ntfy` push notifications.
pub struct MobileSyncController {
    runtime: Arc<RuntimeManager>,
    store: StateStore,
    state_db_path: String,
    pc_name: String,
    server_boot_id: String,
    plan_cache: Mutex<MarkdownRenderCache>,
    hub: Mutex<HubState>,
    condvar: Condvar,
    reconcile_lock: Mutex<()>,
    reconcile_scheduled: AtomicBool,
    daemon: Mutex<Option<ActiveDaemonInstance>>,
    tunnel_supervisor: Mutex<Option<tunnel::CloudflaredSupervisor>>,
    on_ui_refresh: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    presence: Arc<presence::PresenceAndNotificationRouter>,
    #[cfg(test)]
    test_tailscale_ip: Mutex<Option<Option<Ipv4Addr>>>,
    #[cfg(test)]
    test_cloudflared_bin: Mutex<Option<PathBuf>>,
}

impl MobileSyncController {
    pub fn new(
        runtime: Arc<RuntimeManager>,
        store: StateStore,
        state_db_path: String,
    ) -> Arc<Self> {
        dto::reset_mobile_history_window_bonus();
        let initial_snap = runtime.snapshot_arc();
        let codex_msgs = &initial_snap.slot(SlotId::Codex).messages;
        let initial_harvest_key = (
            codex_msgs.len(),
            codex_msgs.last().map(|m| m.id).unwrap_or(0),
            codex_msgs.last().is_some_and(|m| m.streaming),
        );
        let paired = store.load_paired_mobile_devices().unwrap_or_default();
        let pc_name = detect_pc_hostname();
        let server_boot_id = format!("boot_{}", &Uuid::new_v4().simple().to_string()[..12]);
        let ts_ip = detect_tailscale_ipv4()
            .map(|ip| ip.to_string())
            .unwrap_or_default();
        let plan_cache = Mutex::new(MarkdownRenderCache::default());
        let initial_fp = compute_milestone_fingerprint(&initial_snap);
        let mut initial_plans = HashMap::new();
        Self::harvest_plan_proposals_into(&initial_snap, &mut initial_plans);
        let mut initial_revs = std::collections::BTreeMap::new();
        for d in ["workflow", "chat", "grants", "artifacts", "commit", "quality"] {
            initial_revs.insert(
                d.to_string(),
                store.v31_get_domain_revision(d).unwrap_or(1),
            );
        }
        let mut initial_dto_val = project_mobile_sync_state(
            &server_boot_id,
            1,
            &pc_name,
            &ts_ip,
            &state_db_path,
            &paired,
            &initial_snap,
            &plan_cache,
        );
        initial_dto_val.domain_revisions = initial_revs.clone();
        let initial_dto = Arc::new(initial_dto_val);
        let pairing = EphemeralPairingSession::generate_new();
        let host_for_qr = if ts_ip.is_empty() {
            "127.0.0.1"
        } else {
            ts_ip.as_str()
        };
        let port = clamp_mobile_sync_port(initial_snap.app_settings.mobile_sync_port);
        let init_mode = crate::storage::sanitize_mobile_sync_mode(&initial_snap.app_settings.mobile_sync_mode);
        let init_cf_installed = tunnel::find_cloudflared_binary().is_some();
        let uri = pairing.pairing_uri(host_for_qr, port, &pc_name);
        let svg = generate_qr_svg(&uri).unwrap_or_default();

        let ctrl = Arc::new(Self {
            runtime,
            store,
            state_db_path,
            pc_name,
            server_boot_id,
            plan_cache,
            hub: Mutex::new(HubState {
                seq_id: 1,
                milestone_fingerprint: initial_fp,
                milestone_seq: 1,
                latest_snap: Arc::clone(&initial_snap),
                last_probe_epochs: current_probe_epochs(),
                last_codex_harvest_key: initial_harvest_key,
                latest_dto: initial_dto,
                dto_dirty: false,
                events: VecDeque::with_capacity(RING_BUFFER_CAPACITY),
                paired_devices: paired,
                pairing,
                cached_qr_uri: uri,
                cached_qr_svg: svg,
                tailscale_ip: ts_ip,
                listening: false,
                bound_port: port,
                ephemeral_port_bound: false,
                bind_error: String::new(),
                sync_mode: init_mode,
                cloudflare_host: String::new(),
                cloudflare_status: if init_cf_installed { "idle".into() } else { "missing".into() },
                cloudflare_error: String::new(),
                cloudflared_installed: init_cf_installed,
                idempotency_order: VecDeque::with_capacity(IDEMPOTENCY_CACHE_CAPACITY),
                idempotency_map: HashMap::with_capacity(IDEMPOTENCY_CACHE_CAPACITY),
                known_plan_proposals: initial_plans,
                seen_translation_errors: initial_snap.translation_errors.clone(),
                domain_revisions: initial_revs.clone(),
                sync_hub: crate::orchestration::v31_hardening::SyncHubState {
                    server_seq: 1,
                    domain_revisions: initial_revs,
                    command_journal: HashMap::new(),
                    device_views: HashMap::new(),
                },
                web_pass_failed_attempts: 0,
                web_pass_locked_until_ms: 0,
            }),
            condvar: Condvar::new(),
            reconcile_lock: Mutex::new(()),
            reconcile_scheduled: AtomicBool::new(false),
            daemon: Mutex::new(None),
            tunnel_supervisor: Mutex::new(None),
            on_ui_refresh: Mutex::new(None),
            presence: Arc::new(presence::PresenceAndNotificationRouter::new()),
            #[cfg(test)]
            test_tailscale_ip: Mutex::new(None),
            #[cfg(test)]
            test_cloudflared_bin: Mutex::new(None),
        });

        if initial_snap.app_settings.mobile_sync_enabled {
            let _ = ctrl.reconcile_listener_with_settings(
                true,
                initial_snap.app_settings.mobile_sync_port,
            );
        }

        ctrl
    }

    pub fn set_on_ui_refresh(&self, cb: Arc<dyn Fn() + Send + Sync>) {
        *self.on_ui_refresh.lock().unwrap() = Some(cb);
    }

    pub fn presence_router(&self) -> Arc<presence::PresenceAndNotificationRouter> {
        Arc::clone(&self.presence)
    }

    fn resolve_web_dist_dir() -> Option<PathBuf> {
        if let Ok(custom) = std::env::var("BRIDGE_WEB_DIST_DIR") {
            let p = PathBuf::from(custom.trim());
            if p.join("index.html").is_file() {
                return Some(p);
            }
        }
        if let Ok(exe) = std::env::current_exe() {
            if let Some(dir) = exe.parent() {
                let candidate = dir.join("web_dist");
                if candidate.join("index.html").is_file() {
                    return Some(candidate);
                }
            }
        }
        None
    }

    fn try_serve_static_web(&self, stream: &mut TcpStream, req_path: &str) -> bool {
        let Some(root) = Self::resolve_web_dist_dir() else {
            return false;
        };
        let Ok(canon_root) = std::fs::canonicalize(&root) else {
            return false;
        };
        let rel = req_path.trim_start_matches('/');
        let rel = if rel.is_empty() { "index.html" } else { rel };
        if rel.contains("..") || rel.contains('\\') || rel.contains(':') {
            return false;
        }
        let target = root.join(rel);
        let chosen = if target.is_file() {
            target
        } else if !rel.contains('.') {
            root.join("index.html")
        } else {
            return false;
        };
        let Ok(canon_file) = std::fs::canonicalize(&chosen) else {
            return false;
        };
        if !canon_file.starts_with(&canon_root) || !canon_file.is_file() {
            return false;
        }
        let Ok(bytes) = std::fs::read(&canon_file) else {
            return false;
        };
        let mime = match canon_file
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase()
            .as_str()
        {
            "html" => "text/html; charset=utf-8",
            "js" | "mjs" => "application/javascript; charset=utf-8",
            "css" => "text/css; charset=utf-8",
            "json" | "webmanifest" => "application/json; charset=utf-8",
            "svg" => "image/svg+xml",
            "png" => "image/png",
            "jpg" | "jpeg" => "image/jpeg",
            "webp" => "image/webp",
            "ico" => "image/x-icon",
            "woff2" => "font/woff2",
            _ => "application/octet-stream",
        };
        let header = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nX-Content-Type-Options: nosniff\r\nCache-Control: {}\r\nConnection: close\r\n\r\n",
            mime,
            bytes.len(),
            if rel == "index.html" || rel == "sw.js" {
                "no-cache"
            } else {
                "public, max-age=3600"
            }
        );
        let _ = stream.write_all(header.as_bytes());
        let _ = stream.write_all(&bytes);
        let _ = stream.flush();
        true
    }

    fn notify_pc_ui(&self) {
        let cb_opt = self.on_ui_refresh.lock().unwrap().clone();
        if let Some(cb) = cb_opt {
            cb();
        }
    }

    #[cfg(test)]
    pub fn set_test_tailscale_ip(&self, val: Option<Ipv4Addr>) {
        *self.test_tailscale_ip.lock().unwrap() = Some(val);
    }

    #[cfg(test)]
    pub fn set_test_cloudflared_bin(&self, bin: Option<PathBuf>) {
        *self.test_cloudflared_bin.lock().unwrap() = bin;
    }

    fn effective_tailscale_ipv4(&self) -> Option<Ipv4Addr> {
        #[cfg(test)]
        if let Some(override_val) = *self.test_tailscale_ip.lock().unwrap() {
            return override_val;
        }
        detect_tailscale_ipv4()
    }

    fn effective_cloudflared_mock_bin(&self) -> Option<PathBuf> {
        #[cfg(test)]
        {
            return self.test_cloudflared_bin.lock().unwrap().clone();
        }
        #[cfg(not(test))]
        {
            None
        }
    }

    /// Starts, stops, or rebinds the embedded TCP listener when `mobile_sync_enabled` or `mobile_sync_port` changes.
    /// Serialized by `reconcile_lock` (lock order: `reconcile_lock` -> `daemon` -> `tunnel_supervisor` -> `hub`).
    pub fn reconcile_listener_with_settings(
        self: &Arc<Self>,
        enabled: bool,
        requested_port: u16,
    ) -> Result<u16, String> {
        let _reconcile_guard = self.reconcile_lock.lock().unwrap();
        let port = if requested_port == 0 {
            0
        } else {
            clamp_mobile_sync_port(requested_port)
        };
        let detected_ts = self.effective_tailscale_ipv4();
        let ts_str = detected_ts.map(|ip| ip.to_string()).unwrap_or_default();
        let sync_mode = {
            let h = self.hub.lock().unwrap();
            crate::storage::sanitize_mobile_sync_mode(&h.latest_snap.app_settings.mobile_sync_mode)
        };
        let cf_installed =
            self.effective_cloudflared_mock_bin().is_some() || tunnel::find_cloudflared_binary().is_some();

        let mut daemon_guard = self.daemon.lock().unwrap();
        if !enabled {
            apply_windows_mobile_awake_policy(false);
            self.stop_tunnel_supervisor();
            if let Some(mut running) = daemon_guard.take() {
                running.stop(&self.condvar);
            }
            {
                let mut h = self.hub.lock().unwrap();
                h.listening = false;
                h.ephemeral_port_bound = false;
                h.tailscale_ip = ts_str;
                h.sync_mode = sync_mode;
                h.cloudflare_host.clear();
                h.cloudflare_error.clear();
                h.cloudflare_status = if cf_installed {
                    "idle".into()
                } else {
                    "missing".into()
                };
                h.cloudflared_installed = cf_installed;
                h.bind_error.clear();
                Self::refresh_qr_cache_locked(&mut h, &self.pc_name);
            }
            self.condvar.notify_all();
            self.notify_pc_ui();
            return Ok(port);
        }

        if let Some(ref running) = *daemon_guard {
            if port != 0 && running.port == port && running.tailscale_ip == ts_str {
                let run_port = running.port;
                let prev_mode = {
                    let mut h = self.hub.lock().unwrap();
                    let pm = h.sync_mode.clone();
                    h.sync_mode = sync_mode.clone();
                    h.cloudflared_installed = cf_installed;
                    pm
                };
                drop(daemon_guard);
                let need_cf_reconcile = prev_mode != sync_mode
                    || (sync_mode == "cloudflare"
                        && self.tunnel_supervisor.lock().unwrap().is_none());
                if need_cf_reconcile {
                    self.reconcile_tunnel_supervisor(run_port, &sync_mode);
                    let mut h = self.hub.lock().unwrap();
                    Self::refresh_qr_cache_locked(&mut h, &self.pc_name);
                    drop(h);
                    self.notify_pc_ui();
                }
                return Ok(run_port);
            }
        }
        // Only tear down an active Cloudflare Tunnel when leaving cloudflare mode or changing port.
        // Turning Tailscale VPN on/off MUST NOT interrupt a working Cloudflare Tunnel!
        let must_stop_tunnel_before_rebind = sync_mode != "cloudflare"
            || self
                .tunnel_supervisor
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|s| port != 0 && s.port != port);
        if must_stop_tunnel_before_rebind {
            self.stop_tunnel_supervisor();
        }
        if let Some(mut old) = daemon_guard.take() {
            old.stop(&self.condvar);
        }

        // Bind strictly to Loopback 127.0.0.1:<port> AND (if active) Tailscale 100.x.y.z:<port> — NEVER 0.0.0.0!
        let lo_listener = match TcpListener::bind((Ipv4Addr::LOCALHOST, port)) {
            Ok(l) => l,
            Err(e) => {
                self.stop_tunnel_supervisor();
                let err_msg = format!("Không thể mở cổng {}: {}", port, e);
                {
                    let mut h = self.hub.lock().unwrap();
                    h.listening = false;
                    h.tailscale_ip = ts_str;
                    h.cloudflare_host.clear();
                    h.bind_error = err_msg.clone();
                }
                self.notify_pc_ui();
                return Err(err_msg);
            }
        };
        let actual_port = lo_listener
            .local_addr()
            .map(|a| a.port())
            .unwrap_or(port);

        let mut listeners = vec![lo_listener];
        if let Some(ts_ip) = detected_ts {
            if let Ok(ts_listener) = TcpListener::bind((ts_ip, actual_port)) {
                listeners.push(ts_listener);
            }
        }

        let shutdown = Arc::new(AtomicBool::new(false));
        let client_streams: Arc<Mutex<Vec<TcpStream>>> = Arc::new(Mutex::new(Vec::new()));
        let mut bound_addrs = Vec::with_capacity(listeners.len());
        let mut accept_threads = Vec::with_capacity(listeners.len());

        for listener in listeners {
            if let Ok(addr) = listener.local_addr() {
                bound_addrs.push(addr);
            }
            let ctrl_clone = Arc::clone(self);
            let sd_clone = Arc::clone(&shutdown);
            let clients_clone = Arc::clone(&client_streams);
            let jh = std::thread::Builder::new()
                .name("bridge-mobile-accept".into())
                .spawn(move || {
                    Self::accept_loop(ctrl_clone, listener, sd_clone, clients_clone);
                })
                .map_err(|e| format!("Failed spawning mobile accept thread: {}", e))?;
            accept_threads.push(jh);
        }

        *daemon_guard = Some(ActiveDaemonInstance {
            port: actual_port,
            tailscale_ip: ts_str.clone(),
            shutdown,
            bound_addrs,
            client_streams,
            accept_threads,
        });

        {
            let mut h = self.hub.lock().unwrap();
            h.listening = true;
            h.bound_port = actual_port;
            h.ephemeral_port_bound = requested_port == 0;
            h.tailscale_ip = ts_str;
            h.sync_mode = sync_mode.clone();
            h.cloudflared_installed = cf_installed;
            h.bind_error.clear();
            if h.pairing.is_expired(Utc::now().timestamp_millis()) || h.pairing.is_locked() {
                h.pairing = EphemeralPairingSession::generate_new();
            }
            Self::refresh_qr_cache_locked(&mut h, &self.pc_name);
        }
        drop(daemon_guard);
        self.reconcile_tunnel_supervisor(actual_port, &sync_mode);
        apply_windows_mobile_awake_policy(true);
        self.condvar.notify_all();
        self.notify_pc_ui();
        Ok(actual_port)
    }

    fn stop_tunnel_supervisor(&self) {
        if let Ok(mut tg) = self.tunnel_supervisor.lock() {
            if let Some(mut sup) = tg.take() {
                sup.stop();
            }
        }
    }

    pub fn publish_current_discovery(&self, explicit_host: Option<&str>) {
        let (server, disc_topic, tunnel_key, pass_topic, pass_btun_key, host, boot_id) = {
            let h = self.hub.lock().unwrap();
            let host_str = explicit_host
                .map(ToString::to_string)
                .unwrap_or_else(|| h.cloudflare_host.clone());
            (
                h.latest_snap.app_settings.mobile_ntfy_server.clone(),
                h.latest_snap.app_settings.mobile_discovery_topic.clone(),
                h.latest_snap.app_settings.mobile_tunnel_key.clone(),
                h.latest_snap.app_settings.mobile_web_pass_topic.clone(),
                h.latest_snap.app_settings.mobile_web_pass_btun_key.clone(),
                host_str,
                self.server_boot_id.clone(),
            )
        };
        if host.trim().is_empty() {
            return;
        }
        let rec = tunnel::DiscoveryRecord {
            v: 1,
            host,
            scheme: "https".to_string(),
            port: 443,
            ts: Utc::now().timestamp(),
            boot: boot_id,
        };
        let handle = self.runtime.tokio_handle();
        if !disc_topic.trim().is_empty() && tunnel_key.trim().len() >= 16 {
            if let Ok(envelope) = tunnel::encrypt_discovery_record(&tunnel_key, &rec) {
                let srv = server.clone();
                handle.spawn(async move {
                    let _ = ntfy::publish_silent_discovery(srv, disc_topic, envelope).await;
                });
            }
        }
        if !pass_topic.trim().is_empty() && pass_btun_key.trim().len() >= 32 {
            if let Ok(envelope) = tunnel::encrypt_discovery_record(&pass_btun_key, &rec) {
                let srv = server;
                handle.spawn(async move {
                    let _ = ntfy::publish_silent_discovery(srv, pass_topic, envelope).await;
                });
            }
        }
    }

    pub fn reset_web_password_lockout(&self) {
        let mut h = self.hub.lock().unwrap();
        h.web_pass_failed_attempts = 0;
        h.web_pass_locked_until_ms = 0;
    }

    fn reconcile_tunnel_supervisor(self: &Arc<Self>, actual_port: u16, sync_mode: &str) {
        if sync_mode != "cloudflare" {
            self.stop_tunnel_supervisor();
            let mut h = self.hub.lock().unwrap();
            h.cloudflare_host.clear();
            h.cloudflare_error.clear();
            h.cloudflare_status = if tunnel::find_cloudflared_binary().is_some() {
                "idle".into()
            } else {
                "missing".into()
            };
            Self::refresh_qr_cache_locked(&mut h, &self.pc_name);
            return;
        }

        let mock_bin = self.effective_cloudflared_mock_bin();
        let cf_installed = mock_bin.is_some() || tunnel::find_cloudflared_binary().is_some();
        if !cf_installed {
            self.stop_tunnel_supervisor();
            let mut h = self.hub.lock().unwrap();
            h.cloudflared_installed = false;
            h.cloudflare_host.clear();
            h.cloudflare_status = "missing".into();
            h.cloudflare_error = "Chưa cài cloudflared trên máy tính Windows.".into();
            Self::refresh_qr_cache_locked(&mut h, &self.pc_name);
            return;
        }

        let mut tg = self.tunnel_supervisor.lock().unwrap();
        if let Some(ref existing) = *tg {
            if existing.port == actual_port {
                return;
            }
        }
        if let Some(mut old) = tg.take() {
            old.stop();
        }
        let ctrl_status = Arc::clone(self);
        let ctrl_hb = Arc::clone(self);
        let sup = tunnel::CloudflaredSupervisor::start(
            actual_port,
            mock_bin,
            move |status, maybe_host, maybe_err| {
                {
                    let mut h = ctrl_status.hub.lock().unwrap();
                    h.cloudflare_status = status.to_string();
                    h.cloudflared_installed = status != "missing";
                    if let Some(host) = maybe_host {
                        h.cloudflare_host = host;
                        h.cloudflare_error.clear();
                    } else if matches!(status, "missing" | "error" | "restarting" | "rate_limited") {
                        h.cloudflare_host.clear();
                    }
                    if let Some(err) = maybe_err {
                        h.cloudflare_error = err;
                    }
                    Self::refresh_qr_cache_locked(&mut h, &ctrl_status.pc_name);
                }
                ctrl_status.notify_pc_ui();
            },
            move |host| {
                ctrl_hb.publish_current_discovery(Some(host));
            },
        );
        *tg = Some(sup);
    }

    /// 1-click install/verify `cloudflared.exe` and restart Cloudflare Quick Tunnel if enabled.
    pub fn install_and_restart_cloudflared(self: &Arc<Self>) -> Result<String, String> {
        let bin = tunnel::install_or_verify_cloudflared()?;
        let (enabled, want_port) = {
            let mut h = self.hub.lock().unwrap();
            h.cloudflared_installed = true;
            h.cloudflare_error.clear();
            if h.cloudflare_status == "missing" {
                h.cloudflare_status = "idle".into();
            }
            (
                h.latest_snap.app_settings.mobile_sync_enabled,
                clamp_mobile_sync_port(h.latest_snap.app_settings.mobile_sync_port),
            )
        };
        if enabled {
            {
                let _reconcile_guard = self.reconcile_lock.lock().unwrap();
                self.stop_tunnel_supervisor();
            }
            let _ = self.reconcile_listener_with_settings(true, want_port);
        }
        self.notify_pc_ui();
        Ok(format!("Đã sẵn sàng cloudflared: {}", bin.display()))
    }

    pub fn shutdown(&self) {
        apply_windows_mobile_awake_policy(false);
        self.stop_tunnel_supervisor();
        if let Ok(mut h) = self.hub.lock() {
            h.listening = false;
            h.cloudflare_host.clear();
        }
        self.condvar.notify_all();
        if let Ok(mut dg) = self.daemon.lock() {
            if let Some(mut running) = dg.take() {
                running.stop(&self.condvar);
            }
        }
        self.condvar.notify_all();
    }

    #[allow(dead_code)]
    pub fn bound_port(&self) -> u16 {
        self.hub.lock().unwrap().bound_port
    }

    pub fn regenerate_pairing_session(&self) -> MobileSyncUiProjection {
        {
            let mut h = self.hub.lock().unwrap();
            if let Some(ip) = detect_tailscale_ipv4() {
                h.tailscale_ip = ip.to_string();
            }
            h.pairing = EphemeralPairingSession::generate_new();
            Self::refresh_qr_cache_locked(&mut h, &self.pc_name);
        }
        self.ui_projection(true)
    }

    pub fn revoke_all_devices(&self) -> Result<usize, String> {
        self.store.save_paired_mobile_devices(&[])?;
        let new_tk = crate::storage::generate_random_tunnel_key();
        let new_disc = crate::storage::generate_random_discovery_topic();
        let _ = self.runtime.update_app_setting("mobile_tunnel_key", &new_tk);
        let _ = self
            .runtime
            .update_app_setting("mobile_discovery_topic", &new_disc);
        let (removed, has_cf_host) = {
            let mut h = self.hub.lock().unwrap();
            let count = h.paired_devices.len();
            h.paired_devices.clear();
            let mut next_snap = (*h.latest_snap).clone();
            next_snap.app_settings.mobile_tunnel_key = new_tk;
            next_snap.app_settings.mobile_discovery_topic = new_disc;
            h.latest_snap = Arc::new(next_snap);
            h.pairing = EphemeralPairingSession::generate_new();
            Self::refresh_qr_cache_locked(&mut h, &self.pc_name);
            Self::bump_seq_locked(
                &mut h,
                &self.server_boot_id,
                &self.pc_name,
                &self.state_db_path,
                &self.plan_cache,
                "devices_revoked",
                "Revoked all paired mobile devices",
                None,
                true,
            );
            (count, !h.cloudflare_host.is_empty())
        };
        if has_cf_host {
            self.publish_current_discovery(None);
        }
        // Immediately disconnect any active WebSocket/SSE client streams
        if let Ok(dg) = self.daemon.lock() {
            if let Some(ref running) = *dg {
                if let Ok(mut streams) = running.client_streams.lock() {
                    for s in streams.drain(..) {
                        let _ = s.shutdown(Shutdown::Both);
                    }
                }
            }
        }
        self.condvar.notify_all();
        self.notify_pc_ui();
        Ok(removed)
    }

    pub fn revoke_self_device(&self, target_device_id: &str) -> Result<usize, String> {
        let (kept, removed) = {
            let h = self.hub.lock().unwrap();
            let mut kept_vec = Vec::new();
            let mut rem = 0usize;
            for d in &h.paired_devices {
                if d.device_id == target_device_id {
                    rem += 1;
                } else {
                    kept_vec.push(d.clone());
                }
            }
            (kept_vec, rem)
        };
        self.store.save_paired_mobile_devices(&kept)?;
        {
            let mut h = self.hub.lock().unwrap();
            h.paired_devices = kept;
            Self::bump_seq_locked(
                &mut h,
                &self.server_boot_id,
                &self.pc_name,
                &self.state_db_path,
                &self.plan_cache,
                "device_unpaired_self",
                "Device unpaired itself from Bridge V2",
                None,
                true,
            );
        }
        self.condvar.notify_all();
        self.notify_pc_ui();
        Ok(removed)
    }

    pub fn revoke_other_devices(&self, keep_device_id: &str) -> Result<usize, String> {
        let (kept, removed) = {
            let h = self.hub.lock().unwrap();
            let mut kept_vec = Vec::new();
            let mut rem = 0usize;
            for d in &h.paired_devices {
                if d.device_id == keep_device_id {
                    kept_vec.push(d.clone());
                } else {
                    rem += 1;
                }
            }
            (kept_vec, rem)
        };
        self.store.save_paired_mobile_devices(&kept)?;
        {
            let mut h = self.hub.lock().unwrap();
            h.paired_devices = kept;
            Self::bump_seq_locked(
                &mut h,
                &self.server_boot_id,
                &self.pc_name,
                &self.state_db_path,
                &self.plan_cache,
                "devices_revoked_others",
                "Revoked other paired mobile devices",
                None,
                true,
            );
        }
        self.condvar.notify_all();
        self.notify_pc_ui();
        Ok(removed)
    }

    fn harvest_plan_proposals_into(
        snap: &RuntimeSnapshot,
        known_plans: &mut HashMap<String, WorkflowPlanProposal>,
    ) {
        let (_pid, _pname, ws) = Self::active_project_and_ws(snap);
        for m in snap.slot(SlotId::Codex).messages.iter().rev().take(120) {
            if m.sender_kind == "agent" && !m.streaming && m.body.contains("bridge-plan") {
                if let (_, Some(p)) = extract_plan_from_markdown(&m.body, &ws) {
                    if !p.plan_uid.is_empty() {
                        known_plans.insert(p.plan_uid.clone(), p);
                    }
                }
            }
        }
        if known_plans.len() > 256 {
            let keys_to_remove: Vec<String> = known_plans.keys().take(known_plans.len() - 256).cloned().collect();
            for k in keys_to_remove {
                known_plans.remove(&k);
            }
        }
    }

    pub fn notify_async_error(&self, action_label: &str, err: String) {
        let mut h = self.hub.lock().unwrap();
        if !h.latest_snap.app_settings.notifications_enabled {
            return;
        }
        let vi = !h
            .latest_snap
            .app_settings
            .language
            .trim()
            .eq_ignore_ascii_case("en");
        let title = if vi {
            format!("Không thực hiện được: {}", action_label)
        } else {
            format!("Action failed: {}", action_label)
        };
        let friendly_body = if vi {
            "Thao tác chưa hoàn tất. Mở ứng dụng để xem chi tiết kỹ thuật và thử lại.".to_string()
        } else {
            err
        };
        let notif = MobileNotificationDto {
            tone: "red".to_string(),
            title: title.clone(),
            body: friendly_body,
            target_page: 1,
            target_slot: -1,
            target_task_id: h.latest_snap.orchestration.control.active_task_id.clone(),
            target_turn_id: String::new(),
            target_plan_uid: String::new(),
            allow_sound_and_lockscreen: false,
        };
        Self::bump_seq_locked(
            &mut h,
            &self.server_boot_id,
            &self.pc_name,
            &self.state_db_path,
            &self.plan_cache,
            "notification",
            &title,
            Some(notif),
            true,
        );
        h.milestone_seq = h.seq_id;
        drop(h);
        self.condvar.notify_all();
    }

    /// Ingests a newly emitted `RuntimeSnapshot` (and any `NotificationTracker` events),
    /// increments monotonic `seq_id`, wakes live WebSocket/SSE mobile watchers, reconciles listener
    /// settings if `mobile_sync_enabled`/`mobile_sync_port` changed, and dispatches `< 0.5s` `ntfy` push!
    #[allow(dead_code)]
    pub fn on_runtime_snapshot(
        self: &Arc<Self>,
        snap: RuntimeSnapshot,
        notifications: &[MobileNotificationDto],
    ) {
        self.on_runtime_snapshot_arc(Arc::new(snap), notifications);
    }

    pub fn on_runtime_snapshot_arc(
        self: &Arc<Self>,
        snap: Arc<RuntimeSnapshot>,
        notifications: &[MobileNotificationDto],
    ) {
        let want_enabled = snap.app_settings.mobile_sync_enabled;
        let want_port = clamp_mobile_sync_port(snap.app_settings.mobile_sync_port);
        let want_mode = crate::storage::sanitize_mobile_sync_mode(&snap.app_settings.mobile_sync_mode);
        let ntfy_enabled = snap.app_settings.mobile_ntfy_enabled;
        let ntfy_server = snap.app_settings.mobile_ntfy_server.clone();
        let ntfy_topic = snap.app_settings.mobile_ntfy_topic.clone();
        let ntfy_settings = snap.app_settings.clone();
        let vi = !snap.app_settings.language.trim().eq_ignore_ascii_case("en");
        let next_fp = compute_milestone_fingerprint(&snap);
        let cur_epochs = current_probe_epochs();

        let (need_reconcile, new_seq, prefer_web_pwa) = {
            let mut h = self.hub.lock().unwrap();
            let port_changed =
                h.listening && !h.ephemeral_port_bound && h.bound_port != want_port;
            let mode_changed = h.sync_mode != want_mode;
            let state_changed = h.listening != want_enabled || port_changed || mode_changed;

            // Fast-path dedup: skip identical Arc snapshot + unchanged probe epochs with zero notifications
            if notifications.is_empty()
                && !state_changed
                && Arc::ptr_eq(&h.latest_snap, &snap)
                && cur_epochs == h.last_probe_epochs
                && h.seen_translation_errors == snap.translation_errors
            {
                return;
            }
            h.last_probe_epochs = cur_epochs;

            // Translation errors are shown inline on the translate button (never pushed as notification bell spam).
            let all_notifs: Vec<MobileNotificationDto> = notifications.to_vec();
            h.seen_translation_errors = snap.translation_errors.clone();
            let codex_msgs = &snap.slot(SlotId::Codex).messages;
            let next_harvest_key = (
                codex_msgs.len(),
                codex_msgs.last().map(|m| m.id).unwrap_or(0),
                codex_msgs.last().is_some_and(|m| m.streaming),
            );
            if next_harvest_key != h.last_codex_harvest_key {
                h.last_codex_harvest_key = next_harvest_key;
                Self::harvest_plan_proposals_into(&snap, &mut h.known_plan_proposals);
            }

            let is_milestone = next_fp != h.milestone_fingerprint || !all_notifs.is_empty();
            let is_active_flow = snap.orchestration.control.active_execution_op_id.is_some()
                || SlotId::ALL.iter().any(|&sid| {
                    matches!(
                        snap.slot(sid).operation_state,
                        crate::adapters::SlotOperationState::Sending
                            | crate::adapters::SlotOperationState::Cancelling
                    )
                });
            h.milestone_fingerprint = next_fp;
            h.latest_snap = snap;

            // Completion-driven (milestone-only) sync: during mid-stream token deltas with no milestone
            // or notification, store the latest snapshot silently without bumping `seq_id` or waking WS.
            if all_notifs.is_empty() && !is_milestone && !state_changed && is_active_flow {
                return;
            }

            if all_notifs.is_empty() {
                // M-AUD-10: Zero-overhead lazy fast-path! Defer `project_mobile_sync_state` when Mobile Sync
                // is disabled, or when 0 phones are paired, or during rapid streaming (materialized lazily in `build_sync_payload`)!
                Self::bump_seq_locked(
                    &mut h,
                    &self.server_boot_id,
                    &self.pc_name,
                    &self.state_db_path,
                    &self.plan_cache,
                    "snapshot",
                    "Runtime state updated",
                    None,
                    true,
                );
            } else {
                let lazy = (!want_enabled && !h.listening) || h.paired_devices.is_empty();
                for n in &all_notifs {
                    Self::bump_seq_locked(
                        &mut h,
                        &self.server_boot_id,
                        &self.pc_name,
                        &self.state_db_path,
                        &self.plan_cache,
                        "notification",
                        &n.title,
                        Some(n.clone()),
                        lazy,
                    );
                }
            }
            if is_milestone {
                h.milestone_seq = h.seq_id;
            }
            (state_changed, h.seq_id, has_web_pwa_paired_device(&h.paired_devices))
        };
        self.condvar.notify_all();

        if need_reconcile {
            if !self.reconcile_scheduled.swap(true, Ordering::SeqCst) {
                let ctrl = Arc::clone(self);
                std::thread::spawn(move || loop {
                    ctrl.reconcile_scheduled.store(false, Ordering::SeqCst);
                    let (en, p) = {
                        let h = ctrl.hub.lock().unwrap();
                        (
                            h.latest_snap.app_settings.mobile_sync_enabled,
                            clamp_mobile_sync_port(h.latest_snap.app_settings.mobile_sync_port),
                        )
                    };
                    let _ = ctrl.reconcile_listener_with_settings(en, p);
                    if !ctrl.reconcile_scheduled.load(Ordering::SeqCst) {
                        break;
                    }
                });
            }
        }

        if ntfy_enabled && !ntfy_topic.trim().is_empty() && !notifications.is_empty() {
            let handle = self.runtime.tokio_handle();
            let local_now = Local::now();
            let now_ms = Utc::now().timestamp_millis();
            for n in notifications {
                // Mục 3: Only user-awaited results or action-needed alerts may wake lock screen / ntfy!
                // Progress, auto-retries, and autonomous Agent loops remain silent in-app only.
                if !n.allow_sound_and_lockscreen {
                    continue;
                }
                // V4.0 §14: Centralized presence routing — suppress external push/sound if PC or Web is active!
                let dedupe_key = format!("ntfy:{}:{}:{}:{}", n.target_task_id, n.target_plan_uid, n.tone, n.title);
                let route = self.presence.route_notification(&dedupe_key, &dedupe_key, now_ms, true);
                if route.suppress_external_push {
                    continue;
                }
                let ntfy_level = if n.tone == "red" {
                    "N4"
                } else if n.tone == "amber" || !n.target_plan_uid.is_empty() || n.target_page == 1 {
                    "N3"
                } else {
                    "N2"
                };
                if !should_allow_notification_now(
                    &ntfy_settings,
                    ntfy_level,
                    local_now.hour(),
                    local_now.minute(),
                ) {
                    continue;
                }
                let payload = build_ntfy_push_payload_with_target(
                    &ntfy_topic,
                    &n.tone,
                    &n.title,
                    &n.body,
                    n.target_page,
                    n.target_slot,
                    &n.target_task_id,
                    &n.target_plan_uid,
                    new_seq,
                    vi,
                    prefer_web_pwa,
                );
                let srv = ntfy_server.clone();
                handle.spawn(async move {
                    let _ = send_ntfy_push(srv, payload).await;
                });
            }
        }
    }

    /// Triggers an immediate `< 0.5s` test push notification to the configured `ntfy` server & topic.
    pub fn send_test_mobile_push(&self) -> Result<(), String> {
        let (srv, topic, seq, vi, prefer_web_pwa) = {
            let h = self.hub.lock().unwrap();
            let cfg = &h.latest_snap.app_settings;
            (
                cfg.mobile_ntfy_server.clone(),
                cfg.mobile_ntfy_topic.clone(),
                h.seq_id,
                !cfg.language.trim().eq_ignore_ascii_case("en"),
                has_web_pwa_paired_device(&h.paired_devices),
            )
        };
        if topic.trim().is_empty() {
            return Err(if vi {
                "Chưa có Topic ntfy — hãy nhập hoặc tạo Topic mới.".to_string()
            } else {
                "Missing ntfy topic — enter or generate a topic first.".to_string()
            });
        }
        let title = if vi {
            "Bridge V2 · Thông báo đẩy iPhone (< 0,5s)"
        } else {
            "Bridge V2 · iPhone Instant Push (< 0.5s)"
        };
        let body = if vi {
            format!(
                "Kết nối đẩy từ máy tính {} hoạt động tốt! Chạm để mở ứng dụng Bridge Mobile.",
                self.pc_name
            )
        } else {
            format!(
                "Push delivery from {} is active! Tap to open Bridge Mobile.",
                self.pc_name
            )
        };
        let payload = build_ntfy_push_payload_with_target(&topic, "green", title, &body, 0, -1, "", "", seq, vi, prefer_web_pwa);
        let handle = self.runtime.tokio_handle();
        handle.spawn(async move {
            let _ = send_ntfy_push(srv, payload).await;
        });
        Ok(())
    }

    /// Pure in-memory projection for PC `Settings -> 2. Kết nối` (`0` disk I/O, cached QR SVG!).
    pub fn ui_projection(&self, vi: bool) -> MobileSyncUiProjection {
        let mut h = self.hub.lock().unwrap();
        let now_ms = Utc::now().timestamp_millis();
        if h.pairing.is_expired(now_ms) && !h.pairing.is_locked() {
            h.pairing = EphemeralPairingSession::generate_new();
            Self::refresh_qr_cache_locked(&mut h, &self.pc_name);
        }
        let endpoint_display = if !h.listening {
            if !h.bind_error.is_empty() {
                h.bind_error.clone()
            } else if vi {
                "Đang tắt (Mặc định an toàn)".to_string()
            } else {
                "Disabled (Off by default)".to_string()
            }
        } else if h.sync_mode == "cloudflare" {
            if !h.cloudflare_host.is_empty() {
                format!("https://{} (Không cần VPN)", h.cloudflare_host)
            } else if h.cloudflare_status == "missing" || !h.cloudflared_installed {
                if vi {
                    "Chưa cài cloudflared — bấm 'Cài / Kiểm tra'".to_string()
                } else {
                    "cloudflared missing — click 'Install / Check'".to_string()
                }
            } else if !h.cloudflare_error.is_empty() {
                h.cloudflare_error.clone()
            } else if vi {
                "Đang mở Cloudflare Tunnel...".to_string()
            } else {
                "Starting Cloudflare Tunnel...".to_string()
            }
        } else if !h.tailscale_ip.is_empty() {
            format!("{}:{} (Tailscale + 127.0.0.1)", h.tailscale_ip, h.bound_port)
        } else if vi {
            format!("127.0.0.1:{} (Chưa phát hiện IP Tailscale 100.x)", h.bound_port)
        } else {
            format!("127.0.0.1:{} (Tailscale 100.x not detected)", h.bound_port)
        };

        let paired_summary = if h.paired_devices.is_empty() {
            if vi {
                "Chưa có iPhone nào ghép đôi".to_string()
            } else {
                "No paired iPhone devices".to_string()
            }
        } else {
            let names: Vec<&str> = h
                .paired_devices
                .iter()
                .map(|d| d.device_name.as_str())
                .collect();
            if vi {
                format!("{} thiết bị: {}", h.paired_devices.len(), names.join(", "))
            } else {
                format!("{} device(s): {}", h.paired_devices.len(), names.join(", "))
            }
        };

        MobileSyncUiProjection {
            listening: h.listening,
            bound_port: h.bound_port,
            tailscale_ip: h.tailscale_ip.clone(),
            endpoint_display,
            pin_display: h.pairing.pin_display.clone(),
            pairing_locked: h.pairing.is_locked(),
            pairing_uri: h.cached_qr_uri.clone(),
            qr_svg: h.cached_qr_svg.clone(),
            paired_count: h.paired_devices.len(),
            paired_summary,
            bind_error: h.bind_error.clone(),
            sync_mode: h.sync_mode.clone(),
            cloudflare_host: h.cloudflare_host.clone(),
            cloudflare_status: h.cloudflare_status.clone(),
            cloudflare_error: h.cloudflare_error.clone(),
            cloudflared_installed: h.cloudflared_installed,
            web_pc_id: h.latest_snap.app_settings.mobile_web_pc_id.clone(),
            web_password_enabled: !h
                .latest_snap
                .app_settings
                .mobile_web_pass_proof_sha256
                .trim()
                .is_empty()
                && !h
                    .latest_snap
                    .app_settings
                    .mobile_web_pass_topic
                    .trim()
                    .is_empty(),
        }
    }

    fn refresh_qr_cache_locked(h: &mut HubState, pc_name: &str) {
        let uri = if h.sync_mode == "cloudflare" && !h.cloudflare_host.is_empty() {
            h.pairing.pairing_uri_cloudflare(
                &h.cloudflare_host,
                pc_name,
                &h.latest_snap.app_settings.mobile_tunnel_key,
            )
        } else {
            let host = if h.tailscale_ip.is_empty() {
                "127.0.0.1"
            } else {
                h.tailscale_ip.as_str()
            };
            h.pairing.pairing_uri(host, h.bound_port, pc_name)
        };
        if h.cached_qr_uri != uri || h.cached_qr_svg.is_empty() {
            if let Ok(svg) = generate_qr_svg(&uri) {
                h.cached_qr_svg = svg;
                h.cached_qr_uri = uri;
            }
        }
    }

    fn ensure_latest_dto_locked(
        h: &mut HubState,
        server_boot_id: &str,
        pc_name: &str,
        state_db_path: &str,
        plan_cache: &Mutex<MarkdownRenderCache>,
    ) {
        if h.dto_dirty || h.latest_dto.seq_id != h.seq_id {
            let mut dto = project_mobile_sync_state(
                server_boot_id,
                h.seq_id,
                pc_name,
                &h.tailscale_ip,
                state_db_path,
                &h.paired_devices,
                &h.latest_snap,
                plan_cache,
            );
            dto.domain_revisions = h.domain_revisions.clone();
            h.latest_dto = Arc::new(dto);
            h.dto_dirty = false;
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn bump_seq_locked(
        h: &mut HubState,
        server_boot_id: &str,
        pc_name: &str,
        state_db_path: &str,
        plan_cache: &Mutex<MarkdownRenderCache>,
        kind: &str,
        summary: &str,
        notification: Option<MobileNotificationDto>,
        defer_dto_projection: bool,
    ) {
        h.seq_id = h.seq_id.saturating_add(1);
        let next_seq = h.seq_id;
        if defer_dto_projection {
            h.dto_dirty = true;
        } else {
            let mut dto = project_mobile_sync_state(
                server_boot_id,
                next_seq,
                pc_name,
                &h.tailscale_ip,
                state_db_path,
                &h.paired_devices,
                &h.latest_snap,
                plan_cache,
            );
            dto.domain_revisions = h.domain_revisions.clone();
            h.latest_dto = Arc::new(dto);
            h.dto_dirty = false;
        }
        if h.events.len() >= RING_BUFFER_CAPACITY {
            h.events.pop_front();
        }
        let (tone, title, body, target_page, target_slot) = match &notification {
            Some(n) => (
                n.tone.clone(),
                n.title.clone(),
                n.body.clone(),
                n.target_page,
                n.target_slot,
            ),
            None => (
                "blue".to_string(),
                summary.to_string(),
                String::new(),
                -1,
                -1,
            ),
        };
        h.events.push_back(MobileSyncEventDto {
            seq_id: next_seq,
            timestamp_ms: Utc::now().timestamp_millis(),
            kind: kind.to_string(),
            summary: summary.to_string(),
            tone,
            title,
            body,
            target_page,
            target_slot,
            notification,
        });
    }

    fn accept_loop(
        ctrl: Arc<Self>,
        listener: TcpListener,
        shutdown: Arc<AtomicBool>,
        client_streams: Arc<Mutex<Vec<TcpStream>>>,
    ) {
        while !shutdown.load(Ordering::SeqCst) {
            let (mut stream, peer_addr) = match listener.accept() {
                Ok(pair) => pair,
                Err(_) => {
                    if shutdown.load(Ordering::SeqCst) {
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(20));
                    continue;
                }
            };
            if shutdown.load(Ordering::SeqCst) {
                let _ = stream.shutdown(Shutdown::Both);
                break;
            }
            if !is_allowed_mobile_peer_ip(peer_addr.ip()) {
                let _ = write_http_json(
                    &mut stream,
                    403,
                    "Forbidden",
                    &json!({
                        "ok": false,
                        "error": "forbidden_ip",
                        "message": "Bridge V2 Mobile Sync accepts Tailscale (100.64.0.0/10) and Loopback connections only."
                    }),
                    None,
                );
                let _ = stream.shutdown(Shutdown::Both);
                continue;
            }

            let ctrl_conn = Arc::clone(&ctrl);
            let sd_conn = Arc::clone(&shutdown);
            let clients_for_long_lived = Arc::clone(&client_streams);
            std::thread::spawn(move || {
                ctrl_conn.handle_connection(stream, sd_conn, clients_for_long_lived);
            });
        }
    }

    fn authenticate_token(&self, raw_token: &str) -> Option<String> {
        let trimmed = raw_token.trim();
        if trimmed.is_empty() {
            return None;
        }
        let candidate_hash = sha256_bytes(trimmed.as_bytes());
        let mut h = self.hub.lock().unwrap();
        for dev in &mut h.paired_devices {
            if constant_time_eq(dev.token_sha256.as_bytes(), candidate_hash.as_bytes()) {
                dev.last_seen_at = Utc::now().to_rfc3339();
                return Some(dev.device_id.clone());
            }
        }
        None
    }

    fn is_device_still_paired(&self, device_id: &str) -> bool {
        let h = self.hub.lock().unwrap();
        h.paired_devices.iter().any(|d| d.device_id == device_id)
    }

    fn build_sync_payload(
        &self,
        since_seq: u64,
        client_boot_id: Option<&str>,
        force_full: bool,
    ) -> (
        u64,
        bool,
        bool,
        Vec<MobileSyncEventDto>,
        Option<Arc<MobileSyncStateDto>>,
    ) {
        let mut h = self.hub.lock().unwrap();
        let cur = h.seq_id;
        let boot_mismatch = client_boot_id
            .map(str::trim)
            .filter(|b| !b.is_empty())
            .is_some_and(|b| b != self.server_boot_id);
        let seq_ahead_of_server = since_seq > cur;

        if !force_full && !boot_mismatch && !seq_ahead_of_server && since_seq == cur && cur > 0 {
            return (cur, true, false, Vec::new(), None);
        }
        Self::ensure_latest_dto_locked(
            &mut h,
            &self.server_boot_id,
            &self.pc_name,
            &self.state_db_path,
            &self.plan_cache,
        );
        if !force_full && !boot_mismatch && !seq_ahead_of_server && since_seq > 0 && since_seq < cur {
            let oldest_seq = h.events.front().map(|e| e.seq_id).unwrap_or(cur + 1);
            if oldest_seq <= since_seq + 1 {
                let missed = compact_sync_events(
                    h.events
                        .iter()
                        .filter(|e| e.seq_id > since_seq)
                        .cloned(),
                );
                return (cur, false, false, missed, Some(Arc::clone(&h.latest_dto)));
            }
        }
        let recent = compact_sync_events(h.events.iter().rev().take(64).rev().cloned());
        (cur, false, true, recent, Some(Arc::clone(&h.latest_dto)))
    }

    fn handle_connection(
        self: Arc<Self>,
        mut stream: TcpStream,
        shutdown: Arc<AtomicBool>,
        client_streams: Arc<Mutex<Vec<TcpStream>>>,
    ) {
        let _ = stream.set_read_timeout(Some(Duration::from_secs(8)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(8)));
        let _ = stream.set_nodelay(true);

        let req = match read_http_request(&mut stream) {
            Ok(r) => r,
            Err(_) => {
                let _ = stream.shutdown(Shutdown::Both);
                return;
            }
        };

        // Strict browser Origin allowlist check BEFORE preflight, Tunnel Key, or WebSocket upgrade
        let cors_origin = match resolve_allowed_browser_origin(&req.headers) {
            Ok(opt) => opt,
            Err(bad_origin) => {
                let _ = write_http_json(
                    &mut stream,
                    403,
                    "Forbidden",
                    &json!({
                        "ok": false,
                        "error": "forbidden_origin",
                        "message": format!("Origin không được phép truy cập Bridge V2: {}", bad_origin)
                    }),
                    None,
                );
                return;
            }
        };
        let cors_ref = cors_origin.as_deref();

        if req.method.eq_ignore_ascii_case("OPTIONS") {
            let _ = write_http_json(&mut stream, 200, "OK", &json!({"ok": true}), cors_ref);
            return;
        }

        // Security Gate: Any request arriving via Cloudflare Tunnel MUST carry the exact X-Bridge-Tunnel-Key
        // BEFORE reaching /api/v1/health, /api/v1/pair, /api/v1/ws, or any authenticated route.
        // Browser WebSocket/media/SSE APIs cannot attach custom headers, so `?tk=` is accepted ONLY on those 3 routes.
        let is_cf_req = is_cloudflare_proxied_request(&req.headers);
        if is_cf_req {
            let (mode_ok, expected_key, pass_btun_key) = {
                let h = self.hub.lock().unwrap();
                (
                    h.sync_mode == "cloudflare",
                    h.latest_snap.app_settings.mobile_tunnel_key.clone(),
                    h.latest_snap.app_settings.mobile_web_pass_btun_key.clone(),
                )
            };
            let allow_query_tk = matches!(
                req.path.as_str(),
                "/api/v1/ws" | "/api/v1/step-file" | "/api/v1/chat-image" | "/api/v1/events"
            );
            let provided_key = req
                .headers
                .get("x-bridge-tunnel-key")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    if allow_query_tk {
                        req.query.get("tk").map(|s| s.trim())
                    } else {
                        None
                    }
                })
                .unwrap_or("");
            let matches_main_key = expected_key.len() >= 16
                && constant_time_eq(provided_key.as_bytes(), expected_key.as_bytes());
            let is_pair_post =
                req.method.eq_ignore_ascii_case("POST") && req.path == "/api/v1/pair";
            let matches_pass_key = is_pair_post
                && pass_btun_key.len() >= 32
                && constant_time_eq(provided_key.as_bytes(), pass_btun_key.as_bytes());
            if !mode_ok || (!matches_main_key && !matches_pass_key) {
                let _ = write_http_json(
                    &mut stream,
                    403,
                    "Forbidden",
                    &json!({
                        "ok": false,
                        "error": "invalid_tunnel_key",
                        "message": "Yêu cầu qua Cloudflare Tunnel thiếu hoặc sai X-Bridge-Tunnel-Key. Vui lòng kiểm tra mật khẩu Web hoặc quét lại mã QR trên PC."
                    }),
                    cors_ref,
                );
                return;
            }
        }

        // 0.5 Bounded per-IP/class sliding-window rate limiter (runs before static & API routes!)
        {
            let now_ms = Utc::now().timestamp_millis();
            let (rate_class, max_req, win_ms) = if !req.path.starts_with("/api/") {
                ("static", 600usize, 10_000i64)
            } else if req.path == "/api/v1/command" || req.path == "/api/v1/chat-image" {
                ("cmd", 120usize, 10_000i64)
            } else {
                ("api", 360usize, 10_000i64)
            };
            let peer_ip_str = stream
                .peer_addr()
                .map(|a| a.ip().to_string())
                .unwrap_or_else(|_| "unknown".to_string());
            let bucket = format!("{}:{}", peer_ip_str, rate_class);
            if !self.presence.allow_rate(&bucket, max_req, win_ms, now_ms) {
                let _ = write_http_json(
                    &mut stream,
                    429,
                    "Too Many Requests",
                    &json!({"ok": false, "message": "Quá nhiều yêu cầu trong thời gian ngắn, vui lòng thử lại sau."}),
                    cors_ref,
                );
                return;
            }
        }

        // 0.6 Optional same-origin static Web PWA serving (`GET /`, `/assets/*`, `/manifest.webmanifest`, `/sw.js`)
        if req.method.eq_ignore_ascii_case("GET") && !req.path.starts_with("/api/") {
            if self.try_serve_static_web(&mut stream, &req.path) {
                return;
            }
        }

        // 1. Unauthenticated Health Probe (Tailscale/Loopback IP already verified!)
        if req.method.eq_ignore_ascii_case("GET") && req.path == "/api/v1/health" {
            let (seq_id, paired_count) = {
                let h = self.hub.lock().unwrap();
                (h.seq_id, h.paired_devices.len())
            };
            let _ = write_http_json(
                &mut stream,
                200,
                "OK",
                &json!({
                    "ok": true,
                    "app": "bridge-v2",
                    "version": "0.3.0",
                    "pc_name": self.pc_name,
                    "server_boot_id": self.server_boot_id,
                    "seq_id": seq_id,
                    "paired_count": paired_count,
                }),
                cors_ref,
            );
            return;
        }

        // 2. One-Time PIN / QR Pairing Endpoint
        if req.method.eq_ignore_ascii_case("POST") && req.path == "/api/v1/pair" {
            self.handle_http_pair(&mut stream, &req.body, is_cf_req, cors_ref);
            return;
        }

        // Extract Bearer token (`Authorization: Bearer <token>` or `?token=<token>`)
        let bearer = req
            .headers
            .get("authorization")
            .and_then(|v| {
                let t = v.trim();
                t.strip_prefix("Bearer ")
                    .or_else(|| t.strip_prefix("bearer "))
                    .map(str::trim)
            })
            .or_else(|| req.query.get("token").map(String::as_str))
            .unwrap_or("");

        let Some(device_id) = self.authenticate_token(bearer) else {
            let _ = write_http_json(
                &mut stream,
                401,
                "Unauthorized",
                &json!({
                    "ok": false,
                    "error": "unauthorized",
                    "message": "Phiên ghép đôi iPhone không hợp lệ hoặc đã bị thu hồi. Vui lòng quét lại mã QR trên PC."
                }),
                cors_ref,
            );
            return;
        };

        let since_seq = req
            .query
            .get("since_seq")
            .and_then(|s| s.trim().parse::<u64>().ok())
            .unwrap_or(0);
        let client_boot_id = req.query.get("boot_id").cloned();
        let force_full = req
            .query
            .get("force")
            .is_some_and(|v| matches!(v.trim(), "1" | "true" | "yes"));

        // 3. Monotonic `seq_id` Catch-Up Sync (`GET /api/v1/sync?since_seq=<u64>&boot_id=<str>`)
        if req.method.eq_ignore_ascii_case("POST") && req.path == "/api/v1/presence" {
            let parsed: Value = serde_json::from_slice(&req.body).unwrap_or_else(|_| json!({}));
            let now_ms = Utc::now().timestamp_millis();
            let surface = parsed.get("surface").and_then(Value::as_str).unwrap_or("web").to_string();
            let visible = parsed.get("visible").and_then(Value::as_bool).unwrap_or(true);
            let focused = parsed.get("focused").and_then(Value::as_bool).unwrap_or(visible);
            let last_input_ms = parsed
                .get("last_input_ms")
                .and_then(Value::as_i64)
                .unwrap_or(0)
                .clamp(0, now_ms);
            self.presence.update_client_presence(presence::ClientPresenceRecord {
                device_id: device_id.to_string(),
                surface,
                visible,
                focused,
                last_heartbeat_ms: now_ms,
                last_input_ms,
            });
            if let Some(ack_id) = parsed.get("toast_ack_event_id").and_then(Value::as_str) {
                if !ack_id.trim().is_empty() {
                    self.presence.acknowledge_toast(ack_id.trim());
                }
            }
            let _ = write_http_json(
                &mut stream,
                200,
                "OK",
                &json!({"ok": true, "ttl_ms": presence::PRESENCE_ACTIVE_TTL_MS, "toast_ttl_ms": presence::IN_APP_TOAST_TTL_MS}),
                cors_ref,
            );
            return;
        }
        if req.method.eq_ignore_ascii_case("GET") && req.path == "/api/v1/sync" {
            let (seq_id, up_to_date, full_resync, events, state_opt) =
                self.build_sync_payload(since_seq, client_boot_id.as_deref(), force_full);
            let _ = write_http_json(
                &mut stream,
                200,
                "OK",
                &json!({
                    "ok": true,
                    "server_boot_id": self.server_boot_id,
                    "up_to_date": up_to_date,
                    "full_resync": full_resync,
                    "seq_id": seq_id,
                    "events": events,
                    "state": state_opt.as_deref(),
                }),
                cors_ref,
            );
            return;
        }

        // 3B. Authenticated Step Output / Media File Delivery (`GET /api/v1/step-file?task_id=<str>&idx=<usize>&rel=<opt>`)
        if req.method.eq_ignore_ascii_case("GET") && req.path == "/api/v1/step-file" {
            let tid = req
                .query
                .get("task_id")
                .map(|s| s.trim())
                .unwrap_or("");
            let idx = req
                .query
                .get("idx")
                .and_then(|s| s.trim().parse::<usize>().ok())
                .unwrap_or(0);
            let rel_param = req
                .query
                .get("rel")
                .map(|s| s.trim())
                .filter(|s| !s.is_empty());
            let snap = self.runtime.snapshot();
            let Some(task) = snap.orchestration.tasks.iter().find(|t| t.task_id == tid) else {
                let _ = write_http_json(
                    &mut stream,
                    404,
                    "Not Found",
                    &json!({"ok": false, "message": "Không tìm thấy bước yêu cầu."}),
                    cors_ref,
                );
                return;
            };
            const MAX_SERVE_BYTES: u64 = 64 * 1024 * 1024;
            // Fast path: resolve explicit workspace-relative `rel` (strict canonical workspace & media-extension guard!)
            if let Some(rel) = rel_param {
                let decoded_rel = rel.replace("%2F", "/").replace("%2f", "/").replace("%20", " ");
                if !decoded_rel.contains("..") {
                    if let Ok(canon_ws) = std::fs::canonicalize(&task.workspace_path) {
                        let cand = PathBuf::from(&task.workspace_path).join(decoded_rel.trim_start_matches('/'));
                        let fallback_name = Path::new(&decoded_rel)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("");
                        let durable_cand = if !fallback_name.is_empty() {
                            Some(canon_ws.join(".bridge").join("evidence").join(tid).join(fallback_name))
                        } else {
                            None
                        };
                        let resolved = [Some(cand), durable_cand]
                            .into_iter()
                            .flatten()
                            .find_map(|p| {
                                let cf = std::fs::canonicalize(&p).ok()?;
                                if cf.starts_with(&canon_ws) && cf.is_file() {
                                    let ext = cf.extension()?.to_str()?.to_ascii_lowercase();
                                    let mime = match ext.as_str() {
                                        "png" => "image/png",
                                        "jpg" | "jpeg" => "image/jpeg",
                                        "webp" => "image/webp",
                                        "gif" => "image/gif",
                                        "bmp" => "image/bmp",
                                        "wav" => "audio/wav",
                                        "mp3" => "audio/mpeg",
                                        "m4a" => "audio/mp4",
                                        "ogg" => "audio/ogg",
                                        "flac" => "audio/flac",
                                        "mp4" => "video/mp4",
                                        "mov" => "video/quicktime",
                                        "webm" => "video/webm",
                                        "pdf" => "application/pdf",
                                        "zip" => "application/zip",
                                        "csv" => "text/csv; charset=utf-8",
                                        "log" | "txt" => "text/plain; charset=utf-8",
                                        _ => return None,
                                    };
                                    Some((cf, mime))
                                } else {
                                    None
                                }
                            });
                        if let Some((cf, mime)) = resolved {
                            if let Ok(meta) = std::fs::metadata(&cf) {
                                if meta.len() <= MAX_SERVE_BYTES {
                                    if let Ok(bytes) = std::fs::read(&cf) {
                                        let fname = cf.file_name().and_then(|n| n.to_str()).unwrap_or("evidence.bin");
                                        let _ = write_http_binary(&mut stream, mime, fname, &bytes, cors_ref);
                                        return;
                                    }
                                }
                            }
                        }
                    }
                }
            }
            // Fallback: aggregate operation evidence summaries, attempt summaries, and matching slot messages
            let mut op_reports: Vec<String> = snap
                .orchestration
                .operations
                .iter()
                .filter(|o| o.task_id == tid)
                .map(|o| o.evidence_summary.clone())
                .collect();
            let op_ids: std::collections::HashSet<&str> = snap
                .orchestration
                .operations
                .iter()
                .filter(|o| o.task_id == tid)
                .map(|o| o.operation_id.as_str())
                .collect();
            for att in &snap.orchestration.attempts {
                if op_ids.contains(att.operation_id.as_str()) && !att.outcome_summary.trim().is_empty() {
                    op_reports.push(att.outcome_summary.clone());
                }
            }
            let op_report_refs: Vec<&str> = op_reports.iter().map(String::as_str).collect();
            let extra_paths: Vec<String> = snap
                .v31
                .recovery_sessions
                .iter()
                .filter(|r| r.workflow_id == tid)
                .flat_map(|r| r.artifact_paths.iter().cloned())
                .collect();
            let atts = crate::runtime::streamlined_wf::collect_step_attachments(
                &task.workspace_path,
                tid,
                op_report_refs,
                &extra_paths,
            );
            let Some(att) = atts.get(idx) else {
                let _ = write_http_json(
                    &mut stream,
                    404,
                    "Not Found",
                    &json!({"ok": false, "message": "Không tìm thấy tệp đính kèm của bước."}),
                    cors_ref,
                );
                return;
            };
            if att.size_bytes > MAX_SERVE_BYTES {
                let _ = write_http_json(
                    &mut stream,
                    413,
                    "Payload Too Large",
                    &json!({"ok": false, "message": "Tệp vượt quá giới hạn truyền trực tiếp 64 MB."}),
                    cors_ref,
                );
                return;
            }
            match std::fs::read(&att.local_path) {
                Ok(bytes) => {
                    let _ = write_http_binary(
                        &mut stream,
                        &att.mime_type,
                        &att.file_name,
                        &bytes,
                        cors_ref,
                    );
                }
                Err(err) => {
                    let _ = write_http_json(
                        &mut stream,
                        500,
                        "Internal Server Error",
                        &json!({"ok": false, "message": format!("Không đọc được tệp: {}", err)}),
                        cors_ref,
                    );
                }
            }
            return;
        }

        // 3C. Authenticated Chat Image Upload & Delivery (`POST/GET /api/v1/chat-image`)
        if req.method.eq_ignore_ascii_case("POST") && req.path == "/api/v1/chat-image" {
            let snap = self.runtime.snapshot();
            let (_, _, ws) = Self::active_project_and_ws(&snap);
            let orig_name = req
                .query
                .get("name")
                .map(|s| s.trim())
                .unwrap_or("image.jpg");
            let ct = req
                .headers
                .get("content-type")
                .map(|s| s.to_ascii_lowercase())
                .unwrap_or_default();
            let bytes = if ct.starts_with("application/json") {
                match serde_json::from_slice::<Value>(&req.body) {
                    Ok(v) => {
                        let b64 = v
                            .get("data_base64")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .trim();
                        match decode_base64_simple(b64) {
                            Ok(b) => b,
                            Err(msg) => {
                                let _ = write_http_json(
                                    &mut stream,
                                    400,
                                    "Bad Request",
                                    &json!({"ok": false, "message": msg}),
                                    cors_ref,
                                );
                                return;
                            }
                        }
                    }
                    Err(e) => {
                        let _ = write_http_json(
                            &mut stream,
                            400,
                            "Bad Request",
                            &json!({"ok": false, "message": format!("JSON ảnh không hợp lệ: {}", e)}),
                            cors_ref,
                        );
                        return;
                    }
                }
            } else {
                req.body.clone()
            };
            match crate::runtime::chat_images::save_uploaded_chat_image(&ws, orig_name, &bytes) {
                Ok(att) => {
                    if let Ok(manifest_json) = serde_json::to_string(&att) {
                        let _ = self.store.upsert_v4_attachment_manifest_json(
                            &att.image_id,
                            "",
                            &att.sha256,
                            &manifest_json,
                            &Utc::now().to_rfc3339(),
                        );
                    }
                    let _ = write_http_json(
                        &mut stream,
                        200,
                        "OK",
                        &json!({
                            "ok": true,
                            "image_id": att.image_id,
                            "manifest_id": att.image_id,
                            "file_name": att.file_name,
                            "original_filename": att.original_selected_path,
                            "mime_type": att.mime_type,
                            "size_bytes": att.size_bytes,
                            "sha256": att.sha256,
                            "rel_path": att.rel_path,
                            "download_url": format!("/api/v1/chat-image?id={}", att.image_id)
                        }),
                        cors_ref,
                    );
                }
                Err(msg) => {
                    let _ = write_http_json(
                        &mut stream,
                        400,
                        "Bad Request",
                        &json!({"ok": false, "message": msg}),
                        cors_ref,
                    );
                }
            }
            return;
        }
        if req.method.eq_ignore_ascii_case("GET") && req.path == "/api/v1/chat-image" {
            let image_id = req.query.get("id").map(|s| s.trim()).unwrap_or("");
            if !crate::runtime::chat_images::is_safe_chat_image_id(image_id) {
                let _ = write_http_json(
                    &mut stream,
                    400,
                    "Bad Request",
                    &json!({"ok": false, "message": "Mã ảnh không hợp lệ."}),
                    cors_ref,
                );
                return;
            }
            let snap = self.runtime.snapshot();
            let (_, _, active_ws) = Self::active_project_and_ws(&snap);
            let mut candidates: Vec<String> = vec![active_ws];
            for p in &snap.registered_projects {
                if !p.workspace_path.trim().is_empty()
                    && !candidates.iter().any(|c| c == &p.workspace_path)
                {
                    candidates.push(p.workspace_path.clone());
                }
            }
            let found = candidates.into_iter().find_map(|ws| {
                crate::runtime::chat_images::resolve_chat_image_in_workspace(&ws, image_id).ok()
            });
            let Some(att) = found else {
                let _ = write_http_json(
                    &mut stream,
                    404,
                    "Not Found",
                    &json!({"ok": false, "message": "Không tìm thấy ảnh đính kèm."}),
                    cors_ref,
                );
                return;
            };
            match std::fs::read(&att.abs_path) {
                Ok(bytes) => {
                    let _ = write_http_binary(
                        &mut stream,
                        &att.mime_type,
                        &att.file_name,
                        &bytes,
                        cors_ref,
                    );
                }
                Err(e) => {
                    let _ = write_http_json(
                        &mut stream,
                        500,
                        "Internal Server Error",
                        &json!({"ok": false, "message": format!("Không đọc được tệp ảnh: {}", e)}),
                        cors_ref,
                    );
                }
            }
            return;
        }

        // 4. RFC 6455 WebSocket Real-Time Stream + Bidirectional Command Socket (`GET /api/v1/ws`)
        if req.method.eq_ignore_ascii_case("GET") && req.path == "/api/v1/ws" {
            let is_ws_upgrade = req
                .headers
                .get("upgrade")
                .is_some_and(|u| u.to_ascii_lowercase().contains("websocket"));
            let Some(ws_key) = req.headers.get("sec-websocket-key").cloned() else {
                let _ = write_http_json(
                    &mut stream,
                    400,
                    "Bad Request",
                    &json!({"ok": false, "error": "missing_ws_key"}),
                    cors_ref,
                );
                return;
            };
            if !is_ws_upgrade || ws_key.trim().is_empty() {
                let _ = write_http_json(
                    &mut stream,
                    400,
                    "Bad Request",
                    &json!({"ok": false, "error": "invalid_ws_upgrade"}),
                    cors_ref,
                );
                return;
            }
            if let Ok(cloned) = stream.try_clone() {
                if let Ok(mut list) = client_streams.lock() {
                    list.retain(|s| s.peer_addr().is_ok());
                    list.push(cloned);
                }
            }
            self.serve_websocket(
                stream,
                shutdown,
                device_id,
                ws_key,
                since_seq,
                client_boot_id,
            );
            return;
        }

        // 5. Server-Sent Events Stream (`GET /api/v1/events`)
        if req.method.eq_ignore_ascii_case("GET") && req.path == "/api/v1/events" {
            if let Ok(cloned) = stream.try_clone() {
                if let Ok(mut list) = client_streams.lock() {
                    list.retain(|s| s.peer_addr().is_ok());
                    list.push(cloned);
                }
            }
            self.serve_sse(stream, shutdown, device_id, since_seq, client_boot_id, cors_ref);
            return;
        }

        // 6. Bidirectional Action Command Endpoint (`POST /api/v1/command`)
        if req.method.eq_ignore_ascii_case("POST") && req.path == "/api/v1/command" {
            let parsed: Value = match serde_json::from_slice(&req.body) {
                Ok(v) => v,
                Err(e) => {
                    let _ = write_http_json(
                        &mut stream,
                        400,
                        "Bad Request",
                        &json!({"ok": false, "message": format!("Invalid command JSON: {}", e)}),
                        cors_ref,
                    );
                    return;
                }
            };
            let client_action_id = parsed
                .get("client_action_id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let action = parsed
                .get("action")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let mut payload = parsed.get("payload").cloned().unwrap_or_else(|| json!({}));
            if let Some(obj) = payload.as_object_mut() {
                if !obj.contains_key("expected_revision") {
                    if let Some(er) = parsed.get("expected_revision") {
                        obj.insert("expected_revision".to_string(), er.clone());
                    }
                }
                if !obj.contains_key("domain") {
                    if let Some(dm) = parsed.get("domain") {
                        obj.insert("domain".to_string(), dm.clone());
                    }
                }
            }

            let outcome = self.execute_mobile_command(&device_id, &client_action_id, &action, &payload);
            let is_conflict = !outcome.ok
                && outcome
                    .data
                    .as_ref()
                    .and_then(|d| d.get("error_code").or_else(|| d.get("code")))
                    .and_then(Value::as_str)
                    == Some("REVISION_CONFLICT");
            let (status_code, status_text) = if is_conflict {
                (409, "Conflict")
            } else {
                (200, "OK")
            };
            let _ = write_http_json(&mut stream, status_code, status_text, &outcome, cors_ref);
            return;
        }

        let _ = write_http_json(
            &mut stream,
            404,
            "Not Found",
            &json!({"ok": false, "error": "not_found", "path": req.path}),
            cors_ref,
        );
    }

    fn handle_http_pair(
        &self,
        stream: &mut TcpStream,
        body: &[u8],
        via_cloudflare: bool,
        cors_origin: Option<&str>,
    ) {
        #[derive(Deserialize)]
        struct PairReq {
            #[serde(default)]
            nonce: String,
            #[serde(default)]
            pin: String,
            #[serde(default)]
            device_name: String,
            #[serde(default)]
            auth_mode: String,
            #[serde(default)]
            pc_id: String,
            #[serde(default)]
            auth_proof: String,
        }

        let req: PairReq = match serde_json::from_slice(body) {
            Ok(r) => r,
            Err(e) => {
                let _ = write_http_json(
                    stream,
                    400,
                    "Bad Request",
                    &json!({"ok": false, "error": "bad_json", "message": e.to_string()}),
                    cors_origin,
                );
                return;
            }
        };

        let clean_pin: String = req.pin.chars().filter(|c| c.is_ascii_digit()).collect();
        let clean_nonce = req.nonce.trim();
        let clean_device_name = {
            let trimmed = req.device_name.trim();
            if trimmed.is_empty() {
                "iPhone 13".to_string()
            } else {
                trimmed.chars().take(48).collect()
            }
        };

        let is_password_mode =
            req.auth_mode.trim().eq_ignore_ascii_case("password") || !req.auth_proof.trim().is_empty();
        let now_ms = Utc::now().timestamp_millis();
        let pair_attempt = {
            let mut h = self.hub.lock().unwrap();
            let vi = !h
                .latest_snap
                .app_settings
                .language
                .trim()
                .eq_ignore_ascii_case("en");

            if is_password_mode {
                if h.web_pass_locked_until_ms > 0 && now_ms < h.web_pass_locked_until_ms {
                    let wait_secs = ((h.web_pass_locked_until_ms - now_ms) + 999) / 1000;
                    Err((
                        429,
                        "Too Many Requests",
                        "password_locked",
                        if vi {
                            format!("Đăng nhập sai quá nhiều lần. Vui lòng thử lại sau {} giây.", wait_secs)
                        } else {
                            format!("Too many wrong password attempts. Try again in {}s.", wait_secs)
                        },
                    ))
                } else {
                    if h.web_pass_locked_until_ms > 0 && now_ms >= h.web_pass_locked_until_ms {
                        h.web_pass_failed_attempts = 0;
                        h.web_pass_locked_until_ms = 0;
                    }
                    let expected_pc_id = h.latest_snap.app_settings.mobile_web_pc_id.trim().to_ascii_lowercase();
                    let expected_proof_hash = h.latest_snap.app_settings.mobile_web_pass_proof_sha256.trim().to_ascii_lowercase();
                    if expected_proof_hash.len() != 64 {
                        Err((
                            401,
                            "Unauthorized",
                            "password_disabled",
                            if vi {
                                "Máy tính PC chưa đặt Mật khẩu Web cố định trong Cài đặt → 2. Kết nối.".to_string()
                            } else {
                                "Fixed Web Password is not configured on PC Settings.".to_string()
                            },
                        ))
                    } else {
                        let req_pc_id = tunnel::normalize_web_pc_id(&req.pc_id);
                        let req_proof_hash = sha256_bytes(req.auth_proof.trim().as_bytes());
                        let pc_ok = !expected_pc_id.is_empty() && req_pc_id == expected_pc_id;
                        let proof_ok = !req.auth_proof.trim().is_empty()
                            && constant_time_eq(req_proof_hash.as_bytes(), expected_proof_hash.as_bytes());
                        if !pc_ok || !proof_ok {
                            h.web_pass_failed_attempts = h.web_pass_failed_attempts.saturating_add(1);
                            if h.web_pass_failed_attempts >= MAX_PAIRING_FAILED_ATTEMPTS {
                                h.web_pass_locked_until_ms = now_ms + 60_000;
                                Err((
                                    429,
                                    "Too Many Requests",
                                    "password_locked",
                                    if vi {
                                        "Nhập sai mật khẩu 5 lần — tạm khóa đăng nhập 60 giây.".to_string()
                                    } else {
                                        "5 wrong password attempts — login locked for 60s.".to_string()
                                    },
                                ))
                            } else {
                                let rem = MAX_PAIRING_FAILED_ATTEMPTS.saturating_sub(h.web_pass_failed_attempts);
                                Err((
                                    401,
                                    "Unauthorized",
                                    "invalid_credentials",
                                    if vi {
                                        format!("Sai Mã PC hoặc mật khẩu (còn {} lần thử).", rem)
                                    } else {
                                        format!("Invalid PC ID or password ({} attempt(s) remaining).", rem)
                                    },
                                ))
                            }
                        } else {
                            h.web_pass_failed_attempts = 0;
                            h.web_pass_locked_until_ms = 0;
                            let raw_token = format!(
                                "bm_live_{}{}",
                                Uuid::new_v4().simple(),
                                Uuid::new_v4().simple()
                            );
                            let token_sha256 = sha256_bytes(raw_token.as_bytes());
                            let device_id = format!("dev_{}", &Uuid::new_v4().simple().to_string()[..12]);
                            let now_iso = Utc::now().to_rfc3339();
                            let new_dev = PairedMobileDevice {
                                device_id: device_id.clone(),
                                device_name: clean_device_name,
                                token_sha256,
                                paired_at: now_iso.clone(),
                                last_seen_at: now_iso,
                            };
                            let mut next_devices = h.paired_devices.clone();
                            next_devices.push(new_dev);
                            Ok((raw_token, device_id, next_devices))
                        }
                    }
                }
            } else if h.pairing.is_locked() {
                Err((
                    429,
                    "Too Many Requests",
                    "pairing_locked",
                    if vi {
                        "Mã PIN đã bị khóa sau 5 lần nhập sai liên tiếp. Hãy bấm 'Tạo mã QR / PIN mới' trên máy tính.".to_string()
                    } else {
                        "Pairing PIN locked after 5 failed attempts. Click 'Regenerate QR / PIN' on PC.".to_string()
                    },
                ))
            } else if h.pairing.is_expired(now_ms) {
                Err((
                    401,
                    "Unauthorized",
                    "pairing_expired",
                    if vi {
                        "Mã QR / PIN đã hết hạn (5 phút). Hãy bấm 'Tạo mã QR / PIN mới' trên máy tính.".to_string()
                    } else {
                        "Pairing QR / PIN expired (5-minute TTL). Regenerate QR / PIN on PC.".to_string()
                    },
                ))
            } else {
                let pin_ok =
                    clean_pin.len() == 6 && constant_time_eq(clean_pin.as_bytes(), h.pairing.pin_digits.as_bytes());
                let nonce_ok = clean_nonce.is_empty()
                    || constant_time_eq(clean_nonce.as_bytes(), h.pairing.nonce.as_bytes());
                if !pin_ok || !nonce_ok {
                    h.pairing.failed_attempts += 1;
                    let rem = MAX_PAIRING_FAILED_ATTEMPTS.saturating_sub(h.pairing.failed_attempts);
                    Err((
                        if rem == 0 { 429 } else { 401 },
                        if rem == 0 { "Too Many Requests" } else { "Unauthorized" },
                        if rem == 0 { "pairing_locked" } else { "invalid_pin" },
                        if vi {
                            if rem == 0 {
                                "Nhập sai PIN 5 lần — phiên ghép đôi đã tự động khóa.".to_string()
                            } else {
                                format!("Mã PIN hoặc mã phiên không đúng (còn {} lần thử).", rem)
                            }
                        } else if rem == 0 {
                            "5 wrong PIN attempts — pairing session locked.".to_string()
                        } else {
                            format!("Invalid pairing PIN or nonce ({} attempt(s) remaining).", rem)
                        },
                    ))
                } else {
                    // Valid! Mint high-entropy 256-bit Bearer token & consume one-time PIN immediately
                    let raw_token = format!(
                        "bm_live_{}{}",
                        Uuid::new_v4().simple(),
                        Uuid::new_v4().simple()
                    );
                    let token_sha256 = sha256_bytes(raw_token.as_bytes());
                    let device_id = format!("dev_{}", &Uuid::new_v4().simple().to_string()[..12]);
                    let now_iso = Utc::now().to_rfc3339();
                    let new_dev = PairedMobileDevice {
                        device_id: device_id.clone(),
                        device_name: clean_device_name,
                        token_sha256,
                        paired_at: now_iso.clone(),
                        last_seen_at: now_iso,
                    };
                    let mut next_devices = h.paired_devices.clone();
                    next_devices.push(new_dev);
                    // Rotate one-time pairing session immediately so PIN/nonce cannot be replayed
                    h.pairing = EphemeralPairingSession::generate_new();
                    Self::refresh_qr_cache_locked(&mut h, &self.pc_name);
                    Ok((raw_token, device_id, next_devices))
                }
            }
        };

        match pair_attempt {
            Err((code, reason, err_code, msg)) => {
                let _ = write_http_json(
                    stream,
                    code,
                    reason,
                    &json!({
                        "ok": false,
                        "error": err_code,
                        "message": msg,
                    }),
                    cors_origin,
                );
            }
            Ok((raw_token, device_id, next_devices)) => {
                // Persist SHA-256 hashed device registry outside HubState lock (`AUD-08` / `AUD-22`)
                if let Err(e) = self.store.save_paired_mobile_devices(&next_devices) {
                    let _ = write_http_json(
                        stream,
                        500,
                        "Internal Server Error",
                        &json!({"ok": false, "error": "storage_error", "message": e}),
                        cors_origin,
                    );
                    return;
                }
                let (
                    seq_id,
                    ts_ip,
                    port,
                    ntfy_srv,
                    ntfy_top,
                    sync_mode,
                    cf_host,
                    tunnel_key,
                    disc_topic,
                    state_dto,
                ) = {
                    let mut h = self.hub.lock().unwrap();
                    if h.tailscale_ip.is_empty() {
                        if let Some(ip) = detect_tailscale_ipv4() {
                            h.tailscale_ip = ip.to_string();
                            Self::refresh_qr_cache_locked(&mut h, &self.pc_name);
                        }
                    }
                    h.paired_devices = next_devices;
                    Self::bump_seq_locked(
                        &mut h,
                        &self.server_boot_id,
                        &self.pc_name,
                        &self.state_db_path,
                        &self.plan_cache,
                        "device_paired",
                        "New iPhone paired with Bridge V2",
                        None,
                        false,
                    );
                    (
                        h.seq_id,
                        h.tailscale_ip.clone(),
                        h.bound_port,
                        h.latest_snap.app_settings.mobile_ntfy_server.clone(),
                        h.latest_snap.app_settings.mobile_ntfy_topic.clone(),
                        h.sync_mode.clone(),
                        h.cloudflare_host.clone(),
                        h.latest_snap.app_settings.mobile_tunnel_key.clone(),
                        h.latest_snap.app_settings.mobile_discovery_topic.clone(),
                        Arc::clone(&h.latest_dto),
                    )
                };
                let use_cf = via_cloudflare || (sync_mode == "cloudflare" && !cf_host.is_empty());
                let public_scheme = if use_cf { "https" } else { "http" };
                let public_host = if use_cf {
                    cf_host.clone()
                } else {
                    ts_ip.clone()
                };
                let public_port = if use_cf { 443u16 } else { port };
                self.condvar.notify_all();
                self.notify_pc_ui();
                let _ = write_http_json(
                    stream,
                    200,
                    "OK",
                    &json!({
                        "ok": true,
                        "token": raw_token,
                        "device_id": device_id,
                        "pc_name": self.pc_name,
                        "server_boot_id": self.server_boot_id,
                        "tailscale_ip": ts_ip,
                        "port": port,
                        "sync_mode": sync_mode,
                        "public_scheme": public_scheme,
                        "public_host": public_host,
                        "public_port": public_port,
                        "tunnel_key": tunnel_key,
                        "discovery_topic": disc_topic,
                        "discovery_server": ntfy_srv,
                        "ntfy_server": ntfy_srv,
                        "ntfy_topic": ntfy_top,
                        "seq_id": seq_id,
                        "state": &*state_dto,
                    }),
                    cors_origin,
                );
            }
        }
    }

    fn serve_websocket(
        self: Arc<Self>,
        mut stream: TcpStream,
        shutdown: Arc<AtomicBool>,
        device_id: String,
        ws_key: String,
        since_seq: u64,
        client_boot_id: Option<String>,
    ) {
        let accept_val = compute_websocket_accept_key(&ws_key);
        let handshake = format!(
            "HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: {}\r\n\r\n",
            accept_val
        );
        if stream.write_all(handshake.as_bytes()).and_then(|_| stream.flush()).is_err() {
            let _ = stream.shutdown(Shutdown::Both);
            return;
        }

        let mut reader_stream = match stream.try_clone() {
            Ok(s) => s,
            Err(_) => {
                let _ = stream.shutdown(Shutdown::Both);
                return;
            }
        };
        let _ = reader_stream.set_read_timeout(Some(Duration::from_millis(500)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(20)));

        let writer = Arc::new(Mutex::new(stream));
        let ws_closed = Arc::new(AtomicBool::new(false));

        // Send immediate initial catch-up `sync` frame (checks `client_boot_id` so PC restarts trigger full_resync!)
        let initial_seq = {
            let (cur_seq, up_to_date, full_resync, events, state_opt) =
                self.build_sync_payload(since_seq, client_boot_id.as_deref(), false);
            let init_msg = serde_json::to_string(&json!({
                "type": "sync",
                "server_boot_id": self.server_boot_id,
                "seq_id": cur_seq,
                "up_to_date": up_to_date,
                "full_resync": full_resync,
                "events": events,
                "state": state_opt.as_deref(),
            }))
            .unwrap_or_default();
            let mut w = writer.lock().unwrap();
            if write_ws_text(&mut *w, &init_msg).is_err() {
                let _ = w.shutdown(Shutdown::Both);
                return;
            }
            cur_seq
        };

        // Spawn dedicated server->client push & 15s heartbeat thread (Milestone-First: < 15ms on milestones, 1,000ms coalescer on mid-stream token deltas)
        let push_ctrl = Arc::clone(&self);
        let push_writer = Arc::clone(&writer);
        let push_sd = Arc::clone(&shutdown);
        let push_closed = Arc::clone(&ws_closed);
        let push_dev = device_id.clone();
        let push_jh = std::thread::spawn(move || {
            let mut last_sent_seq = initial_seq;
            let mut last_ping = Instant::now();
            while !push_sd.load(Ordering::SeqCst) && !push_closed.load(Ordering::SeqCst) {
                if !push_ctrl.is_device_still_paired(&push_dev) {
                    if let Ok(mut w) = push_writer.lock() {
                        let _ = write_ws_close(&mut *w);
                        let _ = w.shutdown(Shutdown::Both);
                    }
                    push_closed.store(true, Ordering::SeqCst);
                    break;
                }

                let should_push_now = {
                    let h = push_ctrl.hub.lock().unwrap();
                    let is_active_flow = h
                        .latest_snap
                        .orchestration
                        .control
                        .active_execution_op_id
                        .is_some()
                        || SlotId::ALL.iter().any(|&sid| {
                            matches!(
                                h.latest_snap.slot(sid).operation_state,
                                crate::adapters::SlotOperationState::Sending
                                    | crate::adapters::SlotOperationState::Cancelling
                            )
                        });
                    let is_milestone = h.milestone_seq > last_sent_seq;
                    // Completion-driven (milestone-only) WS sync: push immediately on milestones/completion
                    // or idle state updates, never flood partial 1.2s snapshots while an agent is mid-stream!
                    if h.seq_id > last_sent_seq && (is_milestone || !is_active_flow) {
                        true
                    } else {
                        let (g, _) = push_ctrl
                            .condvar
                            .wait_timeout(h, Duration::from_secs(2))
                            .unwrap();
                        if g.seq_id <= last_sent_seq {
                            false
                        } else {
                            let is_ms = g.milestone_seq > last_sent_seq;
                            let active = g
                                .latest_snap
                                .orchestration
                                .control
                                .active_execution_op_id
                                .is_some()
                                || SlotId::ALL.iter().any(|&sid| {
                                    matches!(
                                        g.latest_snap.slot(sid).operation_state,
                                        crate::adapters::SlotOperationState::Sending
                                            | crate::adapters::SlotOperationState::Cancelling
                                    )
                                });
                            is_ms || !active
                        }
                    }
                };

                if !should_push_now {
                    if last_ping.elapsed() >= Duration::from_secs(20) {
                        last_ping = Instant::now();
                        if let Ok(mut w) = push_writer.lock() {
                            if write_ws_ping(&mut *w, b"hb").is_err() {
                                push_closed.store(true, Ordering::SeqCst);
                                break;
                            }
                        }
                    }
                    continue;
                }

                let (cur_seq, up_to_date, full_resync, events, state_opt) =
                    push_ctrl.build_sync_payload(last_sent_seq, Some(&push_ctrl.server_boot_id), false);
                if up_to_date {
                    continue;
                }
                let frame_txt = serde_json::to_string(&json!({
                    "type": "sync",
                    "server_boot_id": push_ctrl.server_boot_id,
                    "seq_id": cur_seq,
                    "up_to_date": false,
                    "full_resync": full_resync,
                    "events": events,
                    "state": state_opt.as_deref(),
                }))
                .unwrap_or_default();
                let mut w = push_writer.lock().unwrap();
                if write_ws_text(&mut *w, &frame_txt).is_err() {
                    push_closed.store(true, Ordering::SeqCst);
                    let _ = w.shutdown(Shutdown::Both);
                    break;
                }
                last_sent_seq = cur_seq;
                last_ping = Instant::now();
            }
        });

        // Reader loop on current thread: handles Ping -> Pong, Close, and bidirectional `"command"` frames
        while !shutdown.load(Ordering::SeqCst) && !ws_closed.load(Ordering::SeqCst) {
            if !self.is_device_still_paired(&device_id) {
                break;
            }
            match read_ws_frame(&mut reader_stream) {
                Ok(WsFrame::Ping(payload)) => {
                    let mut w = writer.lock().unwrap();
                    if write_ws_pong(&mut *w, &payload).is_err() {
                        break;
                    }
                }
                Ok(WsFrame::Pong(_)) => {}
                Ok(WsFrame::Close) => {
                    let mut w = writer.lock().unwrap();
                    let _ = write_ws_close(&mut *w);
                    break;
                }
                Ok(WsFrame::Text(txt)) => {
                    if let Ok(val) = serde_json::from_str::<Value>(&txt) {
                        let msg_type = val.get("type").and_then(Value::as_str).unwrap_or("command");
                        if msg_type == "ping" {
                            let mut w = writer.lock().unwrap();
                            let _ = write_ws_text(&mut *w, r#"{"type":"pong"}"#);
                            continue;
                        }
                        if msg_type == "presence" {
                            let now_ms = Utc::now().timestamp_millis();
                            let surface = val.get("surface").and_then(Value::as_str).unwrap_or("web").to_string();
                            let visible = val.get("visible").and_then(Value::as_bool).unwrap_or(true);
                            let focused = val.get("focused").and_then(Value::as_bool).unwrap_or(visible);
                            let last_input_ms = val
                                .get("last_input_ms")
                                .and_then(Value::as_i64)
                                .unwrap_or(0)
                                .clamp(0, now_ms);
                            self.presence.update_client_presence(presence::ClientPresenceRecord {
                                device_id: device_id.to_string(),
                                surface,
                                visible,
                                focused,
                                last_heartbeat_ms: now_ms,
                                last_input_ms,
                            });
                            continue;
                        }
                        if msg_type == "toast_ack" {
                            if let Some(eid) = val.get("event_id").and_then(Value::as_str) {
                                if !eid.trim().is_empty() {
                                    self.presence.acknowledge_toast(eid.trim());
                                }
                            }
                            continue;
                        }
                        if msg_type == "command" || val.get("action").is_some() {
                            let client_action_id = val
                                .get("client_action_id")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            let action = val
                                .get("action")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .trim()
                                .to_string();
                            let mut payload = val.get("payload").cloned().unwrap_or_else(|| json!({}));
                            if let Some(obj) = payload.as_object_mut() {
                                if !obj.contains_key("expected_revision") {
                                    if let Some(er) = val.get("expected_revision") {
                                        obj.insert("expected_revision".to_string(), er.clone());
                                    }
                                }
                                if !obj.contains_key("domain") {
                                    if let Some(dm) = val.get("domain") {
                                        obj.insert("domain".to_string(), dm.clone());
                                    }
                                }
                            }
                            let outcome = self.execute_mobile_command(
                                &device_id,
                                &client_action_id,
                                &action,
                                &payload,
                            );
                            let ack = serde_json::to_string(&json!({
                                "type": "command_ack",
                                "client_action_id": outcome.client_action_id,
                                "ok": outcome.ok,
                                "message": outcome.message,
                                "server_boot_id": outcome.server_boot_id,
                                "seq_id": outcome.seq_id,
                                "artifact_content_md": outcome.artifact_content_md,
                                "error": outcome.error,
                                "data": outcome.data,
                                "state": outcome.state.as_deref(),
                            }))
                            .unwrap_or_default();
                            let mut w = writer.lock().unwrap();
                            if write_ws_text(&mut *w, &ack).is_err() {
                                break;
                            }
                        }
                    }
                }
                Ok(WsFrame::Binary(_)) => {}
                Err(e)
                    if matches!(
                        e.kind(),
                        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                    ) =>
                {
                    continue;
                }
                Err(_) => break,
            }
        }

        ws_closed.store(true, Ordering::SeqCst);
        if let Some(p) = crate::SHARED_PRESENCE_ROUTER.get() {
            p.remove_client_presence(&device_id);
        }
        self.condvar.notify_all();
        if let Ok(w) = writer.lock() {
            let _ = w.shutdown(Shutdown::Both);
        }
        let _ = push_jh.join();
    }

    fn serve_sse(
        self: Arc<Self>,
        mut stream: TcpStream,
        shutdown: Arc<AtomicBool>,
        device_id: String,
        since_seq: u64,
        client_boot_id: Option<String>,
        cors_origin: Option<&str>,
    ) {
        let cors_hdr = format_cors_headers(cors_origin);
        let headers = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream; charset=utf-8\r\nCache-Control: no-cache\r\n{}Connection: keep-alive\r\n\r\n",
            cors_hdr
        );
        if stream.write_all(headers.as_bytes()).and_then(|_| stream.flush()).is_err() {
            return;
        }
        let (mut last_seq, up_to_date, full_resync, events, state_opt) =
            self.build_sync_payload(since_seq, client_boot_id.as_deref(), false);
        let init_json = serde_json::to_string(&json!({
            "type": "sync",
            "server_boot_id": self.server_boot_id,
            "seq_id": last_seq,
            "up_to_date": up_to_date,
            "full_resync": full_resync,
            "events": events,
            "state": state_opt.as_deref(),
        }))
        .unwrap_or_default();
        if stream
            .write_all(format!("event: sync\ndata: {}\n\n", init_json).as_bytes())
            .and_then(|_| stream.flush())
            .is_err()
        {
            return;
        }

        let mut last_hb = Instant::now();
        while !shutdown.load(Ordering::SeqCst) && self.is_device_still_paired(&device_id) {
            let has_new = {
                let h = self.hub.lock().unwrap();
                let (g, _) = self
                    .condvar
                    .wait_timeout(h, Duration::from_secs(1))
                    .unwrap();
                g.seq_id > last_seq
            };
            if !has_new {
                if last_hb.elapsed() >= Duration::from_secs(15) {
                    last_hb = Instant::now();
                    if stream
                        .write_all(b": heartbeat\n\n")
                        .and_then(|_| stream.flush())
                        .is_err()
                    {
                        break;
                    }
                }
                continue;
            }
            let (cur_seq, utd, full, evs, st_opt) =
                self.build_sync_payload(last_seq, Some(&self.server_boot_id), false);
            if utd {
                continue;
            }
            let data = serde_json::to_string(&json!({
                "type": "sync",
                "server_boot_id": self.server_boot_id,
                "seq_id": cur_seq,
                "up_to_date": false,
                "full_resync": full,
                "events": evs,
                "state": st_opt.as_deref(),
            }))
            .unwrap_or_default();
            if stream
                .write_all(format!("event: sync\ndata: {}\n\n", data).as_bytes())
                .and_then(|_| stream.flush())
                .is_err()
            {
                break;
            }
            last_seq = cur_seq;
            last_hb = Instant::now();
        }
        let _ = stream.shutdown(Shutdown::Both);
    }

    /// Executes any of the 38 Bridge V2 mobile actions with `client_action_id` idempotency deduplication
    /// and 1-RTT Read-Your-Writes inline `state` snapshot delivery.
    pub fn execute_mobile_command(
        self: &Arc<Self>,
        device_id: &str,
        client_action_id: &str,
        action: &str,
        payload: &Value,
    ) -> MobileCommandOutcome {
        if !client_action_id.is_empty() {
            let h = self.hub.lock().unwrap();
            if let Some(cached) = h.idempotency_map.get(client_action_id) {
                return cached.clone();
            }
            let seq_hint = h.seq_id;
            let replay_dto = Arc::clone(&h.latest_dto);
            drop(h);
            // Durable cross-restart replay check from SQLite v10 `v31_sync_commands`
            if let Ok(Some(saved_json)) = self.store.v31_lookup_sync_command(client_action_id) {
                if let Ok(val) = serde_json::from_str::<Value>(&saved_json) {
                    let msg = val
                        .get("message")
                        .and_then(Value::as_str)
                        .unwrap_or("Replayed")
                        .to_string();
                    let data = val.get("data").cloned();
                    return MobileCommandOutcome {
                        ok: true,
                        client_action_id: client_action_id.to_string(),
                        message: msg,
                        server_boot_id: self.server_boot_id.clone(),
                        seq_id: val.get("seq_id").and_then(Value::as_u64).unwrap_or(seq_hint),
                        artifact_content_md: None,
                        error: None,
                        data,
                        state: Some(replay_dto),
                    };
                }
            }
        }

        // P0-08: Optimistic concurrency check (`expected_revision` + `domain`) through `SyncHubState`
        let v31_domain = payload
            .get("domain")
            .and_then(Value::as_str)
            .unwrap_or(match action {
                "send_message" => "chat",
                "create_commit_candidate"
                | "approve_commit_candidate"
                | "execute_luna_commit"
                | "reconcile_commit"
                | "v31_prepare_commit_candidate"
                | "v31_select_candidate_hunks"
                | "v31_create_commit_candidate"
                | "v31_approve_commit_candidate"
                | "v31_execute_luna_commit"
                | "v31_reconcile_commit"
                | "vcp_local_commit" => "commit",
                "decide_scope_expansion"
                | "approve_task_write"
                | "request_write_approval"
                | "request_scope_expansion"
                | "reconcile_ownership"
                | "v31_grant_decision"
                | "v31_decide_permission_request"
                | "v31_revoke_grant"
                | "v31_reconcile_lock"
                | "decide_approval" => "grants",
                "v31_run_quality_check" => "quality",
                "sync_bridge_docs" | "ensure_bridge_gitignore" => "artifacts",
                _ => "workflow",
            });
        if let Some(exp_rev) = payload.get("expected_revision").and_then(Value::as_u64) {
            let cur_rev = self.store.v31_get_domain_revision(v31_domain).unwrap_or(1);
            let check_res = {
                let mut h = self.hub.lock().unwrap();
                h.domain_revisions
                    .insert(v31_domain.to_string(), cur_rev);
                h.sync_hub
                    .domain_revisions
                    .insert(v31_domain.to_string(), cur_rev);
                h.sync_hub
                    .check_or_replay_command(client_action_id, v31_domain, Some(exp_rev))
            };
            if let Err(conflict) = check_res {
                let conflict_msg = format!(
                    "REVISION_CONFLICT: domain '{}' expected v{}, PC is at v{}. Reload before retrying.",
                    v31_domain, exp_rev, conflict.domain_revision
                );
                let fresh_snap = self.runtime.snapshot_arc();
                let mut h = self.hub.lock().unwrap();
                h.latest_snap = fresh_snap;
                h.domain_revisions
                    .insert(v31_domain.to_string(), conflict.domain_revision);
                h.sync_hub
                    .domain_revisions
                    .insert(v31_domain.to_string(), conflict.domain_revision);
                let seq = h.seq_id;
                let mut dto_val = project_mobile_sync_state(
                    &self.server_boot_id,
                    seq,
                    &self.pc_name,
                    &h.tailscale_ip,
                    &self.state_db_path,
                    &h.paired_devices,
                    &h.latest_snap,
                    &self.plan_cache,
                );
                dto_val.domain_revisions = h.domain_revisions.clone();
                let dto = Arc::new(dto_val);
                h.latest_dto = Arc::clone(&dto);
                h.dto_dirty = false;
                drop(h);
                return MobileCommandOutcome {
                    ok: false,
                    client_action_id: client_action_id.to_string(),
                    message: conflict_msg.clone(),
                    server_boot_id: self.server_boot_id.clone(),
                    seq_id: seq,
                    artifact_content_md: None,
                    error: Some(conflict_msg),
                    data: Some(json!({
                        "code": "REVISION_CONFLICT",
                        "error_code": "REVISION_CONFLICT",
                        "domain": v31_domain,
                        "expected_revision": exp_rev,
                        "current_revision": conflict.domain_revision
                    })),
                    state: Some(dto),
                };
            }
        }

        let seq_before_dispatch = self.hub.lock().unwrap().seq_id;
        let res = self.dispatch_action_inner(device_id, action, payload);
        let is_readonly_action = matches!(
            action,
            "read_artifact_detail"
                | "list_workspace_files"
                | "v31_ask_codex_step"
                | "v31_recheck_step"
                | "v31_analyze_rca"
                | "v31_set_device_view"
                | "test_mobile_push"
        );
        let include_inline_state = !is_readonly_action && action != "revoke_self_device";
        let is_stale_scope_err = matches!(&res, Err(e) if e.starts_with("STALE_SCOPE"));
        let (cur_seq, inline_state, stale_scope_data) = {
            let fresh_snap = self.runtime.snapshot_arc();
            let mut h = self.hub.lock().unwrap();
            let stale_data = if is_stale_scope_err {
                let ap_id = payload
                    .get("approval_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let maybe_ap = fresh_snap
                    .governance
                    .approvals
                    .iter()
                    .find(|a| a.approval_id == ap_id);
                let maybe_task = maybe_ap.and_then(|ap| {
                    fresh_snap
                        .orchestration
                        .tasks
                        .iter()
                        .find(|t| t.task_id == ap.task_id)
                });
                if let (Some(ap), Some(t)) = (maybe_ap, maybe_task) {
                    let latest_current = t.target_paths.clone();
                    let proposed: Vec<String> = payload
                        .get("selected_add_paths")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(Value::as_str)
                                .map(|s| s.trim().replace('\\', "/"))
                                .filter(|s| !s.is_empty())
                                .collect::<Vec<_>>()
                        })
                        .filter(|v| !v.is_empty())
                        .unwrap_or_else(|| {
                            ap.conditions
                                .iter()
                                .flat_map(|c| c.allowed_path_prefixes.iter().cloned())
                                .map(|p| p.trim().replace('\\', "/"))
                                .filter(|p| !p.is_empty())
                                .collect()
                        });
                    let mut latest_after = latest_current.clone();
                    for p in &proposed {
                        if !latest_after.iter().any(|e| e.eq_ignore_ascii_case(p)) {
                            latest_after.push(p.clone());
                        }
                    }
                    Some(json!({
                        "code": "STALE_SCOPE",
                        "task_id": t.task_id,
                        "approval_id": ap.approval_id,
                        "latest_current_paths": latest_current,
                        "latest_after_paths": latest_after,
                    }))
                } else {
                    Some(json!({ "code": "STALE_SCOPE" }))
                }
            } else {
                None
            };
            let should_send_state = include_inline_state;
            if should_send_state {
                // Bump domain revision on every successful mutating command (even if client_action_id is empty!)
                if res.is_ok() {
                    if let Ok((bumped_seq, bumped_rev)) =
                        self.store.v31_bump_domain_revision(v31_domain)
                    {
                        h.domain_revisions
                            .insert(v31_domain.to_string(), bumped_rev);
                        h.sync_hub
                            .domain_revisions
                            .insert(v31_domain.to_string(), bumped_rev);
                        let _ = h.sync_hub.apply_event_to_device(
                            device_id,
                            bumped_seq,
                            v31_domain,
                            bumped_rev,
                        );
                    }
                }
                let codex_msgs = &fresh_snap.slot(SlotId::Codex).messages;
                let next_harvest_key = (
                    codex_msgs.len(),
                    codex_msgs.last().map(|m| m.id).unwrap_or(0),
                    codex_msgs.last().is_some_and(|m| m.streaming),
                );
                if next_harvest_key != h.last_codex_harvest_key {
                    h.last_codex_harvest_key = next_harvest_key;
                    Self::harvest_plan_proposals_into(&fresh_snap, &mut h.known_plan_proposals);
                }
                h.latest_snap = fresh_snap;
                if h.seq_id == seq_before_dispatch {
                    h.seq_id = h.seq_id.saturating_add(1);
                }
                let mut dto_val = project_mobile_sync_state(
                    &self.server_boot_id,
                    h.seq_id,
                    &self.pc_name,
                    &h.tailscale_ip,
                    &self.state_db_path,
                    &h.paired_devices,
                    &h.latest_snap,
                    &self.plan_cache,
                );
                dto_val.domain_revisions = h.domain_revisions.clone();
                let dto = Arc::new(dto_val);
                h.latest_dto = Arc::clone(&dto);
                h.dto_dirty = false;
                let seq_out = h.seq_id;
                (seq_out, Some(dto), stale_data)
            } else {
                // Only bump domain revision for real mutating commands (never read-only queries!)
                if res.is_ok() && !is_readonly_action {
                    if let Ok((bumped_seq, bumped_rev)) =
                        self.store.v31_bump_domain_revision(v31_domain)
                    {
                        h.domain_revisions
                            .insert(v31_domain.to_string(), bumped_rev);
                        h.sync_hub
                            .domain_revisions
                            .insert(v31_domain.to_string(), bumped_rev);
                        let _ = h.sync_hub.apply_event_to_device(
                            device_id,
                            bumped_seq,
                            v31_domain,
                            bumped_rev,
                        );
                    }
                }
                (h.seq_id, None, stale_data)
            }
        };

        let outcome = match res {
            Ok((msg, data)) => {
                let artifact_content_md = if action == "read_artifact_detail" {
                    data.as_ref()
                        .and_then(|d| d.get("content_md"))
                        .and_then(Value::as_str)
                        .map(ToString::to_string)
                } else {
                    None
                };
                MobileCommandOutcome {
                    ok: true,
                    client_action_id: client_action_id.to_string(),
                    message: msg,
                    server_boot_id: self.server_boot_id.clone(),
                    seq_id: cur_seq,
                    artifact_content_md,
                    error: None,
                    data,
                    state: inline_state,
                }
            }
            Err(err_msg) => MobileCommandOutcome {
                ok: false,
                client_action_id: client_action_id.to_string(),
                message: err_msg.clone(),
                server_boot_id: self.server_boot_id.clone(),
                seq_id: cur_seq,
                artifact_content_md: None,
                error: Some(err_msg),
                data: stale_scope_data,
                state: if include_inline_state { inline_state } else { None },
            },
        };

        // Cache ONLY successful MUTATING outcomes (`outcome.ok && !is_readonly_action`) so read-only queries stay fresh!
        if outcome.ok && !is_readonly_action && !client_action_id.is_empty() {
            let mut h = self.hub.lock().unwrap();
            let cur_rev = *h.domain_revisions.get(v31_domain).unwrap_or(&1);
            h.sync_hub.record_command_result(
                crate::orchestration::v31_hardening::SyncCommandResult {
                    ok: outcome.ok,
                    command_id: client_action_id.to_string(),
                    status: "completed".to_string(),
                    error: None,
                    deduplicated: false,
                    server_seq: cur_seq,
                    domain_revision: cur_rev,
                },
            );
            if let Ok(resp_json) = serde_json::to_string(&outcome) {
                let _ = self.store.v31_record_sync_command(
                    client_action_id,
                    device_id,
                    v31_domain,
                    "completed",
                    &resp_json,
                    cur_seq,
                    cur_rev,
                    Utc::now().timestamp_millis(),
                );
            }
            if !h.idempotency_map.contains_key(client_action_id) {
                if h.idempotency_order.len() >= IDEMPOTENCY_CACHE_CAPACITY {
                    if let Some(oldest) = h.idempotency_order.pop_front() {
                        h.idempotency_map.remove(&oldest);
                    }
                }
                h.idempotency_order.push_back(client_action_id.to_string());
                h.idempotency_map
                    .insert(client_action_id.to_string(), outcome.clone());
            }
        }

        outcome
    }

    fn active_project_and_ws(snap: &RuntimeSnapshot) -> (String, String, String) {
        if let Some(p) = snap
            .registered_projects
            .iter()
            .find(|p| p.is_selected)
            .or_else(|| snap.registered_projects.first())
        {
            (
                p.project_id.clone(),
                p.name.clone(),
                p.workspace_path.clone(),
            )
        } else {
            (
                "local".to_string(),
                "Local Workspace".to_string(),
                snap.app_settings.default_workspace_path.clone(),
            )
        }
    }

    fn parse_slot_arg(payload: &Value, key: &str) -> Result<SlotId, String> {
        let raw = payload
            .get(key)
            .or_else(|| payload.get("slot_id"))
            .or_else(|| payload.get("target"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim();
        if raw.eq_ignore_ascii_case("group") {
            return Ok(SlotId::Codex);
        }
        SlotId::from_id_str(raw).ok_or_else(|| format!("Slot không hợp lệ: '{}'", raw))
    }

    fn resolve_target_task_id(&self, snap: &RuntimeSnapshot, payload: &Value) -> Result<String, String> {
        if let Some(tid) = payload
            .get("task_id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            return Ok(tid.to_string());
        }
        if !snap.orchestration.control.active_task_id.trim().is_empty() {
            return Ok(snap.orchestration.control.active_task_id.clone());
        }
        snap.orchestration
            .tasks
            .first()
            .map(|t| t.task_id.clone())
            .ok_or_else(|| "Chưa có tác vụ quy trình đang hoạt động.".to_string())
    }

    fn find_plan_proposal(
        &self,
        snap: &RuntimeSnapshot,
        plan_uid: &str,
        raw_plan_markdown: &str,
        fallback_body: &str,
        workspace_path: &str,
    ) -> Option<WorkflowPlanProposal> {
        if !raw_plan_markdown.trim().is_empty() {
            if let (_, Some(p)) = extract_plan_from_markdown(raw_plan_markdown, workspace_path) {
                if plan_uid.is_empty() || p.plan_uid == plan_uid {
                    return Some(p);
                }
            }
        }
        if !plan_uid.is_empty() {
            if let Ok(h) = self.hub.lock() {
                if let Some(cached) = h.known_plan_proposals.get(plan_uid) {
                    return Some(cached.clone());
                }
            }
        }
        if !fallback_body.trim().is_empty() {
            if let (_, Some(p)) = extract_plan_from_markdown(fallback_body, workspace_path) {
                if plan_uid.is_empty() || p.plan_uid == plan_uid {
                    return Some(p);
                }
            }
        }
        for sid in SlotId::ALL {
            for m in snap.slot(sid).messages.iter().rev() {
                if m.sender_kind == "agent" && !m.streaming && m.body.contains("bridge-plan") {
                    if let (_, Some(p)) = extract_plan_from_markdown(&m.body, workspace_path) {
                        if plan_uid.is_empty() || p.plan_uid == plan_uid {
                            return Some(p);
                        }
                    }
                }
            }
        }
        None
    }

    fn dispatch_action_inner(
        self: &Arc<Self>,
        device_id: &str,
        action: &str,
        payload: &Value,
    ) -> Result<(String, Option<Value>), String> {
        let rt = &self.runtime;
        let snap = rt.snapshot();
        let vi = !snap.app_settings.language.trim().eq_ignore_ascii_case("en");
        let (_proj_id, proj_name, ws) = Self::active_project_and_ws(&snap);

        match action {
            // ---------------- 1. INTERACTION ----------------
            "send_message" => {
                let target_raw = payload
                    .get("target")
                    .or_else(|| payload.get("slot_id"))
                    .and_then(Value::as_str)
                    .unwrap_or("group")
                    .trim();
                let slot = if target_raw.eq_ignore_ascii_case("group") || target_raw.is_empty() {
                    snap.active_coordinator_slot()
                } else {
                    SlotId::from_id_str(target_raw)
                        .ok_or_else(|| format!("Slot không hợp lệ: '{}'", target_raw))?
                };
                let raw_text = payload
                    .get("text")
                    .or_else(|| payload.get("prompt"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let image_ids: Vec<String> = payload
                    .get("image_ids")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                if image_ids.len() > crate::runtime::chat_images::MAX_CHAT_IMAGES_PER_MESSAGE {
                    return Err(if vi {
                        "Mỗi tin nhắn chỉ được đính kèm tối đa 10 ảnh.".into()
                    } else {
                        "Maximum 10 images per message.".into()
                    });
                }
                if raw_text.trim().is_empty() && image_ids.is_empty() {
                    return Err(if vi {
                        "Nội dung tin nhắn không được để trống.".into()
                    } else {
                        "Message text cannot be empty.".into()
                    });
                }
                let mut resolved_images = Vec::with_capacity(image_ids.len());
                for id in &image_ids {
                    resolved_images.push(
                        crate::runtime::chat_images::resolve_chat_image_in_workspace(&ws, id)?,
                    );
                }
                let ask_plan = payload
                    .get("ask_plan")
                    .or_else(|| payload.get("ask_codex_for_plan"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let call_subagent = payload
                    .get("call_subagent")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                // V3.1 Decision 2.1: direct subagent call is completely removed!
                if call_subagent {
                    return Err("Tính năng 'Gọi agent con trực tiếp' đã bị loại bỏ theo V3.1. Hãy gửi yêu cầu tại Kênh chung — Codex.".into());
                }
                let is_group = target_raw.eq_ignore_ascii_case("group")
                    || target_raw.eq_ignore_ascii_case("general")
                    || target_raw.is_empty();
                // V3.1 Decision 2.1 / Section 11 (P1-1): ONLY `Kênh chung — Codex` (`group`/`general`) allows input;
                // every individual agent channel (`01 Codex` .. `08 Carbon Orchestrator`) is strictly read-only history!
                let channel_for_v31 = if is_group {
                    "general"
                } else {
                    slot.id_str()
                };
                let mode_raw = payload
                    .get("chat_mode")
                    .and_then(Value::as_str)
                    .unwrap_or(if ask_plan { "plan" } else { "exchange" });
                let survey_target_opt = payload.get("survey_target").and_then(Value::as_str);
                let plan_wrapped = if mode_raw.eq_ignore_ascii_case("plan") || ask_plan {
                    Some(append_plan_mode_instruction_with_docs(
                        raw_text,
                        &proj_name,
                        &ws,
                        &snap.app_settings.language,
                        &snap.app_settings.bridge_docs_folder,
                    ))
                } else {
                    None
                };
                let (suggestion, actual_slot) = rt.v31_send_general_chat_with_images(
                    channel_for_v31,
                    mode_raw,
                    survey_target_opt,
                    raw_text.to_string(),
                    plan_wrapped,
                    &ws,
                    resolved_images,
                )?;
                Ok((
                    if vi {
                        format!("Đã gửi tin nhắn tới {}.", actual_slot.display_name())
                    } else {
                        format!("Dispatched message to {}.", actual_slot.display_name())
                    },
                    Some(json!({
                        "slot_id": actual_slot.id_str(),
                        "chat_mode": mode_raw,
                        "mode_suggestion": suggestion.map(|m| m.as_str()).unwrap_or("")
                    })),
                ))
            }
            "v31_set_survey_target" => {
                let target = payload
                    .get("survey_target")
                    .or_else(|| payload.get("target"))
                    .and_then(Value::as_str)
                    .unwrap_or("auto");
                let norm = rt.v31_set_survey_target(target);
                Ok((
                    format!("Đã chọn đặc vụ khảo sát: {}", norm),
                    Some(json!({ "survey_target": norm })),
                ))
            }
            "v31_dismiss_pending_context" => {
                let new_epoch = rt.v31_dismiss_pending_context(&ws);
                Ok((
                    "Đã ngắt nối ngữ cảnh cũ cho chủ đề mới.".to_string(),
                    Some(json!({ "context_epoch": new_epoch })),
                ))
            }
            "cancel_slot_turn" => {
                let slot = Self::parse_slot_arg(payload, "slot_id")?;
                rt.cancel_active_turn(slot);
                Ok((
                    if vi {
                        format!("Đã gửi yêu cầu dừng lượt của {}.", slot.display_name())
                    } else {
                        format!("Requested turn cancellation for {}.", slot.display_name())
                    },
                    None,
                ))
            }
            "approve_plan" => {
                let plan_uid = payload
                    .get("plan_uid")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let raw_plan_md = payload
                    .get("raw_plan_markdown")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let msg_body = payload
                    .get("message_body")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let start_immediately = payload
                    .get("start_immediately")
                    .and_then(Value::as_bool)
                    .unwrap_or(true);
                let explicit_image_ids: Vec<String> = payload
                    .get("image_ids")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                let ws_for_imgs = ws.clone();
                let proposal = self
                    .find_plan_proposal(&snap, plan_uid, raw_plan_md, msg_body, &ws)
                    .ok_or_else(|| {
                        if vi {
                            "Không tìm thấy Thẻ Kế hoạch tương ứng. Hãy kéo làm mới trang Tương tác và thử lại.".to_string()
                        } else {
                            "Could not locate matching Workflow Plan Proposal. Pull to refresh Interaction and retry.".to_string()
                        }
                    })?;
                let p_uid = proposal.plan_uid.clone();
                let (done_tx, done_rx) = mpsc::sync_channel(1);
                let ctrl_err = Arc::clone(self);
                rt.spawn_approve_or_create_plan_async(
                    proposal,
                    proj_name,
                    ws,
                    start_immediately,
                    start_immediately,
                    move |res| {
                        if done_tx.send(res).is_err() {
                            // Timed out waiting synchronously; surface async error if it failed later
                        }
                        let _ = ctrl_err;
                    },
                )?;
                match done_rx.recv_timeout(Duration::from_secs(8)) {
                    Ok(Ok((task, ops, note_opt))) => {
                        if !explicit_image_ids.is_empty() {
                            let _ = rt.bind_task_image_ids(
                                &task.task_id,
                                &ws_for_imgs,
                                &explicit_image_ids,
                            );
                        }
                        let _ = self.store.resolve_notifications_by_target(
                            "open_plan",
                            "",
                            &p_uid,
                            "resolved_on_mobile",
                        );
                        let msg = if vi {
                            if start_immediately {
                                format!(
                                    "Đã tạo & kích hoạt quy trình {} ({} bước).",
                                    task.task_id,
                                    ops.len()
                                )
                            } else {
                                format!(
                                    "Đã tạo sơ đồ quy trình {} ({} bước).",
                                    task.task_id,
                                    ops.len()
                                )
                            }
                        } else if start_immediately {
                            format!(
                                "Created & activated workflow {} ({} steps).",
                                task.task_id,
                                ops.len()
                            )
                        } else {
                            format!("Created workflow DAG {} ({} steps).", task.task_id, ops.len())
                        };
                        Ok((
                            msg,
                            Some(json!({
                                "plan_uid": p_uid,
                                "task_id": task.task_id,
                                "steps_count": ops.len(),
                                "dispatch_note": note_opt,
                            })),
                        ))
                    }
                    Ok(Err(err_msg)) => Err(err_msg),
                    Err(_) => Ok((
                        if vi {
                            "Đang hoàn tất khởi tạo quy trình trên máy tính...".into()
                        } else {
                            "Finalizing workflow creation on PC...".into()
                        },
                        Some(json!({"plan_uid": p_uid})),
                    )),
                }
            }
            "translate_text" => {
                let source_key = payload
                    .get("source_key")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let raw_text = payload
                    .get("text")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let text = resolve_full_translatable_text(
                    &snap,
                    &self.store,
                    &ws,
                    &source_key,
                    payload,
                    &raw_text,
                );
                if source_key.is_empty() || text.trim().is_empty() {
                    return Err("Thiếu source_key hoặc nội dung cần dịch.".into());
                }
                rt.translate_or_toggle_vi(source_key.clone(), text);
                Ok((
                    if vi {
                        "Đang dịch sang Tiếng Việt...".into()
                    } else {
                        "Translating to Vietnamese...".into()
                    },
                    Some(json!({"source_key": source_key})),
                ))
            }
            "load_older_history" => {
                let target_raw = payload
                    .get("slot_id")
                    .or_else(|| payload.get("target"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let is_group = target_raw.is_empty()
                    || target_raw.eq_ignore_ascii_case("group")
                    || target_raw.eq_ignore_ascii_case("general");
                if is_group {
                    for &sid in &SlotId::ALL {
                        if snap.slot(sid).history_has_more
                            || !snap.slot(sid).active_session_id.is_empty()
                        {
                            rt.load_older_history(sid);
                        }
                    }
                    dto::bump_mobile_history_window_bonus(40);
                } else {
                    let slot = Self::parse_slot_arg(payload, "slot_id")?;
                    rt.load_older_history(slot);
                    dto::bump_mobile_history_window_bonus(32);
                }
                Ok(("Đang tải lịch sử cũ hơn...".into(), None))
            }

            // ---------------- 2. WORKFLOWS ----------------
            "select_task" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                rt.select_orchestrated_task(&tid)?;
                Ok((format!("Đã chọn quy trình {}.", tid), Some(json!({"task_id": tid}))))
            }
            "set_execution_mode" => {
                let raw = payload
                    .get("mode")
                    .and_then(Value::as_str)
                    .unwrap_or("manual")
                    .trim()
                    .to_ascii_lowercase();
                let mode = match raw.as_str() {
                    "read_only" | "review_only" => ExecutionMode::ReviewOnly,
                    "manual" | "manual_task" => ExecutionMode::ManualTaskExecution,
                    "selected_task" | "auto" => ExecutionMode::SelectedTaskExecution,
                    "bounded_auto" | "bounded_autonomous" => {
                        ExecutionMode::BoundedAutonomousExecution
                    }
                    _ => return Err(format!("Chế độ thực thi không hợp lệ: '{}'", raw)),
                };
                rt.set_execution_mode(mode)?;
                Ok(("Đã cập nhật chế độ điều phối.".into(), None))
            }
            "run_primary_step" => {
                let ctrl_cb = Arc::clone(self);
                rt.spawn_run_primary_orchestration_async(ws, move |res| {
                    if let Err(e) = res {
                        ctrl_cb.notify_async_error("Chạy bước quy trình", e);
                    }
                })?;
                Ok((
                    if vi {
                        "Đang kiểm tra cổng điều phối & khởi chạy bước...".into()
                    } else {
                        "Evaluating handover gates & dispatching step...".into()
                    },
                    None,
                ))
            }
            "pause_orchestration" => {
                rt.pause_orchestration()?;
                Ok((
                    if vi { "Đã tạm dừng điều phối.".into() } else { "Orchestration paused.".into() },
                    None,
                ))
            }
            "resume_orchestration" => {
                rt.resume_orchestration()?;
                Ok((
                    if vi { "Đã tiếp tục điều phối.".into() } else { "Orchestration resumed.".into() },
                    None,
                ))
            }
            "cancel_orchestration" => {
                rt.cancel_orchestration()?;
                Ok((
                    if vi { "Đã gửi lệnh hủy điều phối.".into() } else { "Cancellation requested.".into() },
                    None,
                ))
            }
            "retry_step" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let op_opt = payload
                    .get("operation_id")
                    .or_else(|| payload.get("op_id"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                let ctrl_cb = Arc::clone(self);
                rt.spawn_retry_recoverable_operation_async(tid, op_opt, ws, move |res| {
                    if let Err(e) = res {
                        ctrl_cb.notify_async_error("Chạy lại bước", e);
                    }
                })?;
                Ok(("Đang khôi phục & chạy lại bước...".into(), None))
            }
            "resolve_via_codex" => {
                if let Some(tid) = payload
                    .get("task_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != snap.orchestration.control.active_task_id)
                {
                    let _ = rt.select_orchestrated_task(tid);
                }
                let ctrl_cb = Arc::clone(self);
                let msg = rt.spawn_resolve_blocked_step_via_codex_and_rerun(ws, move |res| {
                    if let Err(e) = res {
                        ctrl_cb.notify_async_error("Codex thẩm định (DA2)", e);
                    }
                })?;
                Ok((msg, None))
            }
            "user_grant_and_rerun" => {
                if let Some(tid) = payload
                    .get("task_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != snap.orchestration.control.active_task_id)
                {
                    let _ = rt.select_orchestrated_task(tid);
                }
                let ctrl_cb = Arc::clone(self);
                rt.spawn_user_grant_and_rerun_async(ws, move |res| {
                    if let Err(e) = res {
                        ctrl_cb.notify_async_error("Cấp quyền & chạy lại", e);
                    }
                })?;
                Ok(("Đang cấp quyền phạm vi (DA3) & chạy lại bước...".into(), None))
            }
            "accept_existing_targets" => {
                if let Some(tid) = payload
                    .get("task_id")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty() && *s != snap.orchestration.control.active_task_id)
                {
                    let _ = rt.select_orchestrated_task(tid);
                }
                let ctrl_cb = Arc::clone(self);
                rt.spawn_accept_existing_and_verify_async(ws, move |res| {
                    if let Err(e) = res {
                        ctrl_cb.notify_async_error("Xác nhận tệp đích hiện có", e);
                    }
                })?;
                Ok(("Đang xác nhận SHA-256 tệp hiện có & chuyển sang Kiểm chứng...".into(), None))
            }
            "fast_accept_verified" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let _ = self.store.resolve_notifications_by_target(
                    "open_acceptance",
                    &tid,
                    "",
                    "resolved_on_mobile",
                );
                let ctrl_cb = Arc::clone(self);
                rt.spawn_fast_accept_verified_async(tid, move |res| {
                    if let Err(e) = res {
                        ctrl_cb.notify_async_error("Chốt nghiệm thu nhanh (DA3)", e);
                    }
                })?;
                Ok(("Đang chốt nghiệm thu nhanh (DA3) & bỏ qua sửa đổi thừa...".into(), None))
            }
            "reassess_task" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let ctrl_cb = Arc::clone(self);
                rt.spawn_reassess_task_async(tid, ws, move |res| {
                    if let Err(e) = res {
                        ctrl_cb.notify_async_error("Phân tích điểm chặn bởi Codex", e);
                    }
                })?;
                Ok(("Codex đang phân tích nguyên nhân gốc và lập đề xuất xử lý...".into(), None))
            }
            "accept_task_tech" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                rt.accept_task_technically(&tid)?;
                Ok((format!("Đã phê duyệt kỹ thuật {}.", tid), None))
            }
            "accept_task_user" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                rt.accept_task_as_user(&tid)?;
                Ok((format!("Đã nghiệm thu hoàn tất {}.", tid), None))
            }
            "vcp_local_commit" => {
                // V3.1: Eliminate legacy direct-commit bypass! Route strictly through Luna-Low candidate -> approve -> execute.
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let cand_id = payload
                    .get("candidate_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let req_id = payload
                    .get("request_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let luna_available = resolve_luna_available_for_mobile(rt, payload);
                if !cand_id.is_empty() && !req_id.is_empty() {
                    let res = rt.v31_execute_luna_commit(
                        cand_id,
                        req_id,
                        luna_available,
                        false,
                        device_id,
                    )?;
                    if !res.ok {
                        return Err(format!(
                            "{}: {}",
                            res.error_code.unwrap_or_else(|| "COMMIT_BLOCKED".into()),
                            res.message
                        ));
                    }
                    Ok((
                        format!("Luna – Low đã commit {}: {}", tid, res.commit_hash),
                        Some(serde_json::to_value(&res).unwrap_or_else(|_| json!({}))),
                    ))
                } else {
                    let msg_ov = payload.get("commit_message").and_then(Value::as_str);
                    let entry = rt.v31_prepare_luna_commit_candidate(
                        &tid,
                        msg_ov,
                        luna_available,
                        device_id,
                    )?;
                    Ok((
                        format!(
                            "Đã tạo CommitCandidate {} (gpt-6-luna · low) — vui lòng xem diff & duyệt trước khi commit.",
                            entry.candidate.candidate_id
                        ),
                        Some(serde_json::to_value(&entry).unwrap_or_else(|_| json!({}))),
                    ))
                }
            }
            "requeue_interrupted" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let op = rt.requeue_interrupted_operation(&tid)?;
                Ok((format!("Đã đưa bước {} vào hàng đợi lại.", op.operation_id), None))
            }
            "approve_task_write" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let ap = rt.approve_or_grant_active_task_write(&tid)?;
                Ok((
                    if vi {
                        format!("Đã cấp quyền ghi phạm vi cho tác vụ {}.", tid)
                    } else {
                        format!("Granted Task-scoped write approval for {}.", tid)
                    },
                    Some(json!({"task_id": tid, "approval_id": ap.approval_id})),
                ))
            }
            "acknowledge_unknown" => {
                let slot = Self::parse_slot_arg(payload, "slot_id")?;
                rt.spawn_acknowledge_unknown_async(slot, ws);
                Ok(("Đang đối soát trạng thái Slot...".into(), None))
            }

            // ---------------- 2B. STREAMLINED 1-CLICK WORKFLOW ACTIONS ----------------
            "streamlined_explain" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let exp = rt.streamlined_explain_permission(&tid)?;
                Ok((exp.clone(), Some(json!({"task_id": tid, "explanation": exp}))))
            }
            "streamlined_approve_continue" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let live = payload
                    .get("spawn_live_turn")
                    .and_then(Value::as_bool)
                    .unwrap_or(!cfg!(test));
                let msg = rt.streamlined_approve_and_continue(&tid, live)?;
                Ok((msg, Some(json!({"task_id": tid}))))
            }
            "streamlined_start_step" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let live = payload
                    .get("spawn_live_turn")
                    .and_then(Value::as_bool)
                    .unwrap_or(!cfg!(test));
                let msg = rt.streamlined_start_step(&tid, live)?;
                Ok((msg, Some(json!({"task_id": tid}))))
            }
            "streamlined_pause" => {
                let tid = self
                    .resolve_target_task_id(&snap, payload)
                    .unwrap_or_else(|_| snap.orchestration.control.active_task_id.clone());
                let msg = rt.streamlined_pause_step(&tid)?;
                Ok((msg, Some(json!({"task_id": tid}))))
            }
            "streamlined_change_approach" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let live = payload
                    .get("spawn_live_turn")
                    .and_then(Value::as_bool)
                    .unwrap_or(!cfg!(test));
                let msg = rt.streamlined_change_approach_and_retry(&tid, live)?;
                Ok((msg, Some(json!({"task_id": tid}))))
            }
            "streamlined_force_pass" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let live = payload
                    .get("spawn_live_turn")
                    .and_then(Value::as_bool)
                    .unwrap_or(!cfg!(test));
                let msg = rt.streamlined_force_pass_and_advance(&tid, live)?;
                Ok((msg, Some(json!({"task_id": tid}))))
            }
            "streamlined_reconnect_continue" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let live = payload
                    .get("spawn_live_turn")
                    .and_then(Value::as_bool)
                    .unwrap_or(!cfg!(test));
                let msg = rt.streamlined_reconnect_and_continue(&tid, live)?;
                Ok((msg, Some(json!({"task_id": tid}))))
            }
            "streamlined_recheck_condition" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let probe_override = payload
                    .get("probe_output")
                    .and_then(Value::as_str)
                    .map(|s| s.to_string());
                let live = payload
                    .get("spawn_live_turn")
                    .and_then(Value::as_bool)
                    .unwrap_or(!cfg!(test));
                let res = rt.streamlined_recheck_condition_and_continue(&tid, probe_override, live)?;
                Ok((res.message_vi, Some(json!({"task_id": tid, "resumed": res.resumed, "dispatched_op_id": res.dispatched_op_id}))))
            }
            "v4_update_requirement" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let new_text = payload
                    .get("requirement_text")
                    .or_else(|| payload.get("new_requirement"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let criteria: Vec<String> = payload
                    .get("acceptance_criteria")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect()
                    })
                    .unwrap_or_default();
                let (req_v, ctx_r, stale_n, cancelled_n) =
                    rt.v4_apply_live_requirement_change(&tid, &new_text, criteria)?;
                Ok((
                    format!(
                        "Đã cập nhật yêu cầu sống v{} (CTX R{}, đánh dấu {} khảo sát cũ hết hiệu lực, hủy {} lượt chờ).",
                        req_v, ctx_r, stale_n, cancelled_n
                    ),
                    Some(json!({
                        "task_id": tid,
                        "requirements_revision": req_v,
                        "context_revision": ctx_r,
                        "stale_research_requests": stale_n,
                        "cancelled_stale_ops": cancelled_n
                    })),
                ))
            }
            "v4_run_security_audit" => {
                let tid = payload.get("task_id").and_then(Value::as_str).unwrap_or("").trim().to_string();
                let scope_note = payload.get("scope_note").and_then(Value::as_str).unwrap_or("Kiểm tra bảo mật và logic toàn phạm vi").trim().to_string();
                let msg_id = rt.v4_queue_security_audit(&tid, &scope_note)?;
                Ok((format!("Đã gửi yêu cầu kiểm tra bảo mật/logic (chỉ đọc) tới Carbon & Sol ({}).", msg_id), Some(json!({"message_id": msg_id}))))
            }
            "v4_revoke_delegation" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let reason = payload.get("reason").and_then(Value::as_str).unwrap_or("Thu hồi từ Web/Mobile");
                let did = rt.v4_revoke_delegation(&tid, reason)?;
                Ok((format!("Đã thu hồi ủy quyền '{}'.", did), Some(json!({"delegation_id": did}))))
            }
            "v4_handoff_executor" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let from_s = payload.get("from_role").and_then(Value::as_str).unwrap_or("neon");
                let to_s = payload.get("to_role").and_then(Value::as_str).unwrap_or("hydragon");
                let rem = payload.get("remaining_summary").and_then(Value::as_str).unwrap_or("Tiếp tục phần việc còn lại.");
                let from_r = crate::orchestration::v4_department::DepartmentRole::from_actor_str(from_s).unwrap_or(crate::orchestration::v4_department::DepartmentRole::Neon);
                let to_r = crate::orchestration::v4_department::DepartmentRole::from_actor_str(to_s).unwrap_or(crate::orchestration::v4_department::DepartmentRole::Hydragon);
                let pkg = rt.v4_handoff_executor(&tid, from_r, to_r, rem)?;
                Ok((format!("Đã bàn giao ngữ cảnh {} ({}).", pkg.context_id, to_r.display_name()), Some(json!({"context_id": pkg.context_id}))))
            }
            "v4_submit_external_handoff" => {
                let hval = payload.get("handoff").cloned().unwrap_or_else(|| payload.clone());
                let handoff: crate::orchestration::v4_department::ExternalHandoffImport =
                    serde_json::from_value(hval).map_err(|e| format!("Dữ liệu bàn giao ngoài không hợp lệ: {}", e))?;
                let env = rt.v4_import_external_handoff(handoff)?;
                Ok((format!("Đã nhập bàn giao ngoài ({}).", env.message_id), Some(json!({"message_id": env.message_id}))))
            }
            "read_full_message" => {
                let target_uid = payload
                    .get("message_uid")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let target_id = payload
                    .get("message_id")
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                let preferred_slot = payload
                    .get("slot_id")
                    .and_then(Value::as_str)
                    .and_then(SlotId::from_id_str);
                let mut slot_order: Vec<SlotId> = Vec::with_capacity(SlotId::ALL.len());
                if let Some(ps) = preferred_slot {
                    slot_order.push(ps);
                }
                for &sid in &SlotId::ALL {
                    if Some(sid) != preferred_slot {
                        slot_order.push(sid);
                    }
                }
                let mut found: Option<(String, String, String)> = None;
                for sid in &slot_order {
                    if let Some(m) = snap.slot(*sid).messages.iter().find(|m| {
                        (!target_uid.is_empty()
                            && (m.message_uid == target_uid || m.id.to_string() == target_uid))
                            || (target_id > 0 && m.id == target_id)
                    }) {
                        let clean = if *sid == SlotId::Codex && m.body.contains("bridge-plan") {
                            crate::orchestration::plan::extract_plan_from_markdown(&m.body, &ws).0
                        } else if m.sender_kind == "you" {
                            crate::mobile_sync::dto::clean_visible_user_message_body(&m.body)
                        } else {
                            m.body.clone()
                        };
                        let uid_part = if m.message_uid.is_empty() {
                            m.id.to_string()
                        } else {
                            m.message_uid.clone()
                        };
                        let canonical_key = format!("msg:{}:{}", sid.id_str(), uid_part);
                        let legacy_key = format!("msg:{}", m.message_uid);
                        let tr = snap
                            .translations
                            .get(&canonical_key)
                            .or_else(|| {
                                if !m.message_uid.is_empty() {
                                    snap.translations.get(&legacy_key)
                                } else {
                                    None
                                }
                            })
                            .map(|r| r.translated_vi.clone())
                            .unwrap_or_default();
                        found = Some((uid_part, clean, tr));
                        break;
                    }
                }
                if found.is_none() && !target_uid.is_empty() {
                    for sid in &slot_order {
                        let s = snap.slot(*sid);
                        let sess_id = if !s.active_session_id.is_empty() {
                            &s.active_session_id
                        } else {
                            &s.selected_session_id
                        };
                        if let Ok(rows) = self.store.load_conversation_messages(
                            s.provider.as_str(),
                            sess_id,
                            2000,
                        ) {
                            if let Some(r) = rows.into_iter().find(|r| r.message_uid == target_uid) {
                                let clean = if *sid == SlotId::Codex
                                    && r.role == "agent"
                                    && r.content_md.contains("bridge-plan")
                                {
                                    crate::orchestration::plan::extract_plan_from_markdown(
                                        &r.content_md,
                                        &ws,
                                    )
                                    .0
                                } else if r.role == "you" {
                                    crate::mobile_sync::dto::clean_visible_user_message_body(
                                        &r.content_md,
                                    )
                                } else {
                                    r.content_md
                                };
                                let canonical_key =
                                    format!("msg:{}:{}", sid.id_str(), r.message_uid);
                                let legacy_key = format!("msg:{}", r.message_uid);
                                let tr = snap
                                    .translations
                                    .get(&canonical_key)
                                    .or_else(|| snap.translations.get(&legacy_key))
                                    .map(|rec| rec.translated_vi.clone())
                                    .unwrap_or_default();
                                found = Some((r.message_uid, clean, tr));
                                break;
                            }
                        }
                    }
                }
                let Some((uid, body, tr_vi)) = found else {
                    return Err("Không tìm thấy tin nhắn đầy đủ trong bộ nhớ hoặc lịch sử SQLite.".into());
                };
                let resp_uid = if uid.is_empty() {
                    target_uid.to_string()
                } else {
                    uid
                };
                Ok((
                    "Đã tải đầy đủ nội dung tin nhắn.".into(),
                    Some(json!({
                        "message_uid": resp_uid,
                        "body": body,
                        "translated_vi": tr_vi
                    })),
                ))
            }
            "read_full_turn_report" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let turn_id = payload
                    .get("turn_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let att_opt = snap
                    .orchestration
                    .attempts
                    .iter()
                    .find(|a| a.attempt_id == turn_id);
                let op_lookup = att_opt
                    .map(|a| a.operation_id.as_str())
                    .unwrap_or_else(|| turn_id.strip_prefix("op:").unwrap_or(turn_id));
                let op = snap
                    .orchestration
                    .operations
                    .iter()
                    .find(|o| o.operation_id == op_lookup || (o.task_id == tid && op_lookup.is_empty()))
                    .ok_or_else(|| "Không tìm thấy lượt chạy cần mở đầy đủ.".to_string())?;
                let report = att_opt
                    .map(|a| {
                        if !a.outcome_summary.trim().is_empty() {
                            a.outcome_summary.clone()
                        } else {
                            a.error_detail.clone()
                        }
                    })
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| {
                        if !op.evidence_summary.trim().is_empty() {
                            op.evidence_summary.clone()
                        } else {
                            op.blocker_reason.clone()
                        }
                    });
                let ev_key = att_opt
                    .map(|a| format!("ev_att:{}", a.attempt_id))
                    .unwrap_or_else(|| format!("ev:{}", op.operation_id));
                let tr_vi = snap
                    .translations
                    .get(&ev_key)
                    .or_else(|| snap.translations.get(&format!("ev:{}", op.operation_id)))
                    .map(|r| r.translated_vi.clone())
                    .unwrap_or_default();
                Ok((
                    "Đã tải đầy đủ báo cáo lượt chạy.".into(),
                    Some(json!({
                        "turn_id": turn_id,
                        "report_text": report,
                        "translated_report_vi": tr_vi,
                        "prompt_text": op.dispatched_prompt
                    })),
                ))
            }
            "streamlined_request_plan_adjustment" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let user_req = payload
                    .get("user_request")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                let live = payload
                    .get("spawn_live_codex")
                    .and_then(Value::as_bool)
                    .unwrap_or(!cfg!(test));
                rt.streamlined_request_plan_adjustment(&tid, user_req, live)?;
                Ok((
                    "Đang nhờ Codex điều chỉnh kế hoạch dựa trên các bước đã đạt...".into(),
                    Some(json!({"task_id": tid})),
                ))
            }
            "streamlined_analyze_step" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                rt.streamlined_analyze_step(&tid)?;
                Ok((
                    "Đang phân tích bước bằng đặc vụ nhẹ (Helium / Hydrogen)...".into(),
                    Some(json!({"task_id": tid})),
                ))
            }
            "streamlined_analyze_turn" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let turn_id = payload
                    .get("turn_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string();
                rt.streamlined_analyze_turn(&tid, &turn_id)?;
                Ok((
                    "Đang phân tích lượt chạy bằng đặc vụ nhẹ (Helium / Hydrogen)...".into(),
                    Some(json!({"task_id": tid, "turn_id": turn_id})),
                ))
            }
            "streamlined_decide_permission_items" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let approve = payload
                    .get("approve")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let selected_paths: Vec<String> = payload
                    .get("selected_paths")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let selected_commands: Vec<String> = payload
                    .get("selected_commands")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let live = payload
                    .get("spawn_live_turn")
                    .and_then(Value::as_bool)
                    .unwrap_or(!cfg!(test));
                let msg = rt.streamlined_decide_permission_items(
                    &tid,
                    approve,
                    selected_paths,
                    selected_commands,
                    live,
                )?;
                Ok((msg, Some(json!({"task_id": tid, "approved": approve}))))
            }
            "streamlined_retry_without_rejected" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let live = payload
                    .get("spawn_live_turn")
                    .and_then(Value::as_bool)
                    .unwrap_or(!cfg!(test));
                let msg = rt.streamlined_retry_without_rejected_permissions(&tid, live)?;
                Ok((msg, Some(json!({"task_id": tid}))))
            }
            "streamlined_select_acceptance_video" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let vid = payload
                    .get("video_id")
                    .and_then(Value::as_str)
                    .unwrap_or("v0_0000");
                rt.streamlined_select_acceptance_video(&tid, vid)?;
                Ok((
                    "Đã chọn video mẫu cho bước nghiệm thu.".into(),
                    Some(json!({"task_id": tid, "video_id": vid})),
                ))
            }
            "streamlined_run_carbon_acceptance" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let vid = payload.get("video_id").and_then(Value::as_str);
                let force_dev = payload
                    .get("force_dev_video")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let msg = rt.streamlined_run_carbon_acceptance_test(&tid, vid, force_dev)?;
                Ok((msg, Some(json!({"task_id": tid}))))
            }
            "streamlined_confirm_workflow_acceptance" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let msg = rt.streamlined_confirm_workflow_acceptance(&tid)?;
                Ok((msg, Some(json!({"task_id": tid}))))
            }
            "streamlined_propose_replan" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let dto = rt.streamlined_propose_forward_replan(&tid)?;
                Ok((
                    "Codex đã tạo đề xuất điều chỉnh kế hoạch cho các bước tiếp theo.".into(),
                    Some(serde_json::to_value(&dto).unwrap_or_else(|_| json!({}))),
                ))
            }
            "streamlined_apply_replan" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let live = payload
                    .get("auto_start")
                    .and_then(Value::as_bool)
                    .or_else(|| payload.get("spawn_live_turn").and_then(Value::as_bool))
                    .unwrap_or(!cfg!(test));
                let msg = rt.streamlined_apply_forward_replan(&tid, None, live)?;
                Ok((msg, Some(json!({"task_id": tid}))))
            }
            "streamlined_dismiss_replan" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                rt.streamlined_dismiss_forward_replan(&tid)?;
                Ok(("Đã giữ nguyên lộ trình hiện tại.".into(), None))
            }
            "streamlined_luna_commit" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let custom_msg = payload
                    .get("commit_message")
                    .and_then(Value::as_str)
                    .map(ToString::to_string);
                let sha = rt.streamlined_execute_designated_commit(&tid, custom_msg)?;
                let short: String = sha.chars().take(8).collect();
                Ok((
                    format!("Đã lưu code cục bộ thành công (mã commit: {}, không push).", short),
                    Some(json!({"task_id": tid, "commit_hash": sha})),
                ))
            }
            "streamlined_apply_gitignore" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let msg = rt.streamlined_apply_gitignore_suggestions(&tid)?;
                Ok((msg, Some(json!({"task_id": tid}))))
            }
            "streamlined_dismiss_commit" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                rt.streamlined_dismiss_commit_suggestion(&tid);
                Ok(("Đã tạm ẩn gợi ý commit.".into(), None))
            }

            // ---------------- 3. AGENTS & GOVERNANCE ----------------
            "connect_slot" => {
                let slot = Self::parse_slot_arg(payload, "slot_id")?;
                rt.connect_slot(slot, ws)?;
                Ok((format!("Đang kết nối {}...", slot.display_name()), None))
            }
            "disconnect_slot" => {
                let slot = Self::parse_slot_arg(payload, "slot_id")?;
                rt.disconnect_slot(slot, &ws);
                Ok((format!("Đã ngắt kết nối {}.", slot.display_name()), None))
            }
            "reconnect_slot" => {
                let slot = Self::parse_slot_arg(payload, "slot_id")?;
                rt.reconnect_slot(slot, ws)?;
                Ok((format!("Đang kết nối lại {}...", slot.display_name()), None))
            }
            "create_new_session" => {
                let slot = Self::parse_slot_arg(payload, "slot_id")?;
                let custom = payload
                    .get("custom_label")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string);
                rt.create_new_session_for_slot_with_label(slot, ws, custom)?;
                Ok((format!("Đang tạo phiên sạch mới cho {}...", slot.display_name()), None))
            }
            "bind_existing_session" => {
                let slot = Self::parse_slot_arg(payload, "slot_id")?;
                let sid = payload
                    .get("session_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if sid.is_empty() {
                    return Err("session_id không được để trống.".into());
                }
                let prov = snap.slot(slot).provider;
                let title = payload
                    .get("title")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .or_else(|| {
                        let list = match prov {
                            ProviderKind::Codex => &snap.codex_env.discovered_sessions,
                            ProviderKind::Agy => &snap.agy_env.discovered_sessions,
                        };
                        list.iter()
                            .find(|s| s.id == sid)
                            .and_then(|s| s.name.clone())
                    })
                    .unwrap_or_else(|| sid.clone());
                rt.bind_and_connect_existing_session(slot, sid, title, ws)?;
                Ok((format!("Đang gắn phiên & kết nối {}...", slot.display_name()), None))
            }
            "refresh_sessions" => {
                let prov_raw = payload
                    .get("provider")
                    .and_then(Value::as_str)
                    .unwrap_or("all")
                    .trim()
                    .to_ascii_lowercase();
                match prov_raw.as_str() {
                    "codex" => rt.refresh_provider_sessions(ProviderKind::Codex, ws),
                    "agy" => rt.refresh_provider_sessions(ProviderKind::Agy, ws),
                    _ => {
                        rt.refresh_provider_sessions(ProviderKind::Codex, ws.clone());
                        rt.refresh_provider_sessions(ProviderKind::Agy, ws);
                    }
                }
                Ok(("Đang làm mới danh sách phiên...".into(), None))
            }
            "toggle_favorite_session" => {
                let prov = match payload
                    .get("provider")
                    .and_then(Value::as_str)
                    .unwrap_or("agy")
                    .trim()
                    .to_ascii_lowercase()
                    .as_str()
                {
                    "codex" => ProviderKind::Codex,
                    _ => ProviderKind::Agy,
                };
                let sid = payload
                    .get("session_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let title = payload
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or(sid);
                if sid.is_empty() {
                    return Err("Thiếu session_id.".into());
                }
                let starred = rt.toggle_favorite(prov, sid, title, &ws, "")?;
                Ok((
                    if starred {
                        "Đã đánh dấu phiên yêu thích.".into()
                    } else {
                        "Đã bỏ đánh dấu yêu thích.".into()
                    },
                    Some(json!({"is_favorite": starred})),
                ))
            }
            "clear_flexible_context" => {
                rt.clear_flexible_assignment_context(&ws)?;
                Ok(("Đã xóa sạch ngữ cảnh Slot 5 · Flexible.".into(), None))
            }
            "request_write_approval" => {
                let slot = Self::parse_slot_arg(payload, "slot_id")?;
                let tid = self
                    .resolve_target_task_id(&snap, payload)
                    .unwrap_or_default();
                let ap = rt.request_governance_approval(
                    slot,
                    "write_workspace_source",
                    &proj_name,
                    &ws,
                    &tid,
                    ApprovalScope::Task,
                    &format!(
                        "Requested Task-scoped source write permission for {} from Bridge Mobile",
                        slot.display_name()
                    ),
                    vec![],
                )?;
                Ok(("Đã tạo yêu cầu cấp quyền ghi.".into(), Some(json!({"approval_id": ap.approval_id}))))
            }
            "decide_approval" => {
                let approval_id = payload
                    .get("approval_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if approval_id.is_empty() {
                    return Err("Thiếu approval_id.".into());
                }
                let decision = payload
                    .get("decision")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                let (status, conds, note) = match decision.as_str() {
                    "approve" | "approved" => (
                        ApprovalStatus::Approved,
                        None,
                        "Approved by Product Authority via Bridge Mobile.",
                    ),
                    "conditional" => (
                        ApprovalStatus::ConditionallyApproved,
                        Some(vec![ApprovalCondition {
                            condition_id: "cond-src-verified".into(),
                            description: "Restrict writes to src/ and require independent verification".into(),
                            allowed_path_prefixes: vec!["src/".into()],
                            requires_independent_verification: true,
                            satisfied: true,
                        }]),
                        "Conditionally approved by Product Authority via Bridge Mobile.",
                    ),
                    "reject" | "rejected" => (
                        ApprovalStatus::Rejected,
                        None,
                        "Rejected by Product Authority via Bridge Mobile.",
                    ),
                    "revoke" | "revoked" => (
                        ApprovalStatus::Revoked,
                        None,
                        "Revoked by Product Authority via Bridge Mobile.",
                    ),
                    _ => return Err(format!("Quyết định không hợp lệ: '{}'", decision)),
                };
                let is_scope_expansion = snap.governance.approvals.iter().any(|a| {
                    a.approval_id == approval_id && a.action_kind == "modify_task_target_scope"
                });
                if is_scope_expansion
                    && matches!(
                        decision.as_str(),
                        "approve" | "approved" | "reject" | "rejected"
                    )
                {
                    let approve = matches!(decision.as_str(), "approve" | "approved");
                    let res = rt.decide_scope_expansion_approval(
                        approval_id,
                        ApprovalActor::ProductAuthorityUi,
                        approve,
                        None,
                        note,
                        false,
                    )?;
                    let _ = self.store.resolve_notifications_by_target(
                        "open_scope_expansion",
                        &res.task_id,
                        "",
                        "resolved_on_mobile",
                    );
                    return Ok((
                        res.summary,
                        Some(json!({
                            "approval_id": res.approval.approval_id,
                            "task_id": res.task_id,
                            "approved": res.approved,
                            "saved_target_paths": res.saved_target_paths,
                        })),
                    ));
                }
                rt.decide_governance_approval(
                    approval_id,
                    ApprovalActor::ProductAuthorityUi,
                    status,
                    conds,
                    note,
                )?;
                Ok(("Đã cập nhật quyết định quản trị.".into(), None))
            }
            "list_workspace_files" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let query = payload
                    .get("query")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let limit = payload
                    .get("limit")
                    .and_then(Value::as_u64)
                    .map(|n| n as usize)
                    .unwrap_or(80);
                let (files, total) = rt.list_workspace_candidate_files(&tid, query, limit)?;
                Ok((
                    format!("Đã nạp {} / {} tệp khả dụng trong workspace.", files.len(), total),
                    Some(json!({
                        "task_id": tid,
                        "files": files,
                        "total": total,
                    })),
                ))
            }
            "request_scope_expansion" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let add_paths: Vec<String> =
                    if let Some(arr) = payload.get("add_paths").and_then(Value::as_array) {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect()
                    } else if let Some(raw) = payload.get("add_paths").and_then(Value::as_str) {
                        raw.split(|c| c == ',' || c == '\n' || c == ';')
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect()
                    } else {
                        Vec::new()
                    };
                let reason = payload
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let source = payload
                    .get("source")
                    .and_then(Value::as_str)
                    .map(|s| s.trim())
                    .filter(|s| matches!(*s, "workspace_picker" | "legacy_report_proposal" | "manual_flowcard"))
                    .unwrap_or("workspace_picker");
                let proposer = payload
                    .get("proposer_label")
                    .and_then(Value::as_str)
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or(match source {
                        "legacy_report_proposal" => "Carbon · trích xuất từ báo cáo kiểm chứng",
                        "workspace_picker" => "Người dùng (DA3) · chọn từ workspace",
                        _ => "Người dùng (DA3) · chọn trên flowcard",
                    });
                let summary = payload.get("summary").and_then(Value::as_str);
                let evidence = payload.get("evidence_excerpt").and_then(Value::as_str);
                let score_badge = payload.get("score_badge").and_then(Value::as_str);
                let ap = rt.create_scope_expansion_request(
                    &tid,
                    ApprovalActor::ProductAuthorityUi,
                    add_paths,
                    reason,
                    source,
                    Some(proposer),
                    summary,
                    evidence,
                    score_badge,
                    None,
                    None,
                )?;
                Ok((
                    format!(
                        "Đã tạo yêu cầu mở rộng phạm vi '{}' cho {}.",
                        ap.approval_id, tid
                    ),
                    Some(json!({
                        "approval_id": ap.approval_id,
                        "task_id": tid,
                        "status": ap.status.as_str(),
                    })),
                ))
            }
            "decide_scope_expansion" => {
                let approval_id = payload
                    .get("approval_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if approval_id.is_empty() {
                    return Err("Thiếu approval_id để quyết định mở rộng phạm vi.".into());
                }
                let decision = payload
                    .get("decision")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                let approve = match decision.as_str() {
                    "approve" | "approved" => true,
                    "reject" | "rejected" => false,
                    _ => return Err(format!("Quyết định không hợp lệ: '{}'", decision)),
                };
                let expected_base_paths: Option<Vec<String>> = payload
                    .get("expected_base_paths")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect()
                    });
                let selected_add_paths: Option<Vec<String>> = payload
                    .get("selected_add_paths")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty())
                            .collect()
                    });
                let reconfirmed_after_drift = payload
                    .get("reconfirmed_after_drift")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let note = payload.get("note").and_then(Value::as_str).unwrap_or("");
                let res = rt.decide_scope_expansion_approval_ex(
                    approval_id,
                    ApprovalActor::ProductAuthorityUi,
                    approve,
                    expected_base_paths.as_deref(),
                    selected_add_paths.as_deref(),
                    reconfirmed_after_drift,
                    note,
                    false,
                )?;
                let _ = self.store.resolve_notifications_by_target(
                    "open_scope_expansion",
                    &res.task_id,
                    "",
                    "resolved_on_mobile",
                );
                Ok((
                    res.summary,
                    Some(json!({
                        "approval_id": res.approval.approval_id,
                        "task_id": res.task_id,
                        "approved": res.approved,
                        "saved_target_paths": res.saved_target_paths,
                    })),
                ))
            }
            "run_repair_step_after_scope" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let approval_id = payload
                    .get("approval_id")
                    .and_then(Value::as_str)
                    .map(|s| s.trim())
                    .filter(|s| !s.is_empty());
                let res = rt.run_repair_step_after_scope_expansion(
                    &tid,
                    approval_id,
                    &ws,
                    true,
                    true,
                    false,
                )?;
                Ok((
                    res.summary,
                    Some(json!({
                        "task_id": res.task_id,
                        "operation_id": res.operation_id,
                        "reused_existing_queued": res.reused_existing_queued,
                        "replaced_stale_op_id": res.replaced_stale_op_id,
                        "target_paths": res.target_paths,
                    })),
                ))
            }
            "reconcile_ownership" => {
                let slot = Self::parse_slot_arg(payload, "slot_id")?;
                let note = payload
                    .get("note")
                    .and_then(Value::as_str)
                    .unwrap_or("Reconciled workspace ownership from Bridge Mobile.")
                    .to_string();
                let ctrl_cb = Arc::clone(self);
                rt.spawn_reconcile_ownership_async(slot, note, ws, move |res| {
                    if let Err(e) = res {
                        ctrl_cb.notify_async_error("Đối soát khóa ghi", e);
                    }
                })?;
                Ok(("Đang đối soát khóa ghi thư mục...".into(), None))
            }

            // ---------------- 4. ARTIFACTS ----------------
            "read_artifact_detail" => {
                let art_id = payload
                    .get("artifact_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if art_id.is_empty() {
                    return Err("Thiếu artifact_id.".into());
                }
                let data = self.read_artifact_detail_safe(&snap, art_id, &ws)?;
                Ok(("Đã tải chi tiết thành phẩm.".into(), Some(data)))
            }
            "sync_bridge_docs" => {
                let ctrl_cb = Arc::clone(self);
                rt.spawn_settings_blocking_job(
                    "syncing_bridge_docs",
                    |r| r.sync_all_project_bridge_documents(),
                    move |res| {
                        if let Err(e) = res {
                            ctrl_cb.notify_async_error("Đồng bộ .bridge/INDEX.md", e);
                        }
                    },
                )?;
                Ok(("Đang đồng bộ danh mục `.bridge/INDEX.md`...".into(), None))
            }
            "ensure_bridge_gitignore" => {
                let added = rt.ensure_active_project_bridge_gitignore()?;
                Ok((
                    if added {
                        "Đã thêm `.bridge/` vào `.gitignore`.".into()
                    } else {
                        "`.bridge/` đã có sẵn trong `.gitignore` (hoặc chưa khởi tạo Git).".into()
                    },
                    Some(json!({"added": added})),
                ))
            }

            // ---------------- 5. PROJECTS, QUOTAS & ALL 9 SETTINGS ----------------
            "select_project" => {
                let pid = payload
                    .get("project_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if pid.is_empty() {
                    return Err("Thiếu project_id.".into());
                }
                let sel = rt.select_registered_project(pid)?;
                rt.auto_connect_core_agents(sel.workspace_path.clone());
                Ok((format!("Đã chuyển sang dự án '{}'.", sel.name), None))
            }
            "register_project" => {
                let name = payload
                    .get("name")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let path = payload
                    .get("workspace_path")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let added = rt.register_project(name, path, true)?;
                Ok((
                    format!("Đã đăng ký dự án '{}'.", added.name),
                    Some(json!({"project_id": added.project_id})),
                ))
            }
            "remove_project" => {
                let pid = payload
                    .get("project_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                rt.remove_registered_project(pid)?;
                Ok(("Đã gỡ dự án khỏi danh sách.".into(), None))
            }
            "refresh_quotas" => {
                rt.refresh_all_quotas(ws);
                Ok(("Đang làm mới hạn mức 5h & Tuần...".into(), None))
            }
            "detect_runtimes" => {
                rt.detect_runtimes(ws);
                Ok(("Đang dò môi trường CLI...".into(), None))
            }
            "update_app_setting" | "commit_tunable_constant" => {
                let key = payload
                    .get("key")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let val_str = match payload.get("value") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Bool(b)) => if *b { "true".into() } else { "false".into() },
                    Some(Value::Number(n)) => n.to_string(),
                    _ => String::new(),
                };
                if key.is_empty() {
                    return Err("Thiếu tên cài đặt (key).".into());
                }
                let updated = rt.update_app_setting(key, &val_str)?;
                Ok((
                    format!("Đã lưu cài đặt '{}'.", key),
                    Some(json!({"key": key, "settings": updated})),
                ))
            }
            "commit_budget_limit" => {
                let bkey = payload
                    .get("budget_key")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let raw_val = match payload.get("value") {
                    Some(Value::Number(n)) => n.as_i64().unwrap_or(5) as i32,
                    Some(Value::String(s)) => s
                        .trim()
                        .parse::<i32>()
                        .map_err(|_| format!("Giới hạn ngân sách không hợp lệ: '{}'", s))?,
                    _ => return Err("Thiếu giá trị giới hạn ngân sách.".into()),
                };
                let rec = rt.update_shared_budget_limit(bkey, clamp_shared_budget_limit(raw_val))?;
                Ok((
                    format!("Đã cập nhật trần ngân sách '{}' -> {}.", rec.label, rec.limit),
                    Some(json!({"budget_key": rec.key, "limit": rec.limit})),
                ))
            }
            "reset_budgets_used" => {
                rt.reset_shared_budgets_used()?;
                Ok(("Đã đặt lại bộ đếm ngân sách đã dùng về 0.".into(), None))
            }
            "restore_default_budget_limits" => {
                rt.reset_shared_budget_limits()?;
                Ok(("Đã khôi phục trần ngân sách mặc định 5 / 5 / 3 / 3 / 2.".into(), None))
            }
            "reset_settings_default" => {
                // Keep mobile_sync_enabled active when resetting from an active mobile client so the phone doesn't cut off its own socket!
                let was_sync_on = snap.app_settings.mobile_sync_enabled;
                let was_port = snap.app_settings.mobile_sync_port;
                rt.reset_app_settings_to_default()?;
                if was_sync_on {
                    let _ = rt.update_app_setting("mobile_sync_enabled", "true");
                    let _ = rt.update_app_setting("mobile_sync_port", &was_port.to_string());
                }
                Ok(("Đã khôi phục cài đặt vận hành mặc định.".into(), None))
            }
            "cleanup_finished_tasks" => {
                let include_drafts = payload
                    .get("include_drafts")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let removed = rt.cleanup_finished_and_draft_tasks(include_drafts)?;
                Ok((
                    format!("Đã dọn dẹp {} quy trình đã đóng.", removed),
                    Some(json!({"removed_count": removed})),
                ))
            }
            "test_mobile_push" => {
                self.send_test_mobile_push()?;
                Ok(("Đã phát thông báo đẩy thử nghiệm qua ntfy (< 0,5s).".into(), None))
            }
            "revoke_self_device" => {
                let count = self.revoke_self_device(device_id)?;
                Ok((
                    if vi {
                        "Đã ngắt ghép đôi thiết bị hiện tại khỏi Bridge V2.".into()
                    } else {
                        "Unpaired current mobile device from Bridge V2.".into()
                    },
                    Some(json!({"revoked_count": count})),
                ))
            }
            "revoke_other_devices" => {
                let count = self.revoke_other_devices(device_id)?;
                Ok((
                    format!("Đã thu hồi {} thiết bị khác.", count),
                    Some(json!({"revoked_count": count})),
                ))
            }
            "revoke_all_devices" => {
                let count = self.revoke_all_devices()?;
                Ok((
                    format!("Đã thu hồi tất cả {} thiết bị ghép đôi.", count),
                    Some(json!({"revoked_count": count})),
                ))
            }
            // V3.1 Phase 2+ RC2: Unified through `RuntimeManager::v31_*` (shared state cache + SQLite v10)
            "v31_grant_decision" => {
                let decision = payload
                    .get("decision")
                    .and_then(Value::as_str)
                    .unwrap_or("deny");
                let wf_id = payload.get("workflow_id").and_then(Value::as_str).unwrap_or("");
                let step_id = payload.get("step_id").and_then(Value::as_str).unwrap_or("");
                let stage_id = payload.get("stage_id").and_then(Value::as_str).unwrap_or("");
                let agent = payload
                    .get("grantee_agent")
                    .and_then(Value::as_str)
                    .unwrap_or("Carbon Orchestrator");
                let kind = if payload.get("grant_kind").and_then(Value::as_str)
                    == Some("step_normal_scope")
                {
                    crate::orchestration::v31_hardening::GrantKind::StepNormalScope
                } else {
                    crate::orchestration::v31_hardening::GrantKind::OrchestratorTempRescue
                };
                let ttl_mins = payload
                    .get("ttl_minutes")
                    .and_then(Value::as_i64)
                    .unwrap_or(30);
                let ops: Vec<String> = payload
                    .get("allowed_operations")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_else(|| vec!["gui_control".to_string()]);
                let paths: Vec<String> = payload
                    .get("file_scope")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let cmd_spec = payload.get("command_spec").and_then(Value::as_str).map(ToString::to_string);
                let rs_id = payload.get("recovery_session_id").and_then(Value::as_str).unwrap_or("");
                match rt.v31_decide_grant(
                    wf_id, stage_id, step_id, agent, kind, decision, ttl_mins, ops, paths, cmd_spec, rs_id, device_id,
                )? {
                    Some(rec) => Ok((
                        format!("Đã cấp quyền {} (TTL {} phút) — sẵn sàng thực thi.", rec.grant_id, ttl_mins.clamp(1, 240)),
                        Some(json!({
                            "grant_id": rec.grant_id,
                            "status": "ready_to_execute",
                            "expires_at_ms": rec.expires_at_ms,
                            "isolated_temp_rescue": rec.is_isolated_temp_rescue()
                        })),
                    )),
                    None => Ok((
                        format!("Đã từ chối cấp quyền cho {} · {}.", wf_id, step_id),
                        Some(json!({"decision": "denied"})),
                    )),
                }
            }
            "v31_revoke_grant" => {
                let grant_id = payload
                    .get("grant_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let reason = payload
                    .get("reason")
                    .and_then(Value::as_str)
                    .unwrap_or("Thu hồi tức thì bởi người dùng");
                let rec = rt.v31_revoke_grant(grant_id, device_id, reason)?;
                Ok((
                    format!("Đã thu hồi quyền {} — dừng an toàn.", rec.grant_id),
                    Some(json!({"grant_id": rec.grant_id, "status": "revoked"})),
                ))
            }
            "v31_reconcile_lock" => {
                let confirmed = payload
                    .get("confirmed_stopped")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let ws_root = payload
                    .get("workspace_root")
                    .and_then(Value::as_str)
                    .unwrap_or(&ws);
                rt.v31_reconcile_interrupted_lock(ws_root, confirmed)?;
                Ok((
                    "Đã xác nhận phiên cũ dừng hẳn và nhả khóa workspace treo.".into(),
                    Some(json!({"reconciled": true})),
                ))
            }
            "v31_ask_codex_step" => {
                let wf_id = payload.get("workflow_id").and_then(Value::as_str).unwrap_or("");
                let step_id = payload.get("step_id").and_then(Value::as_str).unwrap_or("");
                let question = payload.get("question").and_then(Value::as_str).unwrap_or("");
                let ans = rt.v31_ask_codex_flowcard(wf_id, step_id, question)?;
                Ok((
                    ans.text.clone(),
                    Some(json!({"read_only": true, "answer": ans.text, "verdict": ans.verdict})),
                ))
            }
            "v31_recheck_step" => {
                let wf_id = payload.get("workflow_id").and_then(Value::as_str).unwrap_or("");
                let step_id = payload.get("step_id").and_then(Value::as_str).unwrap_or("");
                let live_digests: std::collections::BTreeMap<String, String> = payload
                    .get("live_digests")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default();
                let new_defects: Vec<crate::orchestration::v31_hardening::OpenDefectRecord> = payload
                    .get("new_defects")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default();
                let ans = rt.v31_recheck_flowcard(wf_id, step_id, &live_digests, &new_defects)?;
                Ok((
                    ans.text.clone(),
                    Some(json!({"verdict": ans.verdict, "answer": ans.text, "read_only": true})),
                ))
            }
            "v31_analyze_rca" => {
                let wf_id = payload.get("workflow_id").and_then(Value::as_str).unwrap_or("");
                let step_id = payload.get("step_id").and_then(Value::as_str).unwrap_or("");
                let ans = rt.v31_analyze_flowcard_rca(wf_id, step_id)?;
                Ok((
                    ans.text.clone(),
                    Some(json!({"read_only": true, "root_cause": ans.text, "verdict": ans.verdict})),
                ))
            }
            // V3.1 Phase 3: Deterministic 3-step remote commit via Codex Luna - Low (NO fallback!)
            "v31_create_commit_candidate" => {
                let wf_id = payload
                    .get("workflow_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let selected_ws = snap
                    .registered_projects
                    .iter()
                    .find(|p| p.is_selected)
                    .map(|p| p.workspace_path.clone())
                    .unwrap_or_default();
                let ws_path = payload
                    .get("workspace_path")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| selected_ws.clone());
                // P0-3: Validate workspace_path strictly against registered projects!
                let is_registered = snap
                    .registered_projects
                    .iter()
                    .any(|p| p.workspace_path.eq_ignore_ascii_case(&ws_path));
                if ws_path.is_empty() || !is_registered {
                    return Err("UNREGISTERED_WORKSPACE: workspace_path không thuộc dự án đã đăng ký.".into());
                }
                // Fail-closed defaults: NEVER trust client-spoofed `luna_available` in production (P1-3)!
                let luna_available = resolve_luna_available_for_mobile(rt, payload);
                let plan_version = payload
                    .get("plan_version")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32;
                let accepted_plan_version = payload
                    .get("accepted_plan_version")
                    .and_then(Value::as_u64)
                    .unwrap_or(0) as u32;
                let acceptance_id = payload
                    .get("acceptance_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let commit_message = payload
                    .get("commit_message")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let evidence_ok = payload
                    .get("evidence_all_valid")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if plan_version == 0 || acceptance_id.is_empty() || commit_message.is_empty() {
                    return Err("MISSING_CANDIDATE_FIELDS: Cần plan_version, acceptance_id và commit_message.".into());
                }
                let hunks: Vec<crate::runtime::commit_luna::DiffHunk> = payload
                    .get("hunks")
                    .cloned()
                    .and_then(|v| serde_json::from_value(v).ok())
                    .unwrap_or_default();
                let owned_keys: std::collections::BTreeSet<String> = payload
                    .get("owned_hunk_keys")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                // Remote callers may NEVER bypass USER_STAGED_INDEX_PRESENT!
                let cand = crate::runtime::commit_luna::create_commit_candidate(
                    crate::runtime::commit_luna::CreateCandidateInput {
                        repo: std::path::Path::new(&ws_path),
                        workflow_id: wf_id,
                        plan_version,
                        accepted_plan_version,
                        acceptance_id,
                        evidence_all_valid: evidence_ok,
                        luna_available,
                        hunks: &hunks,
                        owned_hunk_keys: &owned_keys,
                        commit_message,
                        origin: device_id,
                        allow_when_user_index_present: false,
                    },
                )
                .map_err(|e| {
                    format!(
                        "{}: {}",
                        e.error_code.unwrap_or_else(|| "COMMIT_BLOCKED".into()),
                        e.message
                    )
                })?;
                let payload_json = serde_json::to_string(&cand).unwrap_or_else(|_| "{}".into());
                self.store.v31_save_commit_candidate(
                    &cand.candidate_id,
                    &cand.workflow_id,
                    cand.plan_version,
                    &cand.acceptance_id,
                    &cand.base_head_sha,
                    &cand.commit_message,
                    &cand.candidate_fingerprint,
                    &cand.candidate_digest,
                    &payload_json,
                    "review_ready",
                    cand.created_at_ms,
                )?;
                Ok((
                    format!("Đã tạo CommitCandidate {} (gpt-6-luna · low).", cand.candidate_id),
                    Some(serde_json::to_value(&cand).unwrap_or_else(|_| json!({}))),
                ))
            }
            "v31_approve_commit_candidate" => {
                // P0-2: Route strictly through RuntimeManager so RAM commit_candidates/commit_approvals,
                // SQLite approval_json, and live WS emit stay 100% authoritative and synchronized!
                let cid = payload.get("candidate_id").and_then(Value::as_str).unwrap_or("");
                let cdig = payload.get("candidate_digest").and_then(Value::as_str).unwrap_or("");
                let approval = rt.v31_approve_luna_commit_candidate(cid, cdig, device_id)?;
                Ok((
                    format!("Đã duyệt gói commit {}.", approval.candidate_id),
                    Some(serde_json::to_value(&approval).unwrap_or_else(|_| json!({}))),
                ))
            }
            "v31_execute_luna_commit" => {
                // P0-2 & P1-3: Route strictly through RuntimeManager so Single-Writer workspace lock
                // (`rt.inner.snapshot.v31.locks`), `task.workspace_path`, `commit_candidates`,
                // `code_preservation`, and real runtime Luna availability are 100% unified across PC & Mobile!
                let cid = payload.get("candidate_id").and_then(Value::as_str).unwrap_or("").trim();
                let req_id = payload
                    .get("request_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                if req_id.is_empty() {
                    return Err("MISSING_REQUEST_ID".into());
                }
                // Optional message/plan-version tamper guard when supplied by caller
                if let Some((_st, _dig, raw_json)) = self.store.v31_get_commit_candidate(cid)? {
                    if let Ok(cand) = serde_json::from_str::<crate::runtime::commit_luna::CommitCandidate>(&raw_json) {
                        if let Some(cur_msg) = payload.get("current_commit_message").and_then(Value::as_str) {
                            if !cur_msg.trim().is_empty() && cur_msg.trim() != cand.commit_message.trim() {
                                return Err("COMMIT_MESSAGE_DRIFT: Nội dung commit không khớp bản đã duyệt.".into());
                            }
                        }
                        if let Some(cur_pv) = payload.get("current_plan_version").and_then(Value::as_u64) {
                            if (cur_pv as u32) != cand.plan_version {
                                return Err("PLAN_VERSION_DRIFT: Phiên bản kế hoạch không khớp bản đã duyệt.".into());
                            }
                        }
                    }
                }
                let luna_available = resolve_luna_available_for_mobile(rt, payload);
                let res = rt.v31_execute_luna_commit(cid, req_id, luna_available, false, device_id)?;
                if !res.ok {
                    return Err(format!(
                        "{}: {}",
                        res.error_code.unwrap_or_else(|| "COMMIT_FAILED".into()),
                        res.message
                    ));
                }
                Ok((
                    res.message.clone(),
                    Some(serde_json::to_value(&res).unwrap_or_else(|_| json!({}))),
                ))
            }
            "v31_set_device_view" => {
                let wf_id = payload
                    .get("viewed_workflow_id")
                    .or_else(|| payload.get("task_id"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let mut h = self.hub.lock().unwrap();
                h.sync_hub.set_device_view(device_id, wf_id);
                Ok((
                    format!("Đã lưu góc nhìn cục bộ thiết bị ({}).", wf_id),
                    Some(json!({"viewed_workflow_id": wf_id, "local_only": true})),
                ))
            }
            "v31_prepare_commit_candidate" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let msg_ov = payload.get("commit_message").and_then(Value::as_str);
                let luna_available = resolve_luna_available_for_mobile(rt, payload);
                let entry = rt.v31_prepare_luna_commit_candidate(
                    &tid,
                    msg_ov,
                    luna_available,
                    device_id,
                )?;
                Ok((
                    format!("Đã tạo CommitCandidate {} (gpt-6-luna · low).", entry.candidate.candidate_id),
                    Some(serde_json::to_value(&entry).unwrap_or_else(|_| json!({}))),
                ))
            }
            "v31_select_candidate_hunks" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let hunk_ids: Vec<String> = payload
                    .get("selected_hunk_ids")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                let luna_available = resolve_luna_available_for_mobile(rt, payload);
                let entry = rt.v31_select_candidate_hunks(
                    &tid,
                    &hunk_ids,
                    luna_available,
                    device_id,
                )?;
                Ok((
                    format!("Đã cập nhật hunk cho candidate {}.", entry.candidate.candidate_id),
                    Some(serde_json::to_value(&entry).unwrap_or_else(|_| json!({}))),
                ))
            }
            "v31_start_orchestrator_recovery" => {
                let wf_id = payload.get("workflow_id").and_then(Value::as_str).unwrap_or("");
                let stage_id = payload.get("stage_id").and_then(Value::as_str).unwrap_or("");
                let step_id = payload.get("step_id").and_then(Value::as_str).unwrap_or("");
                let orch = payload
                    .get("orchestrator_agent")
                    .and_then(Value::as_str)
                    .unwrap_or("Carbon Orchestrator");
                let op = payload
                    .get("required_op")
                    .and_then(Value::as_str)
                    .unwrap_or("gui_control");
                let reason = payload.get("reason").and_then(Value::as_str).unwrap_or("Phục hồi nội Flowcard");
                let scope: Vec<String> = payload
                    .get("file_scope")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(ToString::to_string).collect())
                    .unwrap_or_default();
                let cmd_spec = payload.get("command_spec").and_then(Value::as_str);
                let rs = rt.v31_start_orchestrator_recovery(
                    wf_id, stage_id, step_id, orch, op, &scope, cmd_spec, reason,
                )?;
                Ok((
                    format!("Đã khởi động phiên phục hồi {} ({}).", rs.recovery_session_id, rs.orchestrator_agent),
                    Some(serde_json::to_value(&rs).unwrap_or_else(|_| json!({}))),
                ))
            }
            "v31_decide_permission_request" => {
                let req_id = payload
                    .get("request_id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let decision = payload
                    .get("decision")
                    .and_then(Value::as_str)
                    .unwrap_or("deny");
                let ttl_opt = payload.get("ttl_minutes").and_then(Value::as_i64);
                let selected_files: Option<Vec<String>> = payload
                    .get("selected_files")
                    .and_then(Value::as_array)
                    .map(|a| {
                        a.iter()
                            .filter_map(Value::as_str)
                            .map(ToString::to_string)
                            .collect()
                    });
                let more_info = payload.get("more_info_note").and_then(Value::as_str);
                let (req, grant) = rt.v31_decide_permission_request_ext(
                    req_id,
                    decision,
                    ttl_opt,
                    selected_files,
                    more_info,
                    device_id,
                )?;
                Ok((
                    format!("Đã cập nhật yêu cầu quyền {} -> {}.", req.request_id, req.status),
                    Some(json!({ "request": req, "grant": grant })),
                ))
            }
            "v31_diagnose_propose" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let stage_id = payload
                    .get("stage_id")
                    .and_then(Value::as_str)
                    .unwrap_or("STG-01");
                let step_id = payload
                    .get("step_id")
                    .and_then(Value::as_str)
                    .unwrap_or("step-active");
                let ctx_txt = payload
                    .get("report_context")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let prop = rt.v31_diagnose_and_propose(
                    &tid,
                    stage_id,
                    step_id,
                    ctx_txt,
                    None,
                    Vec::new(),
                    Vec::new(),
                )?;
                Ok((
                    format!("Codex đã phân loại '{}': {}", prop.category.label_vi(), prop.recommended_option),
                    Some(serde_json::to_value(&prop).unwrap_or_else(|_| json!({}))),
                ))
            }
            "v31_select_product_decision" => {
                let proposal_id = payload
                    .get("proposal_id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let option_id = payload
                    .get("option_id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let prop = rt.v31_select_product_decision(proposal_id, option_id, device_id)?;
                Ok((
                    format!("Đã chốt phương án '{}' cho đề xuất {}.", option_id, prop.proposal_id),
                    Some(serde_json::to_value(&prop).unwrap_or_else(|_| json!({}))),
                ))
            }
            "v31_accept_proposal" => {
                let proposal_id = payload
                    .get("proposal_id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let (prop, perm_opt) = rt.v31_accept_codex_proposal(proposal_id, device_id)?;
                Ok((
                    format!("Đã chấp nhận đề xuất {} ({}).", prop.proposal_id, prop.category.label_vi()),
                    Some(json!({ "proposal": prop, "permission_request": perm_opt })),
                ))
            }
            "v31_run_quality_check" => {
                let wf_id = payload
                    .get("workflow_id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let stage_id = payload
                    .get("stage_id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let step_id = payload
                    .get("step_id")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let scope_raw = payload
                    .get("scope")
                    .and_then(Value::as_str)
                    .unwrap_or("step");
                let scope_target = payload
                    .get("scope_target")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let cats: Vec<crate::orchestration::v31_hardening::QualityCheckCategory> = payload
                    .get("categories")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .filter_map(crate::orchestration::v31_hardening::QualityCheckCategory::from_str_lossy)
                            .collect()
                    })
                    .unwrap_or_default();
                let env_reason = payload.get("env_cannot_check_reason").and_then(Value::as_str);
                let rep = rt.v31_run_quality_check(
                    wf_id,
                    stage_id,
                    step_id,
                    crate::orchestration::v31_hardening::QualityCheckScope::from_str_lossy(scope_raw),
                    scope_target,
                    cats,
                    env_reason,
                )?;
                Ok((
                    format!("Kiểm tra chất lượng {}: {}", rep.report_id, rep.verdict.label_vi()),
                    Some(serde_json::to_value(&rep).unwrap_or_else(|_| json!({}))),
                ))
            }
            "v31_complete_orchestrator_recovery" => {
                Err("MANUAL_RECOVERY_COMPLETION_FORBIDDEN: Chỉ runtime Orchestrator sau khi thực thi thành công với hiện vật thật trên đĩa mới được phép hoàn tất phiên phục hồi.".into())
            }
            "v31_adjust_plan_post_acceptance" => {
                let tid = self.resolve_target_task_id(&snap, payload)?;
                let mode = payload
                    .get("chat_mode")
                    .and_then(Value::as_str)
                    .unwrap_or("exchange");
                let ch = payload
                    .get("channel")
                    .and_then(Value::as_str)
                    .unwrap_or("general");
                let summary = payload.get("summary").and_then(Value::as_str).unwrap_or("");
                let paths: Vec<String> = payload
                    .get("affected_paths")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_str).map(ToString::to_string).collect())
                    .unwrap_or_default();
                let pv = rt.v31_adjust_plan_post_acceptance(ch, mode, &tid, summary, paths, device_id)?;
                Ok((
                    format!("Đã điều chỉnh kế hoạch {} lên v{} (giữ lịch sử nghiệm thu cũ).", tid, pv.version),
                    Some(serde_json::to_value(&pv).unwrap_or_else(|_| json!({}))),
                ))
            }
            "v31_reconcile_commit" => {
                // P0-2: Route through `rt.v31_reconcile_luna_commit` when `candidate_id` is present
                // (or resolvable from active workflow) so `lost_ack -> committed` updates RAM, SQLite, & emits!
                let cid_raw = payload
                    .get("candidate_id")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let req_id = payload.get("request_id").and_then(Value::as_str).unwrap_or("").trim();
                let fp = payload
                    .get("candidate_fingerprint")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .trim();
                let resolved_cid = if !cid_raw.is_empty() {
                    cid_raw
                } else {
                    let active_tid = snap.orchestration.control.active_task_id.as_str();
                    snap.v31
                        .commit_candidates
                        .get(active_tid)
                        .map(|e| e.candidate.candidate_id.clone())
                        .unwrap_or_default()
                };
                if !resolved_cid.is_empty() {
                    let res = rt.v31_reconcile_luna_commit(&resolved_cid, req_id)?;
                    Ok((
                        res.message.clone(),
                        Some(json!({
                            "committed": res.ok,
                            "commit_hash": res.commit_hash,
                            "status": res.status.label_vi()
                        })),
                    ))
                } else {
                    let hit = crate::runtime::commit_luna::reconcile_commit_after_disconnect(
                        &self.store,
                        req_id,
                        fp,
                    );
                    match hit {
                        Some(hash) => Ok((
                            format!("Đã đối soát commit cục bộ #{}.", hash),
                            Some(json!({"committed": true, "commit_hash": hash})),
                        )),
                        None => Ok((
                            "Chưa ghi nhận commit trong commitJournal — an toàn để thử lại.".into(),
                            Some(json!({"committed": false})),
                        )),
                    }
                }
            }
            other => Err(format!("Hành động không được hỗ trợ: '{}'", other)),
        }
    }

    /// Reads an artifact's full Markdown file safely inside its workspace (or `.bridge/`) on the background HTTP thread.
    fn read_artifact_detail_safe(
        &self,
        snap: &RuntimeSnapshot,
        artifact_id: &str,
        active_ws: &str,
    ) -> Result<Value, String> {
        if let Some(art) = snap
            .artifacts_registry
            .iter()
            .find(|a| a.artifact_id == artifact_id)
        {
            let ws_base = if !art.workspace_path.trim().is_empty() {
                art.workspace_path.as_str()
            } else {
                active_ws
            };
            let mut content_md = art.summary_md.clone();
            let loc = art.location_ref.trim();
            if !loc.is_empty() {
                let lower = loc.replace('\\', "/").to_ascii_lowercase();
                let is_sensitive = lower == ".env"
                    || lower.ends_with("/.env")
                    || lower.starts_with(".env.")
                    || lower.contains("/.env.")
                    || lower == ".git"
                    || lower.starts_with(".git/")
                    || lower.contains("/.git/")
                    || lower.ends_with("auth.json")
                    || lower.ends_with("session.enc");
                if !is_sensitive {
                    let candidate_path = if Path::new(loc).is_absolute() {
                        Path::new(loc).to_path_buf()
                    } else {
                        Path::new(ws_base).join(loc)
                    };
                    let rel_or_abs = candidate_path.to_string_lossy().to_string();
                    if paths_within_workspace(ws_base, std::slice::from_ref(&rel_or_abs))
                        && candidate_path.is_file()
                    {
                        if let Ok(file) = std::fs::File::open(&candidate_path) {
                            let mut buf = Vec::new();
                            if file.take(256 * 1024).read_to_end(&mut buf).is_ok() {
                                let disk_txt = String::from_utf8_lossy(&buf).to_string();
                                if !disk_txt.trim().is_empty() {
                                    content_md = disk_txt;
                                }
                            }
                        }
                    }
                }
            }
            return Ok(json!({
                "artifact_id": art.artifact_id,
                "title": art.title,
                "category": art.category,
                "artifact_type": art.artifact_type,
                "task_id": art.task_id,
                "producer_slot": art.producer_slot,
                "validity_status": art.validity_status,
                "location_ref": art.location_ref,
                "content_md": content_md,
                "updated_at": art.updated_at,
            }));
        }

        if let Some(op_id) = artifact_id.strip_prefix("prompt:") {
            let op_id = op_id.trim();
            if let Some(op) = snap
                .orchestration
                .operations
                .iter()
                .find(|o| o.operation_id == op_id)
            {
                return Ok(json!({
                    "artifact_id": format!("prompt:{}", op.operation_id),
                    "title": format!("Prompt · {} ({})", op.kind.short_label(), op.slot_id.display_name()),
                    "category": "OperationPrompt",
                    "artifact_type": "prompt",
                    "task_id": op.task_id,
                    "producer_slot": op.slot_id.id_str(),
                    "validity_status": op.state.label(),
                    "location_ref": active_ws,
                    "content_md": op.dispatched_prompt,
                    "updated_at": "",
                }));
            }
        }

        if let Some(op) = snap
            .orchestration
            .operations
            .iter()
            .find(|o| o.operation_id == artifact_id)
        {
            return Ok(json!({
                "artifact_id": op.operation_id,
                "title": format!("{} ({})", op.kind.short_label(), op.slot_id.display_name()),
                "category": "Operation",
                "artifact_type": op.kind.label(),
                "task_id": op.task_id,
                "producer_slot": op.slot_id.id_str(),
                "validity_status": op.state.label(),
                "location_ref": active_ws,
                "content_md": op.evidence_summary,
                "updated_at": "",
            }));
        }

        // Safe Style 3B workspace text-file preview fallback (strictly inside active workspace, blocks sensitive secrets & binaries)
        if !active_ws.trim().is_empty() && !artifact_id.trim().is_empty() {
            let clean_ref = artifact_id.split('#').next().unwrap_or(artifact_id).trim();
            let lower = clean_ref.replace('\\', "/").to_ascii_lowercase();
            let is_sensitive = lower == ".env"
                || lower.ends_with("/.env")
                || lower.starts_with(".env.")
                || lower.contains("/.env.")
                || lower == ".git"
                || lower.starts_with(".git/")
                || lower.contains("/.git/")
                || lower.ends_with("auth.json")
                || lower.ends_with("session.enc");
            if !is_sensitive {
                let candidate_path = if Path::new(clean_ref).is_absolute() {
                    Path::new(clean_ref).to_path_buf()
                } else {
                    Path::new(active_ws).join(clean_ref)
                };
                let full_str = candidate_path.to_string_lossy().to_string();
                if paths_within_workspace(active_ws, std::slice::from_ref(&full_str))
                    && candidate_path.is_file()
                {
                    if let Ok(file) = std::fs::File::open(&candidate_path) {
                        let mut buf = Vec::new();
                        if file.take(256 * 1024).read_to_end(&mut buf).is_ok()
                            && !buf.contains(&0u8)
                        {
                            let disk_txt = String::from_utf8_lossy(&buf).to_string();
                            let title = candidate_path
                                .file_name()
                                .map(|s| s.to_string_lossy().to_string())
                                .unwrap_or_else(|| clean_ref.to_string());
                            return Ok(json!({
                                "artifact_id": clean_ref,
                                "title": title,
                                "category": "WorkspaceFile",
                                "artifact_type": "file",
                                "task_id": "",
                                "producer_slot": "",
                                "validity_status": "Workspace",
                                "location_ref": full_str,
                                "content_md": disk_txt,
                                "updated_at": "",
                            }));
                        }
                    }
                }
            }
        }

        Err(format!("Không tìm thấy thành phẩm '{}'.", artifact_id))
    }
}

struct ParsedHttpRequest {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    body: Vec<u8>,
}

fn read_http_request(stream: &mut TcpStream) -> Result<ParsedHttpRequest, String> {
    let mut raw = Vec::with_capacity(2048);
    let mut chunk = [0u8; 1024];
    let header_end = loop {
        let n = stream
            .read(&mut chunk)
            .map_err(|e| format!("HTTP read error: {}", e))?;
        if n == 0 {
            return Err("Connection closed before HTTP headers".into());
        }
        raw.extend_from_slice(&chunk[..n]);
        if let Some(pos) = find_double_crlf(&raw) {
            break pos;
        }
        if raw.len() > 16 * 1024 {
            return Err("HTTP header exceeds 16 KB limit".into());
        }
    };

    let head_str = String::from_utf8_lossy(&raw[..header_end]);
    let mut lines = head_str.split("\r\n");
    let req_line = lines.next().ok_or_else(|| "Missing request line".to_string())?;
    let mut parts = req_line.split_whitespace();
    let method = parts.next().unwrap_or("").to_string();
    let target = parts.next().unwrap_or("/");

    let (raw_path, raw_query) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    };
    let mut query = HashMap::new();
    for pair in raw_query.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = match pair.split_once('=') {
            Some((k, v)) => (k, v),
            None => (pair, ""),
        };
        query.insert(url_decode_component(k), url_decode_component(v));
    }

    let mut headers: HashMap<String, String> = HashMap::new();
    for line in lines {
        if let Some((k, v)) = line.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim();
            headers
                .entry(key)
                .and_modify(|existing| {
                    if !existing.is_empty() && !val.is_empty() {
                        existing.push_str(", ");
                    }
                    existing.push_str(val);
                })
                .or_insert_with(|| val.to_string());
        }
    }

    let content_len = headers
        .get("content-length")
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(0);
    let max_body_bytes = if method.eq_ignore_ascii_case("POST") && raw_path == "/api/v1/chat-image" {
        crate::runtime::chat_images::MAX_CHAT_IMAGE_BYTES + 64 * 1024
    } else {
        256 * 1024
    };
    if content_len > max_body_bytes {
        return Err(if max_body_bytes > 256 * 1024 {
            "HTTP image body exceeds 8 MB limit".into()
        } else {
            "HTTP body exceeds 256 KB limit".into()
        });
    }

    let body_start = header_end + 4;
    let already = raw.len().saturating_sub(body_start);
    let mut body = Vec::with_capacity(content_len);
    if already > 0 {
        let take_n = already.min(content_len);
        body.extend_from_slice(&raw[body_start..body_start + take_n]);
    }
    while body.len() < content_len {
        let rem = content_len - body.len();
        let read_cap = rem.min(chunk.len());
        let n = stream
            .read(&mut chunk[..read_cap])
            .map_err(|e| format!("HTTP body read error: {}", e))?;
        if n == 0 {
            return Err("Unexpected EOF while reading HTTP body".into());
        }
        body.extend_from_slice(&chunk[..n]);
    }

    Ok(ParsedHttpRequest {
        method,
        path: raw_path.to_string(),
        query,
        headers,
        body,
    })
}

fn find_double_crlf(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n")
}

fn decode_base64_simple(input: &str) -> Result<Vec<u8>, String> {
    let cleaned: Vec<u8> = input
        .bytes()
        .filter(|b| !b.is_ascii_whitespace())
        .collect();
    if cleaned.is_empty() {
        return Ok(Vec::new());
    }
    if cleaned.len() % 4 != 0 {
        return Err("Dữ liệu base64 không hợp lệ.".into());
    }
    fn val(b: u8) -> Result<u8, String> {
        match b {
            b'A'..=b'Z' => Ok(b - b'A'),
            b'a'..=b'z' => Ok(b - b'a' + 26),
            b'0'..=b'9' => Ok(b - b'0' + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err("Ký tự base64 không hợp lệ.".into()),
        }
    }
    let mut out = Vec::with_capacity((cleaned.len() / 4) * 3);
    for chunk in cleaned.chunks_exact(4) {
        let a = val(chunk[0])?;
        let b = val(chunk[1])?;
        out.push((a << 2) | (b >> 4));
        if chunk[2] != b'=' {
            let c = val(chunk[2])?;
            out.push((b << 4) | (c >> 2));
            if chunk[3] != b'=' {
                let d = val(chunk[3])?;
                out.push((c << 6) | d);
            }
        }
    }
    Ok(out)
}

fn format_cors_headers(cors_origin: Option<&str>) -> String {
    match cors_origin {
        Some(orig) if !orig.is_empty() => format!(
            "Access-Control-Allow-Origin: {}\r\nVary: Origin\r\nAccess-Control-Allow-Methods: GET, POST, OPTIONS\r\nAccess-Control-Allow-Headers: Authorization, Content-Type, X-Bridge-Tunnel-Key\r\nAccess-Control-Expose-Headers: Content-Disposition, Content-Type\r\nAccess-Control-Max-Age: 86400\r\n",
            orig
        ),
        _ => String::new(),
    }
}

fn write_http_binary(
    stream: &mut TcpStream,
    content_type: &str,
    file_name: &str,
    bytes: &[u8],
    cors_origin: Option<&str>,
) -> std::io::Result<()> {
    let safe_name: String = file_name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        .collect();
    let disp_name = if safe_name.is_empty() {
        "evidence.bin"
    } else {
        safe_name.as_str()
    };
    let cors_hdr = format_cors_headers(cors_origin);
    let head = format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nContent-Length: {}\r\nContent-Disposition: inline; filename=\"{}\"\r\nCache-Control: private, max-age=60\r\n{}Connection: close\r\n\r\n",
        content_type,
        bytes.len(),
        disp_name,
        cors_hdr
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(bytes)?;
    stream.flush()
}

fn write_http_json<T: Serialize>(
    stream: &mut TcpStream,
    status_code: u16,
    reason: &str,
    body_val: &T,
    cors_origin: Option<&str>,
) -> std::io::Result<()> {
    let body = serde_json::to_vec(body_val).unwrap_or_else(|_| b"{\"ok\":false}".to_vec());
    let cors_hdr = format_cors_headers(cors_origin);
    let head = format!(
        "HTTP/1.1 {} {}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\n{}Connection: close\r\n\r\n",
        status_code,
        reason,
        body.len(),
        cors_hdr
    );
    stream.write_all(head.as_bytes())?;
    stream.write_all(&body)?;
    stream.flush()
}

/// P1-3: Production callers MUST NEVER spoof `luna_available` via request payload;
/// always query real runtime availability from `RuntimeManager` (`#[cfg(test)]` allows test injection).
#[cfg(test)]
fn resolve_luna_available_for_mobile(rt: &RuntimeManager, payload: &Value) -> bool {
    payload
        .get("luna_available")
        .and_then(Value::as_bool)
        .unwrap_or_else(|| rt.v31_is_luna_low_runtime_available())
}

#[cfg(not(test))]
fn resolve_luna_available_for_mobile(rt: &RuntimeManager, _payload: &Value) -> bool {
    rt.v31_is_luna_low_runtime_available()
}

/// Resolves the full untruncated message or workflow report body on PC before translation,
/// ensuring truncated previews sent by mobile clients are never translated in place of full text.
fn resolve_full_translatable_text(
    snap: &RuntimeSnapshot,
    store: &StateStore,
    ws: &str,
    source_key: &str,
    payload: &Value,
    fallback_text: &str,
) -> String {
    if let Some(rest) = source_key.strip_prefix("msg:") {
        let (key_slot, key_uid) = match rest.split_once(':') {
            Some((s, u)) => (SlotId::from_id_str(s.trim()), u.trim()),
            None => (None, rest.trim()),
        };
        let preferred_slot = key_slot.or_else(|| {
            payload
                .get("slot_id")
                .and_then(Value::as_str)
                .and_then(SlotId::from_id_str)
        });
        let target_uid = payload
            .get("message_uid")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(key_uid);
        let target_id = payload
            .get("message_id")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        if !target_uid.is_empty() || target_id > 0 {
            let mut slot_order: Vec<SlotId> = Vec::with_capacity(SlotId::ALL.len());
            if let Some(ps) = preferred_slot {
                slot_order.push(ps);
            }
            for &sid in &SlotId::ALL {
                if Some(sid) != preferred_slot {
                    slot_order.push(sid);
                }
            }
            for sid in &slot_order {
                if let Some(m) = snap.slot(*sid).messages.iter().find(|m| {
                    (!target_uid.is_empty()
                        && (m.message_uid == target_uid || m.id.to_string() == target_uid))
                        || (target_id > 0 && m.id == target_id)
                }) {
                    let clean = if *sid == SlotId::Codex && m.body.contains("bridge-plan") {
                        crate::orchestration::plan::extract_plan_from_markdown(&m.body, ws).0
                    } else {
                        m.body.clone()
                    };
                    if !clean.trim().is_empty() {
                        return clean;
                    }
                }
            }
            if !target_uid.is_empty() {
                for sid in &slot_order {
                    let s = snap.slot(*sid);
                    let sess_id = if !s.active_session_id.is_empty() {
                        &s.active_session_id
                    } else {
                        &s.selected_session_id
                    };
                    if let Ok(rows) =
                        store.load_conversation_messages(s.provider.as_str(), sess_id, 2000)
                    {
                        if let Some(r) = rows.into_iter().find(|r| r.message_uid == target_uid) {
                            let clean = if *sid == SlotId::Codex
                                && r.role == "agent"
                                && r.content_md.contains("bridge-plan")
                            {
                                crate::orchestration::plan::extract_plan_from_markdown(
                                    &r.content_md,
                                    ws,
                                )
                                .0
                            } else {
                                r.content_md
                            };
                            if !clean.trim().is_empty() {
                                return clean;
                            }
                        }
                    }
                }
            }
        }
    } else if let Some(att_id) = source_key.strip_prefix("ev_att:") {
        let att_id = att_id.trim();
        if let Some(att) = snap
            .orchestration
            .attempts
            .iter()
            .find(|a| a.attempt_id == att_id)
        {
            let full = if !att.outcome_summary.trim().is_empty() {
                &att.outcome_summary
            } else {
                &att.error_detail
            };
            if !full.trim().is_empty() {
                return full.clone();
            }
        }
    } else if let Some(op_id) = source_key.strip_prefix("ev:") {
        let op_id = op_id.trim();
        if let Some(op) = snap
            .orchestration
            .operations
            .iter()
            .find(|o| o.operation_id == op_id)
        {
            let full = if !op.evidence_summary.trim().is_empty() {
                &op.evidence_summary
            } else {
                &op.blocker_reason
            };
            if !full.trim().is_empty() {
                return full.clone();
            }
        }
    }
    fallback_text.to_string()
}
