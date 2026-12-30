use crate::adapters::{
    format_timestamp_for_ui, ConnectError, HistoryMessage, HistoryPage, JsonRpcProcess,
    ModelOption, ProviderKind, QuotaSnapshot, RuntimeAvailability, SessionAvailability,
    SessionSummary, TurnEndKind, TurnEvent, TurnOutcome, CREATE_NO_WINDOW,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;
use tokio::sync::{mpsc, oneshot};

#[derive(Debug, Clone, Default)]
pub struct CodexEnumStats {
    pub raw_nonarch: usize,
    pub raw_arch: usize,
    pub unique_nonarch: usize,
    pub unique_arch: usize,
}

pub struct CodexEnvironmentProbe {
    pub availability: RuntimeAvailability,
    pub threads: Vec<SessionSummary>,
    pub enum_stats: CodexEnumStats,
    pub quota: Option<QuotaSnapshot>,
}

pub fn resolve_codex_executable() -> String {
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let managed = PathBuf::from(profile)
            .join(".codex")
            .join("packages")
            .join("app-server-daemon")
            .join("current")
            .join("bin")
            .join("codex.exe");
        if managed.exists() {
            return managed.to_string_lossy().to_string();
        }
    }
    if cfg!(windows) {
        "codex.exe".to_string()
    } else {
        "codex".to_string()
    }
}

/// Non-destructive availability check via `--version`, `app-server daemon version`, and `tasklist`.
pub async fn detect_codex_runtime() -> RuntimeAvailability {
    let exe = resolve_codex_executable();
    let mut ver_cmd = Command::new(&exe);
    ver_cmd
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    ver_cmd.creation_flags(CREATE_NO_WINDOW);

    let (available, version, error) =
        match tokio::time::timeout(Duration::from_secs(12), ver_cmd.output()).await {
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
                        format!("Codex --version exited with {}", out.status)
                    } else {
                        err
                    }),
                )
            }
            Ok(Err(e)) => (
                false,
                None,
                Some(format!("Codex executable not found ({}): {}", exe, e)),
            ),
            Err(_) => (
                false,
                None,
                Some(format!("Timed out running '{} --version' (12s).", exe)),
            ),
        };

    let mut daemon_running = false;
    let mut desktop_processes_detected = false;
    let mut warning = None;

    if available {
        let mut dcmd = Command::new(&exe);
        dcmd.args(["app-server", "daemon", "version"])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        dcmd.creation_flags(CREATE_NO_WINDOW);
        if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(12), dcmd.output()).await {
            if let Ok(v) = serde_json::from_slice::<Value>(&out.stdout) {
                daemon_running = v.get("status").and_then(Value::as_str) == Some("running");
            }
        }

        #[cfg(windows)]
        {
            let mut ps = Command::new("tasklist");
            ps.args(["/FI", "IMAGENAME eq codex.exe", "/FO", "CSV", "/NH"])
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .kill_on_drop(true)
                .creation_flags(CREATE_NO_WINDOW);
            if let Ok(Ok(out)) = tokio::time::timeout(Duration::from_secs(12), ps.output()).await {
                if String::from_utf8_lossy(&out.stdout)
                    .to_ascii_lowercase()
                    .contains("codex.exe")
                {
                    desktop_processes_detected = true;
                }
            }
        }

        if daemon_running || desktop_processes_detected {
            warning = Some(
                "Codex Desktop / daemon detected; Bridge refuses to send overlapping turns onto any currently active thread."
                    .into(),
            );
        }
    }

    RuntimeAvailability {
        provider: ProviderKind::Codex,
        available,
        executable: exe,
        version,
        auth_summary: None,
        capabilities_summary: if available {
            Some("App Server JSON-RPC · thread/list, thread/read, thread/resume, turn/start, rateLimits".into())
        } else {
            None
        },
        available_models: vec![],
        daemon_running,
        desktop_processes_detected,
        warning,
        error,
    }
}

/// Single-process read-only probe collecting Codex auth, models, quota, and paginated thread list.
pub async fn probe_codex_environment(cwd: &str) -> CodexEnvironmentProbe {
    let mut availability = detect_codex_runtime().await;
    if !availability.available {
        return CodexEnvironmentProbe {
            availability,
            threads: vec![],
            enum_stats: CodexEnumStats::default(),
            quota: None,
        };
    }

    let mut proc = match JsonRpcProcess::spawn(
        &availability.executable,
        &[
            "app-server".to_string(),
            "--listen".to_string(),
            "stdio://".to_string(),
        ],
        cwd,
    ) {
        Ok(p) => p,
        Err(e) => {
            availability.error = Some(e);
            return CodexEnvironmentProbe {
                availability,
                threads: vec![],
                enum_stats: CodexEnumStats::default(),
                quota: None,
            };
        }
    };

    let init_res = tokio::time::timeout(Duration::from_secs(20), call_initialize(&mut proc))
        .await
        .map_err(|_| "Timed out waiting for Codex initialize".to_string())
        .and_then(|r| r);
    if let Err(e) = init_res {
        proc.shutdown().await;
        availability.error = Some(e);
        return CodexEnvironmentProbe {
            availability,
            threads: vec![],
            enum_stats: CodexEnumStats::default(),
            quota: None,
        };
    }

    if let Ok(Ok(acc)) = tokio::time::timeout(
        Duration::from_secs(10),
        proc.call("account/read", json!({})),
    )
    .await
    {
        availability.auth_summary = parse_account_summary(&acc);
    }

    if let Ok(Ok(models_val)) = tokio::time::timeout(
        Duration::from_secs(10),
        proc.call("model/list", json!({})),
    )
    .await
    {
        availability.available_models = parse_codex_models(&models_val);
    }

    let quota = match tokio::time::timeout(
        Duration::from_secs(10),
        proc.call("account/rateLimits/read", Value::Null),
    )
    .await
    {
        Ok(Ok(val)) => Some(QuotaSnapshot::from_rpc_value(&val)),
        _ => None,
    };

    let (threads, enum_stats) = list_threads_on_proc(&mut proc).await.unwrap_or_default();

    proc.shutdown().await;

    CodexEnvironmentProbe {
        availability,
        threads,
        enum_stats,
        quota,
    }
}

/// Lightweight read-only Codex `5-hour` & `weekly` quota probe (`account/rateLimits/read`,
/// zero thread enumeration, zero AI tokens consumed).
#[cfg_attr(test, allow(dead_code))]
pub async fn probe_codex_quota_only(cwd: &str) -> Option<QuotaSnapshot> {
    read_codex_rate_limits(cwd).await.ok()
}

pub async fn list_codex_threads(cwd: &str) -> Result<(Vec<SessionSummary>, CodexEnumStats), String> {
    let exe = resolve_codex_executable();
    let mut proc = JsonRpcProcess::spawn(
        &exe,
        &[
            "app-server".to_string(),
            "--listen".to_string(),
            "stdio://".to_string(),
        ],
        cwd,
    )?;
    let init_res = tokio::time::timeout(Duration::from_secs(20), call_initialize(&mut proc))
        .await
        .map_err(|_| "Timed out waiting for Codex initialize".to_string())
        .and_then(|r| r);
    if let Err(e) = init_res {
        proc.shutdown().await;
        return Err(e);
    }

    let list_res = list_threads_on_proc(&mut proc).await;
    proc.shutdown().await;
    list_res
}

async fn list_threads_on_proc(
    proc: &mut JsonRpcProcess,
) -> Result<(Vec<SessionSummary>, CodexEnumStats), String> {
    let mut by_id: HashMap<String, (i64, SessionSummary)> = HashMap::new();
    let mut stats = CodexEnumStats::default();

    for archived in [false, true] {
        let mut cursor: Option<String> = None;
        for _page in 0..20 {
            let mut params = json!({
                "limit": 100,
                "sortKey": "updated_at",
                "sourceKinds": ["cli", "vscode", "exec", "appServer", "unknown"]
            });
            if archived {
                params["archived"] = json!(true);
            }
            if let Some(c) = &cursor {
                params["cursor"] = json!(c);
            }
            let res = tokio::time::timeout(
                Duration::from_secs(15),
                proc.call("thread/list", params),
            )
            .await
            .map_err(|_| "Timed out waiting for thread/list".to_string())
            .and_then(|r| r);

            let val = match res {
                Ok(v) => v,
                Err(e) => {
                    if archived {
                        break;
                    }
                    return Err(e);
                }
            };

            if let Some(arr) = val.get("data").and_then(Value::as_array) {
                if archived {
                    stats.raw_arch += arr.len();
                } else {
                    stats.raw_nonarch += arr.len();
                }
                for item in arr {
                    let summary = thread_json_to_summary(item, archived);
                    if summary.id.is_empty() {
                        continue;
                    }
                    let ts = summary.updated_unix;
                    match by_id.get(&summary.id) {
                        Some((_, prev)) if !prev.archived && archived => {}
                        Some((prev_ts, _)) if *prev_ts > ts => {}
                        _ => {
                            by_id.insert(summary.id.clone(), (ts, summary));
                        }
                    }
                }
            }

            let next = val
                .get("nextCursor")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(ToString::to_string);
            if next.is_none() || next == cursor {
                break;
            }
            cursor = next;
        }
    }

    let mut list: Vec<(i64, SessionSummary)> = by_id.into_values().collect();
    list.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, s) in &list {
        if s.archived {
            stats.unique_arch += 1;
        } else {
            stats.unique_nonarch += 1;
        }
    }
    Ok((list.into_iter().map(|(_, s)| s).collect(), stats))
}

#[allow(dead_code)]
pub async fn read_codex_rate_limits(cwd: &str) -> Result<QuotaSnapshot, String> {
    let exe = resolve_codex_executable();
    let mut proc = JsonRpcProcess::spawn(
        &exe,
        &[
            "app-server".to_string(),
            "--listen".to_string(),
            "stdio://".to_string(),
        ],
        cwd,
    )?;
    let init_res = tokio::time::timeout(Duration::from_secs(15), call_initialize(&mut proc))
        .await
        .map_err(|_| "Timed out initializing Codex app-server for rateLimits (15s)".to_string())
        .and_then(|r| r);
    let res = match init_res {
        Ok(_) => tokio::time::timeout(
            Duration::from_secs(15),
            proc.call("account/rateLimits/read", Value::Null),
        )
        .await
        .map_err(|_| "Timed out waiting for account/rateLimits/read".to_string())
        .and_then(|r| r),
        Err(e) => Err(e),
    };
    proc.shutdown().await;
    Ok(QuotaSnapshot::from_rpc_value(&res?))
}

/// Deletes an isolated throwaway thread created solely for temporary verification.
#[allow(dead_code)]
pub async fn delete_thread(cwd: &str, thread_id: &str) -> Result<(), String> {
    let exe = resolve_codex_executable();
    let mut proc = JsonRpcProcess::spawn(
        &exe,
        &[
            "app-server".to_string(),
            "--listen".to_string(),
            "stdio://".to_string(),
        ],
        cwd,
    )?;
    let init_res = tokio::time::timeout(Duration::from_secs(15), call_initialize(&mut proc))
        .await
        .map_err(|_| "Timed out initializing Codex app-server for thread/delete (15s)".to_string())
        .and_then(|r| r);
    let res = match init_res {
        Ok(_) => tokio::time::timeout(
            Duration::from_secs(15),
            proc.call("thread/delete", json!({ "threadId": thread_id })),
        )
        .await
        .map_err(|_| "Timed out waiting for thread/delete".to_string())
        .and_then(|r| r),
        Err(e) => Err(e),
    };
    proc.shutdown().await;
    res.map(|_| ())
}

async fn call_initialize(proc: &mut JsonRpcProcess) -> Result<Value, String> {
    let res = proc
        .call(
            "initialize",
            json!({
                "clientInfo": {
                    "name": "bridge-v2",
                    "title": "Bridge V2",
                    "version": env!("CARGO_PKG_VERSION")
                },
                "capabilities": { "experimentalApi": false }
            }),
        )
        .await?;
    proc.send_notification("initialized", None).await?;
    Ok(res)
}

/// Persistent `codex app-server --listen stdio://` process reusing V1 protocol.
/// Separates process/thread connection lifecycle from per-turn streaming execution.
pub struct CodexConnection {
    proc: JsonRpcProcess,
    cwd: String,
    thread_id: String,
    thread_title: Option<String>,
    model_observed: Option<String>,
    effort_observed: Option<String>,
    initial_history: Vec<HistoryMessage>,
    turns_executed: u64,
    resumed_existing_thread: bool,
    alive: bool,
}

/// Builds Codex `turn/start` `input` items (`localImage` + `text`) matching `v2/UserInput.ts`.
pub(crate) fn build_codex_turn_input(prompt_text: &str, image_paths: &[String]) -> Vec<Value> {
    let mut items: Vec<Value> = Vec::with_capacity(image_paths.len().min(10) + 1);
    for p in image_paths
        .iter()
        .take(crate::runtime::chat_images::MAX_CHAT_IMAGES_PER_MESSAGE)
    {
        let trimmed = p.trim();
        if !trimmed.is_empty() {
            items.push(json!({ "type": "localImage", "path": trimmed }));
        }
    }
    items.push(json!({ "type": "text", "text": prompt_text }));
    items
}

impl CodexConnection {
    /// Connects to either an existing `thread_id` (via `thread/read` guard + `thread/resume`)
    /// or starts a fresh conversation thread (via `thread/start`) when `thread_id` is `None`.
    pub async fn connect(cwd: &str, existing_thread_id: Option<&str>) -> Result<Self, ConnectError> {
        Self::connect_with_model(cwd, existing_thread_id, None, None, false).await
    }

    pub async fn connect_with_model(
        cwd: &str,
        existing_thread_id: Option<&str>,
        requested_model: Option<&str>,
        requested_effort: Option<&str>,
        ephemeral: bool,
    ) -> Result<Self, ConnectError> {
        let exe = resolve_codex_executable();
        let args = vec![
            "app-server".to_string(),
            "--listen".to_string(),
            "stdio://".to_string(),
        ];
        Self::connect_with_command_opts(
            &exe,
            &args,
            cwd,
            existing_thread_id,
            requested_model,
            requested_effort,
            ephemeral,
        )
        .await
    }

    #[allow(dead_code)]
    pub async fn connect_with_command(
        program: &str,
        args: &[String],
        cwd: &str,
        existing_thread_id: Option<&str>,
    ) -> Result<Self, ConnectError> {
        Self::connect_with_command_opts(program, args, cwd, existing_thread_id, None, None, false)
            .await
    }

    pub async fn connect_with_command_opts(
        program: &str,
        args: &[String],
        cwd: &str,
        existing_thread_id: Option<&str>,
        requested_model: Option<&str>,
        requested_effort: Option<&str>,
        ephemeral: bool,
    ) -> Result<Self, ConnectError> {
        let mut proc = JsonRpcProcess::spawn(program, args, cwd)
            .map_err(ConnectError::RuntimeUnavailable)?;

        let init_res = tokio::time::timeout(Duration::from_secs(25), call_initialize(&mut proc))
            .await
            .map_err(|_| "Timed out waiting for Codex initialize".to_string())
            .and_then(|r| r);
        if let Err(e) = init_res {
            proc.shutdown().await;
            return Err(ConnectError::ConnectionFailed(e));
        }

        let mut initial_history = Vec::new();
        let mut thread_title = None;
        let resumed_existing_thread = existing_thread_id
            .map(str::trim)
            .is_some_and(|s| !s.is_empty());

        let (thread_id, payload) = match existing_thread_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(tid) => {
                // Verify ONLY the selected thread is not active in another client (e.g. Codex Desktop).
                let read_res = tokio::time::timeout(
                    Duration::from_secs(15),
                    proc.call(
                        "thread/read",
                        json!({ "threadId": tid, "includeTurns": false }),
                    ),
                )
                .await
                .map_err(|_| format!("Timed out reading Codex thread {}", tid))
                .and_then(|r| r);

                match read_res {
                    Ok(val) => {
                        let t = val.get("thread").unwrap_or(&val);
                        thread_title = extract_thread_title(t);
                        let st = t
                            .get("status")
                            .and_then(|s| s.get("type"))
                            .and_then(Value::as_str)
                            .unwrap_or("unknown");
                        if st == "active" {
                            proc.shutdown().await;
                            return Err(ConnectError::SessionBusy(format!(
                                "Codex thread '{}' is currently active in another client (e.g. Codex Desktop); refusing to overlap.",
                                tid
                            )));
                        }
                    }
                    Err(e) => {
                        proc.shutdown().await;
                        let lower = e.to_ascii_lowercase();
                        if lower.contains("not loaded") || lower.contains("not found") || lower.contains("no such") {
                            return Err(ConnectError::SessionUnavailable(format!(
                                "Codex thread '{}' is unavailable or has no persisted turns ({}).",
                                tid, e
                            )));
                        }
                        return Err(ConnectError::ConnectionFailed(format!(
                            "Cannot inspect Codex thread '{}': {}",
                            tid, e
                        )));
                    }
                }

                // Resume thread with `excludeTurns: true` (avoids >25s full-history hydration timeouts
                // on large threads in codex-cli 0.175.0) and explicitly enforce requested model/effort
                // so `config.toml` defaults (e.g. `gpt-6-luna`) never hijack the coordinator session.
                let mut resume_params = json!({
                    "threadId": tid,
                    "cwd": cwd,
                    "sandbox": "read-only",
                    "approvalPolicy": "on-request",
                    "excludeTurns": true
                });
                if let Some(m) = requested_model.map(str::trim).filter(|s| !s.is_empty()) {
                    resume_params["model"] = json!(m);
                }
                if let Some(e) = requested_effort.map(str::trim).filter(|s| !s.is_empty()) {
                    resume_params["config"] = json!({ "model_reasoning_effort": e });
                }
                let resumed = tokio::time::timeout(
                    Duration::from_secs(25),
                    proc.call("thread/resume", resume_params),
                )
                .await
                .map_err(|_| format!("Timed out resuming Codex thread {}", tid))
                .and_then(|r| r);

                match resumed {
                    Ok(v) => {
                        let t_obj = v.get("thread").unwrap_or(&v);
                        if thread_title.is_none() {
                            thread_title = extract_thread_title(t_obj);
                        }
                        initial_history = extract_codex_turns_history(t_obj);
                        if initial_history.is_empty() {
                            if let Some(page) = v.get("initialTurnsPage") {
                                initial_history = extract_codex_turns_history(page);
                            }
                        }
                        (tid.to_string(), v)
                    }
                    Err(e) => {
                        proc.shutdown().await;
                        let lower = e.to_ascii_lowercase();
                        if lower.contains("not found") || lower.contains("not loaded") {
                            return Err(ConnectError::SessionUnavailable(e));
                        }
                        return Err(ConnectError::ConnectionFailed(e));
                    }
                }
            }
            None => {
                let mut start_params = json!({
                    "cwd": cwd,
                    "sandbox": "read-only",
                    "approvalPolicy": "on-request",
                    "ephemeral": ephemeral
                });
                if let Some(m) = requested_model.map(str::trim).filter(|s| !s.is_empty()) {
                    start_params["model"] = json!(m);
                }
                if let Some(e) = requested_effort.map(str::trim).filter(|s| !s.is_empty()) {
                    start_params["config"] = json!({ "model_reasoning_effort": e });
                }
                let started = tokio::time::timeout(
                    Duration::from_secs(25),
                    proc.call("thread/start", start_params),
                )
                .await
                .map_err(|_| "Timed out creating Codex thread".to_string())
                .and_then(|r| r);

                match started {
                    Ok(v) => {
                        let t = v.get("thread").unwrap_or(&v);
                        let tid = t
                            .get("id")
                            .and_then(Value::as_str)
                            .unwrap_or("")
                            .to_string();
                        if tid.is_empty() {
                            proc.shutdown().await;
                            return Err(ConnectError::ConnectionFailed(
                                "Codex thread/start returned empty thread id".into(),
                            ));
                        }
                        (tid, v)
                    }
                    Err(e) => {
                        proc.shutdown().await;
                        return Err(ConnectError::ConnectionFailed(e));
                    }
                }
            }
        };

        let model_observed = payload
            .get("model")
            .or_else(|| payload.get("thread").and_then(|t| t.get("model")))
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let effort_observed = payload
            .get("reasoningEffort")
            .or_else(|| payload.get("thread").and_then(|t| t.get("reasoningEffort")))
            .and_then(Value::as_str)
            .map(ToString::to_string);

        Ok(Self {
            proc,
            cwd: cwd.to_string(),
            thread_id,
            thread_title,
            model_observed,
            effort_observed,
            initial_history,
            turns_executed: 0,
            resumed_existing_thread,
            alive: true,
        })
    }

    pub fn is_first_turn_on_resumed_thread(&self) -> bool {
        self.resumed_existing_thread && self.turns_executed == 0
    }

    #[allow(dead_code)]
    pub fn pid(&self) -> Option<u32> {
        self.proc.pid()
    }

    pub fn thread_id(&self) -> &str {
        &self.thread_id
    }

    pub fn thread_title(&self) -> Option<&str> {
        self.thread_title.as_deref()
    }

    pub fn model_observed(&self) -> Option<&str> {
        self.model_observed.as_deref()
    }

    pub fn effort_observed(&self) -> Option<&str> {
        self.effort_observed.as_deref()
    }

    pub fn take_initial_history(&mut self) -> Vec<HistoryMessage> {
        std::mem::take(&mut self.initial_history)
    }

    /// Incrementally fetches a paginated slice of historical turns via `thread/turns/list`
    /// without invoking any AI turn or blocking initial `thread/resume(excludeTurns: true)`.
    pub async fn fetch_turns_page(
        &mut self,
        cursor: Option<&str>,
        limit: u32,
    ) -> Result<HistoryPage, String> {
        if !self.is_alive() {
            return Err("Codex process is no longer alive.".into());
        }
        let mut params = json!({
            "threadId": self.thread_id,
            "limit": limit.clamp(1, 50),
            "itemsView": "summary",
            "sortDirection": "desc"
        });
        if let Some(c) = cursor.map(str::trim).filter(|s| !s.is_empty()) {
            params["cursor"] = json!(c);
        }
        let val = tokio::time::timeout(
            Duration::from_secs(20),
            self.proc.call("thread/turns/list", params),
        )
        .await
        .map_err(|_| "Timed out calling Codex thread/turns/list".to_string())
        .and_then(|r| r)?;

        Ok(parse_codex_turns_list_page(&val, &self.thread_id))
    }

    pub fn is_alive(&mut self) -> bool {
        if !self.alive {
            return false;
        }
        if self.proc.check_alive("Codex").is_err() {
            self.alive = false;
        }
        self.alive
    }

    pub async fn read_rate_limits(&mut self) -> Result<QuotaSnapshot, String> {
        if !self.is_alive() {
            return Err("Codex process is no longer alive.".into());
        }
        let val = tokio::time::timeout(
            Duration::from_secs(15),
            self.proc.call("account/rateLimits/read", Value::Null),
        )
        .await
        .map_err(|_| "Timed out calling account/rateLimits/read".to_string())
        .and_then(|r| r)?;
        Ok(QuotaSnapshot::from_rpc_value(&val))
    }

    /// Best-effort 2-second non-fatal thread rename via `thread/name/set` (`Stage 3.4 §2.2.2`).
    /// Silently ignores RPC unsupported / timeout errors if the installed `codex` CLI version
    /// does not implement `thread/name/set`.
    pub async fn try_set_thread_name_best_effort(&mut self, new_title: &str) {
        let trimmed = new_title.trim();
        if trimmed.is_empty() || !self.is_alive() {
            return;
        }
        let _ = tokio::time::timeout(
            Duration::from_secs(2),
            self.proc.call(
                "thread/name/set",
                json!({
                    "threadId": self.thread_id,
                    "name": trimmed
                }),
            ),
        )
        .await;
        self.thread_title = Some(trimmed.to_string());
    }


    /// Sends one message on the existing persistent thread and streams deltas until `turn/completed`.
    /// Omits `model` and `reasoningEffort` unless explicitly requested by user slot configuration.
    /// Skips the synchronous pre-turn `account/rateLimits/read` RPC (`0ms` overhead) whenever
    /// cached quota is healthy or unknown, re-checking pre-turn ONLY if cached quota was exhausted
    /// so automatic recovery after quota reset continues to work!
    pub async fn send_message(
        &mut self,
        prompt_text: &str,
        requested_model: Option<&str>,
        requested_effort: Option<&str>,
        cached_quota: Option<&QuotaSnapshot>,
        event_tx: mpsc::Sender<TurnEvent>,
        cancel_rx: oneshot::Receiver<()>,
    ) -> TurnOutcome {
        self.send_message_with_images(
            prompt_text,
            &[],
            requested_model,
            requested_effort,
            cached_quota,
            event_tx,
            cancel_rx,
        )
        .await
    }

    pub async fn send_message_with_images(
        &mut self,
        prompt_text: &str,
        image_paths: &[String],
        requested_model: Option<&str>,
        requested_effort: Option<&str>,
        cached_quota: Option<&QuotaSnapshot>,
        event_tx: mpsc::Sender<TurnEvent>,
        mut cancel_rx: oneshot::Receiver<()>,
    ) -> TurnOutcome {
        let reused_connection = self.turns_executed > 0;
        if let Err(detail) = self.proc.check_alive("Codex") {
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

        // Pre-dispatch quota check ONLY when cached snapshot indicates quota exhaustion (`0ms` overhead otherwise!)
        let mut latest_quota = None;
        if should_precheck_codex_quota(cached_quota) {
            if let Ok(Ok(val)) = tokio::time::timeout(
                Duration::from_secs(8),
                self.proc.call("account/rateLimits/read", Value::Null),
            )
            .await
            {
                let snap = QuotaSnapshot::from_rpc_value(&val);
                let _ = event_tx
                    .send(TurnEvent::QuotaUpdated {
                        snapshot: snap.clone(),
                    })
                    .await;
                if snap.is_quota_exhausted() {
                    return TurnOutcome {
                        turn_id: String::new(),
                        end_kind: TurnEndKind::QuotaExhausted,
                        final_text: String::new(),
                        model_observed: self.model_observed.clone(),
                        effort_observed: self.effort_observed.clone(),
                        quota_snapshot: Some(snap),
                        error_detail: Some("Codex account quota is exhausted.".into()),
                        uncertain_dispatch: false,
                        process_exited: false,
                        reused_connection,
                    };
                }
                latest_quota = Some(snap);
            }
        }

        // Strictly read-only sandbox; include model and `effort` (Codex app-server turn/start field).
        let input_items = build_codex_turn_input(prompt_text, image_paths);
        let mut start_params = json!({
            "threadId": self.thread_id,
            "cwd": self.cwd,
            "sandboxPolicy": { "type": "readOnly", "networkAccess": false },
            "approvalPolicy": "on-request",
            "input": Value::Array(input_items)
        });
        if let Some(m) = requested_model.map(str::trim).filter(|s| !s.is_empty()) {
            start_params["model"] = json!(m);
        }
        if let Some(e) = requested_effort.map(str::trim).filter(|s| !s.is_empty()) {
            start_params["effort"] = json!(e);
        }

        self.turns_executed += 1;
        let turn_req_id = match self.proc.send_request("turn/start", start_params).await {
            Ok(id) => id,
            Err(detail) => {
                self.alive = false;
                return TurnOutcome {
                    turn_id: String::new(),
                    end_kind: TurnEndKind::TransportError { retryable: false },
                    final_text: String::new(),
                    model_observed: self.model_observed.clone(),
                    effort_observed: self.effort_observed.clone(),
                    quota_snapshot: latest_quota,
                    error_detail: Some(detail),
                    uncertain_dispatch: true,
                    process_exited: true,
                    reused_connection,
                };
            }
        };

        let mut turn_id = String::new();
        let mut final_text = String::new();
        let mut final_agent_message: Option<String> = None;
        let mut last_agent_message: Option<String> = None;
        let mut turn_started_sent = false;
        let mut cancel_sent = false;
        let mut cancel_kill_deadline: Option<tokio::time::Instant> = None;
        let mut reroute_rejected: Option<(String, String)> = None;
        let req_model_owned = requested_model
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);

        loop {
            tokio::select! {
                _ = &mut cancel_rx, if !cancel_sent => {
                    cancel_sent = true;
                    cancel_kill_deadline = Some(tokio::time::Instant::now() + Duration::from_secs(5));
                    if !turn_id.is_empty() {
                        let _ = self.proc.send_request("turn/interrupt", json!({
                            "threadId": self.thread_id,
                            "turnId": turn_id
                        })).await;
                    }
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
                        quota_snapshot: latest_quota,
                        error_detail: Some("Codex turn interrupted and force-stopped after 5s cancel grace period.".into()),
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
                                quota_snapshot: latest_quota,
                                error_detail: Some("Codex app-server closed stdout before turn/completed.".into()),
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
                                quota_snapshot: latest_quota,
                                error_detail: Some(format!("Codex stdout read error: {}", e)),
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

                    // JSON-RPC Responses
                    if msg.get("method").is_none() && msg.get("id").is_some() {
                        let id = msg.get("id").and_then(Value::as_u64);
                        if id == Some(turn_req_id) {
                            if let Some(err) = msg.get("error") {
                                return TurnOutcome {
                                    turn_id,
                                    end_kind: TurnEndKind::Failed,
                                    final_text,
                                    model_observed: self.model_observed.clone(),
                                    effort_observed: self.effort_observed.clone(),
                                    quota_snapshot: latest_quota,
                                    error_detail: Some(format!("Codex turn/start rejected: {}", err)),
                                    uncertain_dispatch: false,
                                    process_exited: false,
                                    reused_connection,
                                };
                            }
                            if let Some(tid) = msg
                                .get("result")
                                .and_then(|r| r.get("turn"))
                                .and_then(|t| t.get("id"))
                                .and_then(Value::as_str)
                            {
                                turn_id = tid.to_string();
                                if !turn_started_sent {
                                    turn_started_sent = true;
                                    let _ = event_tx.send(TurnEvent::TurnStarted { turn_id: turn_id.clone() }).await;
                                }
                                if cancel_sent {
                                    let _ = self.proc.send_request("turn/interrupt", json!({
                                        "threadId": self.thread_id,
                                        "turnId": turn_id
                                    })).await;
                                }
                            }
                        }
                        continue;
                    }

                    // Server->Client approval request: NEVER auto-approve in Phase 2; decline safely & report.
                    if let (Some(req_id), Some(method)) = (msg.get("id"), msg.get("method").and_then(Value::as_str)) {
                        let _ = event_tx.send(TurnEvent::ApprovalDeclinedSafely {
                            method: method.to_string(),
                            detail: format!("Safely declined server approval request '{}' (no unrestricted execution in Phase 2).", method),
                        }).await;
                        let reply = build_safe_decline_response(method);
                        let _ = self.proc.send_raw(&json!({
                            "jsonrpc": "2.0",
                            "id": req_id,
                            "result": reply
                        })).await;
                        continue;
                    }

                    // Notifications
                    let Some(method) = msg.get("method").and_then(Value::as_str) else {
                        continue;
                    };
                    let params = msg.get("params").cloned().unwrap_or(Value::Null);
                    match method {
                        "account/rateLimits/updated" => {
                            let snap = QuotaSnapshot::from_rpc_value(&params);
                            latest_quota = Some(snap.clone());
                            let _ = event_tx.send(TurnEvent::QuotaUpdated { snapshot: snap }).await;
                        }
                        "turn/started" => {
                            if let Some(tid) = params.get("turn").and_then(|t| t.get("id")).and_then(Value::as_str) {
                                turn_id = tid.to_string();
                                if !turn_started_sent {
                                    turn_started_sent = true;
                                    let _ = event_tx.send(TurnEvent::TurnStarted { turn_id: turn_id.clone() }).await;
                                }
                            }
                        }
                        "item/started" => {
                            if let Some(item) = params.get("item") {
                                if let Some(summary) = describe_codex_item_activity(item, true) {
                                    let _ = event_tx
                                        .send(TurnEvent::ToolActivity { summary })
                                        .await;
                                }
                            }
                        }
                        "item/agentMessage/delta" => {
                            if let Some(delta) = params.get("delta").and_then(Value::as_str) {
                                final_text.push_str(delta);
                                let _ = event_tx.send(TurnEvent::TextDelta { text: delta.to_string() }).await;
                            }
                        }
                        "item/completed" => {
                            if let Some(item) = params.get("item") {
                                let item_type = item.get("type").and_then(Value::as_str).unwrap_or("");
                                if item_type == "agentMessage" {
                                    if let Some(txt) = item.get("text").and_then(Value::as_str) {
                                        last_agent_message = Some(txt.to_string());
                                        if item.get("phase").and_then(Value::as_str) == Some("final_answer") {
                                            final_agent_message = Some(txt.to_string());
                                        }
                                        if final_text.trim().is_empty() {
                                            final_text = txt.to_string();
                                        }
                                    }
                                } else if let Some(summary) = describe_codex_item_activity(item, false) {
                                    let _ = event_tx
                                        .send(TurnEvent::ToolActivity { summary })
                                        .await;
                                }
                            }
                        }
                        "model/rerouted" => {
                            let to_m = params
                                .get("toModel")
                                .or_else(|| params.get("model"))
                                .and_then(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(ToString::to_string);
                            let from_m = self.model_observed.clone().unwrap_or_default();
                            if let Some(ref new_m) = to_m {
                                self.model_observed = Some(new_m.clone());
                            }
                            let _ = event_tx.send(TurnEvent::ModelReroutedWarning {
                                detail: format!(
                                    "Codex server model/rerouted notification: from='{}' to='{}' params={}",
                                    from_m,
                                    to_m.as_deref().unwrap_or("unknown"),
                                    params
                                ),
                            }).await;
                            // V4.0 §6 P1: If runtime reroutes mid-turn away from the requested model,
                            // immediately interrupt the turn so its output can NEVER silently commit/advance state!
                            if let (Some(req_m), Some(new_m)) = (&req_model_owned, &to_m) {
                                if !new_m.eq_ignore_ascii_case(req_m) && reroute_rejected.is_none() {
                                    reroute_rejected = Some((req_m.clone(), new_m.clone()));
                                    if !turn_id.is_empty() && !cancel_sent {
                                        cancel_sent = true;
                                        cancel_kill_deadline = Some(tokio::time::Instant::now() + Duration::from_secs(5));
                                        let _ = self.proc.send_request("turn/interrupt", json!({
                                            "threadId": self.thread_id,
                                            "turnId": turn_id
                                        })).await;
                                    }
                                }
                            }
                        }
                        "turn/completed" => {
                            if params.get("threadId").and_then(Value::as_str) != Some(self.thread_id.as_str()) {
                                continue;
                            }
                            let status_str = params
                                .get("turn")
                                .and_then(|t| t.get("status"))
                                .and_then(Value::as_str)
                                .unwrap_or("completed");
                            let err_str = params
                                .get("turn")
                                .and_then(|t| t.get("error"))
                                .filter(|v| !v.is_null())
                                .map(|v| v.to_string());

                            let (end_kind, final_err) = if let Some((ref req_m, ref obs_m)) = reroute_rejected {
                                (
                                    TurnEndKind::Failed,
                                    Some(format!(
                                        "[MODEL_REROUTED] Runtime tự chuyển model giữa lượt từ '{}' sang '{}' — hủy kết quả để bảo toàn chính sách model.",
                                        req_m, obs_m
                                    )),
                                )
                            } else {
                                let ek = match status_str {
                                    "completed" => TurnEndKind::Completed,
                                    "interrupted" => TurnEndKind::Interrupted,
                                    _ => TurnEndKind::Failed,
                                };
                                let fe = if ek == TurnEndKind::Completed {
                                    None
                                } else {
                                    err_str.or_else(|| Some(format!("Codex turn ended with status={}", status_str)))
                                };
                                (ek, fe)
                            };
                            let text_out = final_agent_message
                                .or(last_agent_message)
                                .unwrap_or(final_text);

                            return TurnOutcome {
                                turn_id,
                                end_kind,
                                final_text: text_out,
                                model_observed: self.model_observed.clone(),
                                effort_observed: self.effort_observed.clone(),
                                quota_snapshot: latest_quota,
                                error_detail: final_err,
                                uncertain_dispatch: false,
                                process_exited: false,
                                reused_connection,
                            };
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    pub async fn shutdown(mut self) {
        self.alive = false;
        self.proc.shutdown().await;
    }

    /// Opens an isolated ephemeral `gpt-6-luna` (`effort: low`) Codex thread strictly for verifying
    /// a designated local commit scope — ZERO fallback to coordinator (`gpt-6.2-sol`) or any other model.
    #[cfg_attr(test, allow(dead_code))]
    pub async fn verify_isolated_luna_commit_session(
        cwd: &str,
        designated_files: &[String],
        commit_msg: &str,
        verification_evidence: &str,
    ) -> Result<(String, String, String), String> {
        const LUNA_MODEL: &str = crate::orchestration::v4_department::LUNA_COMMIT_MODEL_ID;
        const LUNA_EFFORT: &str = crate::orchestration::v4_department::LUNA_COMMIT_EFFORT;
        let mut conn = Self::connect_with_model(
            cwd,
            None,
            Some(LUNA_MODEL),
            Some(LUNA_EFFORT),
            true,
        )
        .await
        .map_err(|e| format!("Không mở được phiên cô lập gpt-6-luna (low): {:?}", e))?;

        let tid = conn.thread_id().to_string();
        let obs_model = conn.model_observed().unwrap_or("").trim().to_string();
        let obs_effort = conn.effort_observed().unwrap_or("").trim().to_string();
        if !obs_model.eq_ignore_ascii_case(LUNA_MODEL) {
            conn.shutdown().await;
            return Err(format!(
                "Phiên commit bị từ chối: model thực tế '{}' không khớp '{}' (không fallback).",
                obs_model, LUNA_MODEL
            ));
        }
        if !obs_effort.is_empty() && !obs_effort.eq_ignore_ascii_case(LUNA_EFFORT) {
            conn.shutdown().await;
            return Err(format!(
                "Phiên commit bị từ chối: effort thực tế '{}' không khớp '{}'.",
                obs_effort, LUNA_EFFORT
            ));
        }

        let files_list = designated_files.join(", ");
        let trimmed_evidence = verification_evidence.trim();
        let evidence_block = if trimmed_evidence.is_empty() {
            "(không có bằng chứng diff/SHA-256 được cung cấp)".to_string()
        } else {
            trimmed_evidence.to_string()
        };
        let prompt = format!(
            "Bạn là Luna commit verifier (read-only). Bridge host đã xác minh trực tiếp workspace và đính kèm sẵn danh sách tệp, SHA-256 và git diff dưới đây — không cần chạy lệnh shell.\n\
             Chỉ xuất DUY NHẤT 1 dòng JSON hợp lệ:\n\
             {{\"action\":\"commit_scope_check\",\"approved\":true,\"files_count\":{},\"message\":\"...\"}}\n\
             Quy tắc duyệt:\n\
             - Trả \"approved\": true nếu danh sách tệp, SHA-256 và nội dung diff phù hợp phạm vi commit message, không chứa bí mật/credential/.env và không có tệp ngoài phạm vi.\n\
             - Trả \"approved\": false kèm lý do tiếng Việt ngắn gọn trong \"message\" nếu lệch phạm vi, lộ bí mật hoặc thiếu/lỗi bằng chứng.\n\
             - Không chạy lệnh sửa file, không giải thích ngoài JSON.\n\n\
             Danh sách tệp được phép commit ({} tệp): [{}]\n\
             Nội dung commit: {}\n\n\
             === BẰNG CHỨNG TỪ BRIDGE HOST ===\n\
             {}\n\
             === HẾT BẰNG CHỨNG ===",
            designated_files.len(),
            designated_files.len(),
            files_list,
            commit_msg,
            evidence_block
        );
        let (ev_tx, mut ev_rx) = mpsc::channel(64);
        let (_cancel_tx, cancel_rx) = oneshot::channel();
        let drain = tokio::spawn(async move {
            while ev_rx.recv().await.is_some() {}
        });
        let outcome = tokio::time::timeout(
            Duration::from_secs(60),
            conn.send_message_with_images(
                &prompt,
                &[],
                Some(LUNA_MODEL),
                Some(LUNA_EFFORT),
                None,
                ev_tx,
                cancel_rx,
            ),
        )
        .await;
        let _ = drain.await;
        conn.shutdown().await;

        let out = outcome.map_err(|_| "Phiên xác minh gpt-6-luna (low) quá thời gian 60s.".to_string())?;
        if let Some(ref om) = out.model_observed {
            if !om.trim().eq_ignore_ascii_case(LUNA_MODEL) {
                return Err(format!(
                    "Phiên commit bị reroute sang model '{}' (yêu cầu '{}').",
                    om, LUNA_MODEL
                ));
            }
        }
        if let Some(ref oe) = out.effort_observed {
            let trimmed_oe = oe.trim();
            if !trimmed_oe.is_empty() && !trimmed_oe.eq_ignore_ascii_case(LUNA_EFFORT) {
                return Err(format!(
                    "Phiên commit bị sai effort thực tế '{}' (yêu cầu '{}').",
                    trimmed_oe, LUNA_EFFORT
                ));
            }
        }
        if out.end_kind != TurnEndKind::Completed {
            return Err(format!(
                "Phiên xác minh gpt-6-luna (low) không hoàn tất ({:?}): {}",
                out.end_kind,
                out.error_detail.unwrap_or_default()
            ));
        }
        // V4.0 §5 P1: Strictly parse and require explicit JSON approval (`approved: true`, exact `files_count`, `action: "commit_scope_check"`).
        let _decision = parse_and_validate_luna_commit_decision(&out.final_text, designated_files.len())?;
        let final_effort = if obs_effort.is_empty() {
            out.effort_observed.unwrap_or_else(|| LUNA_EFFORT.to_string())
        } else {
            obs_effort
        };
        Ok((tid, obs_model, final_effort))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LunaCommitDecision {
    pub action: String,
    pub approved: bool,
    pub files_count: usize,
    pub message: String,
}

/// Pure fail-closed parser for Luna Low's commit verification JSON decision (§5 P1).
/// Rejects malformed JSON, missing `approved`, `approved: false`, wrong `action`, or mismatched `files_count`.
pub fn parse_and_validate_luna_commit_decision(
    raw_text: &str,
    expected_files_count: usize,
) -> Result<LunaCommitDecision, String> {
    let trimmed = raw_text.trim();
    if trimmed.is_empty() {
        return Err("Luna không trả về quyết định JSON xác nhận commit (phản hồi rỗng).".into());
    }
    // Extract raw JSON or first JSON object from markdown fence/prose
    let json_slice = if trimmed.starts_with('{') && trimmed.ends_with('}') {
        trimmed
    } else if let (Some(start), Some(end)) = (trimmed.find('{'), trimmed.rfind('}')) {
        if end >= start {
            &trimmed[start..=end]
        } else {
            return Err("Phản hồi Luna không chứa đối tượng JSON hợp lệ.".into());
        }
    } else {
        return Err("Phản hồi Luna không chứa đối tượng JSON quyết định commit.".into());
    };
    let val: Value = serde_json::from_str(json_slice)
        .map_err(|e| format!("JSON quyết định commit của Luna không hợp lệ: {}", e))?;
    let action = val
        .get("action")
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("");
    if action != "commit_scope_check" {
        return Err(format!(
            "Quyết định Luna sai action ('{}', yêu cầu 'commit_scope_check').",
            action
        ));
    }
    let approved = val
        .get("approved")
        .and_then(Value::as_bool)
        .ok_or_else(|| "Phản hồi Luna thiếu trường boolean bắt buộc 'approved'.".to_string())?;
    let files_count = val
        .get("files_count")
        .and_then(Value::as_u64)
        .ok_or_else(|| "Phản hồi Luna thiếu trường số nguyên bắt buộc 'files_count'.".to_string())?
        as usize;
    let message = val
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if !approved {
        return Err(format!(
            "Luna từ chối commit (approved=false){}.",
            if message.is_empty() {
                String::new()
            } else {
                format!(": {}", message)
            }
        ));
    }
    if files_count != expected_files_count {
        return Err(format!(
            "Số lượng tệp Luna xác nhận ({}) không khớp phạm vi commit thực tế ({}).",
            files_count, expected_files_count
        ));
    }
    Ok(LunaCommitDecision {
        action: action.to_string(),
        approved,
        files_count,
        message,
    })
}

pub fn should_precheck_codex_quota(cached: Option<&QuotaSnapshot>) -> bool {
    cached.is_some_and(|q| q.is_quota_exhausted())
}

pub(crate) fn describe_codex_item_activity(item: &Value, started: bool) -> Option<String> {
    let item_type = item.get("type").and_then(Value::as_str).unwrap_or("").trim();
    if item_type.is_empty() || item_type == "userMessage" || item_type == "agentMessage" {
        return None;
    }
    let msg = match (item_type, started) {
        ("reasoning", true) => "Codex reasoning & analyzing workspace...".to_string(),
        ("reasoning", false) => "Codex finished reasoning step — preparing response...".to_string(),
        ("commandExecution", true) => {
            let cmd = item
                .get("command")
                .and_then(Value::as_str)
                .or_else(|| {
                    item.get("command")
                        .and_then(Value::as_array)
                        .and_then(|a| a.first())
                        .and_then(Value::as_str)
                })
                .unwrap_or("")
                .trim();
            if cmd.is_empty() {
                "Codex inspecting workspace via read-only command...".to_string()
            } else {
                let short: String = cmd.chars().take(44).collect();
                format!("Codex inspecting workspace ({})...", short)
            }
        }
        ("commandExecution", false) => "Codex completed workspace inspection command...".to_string(),
        ("fileRead" | "readFile", true) => "Codex reading workspace files...".to_string(),
        ("fileRead" | "readFile", false) => "Codex finished reading workspace files...".to_string(),
        ("fileSearch" | "webSearch", true) => "Codex searching project context...".to_string(),
        ("fileSearch" | "webSearch", false) => "Codex finished searching project context...".to_string(),
        ("mcpToolCall", true) => "Codex invoking read-only tool...".to_string(),
        ("mcpToolCall", false) => "Codex completed tool call...".to_string(),
        (other, true) => format!("Codex running {}...", other),
        (other, false) => format!("Codex completed {}...", other),
    };
    Some(msg)
}

fn build_safe_decline_response(method: &str) -> Value {
    match method {
        "item/permissions/requestApproval" => json!({ "permissions": {}, "scope": "turn" }),
        "item/tool/requestUserInput" => json!({ "answers": {} }),
        _ => json!({ "decision": "decline" }),
    }
}

fn parse_account_summary(val: &Value) -> Option<String> {
    let acc = val.get("account")?;
    let acc_type = acc.get("type").and_then(Value::as_str).unwrap_or("native");
    let plan = acc.get("planType").and_then(Value::as_str).unwrap_or("");
    if plan.is_empty() {
        Some(format!("Native Auth ({})", acc_type))
    } else {
        Some(format!("Native Auth ({} · {})", acc_type, plan))
    }
}

fn parse_codex_models(val: &Value) -> Vec<ModelOption> {
    let arr = val
        .get("data")
        .or_else(|| val.get("models"))
        .and_then(Value::as_array);
    let Some(items) = arr else {
        return vec![];
    };
    let mut out = Vec::new();
    for item in items {
        let id = item
            .get("id")
            .or_else(|| item.get("model"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        if id.is_empty() {
            continue;
        }
        let display_name = item
            .get("displayName")
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .unwrap_or_else(|| id.clone());
        let default_effort = item
            .get("defaultReasoningEffort")
            .and_then(Value::as_str)
            .map(ToString::to_string);
        let mut supported_efforts = Vec::new();
        if let Some(effs) = item.get("supportedReasoningEfforts").and_then(Value::as_array) {
            for e in effs {
                if let Some(name) = e
                    .get("reasoningEffort")
                    .and_then(Value::as_str)
                    .or_else(|| e.as_str())
                {
                    supported_efforts.push(name.to_string());
                }
            }
        }
        out.push(ModelOption {
            id,
            display_name,
            supported_efforts,
            default_effort,
        });
    }
    out
}

fn extract_thread_title(t: &Value) -> Option<String> {
    if let Some(name) = t
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return Some(name.to_string());
    }
    t.get("preview")
        .and_then(Value::as_str)
        .and_then(|p| p.lines().map(str::trim).find(|l| !l.is_empty()))
        .map(|line| {
            let chars: Vec<char> = line.chars().collect();
            if chars.len() > 80 {
                format!("{}…", chars[..79].iter().collect::<String>())
            } else {
                line.to_string()
            }
        })
}

fn extract_codex_turns_history(thread_val: &Value) -> Vec<HistoryMessage> {
    let mut out = Vec::new();
    let Some(turns) = thread_val.get("turns").and_then(Value::as_array) else {
        return out;
    };
    let thread_id = thread_val
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("");
    for (t_idx, turn) in turns.iter().enumerate() {
        extract_messages_from_codex_turn(turn, thread_id, t_idx, &mut out);
    }
    if out.len() > 60 {
        out = out.split_off(out.len() - 60);
    }
    out
}

pub(crate) fn parse_codex_turns_list_page(val: &Value, thread_id: &str) -> HistoryPage {
    let next_cursor = val
        .get("nextCursor")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);

    let mut messages = Vec::new();
    if let Some(turns) = val.get("data").and_then(Value::as_array) {
        // `sortDirection: "desc"` returns newest turns first; reverse to restore chronological order.
        for (t_idx, turn) in turns.iter().rev().enumerate() {
            extract_messages_from_codex_turn(turn, thread_id, t_idx, &mut messages);
        }
    }

    HistoryPage {
        has_more: next_cursor.is_some(),
        next_cursor,
        messages,
    }
}

fn extract_messages_from_codex_turn(
    turn: &Value,
    thread_id: &str,
    turn_fallback_idx: usize,
    out: &mut Vec<HistoryMessage>,
) {
    let turn_id = turn
        .get("id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("turn-{}", turn_fallback_idx));

    let Some(items) = turn.get("items").and_then(Value::as_array) else {
        return;
    };
    for (i_idx, item) in items.iter().enumerate() {
        let kind = item.get("type").and_then(Value::as_str).unwrap_or("");
        let item_id = item
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| format!("{}:{}:{}", thread_id, turn_id, i_idx));

        match kind {
            "userMessage" => {
                let mut text = String::new();
                if let Some(content) = item.get("content").and_then(Value::as_array) {
                    for part in content {
                        if let Some(t) = part.get("text").and_then(Value::as_str) {
                            if !text.is_empty() {
                                text.push('\n');
                            }
                            text.push_str(t);
                        }
                    }
                } else if let Some(t) = item.get("text").and_then(Value::as_str) {
                    text.push_str(t);
                }
                if !text.trim().is_empty() {
                    out.push(HistoryMessage {
                        native_turn_id: turn_id.clone(),
                        native_item_id: item_id,
                        sender_kind: "you".into(),
                        author: "You (Product Authority)".into(),
                        body: text,
                        timestamp: None,
                        provenance: "native".into(),
                    });
                }
            }
            "agentMessage" => {
                if let Some(t) = item.get("text").and_then(Value::as_str) {
                    if !t.trim().is_empty() {
                        out.push(HistoryMessage {
                            native_turn_id: turn_id.clone(),
                            native_item_id: item_id,
                            sender_kind: "codex".into(),
                            author: "Codex".into(),
                            body: t.to_string(),
                            timestamp: None,
                            provenance: "native".into(),
                        });
                    }
                }
            }
            // Deliberately skip internal `reasoning`, `commandExecution`, `fileChange`, etc.
            _ => {}
        }
    }
}

fn thread_json_to_summary(t: &Value, archived: bool) -> SessionSummary {
    let id = t.get("id").and_then(Value::as_str).unwrap_or("").to_string();
    let name = extract_thread_title(t);
    let cwd = t.get("cwd").and_then(Value::as_str).map(ToString::to_string);
    let status = t
        .get("status")
        .and_then(|s| s.get("type"))
        .and_then(Value::as_str)
        .unwrap_or("unknown")
        .to_string();
    let model = t.get("model").and_then(Value::as_str).map(ToString::to_string);
    let effort = t
        .get("reasoningEffort")
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let updated_unix = t.get("updatedAt").and_then(Value::as_i64).unwrap_or(0);
    let updated_at = if updated_unix > 0 {
        Some(format_timestamp_for_ui(updated_unix, None))
    } else {
        None
    };
    let source = t
        .get("originator")
        .or_else(|| t.get("source"))
        .and_then(Value::as_str)
        .map(ToString::to_string);
    let busy_in_other_client = status == "active";
    let availability = if archived {
        SessionAvailability::Archived
    } else if busy_in_other_client {
        SessionAvailability::Busy
    } else if status == "notLoaded" || status == "idle" {
        SessionAvailability::Available
    } else {
        SessionAvailability::Unknown
    };

    SessionSummary {
        id,
        name,
        cwd,
        status,
        availability,
        archived,
        model,
        effort,
        available_efforts: vec![],
        updated_at,
        updated_unix,
        source,
        busy_in_other_client,
        warning: if busy_in_other_client {
            Some("Thread is currently active in another client (e.g. Codex Desktop).".into())
        } else {
            None
        },
    }
}

#[cfg(test)]
mod tests {
    use super::{
        describe_codex_item_activity, parse_codex_turns_list_page, should_precheck_codex_quota,
    };
    use crate::adapters::{QuotaSnapshot, QuotaWindow};
    use serde_json::json;

    #[test]
    fn codex_zero_overhead_quota_precheck_skips_rpc_when_healthy_or_unknown() {
        assert!(
            !should_precheck_codex_quota(None),
            "Unknown cached quota must skip blocking account/rateLimits/read RPC"
        );
        let healthy = QuotaSnapshot {
            ordinary_usage_allowed: Some(true),
            plan_type: Some("pro".into()),
            rate_limit_reached_type: None,
            spend_control_reached: Some(false),
            primary: Some(QuotaWindow::from_used_percent(42, Some(300), None)),
            secondary: Some(QuotaWindow::from_used_percent(65, Some(10080), None)),
        };
        assert!(
            !should_precheck_codex_quota(Some(&healthy)),
            "Healthy cached quota must skip blocking account/rateLimits/read RPC (0ms overhead)"
        );

        let exhausted = QuotaSnapshot {
            ordinary_usage_allowed: Some(false),
            plan_type: Some("pro".into()),
            rate_limit_reached_type: Some("five_hour".into()),
            spend_control_reached: Some(false),
            primary: Some(QuotaWindow::from_used_percent(
                100,
                Some(300),
                Some(1_900_000_000),
            )),
            secondary: None,
        };
        assert!(
            should_precheck_codex_quota(Some(&exhausted)),
            "Exhausted cached quota must re-check account/rateLimits/read to allow reset recovery"
        );

        assert_eq!(
            describe_codex_item_activity(&json!({ "type": "reasoning" }), true).as_deref(),
            Some("Codex reasoning & analyzing workspace...")
        );
        assert!(
            describe_codex_item_activity(
                &json!({ "type": "commandExecution", "command": "rg --files v2/src" }),
                true
            )
            .unwrap()
            .contains("Codex inspecting workspace")
        );
        assert!(describe_codex_item_activity(&json!({ "type": "agentMessage" }), true).is_none());
    }

    #[test]
    fn codex_turns_list_reverses_desc_order_skips_reasoning_and_keeps_cursor() {
        let val = json!({
            "data": [
                {
                    "id": "turn-2",
                    "items": [
                        { "id": "u2", "type": "userMessage", "content": [{ "type": "text", "text": "Câu hỏi 2" }] },
                        { "id": "r2", "type": "reasoning", "summary": ["hidden"] },
                        { "id": "a2", "type": "agentMessage", "text": "Trả lời **2**" }
                    ]
                },
                {
                    "id": "turn-1",
                    "items": [
                        { "id": "u1", "type": "userMessage", "content": [{ "type": "text", "text": "Câu hỏi 1" }] },
                        { "id": "a1", "type": "agentMessage", "text": "Trả lời **1**" }
                    ]
                }
            ],
            "nextCursor": "cursor-older-page"
        });

        let page = parse_codex_turns_list_page(&val, "thr-sol");
        assert!(page.has_more);
        assert_eq!(page.next_cursor.as_deref(), Some("cursor-older-page"));
        assert_eq!(page.messages.len(), 4);
        assert_eq!(page.messages[0].body, "Câu hỏi 1");
        assert_eq!(page.messages[1].body, "Trả lời **1**");
        assert_eq!(page.messages[2].body, "Câu hỏi 2");
        assert_eq!(page.messages[3].body, "Trả lời **2**");
    }
}
