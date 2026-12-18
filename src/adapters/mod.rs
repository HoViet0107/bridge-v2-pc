pub mod agy;
pub mod codex;

use chrono::{DateTime, Local, TimeZone, Utc};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};

#[cfg(windows)]
pub(crate) const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ProviderKind {
    Codex,
    Agy,
}

impl ProviderKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ProviderKind::Codex => "codex",
            ProviderKind::Agy => "agy",
        }
    }

    pub fn display_name(self) -> &'static str {
        match self {
            ProviderKind::Codex => "Codex",
            ProviderKind::Agy => "Antigravity (AGY)",
        }
    }
}

/// Returns `true` if `id_or_name` is one of AGY ACP's internal `Orchestrator` models
/// (`gemini-pro-orchestrator-neon`, `gemini-pro-orchestrator`, `gemini-pro-orchestrator-argon`,
/// `Orchestrator (Neon)`, etc.), which expose zero `thought_level` options and MUST NEVER
/// be selected by Bridge V2 (`Stage 3.4 §2.1`).
pub fn is_prohibited_agy_orchestrator_model(id_or_name: &str) -> bool {
    id_or_name.to_ascii_lowercase().contains("orchestrator")
}

/// Explicit per-slot connection lifecycle states (Section 7 — never collapses quota or operations).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlotConnectionState {
    RuntimeUnavailable,
    Disconnected,
    Connecting,
    Connected,
    Reconnecting,
    SessionUnavailable,
    SessionBusy,
    ConnectionFailed,
    UnknownOperation,
}

impl SlotConnectionState {
    pub fn as_label(self) -> &'static str {
        match self {
            SlotConnectionState::RuntimeUnavailable => "Runtime Unavailable",
            SlotConnectionState::Disconnected => "Disconnected",
            SlotConnectionState::Connecting => "Connecting...",
            SlotConnectionState::Connected => "Connected",
            SlotConnectionState::Reconnecting => "Reconnecting...",
            SlotConnectionState::SessionUnavailable => "Session Unavailable",
            SlotConnectionState::SessionBusy => "Session Busy",
            SlotConnectionState::ConnectionFailed => "Connection Failed",
            SlotConnectionState::UnknownOperation => "Unknown Operation",
        }
    }

    pub fn tone(self) -> &'static str {
        match self {
            SlotConnectionState::Connected => "green",
            SlotConnectionState::Connecting | SlotConnectionState::Reconnecting => "amber",
            SlotConnectionState::RuntimeUnavailable
            | SlotConnectionState::SessionUnavailable
            | SlotConnectionState::SessionBusy
            | SlotConnectionState::ConnectionFailed
            | SlotConnectionState::UnknownOperation => "red",
            SlotConnectionState::Disconnected => "gray",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SlotOperationState {
    Idle,
    Sending,
    Cancelling,
    Unknown,
}

impl SlotOperationState {
    pub fn as_db_str(self) -> &'static str {
        match self {
            SlotOperationState::Idle => "idle",
            SlotOperationState::Sending => "sending",
            SlotOperationState::Cancelling => "cancelling",
            SlotOperationState::Unknown => "unknown",
        }
    }

    pub fn from_db_str(s: &str) -> Self {
        match s {
            "sending" => SlotOperationState::Sending,
            "cancelling" => SlotOperationState::Cancelling,
            "unknown" => SlotOperationState::Unknown,
            _ => SlotOperationState::Idle,
        }
    }

    pub fn as_label(self) -> &'static str {
        match self {
            SlotOperationState::Idle => "Idle",
            SlotOperationState::Sending => "Sending...",
            SlotOperationState::Cancelling => "Cancelling...",
            SlotOperationState::Unknown => "Unknown (Reconcile)",
        }
    }

    pub fn blocks_mutation(self) -> bool {
        !matches!(self, SlotOperationState::Idle)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum SessionAvailability {
    Available,
    Busy,
    Archived,
    Unavailable,
    Unknown,
}

impl SessionAvailability {
    pub fn as_label(self) -> &'static str {
        match self {
            SessionAvailability::Available => "Available",
            SessionAvailability::Busy => "Busy",
            SessionAvailability::Archived => "Archived",
            SessionAvailability::Unavailable => "Unavailable",
            SessionAvailability::Unknown => "Unknown",
        }
    }

    pub fn tone(self) -> &'static str {
        match self {
            SessionAvailability::Available => "green",
            SessionAvailability::Busy => "amber",
            SessionAvailability::Unavailable => "red",
            SessionAvailability::Archived | SessionAvailability::Unknown => "gray",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModelOption {
    pub id: String,
    pub display_name: String,
    pub supported_efforts: Vec<String>,
    pub default_effort: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConnectError {
    RuntimeUnavailable(String),
    SessionBusy(String),
    SessionUnavailable(String),
    ConnectionFailed(String),
}

impl ConnectError {
    pub fn to_connection_state(&self) -> SlotConnectionState {
        match self {
            ConnectError::RuntimeUnavailable(_) => SlotConnectionState::RuntimeUnavailable,
            ConnectError::SessionBusy(_) => SlotConnectionState::SessionBusy,
            ConnectError::SessionUnavailable(_) => SlotConnectionState::SessionUnavailable,
            ConnectError::ConnectionFailed(_) => SlotConnectionState::ConnectionFailed,
        }
    }

    pub fn message(&self) -> &str {
        match self {
            ConnectError::RuntimeUnavailable(m)
            | ConnectError::SessionBusy(m)
            | ConnectError::SessionUnavailable(m)
            | ConnectError::ConnectionFailed(m) => m,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HistoryMessage {
    pub native_turn_id: String,
    pub native_item_id: String,
    pub sender_kind: String, // "you" | "codex" | "agy"
    pub author: String,
    pub body: String,
    pub timestamp: Option<String>,
    pub provenance: String,  // "native"
}

#[derive(Debug, Clone)]
pub struct HistoryPage {
    pub messages: Vec<HistoryMessage>,
    pub next_cursor: Option<String>,
    pub has_more: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RuntimeAvailability {
    pub provider: ProviderKind,
    pub available: bool,
    pub executable: String,
    pub version: Option<String>,
    pub auth_summary: Option<String>,
    pub capabilities_summary: Option<String>,
    pub available_models: Vec<ModelOption>,
    pub daemon_running: bool,
    pub desktop_processes_detected: bool,
    pub warning: Option<String>,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionSummary {
    pub id: String,
    pub name: Option<String>,
    pub cwd: Option<String>,
    pub status: String,
    pub availability: SessionAvailability,
    pub archived: bool,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub available_efforts: Vec<String>,
    pub updated_at: Option<String>,
    pub updated_unix: i64,
    pub source: Option<String>,
    pub busy_in_other_client: bool,
    pub warning: Option<String>,
}

pub fn format_timestamp_for_ui(unix_secs: i64, iso_fallback: Option<&str>) -> String {
    let dt_local: Option<DateTime<Local>> = if unix_secs > 0 {
        Local.timestamp_opt(unix_secs, 0).single()
    } else if let Some(iso) = iso_fallback {
        DateTime::parse_from_rfc3339(iso)
            .ok()
            .map(|d| d.with_timezone(&Local))
    } else {
        None
    };

    let Some(dt) = dt_local else {
        return iso_fallback
            .filter(|s| !s.trim().is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| "Unknown".to_string());
    };

    let now = Local::now();
    let today = now.date_naive();
    let date = dt.date_naive();
    if date == today {
        format!("Today {}", dt.format("%H:%M"))
    } else if date.succ_opt() == Some(today) {
        format!("Yesterday {}", dt.format("%H:%M"))
    } else {
        dt.format("%b %d, %H:%M").to_string()
    }
}

pub fn parse_rfc3339_to_unix(iso: &str) -> i64 {
    DateTime::parse_from_rfc3339(iso)
        .map(|d| d.with_timezone(&Utc).timestamp())
        .unwrap_or(0)
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaWindow {
    pub used_percent: i32,
    pub remaining_percent: i32,
    pub window_duration_mins: Option<i64>,
    pub resets_at_unix: Option<i64>,
}

impl QuotaWindow {
    pub fn from_used_percent(
        used_percent: i32,
        window_duration_mins: Option<i64>,
        resets_at_unix: Option<i64>,
    ) -> Self {
        let clamped_used = used_percent.clamp(0, 100);
        Self {
            used_percent: clamped_used,
            remaining_percent: (100 - clamped_used).clamp(0, 100),
            window_duration_mins,
            resets_at_unix,
        }
    }

    pub fn from_remaining_percent(
        remaining_percent: i32,
        window_duration_mins: Option<i64>,
        resets_at_unix: Option<i64>,
    ) -> Self {
        let clamped_rem = remaining_percent.clamp(0, 100);
        Self {
            used_percent: (100 - clamped_rem).clamp(0, 100),
            remaining_percent: clamped_rem,
            window_duration_mins,
            resets_at_unix,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuotaSnapshot {
    pub ordinary_usage_allowed: Option<bool>,
    pub plan_type: Option<String>,
    pub rate_limit_reached_type: Option<String>,
    pub spend_control_reached: Option<bool>,
    pub primary: Option<QuotaWindow>,
    pub secondary: Option<QuotaWindow>,
}

impl QuotaSnapshot {
    pub fn from_rpc_value(v: &Value) -> Self {
        let rl = v.get("rateLimits").unwrap_or(v);
        let parse_win = |key: &str| -> Option<QuotaWindow> {
            let w = rl.get(key)?;
            if w.is_null() {
                return None;
            }
            let used = w
                .get("usedPercent")
                .and_then(|val| val.as_i64().or_else(|| val.as_f64().map(|f| f.round() as i64)))?
                as i32;
            let dur = w.get("windowDurationMins").and_then(Value::as_i64);
            let resets = w.get("resetsAt").and_then(|val| {
                val.as_i64()
                    .or_else(|| val.as_str().map(parse_rfc3339_to_unix).filter(|&ts| ts > 0))
            });
            Some(QuotaWindow::from_used_percent(used, dur, resets))
        };

        let raw_pri = parse_win("primary");
        let raw_sec = parse_win("secondary");

        // Duration-aware window assignment (`Stage 3.2 §3.1`):
        // - `primary` always represents the `5-hour` window (`windowDurationMins <= 600`, fallback `raw_pri`).
        // - `secondary` always represents the `weekly` window (`windowDurationMins >= 1440`, fallback `raw_sec`).
        let mut five_hour: Option<QuotaWindow> = None;
        let mut weekly: Option<QuotaWindow> = None;

        for win in [raw_pri.clone(), raw_sec.clone()].into_iter().flatten() {
            if let Some(mins) = win.window_duration_mins {
                if mins <= 600 && five_hour.is_none() {
                    five_hour = Some(win);
                    continue;
                }
                if mins >= 1440 && weekly.is_none() {
                    weekly = Some(win);
                    continue;
                }
            }
        }
        if five_hour.is_none() {
            five_hour = raw_pri.filter(|p| p.window_duration_mins.map_or(true, |m| m < 1440));
        }
        if weekly.is_none() {
            weekly = raw_sec.filter(|s| s.window_duration_mins.map_or(true, |m| m > 600));
        }

        Self {
            ordinary_usage_allowed: v.get("ordinaryUsageAllowed").and_then(Value::as_bool),
            plan_type: rl.get("planType").and_then(Value::as_str).map(ToString::to_string),
            rate_limit_reached_type: rl
                .get("rateLimitReachedType")
                .and_then(Value::as_str)
                .map(ToString::to_string),
            spend_control_reached: rl.get("spendControlReached").and_then(Value::as_bool),
            primary: five_hour,
            secondary: weekly,
        }
    }

    /// Parses live `agy usage --json` output (`Stage 3.2 §3.1`) into a unified `QuotaSnapshot`
    /// (`primary` = `5h` bucket, `secondary` = `weekly` bucket).
    pub fn from_agy_usage_json(v: &Value) -> Option<Self> {
        let groups = v
            .pointer("/command/data/groups")
            .or_else(|| v.pointer("/data/groups"))
            .or_else(|| v.get("groups"))
            .and_then(Value::as_array)?;
        if groups.is_empty() {
            return None;
        }

        let chosen_group = groups
            .iter()
            .find(|g| {
                g.get("name")
                    .and_then(Value::as_str)
                    .map(|n| n.to_ascii_lowercase().contains("gemini"))
                    .unwrap_or(false)
            })
            .or_else(|| {
                groups.iter().find(|g| {
                    g.get("buckets")
                        .and_then(Value::as_array)
                        .map(|b| !b.is_empty())
                        .unwrap_or(false)
                })
            })?;

        let buckets = chosen_group.get("buckets").and_then(Value::as_array)?;
        let mut five_hour: Option<QuotaWindow> = None;
        let mut weekly: Option<QuotaWindow> = None;

        for b in buckets {
            let win_tag = b
                .get("window")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let id_tag = b
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_ascii_lowercase();
            let rem_frac = b
                .get("remaining_fraction")
                .or_else(|| b.get("remainingFraction"))
                .and_then(Value::as_f64)?;
            let pct_left = (rem_frac * 100.0).round().clamp(0.0, 100.0) as i32;
            let resets_unix = b
                .get("reset_time")
                .or_else(|| b.get("resetTime"))
                .and_then(Value::as_str)
                .map(parse_rfc3339_to_unix)
                .filter(|&ts| ts > 0);

            if win_tag == "5h" || id_tag.ends_with("-5h") || win_tag.contains("5h") {
                five_hour = Some(QuotaWindow::from_remaining_percent(
                    pct_left,
                    Some(300),
                    resets_unix,
                ));
            } else if win_tag == "weekly"
                || id_tag.ends_with("-weekly")
                || win_tag.contains("week")
            {
                weekly = Some(QuotaWindow::from_remaining_percent(
                    pct_left,
                    Some(10_080),
                    resets_unix,
                ));
            }
        }

        if five_hour.is_none() && weekly.is_none() {
            return None;
        }
        let exhausted = five_hour.as_ref().is_some_and(|w| w.remaining_percent <= 0)
            || weekly.as_ref().is_some_and(|w| w.remaining_percent <= 0);
        let group_name = chosen_group
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or("Gemini Models")
            .to_string();

        Some(Self {
            ordinary_usage_allowed: Some(!exhausted),
            plan_type: Some(group_name),
            rate_limit_reached_type: if exhausted {
                Some("quota_exhausted".to_string())
            } else {
                None
            },
            spend_control_reached: Some(false),
            primary: five_hour,
            secondary: weekly,
        })
    }

    pub fn is_quota_exhausted(&self) -> bool {
        if self.ordinary_usage_allowed == Some(false) {
            return true;
        }
        if self.spend_control_reached == Some(true) || self.rate_limit_reached_type.is_some() {
            return true;
        }
        self.primary.as_ref().is_some_and(|p| p.used_percent >= 100)
            || self.secondary.as_ref().is_some_and(|s| s.used_percent >= 100)
    }

    pub fn reset_summary(&self) -> Option<String> {
        let ts = if self.secondary.as_ref().is_some_and(|s| s.used_percent >= 100) {
            self.secondary.as_ref().and_then(|s| s.resets_at_unix)
        } else if self.primary.as_ref().is_some_and(|p| p.used_percent >= 100) {
            self.primary.as_ref().and_then(|p| p.resets_at_unix)
        } else {
            self.primary
                .as_ref()
                .and_then(|p| p.resets_at_unix)
                .or_else(|| self.secondary.as_ref().and_then(|s| s.resets_at_unix))
        };
        ts.and_then(|unix| Local.timestamp_opt(unix, 0).single())
            .map(|dt| format!("Resets {}", dt.format("%b %d, %H:%M")))
    }

    #[allow(dead_code)]
    pub fn summary_line(&self) -> String {
        let plan = self.plan_type.as_deref().unwrap_or("unknown");
        let pri = self
            .primary
            .as_ref()
            .map(|p| format!("5h {}%", p.used_percent))
            .unwrap_or_else(|| "5h n/a".into());
        let sec = self
            .secondary
            .as_ref()
            .map(|s| format!("weekly {}%", s.used_percent))
            .unwrap_or_else(|| "weekly n/a".into());
        match self.reset_summary() {
            Some(reset) if self.is_quota_exhausted() => {
                format!("Plan: {} | {} | {} ({})", plan, pri, sec, reset)
            }
            _ => format!("Plan: {} | {} | {}", plan, pri, sec),
        }
    }
}

#[derive(Debug, Clone)]
pub enum TurnEvent {
    TurnStarted {
        turn_id: String,
    },
    TextDelta {
        text: String,
    },
    ToolActivity {
        summary: String,
    },
    ModelReroutedWarning {
        detail: String,
    },
    QuotaUpdated {
        snapshot: QuotaSnapshot,
    },
    ApprovalDeclinedSafely {
        method: String,
        detail: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TurnEndKind {
    Completed,
    Cancelled,
    Interrupted,
    QuotaExhausted,
    TransportError { retryable: bool },
    Failed,
}

#[derive(Debug, Clone)]
pub struct TurnOutcome {
    pub turn_id: String,
    pub end_kind: TurnEndKind,
    pub final_text: String,
    pub model_observed: Option<String>,
    pub effort_observed: Option<String>,
    pub quota_snapshot: Option<QuotaSnapshot>,
    pub error_detail: Option<String>,
    pub uncertain_dispatch: bool,
    pub process_exited: bool,
    pub reused_connection: bool,
}

/// Shared JSON-RPC 2.0 over stdio transport shared cleanly by Codex App Server and AGY ACP.
pub(crate) struct JsonRpcProcess {
    pub(crate) child: Child,
    pub(crate) stdin: ChildStdin,
    pub(crate) lines: tokio::io::Lines<BufReader<ChildStdout>>,
    next_id: u64,
}

impl JsonRpcProcess {
    pub(crate) fn spawn(program: &str, args: &[String], cwd: &str) -> Result<Self, String> {
        let mut cmd = Command::new(program);
        cmd.args(args)
            .current_dir(cwd)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        cmd.creation_flags(CREATE_NO_WINDOW);

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("Failed to spawn '{}': {}", program, e))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| format!("Missing stdin pipe for '{}'", program))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| format!("Missing stdout pipe for '{}'", program))?;

        Ok(Self {
            child,
            stdin,
            lines: BufReader::new(stdout).lines(),
            next_id: 1,
        })
    }

    #[allow(dead_code)]
    pub(crate) fn pid(&self) -> Option<u32> {
        self.child.id()
    }

    pub(crate) fn check_alive(&mut self, label: &str) -> Result<(), String> {
        match self.child.try_wait() {
            Ok(None) => Ok(()),
            Ok(Some(status)) => Err(format!(
                "{} process (PID={:?}) exited unexpectedly (status={}).",
                label,
                self.child.id(),
                status
            )),
            Err(e) => Err(format!("Failed checking {} process state: {}", label, e)),
        }
    }

    pub(crate) async fn send_raw(&mut self, msg: &Value) -> Result<(), String> {
        let mut line = serde_json::to_string(msg).map_err(|e| e.to_string())?;
        line.push('\n');
        self.stdin
            .write_all(line.as_bytes())
            .await
            .map_err(|e| format!("Failed writing JSON-RPC stdin: {}", e))?;
        self.stdin
            .flush()
            .await
            .map_err(|e| format!("Failed flushing JSON-RPC stdin: {}", e))?;
        Ok(())
    }

    pub(crate) async fn send_request(&mut self, method: &str, params: Value) -> Result<u64, String> {
        let id = self.next_id;
        self.next_id += 1;
        let payload = json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        });
        self.send_raw(&payload).await?;
        Ok(id)
    }

    pub(crate) async fn send_notification(
        &mut self,
        method: &str,
        params: Option<Value>,
    ) -> Result<(), String> {
        let payload = match params {
            Some(p) => json!({ "jsonrpc": "2.0", "method": method, "params": p }),
            None => json!({ "jsonrpc": "2.0", "method": method }),
        };
        self.send_raw(&payload).await
    }

    pub(crate) async fn call(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let (res, _) = self.call_collecting_notifications(method, params).await?;
        Ok(res)
    }

    pub(crate) async fn call_collecting_notifications(
        &mut self,
        method: &str,
        params: Value,
    ) -> Result<(Value, Vec<Value>), String> {
        let target_id = self.send_request(method, params).await?;
        let mut notifications = Vec::new();
        loop {
            let line = self
                .lines
                .next_line()
                .await
                .map_err(|e| format!("JSON-RPC read error on {}: {}", method, e))?
                .ok_or_else(|| format!("Process exited before responding to {}", method))?;
            if line.trim().is_empty() {
                continue;
            }
            let Ok(msg) = serde_json::from_str::<Value>(&line) else {
                continue;
            };
            if msg.get("id").and_then(Value::as_u64) == Some(target_id)
                && msg.get("method").is_none()
            {
                if let Some(err) = msg.get("error") {
                    return Err(format!("RPC error on {}: {}", method, err));
                }
                return Ok((msg.get("result").cloned().unwrap_or(Value::Null), notifications));
            }
            if msg.get("method").is_some() && msg.get("id").is_none() {
                notifications.push(msg);
            }
        }
    }

    pub(crate) async fn force_kill_in_place(&mut self) {
        let _ = self.stdin.shutdown().await;
        let _ = self.child.kill().await;
        let _ = tokio::time::timeout(Duration::from_secs(2), self.child.wait()).await;
    }

    pub(crate) async fn shutdown(self) {
        let Self {
            mut child,
            mut stdin,
            ..
        } = self;
        let _ = stdin.shutdown().await;
        drop(stdin);
        let exited = tokio::time::timeout(Duration::from_secs(2), child.wait())
            .await
            .is_ok();
        if !exited {
            let _ = child.kill().await;
            let _ = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{QuotaSnapshot, SlotConnectionState, SlotOperationState};
    use serde_json::json;

    #[test]
    fn quota_snapshot_parses_exhausted_and_available_states() {
        let ok_val = json!({
            "ordinaryUsageAllowed": true,
            "rateLimits": {
                "planType": "plus",
                "primary": { "usedPercent": 12, "windowDurationMins": 300, "resetsAt": 2000000000 },
                "secondary": { "usedPercent": 24, "windowDurationMins": 10080, "resetsAt": 2000500000 }
            }
        });
        let snap_ok = QuotaSnapshot::from_rpc_value(&ok_val);
        assert!(!snap_ok.is_quota_exhausted());
        assert_eq!(snap_ok.plan_type.as_deref(), Some("plus"));
        assert!(snap_ok.reset_summary().is_some());

        let blocked_val = json!({
            "ordinaryUsageAllowed": false,
            "rateLimits": { "primary": { "usedPercent": 100 } }
        });
        let snap_blocked = QuotaSnapshot::from_rpc_value(&blocked_val);
        assert!(snap_blocked.is_quota_exhausted());
        assert!(snap_blocked.reset_summary().is_none());
    }

    #[test]
    fn slot_connection_states_are_distinct_and_honest() {
        assert_eq!(SlotConnectionState::Disconnected.as_label(), "Disconnected");
        assert_eq!(SlotConnectionState::Connected.as_label(), "Connected");
        assert_eq!(SlotConnectionState::SessionBusy.as_label(), "Session Busy");
        assert_eq!(
            SlotConnectionState::SessionUnavailable.as_label(),
            "Session Unavailable"
        );
        assert_eq!(
            SlotConnectionState::UnknownOperation.as_label(),
            "Unknown Operation"
        );
        assert!(SlotOperationState::Unknown.blocks_mutation());
        assert!(!SlotOperationState::Idle.blocks_mutation());
    }
}
