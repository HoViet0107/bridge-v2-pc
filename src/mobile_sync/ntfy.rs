//! `< 0.5s` Lock-Screen Push Notification Dispatcher (`ntfy` APNs + `bridgemobile://` Deep Links, `Stage M1 §2.5`).
//!
//! - Uses direct non-blocking `std::net::TcpStream` HTTP/1.1 POST for `http://` endpoints (`< 5ms`, zero subprocess,
//!   ideal for self-hosted Tailscale `ntfy` and deterministic unit tests).
//! - Uses Windows native `curl.exe --data-binary @-` via `stdin` (`CREATE_NO_WINDOW`, `6s` timeout, zero CLI arg leakage,
//!   `~0.15s` delivery via Schannel) with automatic fallback to `powershell.exe` for `https://` endpoints (`https://ntfy.sh`).

use serde::{Deserialize, Serialize};
use std::io::{Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::process::Stdio;
use std::time::Duration;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NtfyActionDto {
    pub action: String,
    pub label: String,
    pub url: String,
    pub clear: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NtfyPushPayload {
    pub topic: String,
    pub title: String,
    pub message: String,
    pub priority: u8,
    pub tags: Vec<String>,
    pub click: String,
    pub actions: Vec<NtfyActionDto>,
}

pub const DEFAULT_WEB_PWA_BASE_URL: &str = "https://hoviet0107.github.io/bridge-v2-mobile/";

pub fn build_ntfy_push_payload(
    topic: &str,
    tone: &str,
    title: &str,
    body: &str,
    target_page: i32,
    target_slot: i32,
    target_task_id: &str,
    target_plan_uid: &str,
    seq_id: u64,
    vi: bool,
) -> NtfyPushPayload {
    build_ntfy_push_payload_with_target(
        topic,
        tone,
        title,
        body,
        target_page,
        target_slot,
        target_task_id,
        target_plan_uid,
        seq_id,
        vi,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn build_ntfy_push_payload_with_target(
    topic: &str,
    tone: &str,
    title: &str,
    body: &str,
    target_page: i32,
    target_slot: i32,
    target_task_id: &str,
    target_plan_uid: &str,
    seq_id: u64,
    vi: bool,
    prefer_web_pwa: bool,
) -> NtfyPushPayload {
    let mut query = format!(
        "?page={}&slot={}&seq={}",
        target_page, target_slot, seq_id
    );
    if !target_task_id.trim().is_empty() {
        query.push_str("&task=");
        query.push_str(target_task_id.trim());
    }
    if !target_plan_uid.trim().is_empty() {
        query.push_str("&plan=");
        query.push_str(target_plan_uid.trim());
    }
    let native_link = format!("bridgemobile://open{}", query);
    let web_link = format!("{}{}", DEFAULT_WEB_PWA_BASE_URL, query);
    let priority = if matches!(tone, "amber" | "red" | "blue") {
        4
    } else {
        3
    };
    let low_title = title.to_lowercase();
    let tag = if tone == "red" || low_title.contains("lỗi dừng") || low_title.contains("failed") {
        "rotating_light"
    } else if low_title.contains("· block") || low_title.contains("bị chặn") {
        "no_entry_sign"
    } else if low_title.contains("duyệt quyền")
        || low_title.contains("duyệt phạm vi")
        || low_title.contains("approval")
        || low_title.contains("scope")
    {
        "lock"
    } else if low_title.contains("chưa kết nối") || low_title.contains("disconnected") {
        "electric_plug"
    } else if low_title.contains("kế hoạch") || low_title.contains("plan") {
        "memo"
    } else if low_title.contains("nghiệm thu") || low_title.contains("accept") {
        "clipboard"
    } else if low_title.contains("đã trả lời")
        || low_title.contains("khảo sát xong")
        || low_title.contains("replied")
    {
        "speech_balloon"
    } else if tone == "amber" {
        "warning"
    } else {
        "white_check_mark"
    };
    let clean_msg = if body.trim().is_empty() {
        if vi {
            "Chạm để mở trong Bridge V2".to_string()
        } else {
            "Tap to open in Bridge V2".to_string()
        }
    } else {
        body.to_string()
    };
    let (click, actions) = if prefer_web_pwa {
        (
            web_link.clone(),
            vec![
                NtfyActionDto {
                    action: "view".to_string(),
                    label: if vi {
                        "Mở Web App".to_string()
                    } else {
                        "Open Web App".to_string()
                    },
                    url: web_link,
                    clear: true,
                },
                NtfyActionDto {
                    action: "view".to_string(),
                    label: if vi {
                        "Mở App iOS".to_string()
                    } else {
                        "Open iOS App".to_string()
                    },
                    url: native_link,
                    clear: true,
                },
            ],
        )
    } else {
        (
            native_link.clone(),
            vec![
                NtfyActionDto {
                    action: "view".to_string(),
                    label: if vi {
                        "Mở trong Bridge V2".to_string()
                    } else {
                        "Open in Bridge V2".to_string()
                    },
                    url: native_link,
                    clear: true,
                },
                NtfyActionDto {
                    action: "view".to_string(),
                    label: if vi {
                        "Mở Web App".to_string()
                    } else {
                        "Open Web App".to_string()
                    },
                    url: web_link,
                    clear: true,
                },
            ],
        )
    };
    NtfyPushPayload {
        topic: topic.trim().to_string(),
        title: title.to_string(),
        message: clean_msg,
        priority,
        tags: vec![tag.to_string()],
        click,
        actions,
    }
}

/// Sends an `http://host[:port][/base]` JSON POST directly via `std::net::TcpStream` (`< 5ms`, zero subprocess).
fn post_ntfy_plain_http(server_url: &str, json_bytes: &[u8]) -> Result<(), String> {
    let rest = server_url
        .strip_prefix("http://")
        .ok_or_else(|| "Not an http:// URL".to_string())?;
    let (host_port, base_path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx..]),
        None => (rest, "/"),
    };
    let addr_str = if host_port.contains(':') {
        host_port.to_string()
    } else {
        format!("{}:80", host_port)
    };
    let sock_addr = addr_str
        .to_socket_addrs()
        .map_err(|e| format!("Failed resolving ntfy host '{}': {}", addr_str, e))?
        .next()
        .ok_or_else(|| format!("No socket address resolved for '{}'", addr_str))?;

    let mut stream = TcpStream::connect_timeout(&sock_addr, Duration::from_secs(4))
        .map_err(|e| format!("Failed connecting to ntfy '{}': {}", addr_str, e))?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(4)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(4)));

    let path = if base_path.is_empty() { "/" } else { base_path };
    let req_head = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        path,
        host_port,
        json_bytes.len()
    );
    stream
        .write_all(req_head.as_bytes())
        .and_then(|_| stream.write_all(json_bytes))
        .and_then(|_| stream.flush())
        .map_err(|e| format!("Failed sending ntfy HTTP request: {}", e))?;

    let mut resp_buf = [0u8; 512];
    let n = stream
        .read(&mut resp_buf)
        .map_err(|e| format!("Failed reading ntfy HTTP response: {}", e))?;
    let head = String::from_utf8_lossy(&resp_buf[..n]);
    let status_line = head.lines().next().unwrap_or("");
    if status_line.contains(" 200")
        || status_line.contains(" 201")
        || status_line.contains(" 202")
        || status_line.contains(" 204")
    {
        Ok(())
    } else {
        Err(format!("ntfy server returned '{}'", status_line.trim()))
    }
}

/// Sends an `ntfy` push notification off-thread within a bounded `8s` timeout.
pub async fn send_ntfy_push(server_url: String, payload: NtfyPushPayload) -> Result<(), String> {
    if payload.topic.trim().is_empty() {
        return Err("Chưa cấu hình Topic ntfy.".to_string());
    }
    let clean_server = server_url.trim().trim_end_matches('/').to_string();
    if clean_server.is_empty() {
        return Err("Chưa cấu hình máy chủ ntfy.".to_string());
    }
    let json_bytes =
        serde_json::to_vec(&payload).map_err(|e| format!("Failed serializing ntfy JSON: {}", e))?;

    if clean_server.starts_with("http://") {
        return tokio::task::spawn_blocking(move || post_ntfy_plain_http(&clean_server, &json_bytes))
            .await
            .map_err(|e| format!("ntfy HTTP worker join error: {}", e))?;
    }

    // Under `#[cfg(test)]`, never reach out to external internet `https://` servers unexpectedly
    #[cfg(test)]
    {
        if clean_server.starts_with("https://") {
            return Err("External https:// ntfy push disabled in offline unit tests (use http://127.0.0.1:<port>).".to_string());
        }
    }

    // Primary `< 0.5s` native Windows 10/11 `curl.exe` Schannel HTTPS POST via stdin (`--data-binary @-`)
    let mut cmd = tokio::process::Command::new("curl.exe");
    cmd.args([
        "--silent",
        "--show-error",
        "--fail",
        "--max-time",
        "6",
        "-X",
        "POST",
        "-H",
        "Content-Type: application/json; charset=utf-8",
        "--data-binary",
        "@-",
        &clean_server,
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);
    #[cfg(windows)]
    {
        #[allow(unused_imports)]
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    if let Ok(mut child) = cmd.spawn() {
        if let Some(mut stdin) = child.stdin.take() {
            use tokio::io::AsyncWriteExt;
            let _ = stdin.write_all(&json_bytes).await;
            let _ = stdin.shutdown().await;
        }
        match tokio::time::timeout(Duration::from_secs(8), child.wait_with_output()).await {
            Ok(Ok(out)) if out.status.success() => return Ok(()),
            Ok(Ok(out)) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(format!(
                    "Không gửi được thông báo ntfy ({}): {}",
                    out.status,
                    if err.is_empty() { "HTTP error" } else { err.as_str() }
                ));
            }
            Ok(Err(e)) => return Err(format!("Lỗi tiến trình curl ntfy: {}", e)),
            Err(_) => return Err("Quá thời gian gửi thông báo đẩy ntfy (8s).".to_string()),
        }
    }

    // Fallback: PowerShell Invoke-RestMethod reading UTF-8 JSON from stdin
    let mut ps = tokio::process::Command::new("powershell.exe");
    ps.args([
        "-NoProfile",
        "-NonInteractive",
        "-Command",
        "$body = [Console]::In.ReadToEnd(); Invoke-RestMethod -Method Post -Uri $env:BRIDGE_NTFY_URL -ContentType 'application/json; charset=utf-8' -Body ([System.Text.Encoding]::UTF8.GetBytes($body)) -TimeoutSec 6 | Out-Null",
    ])
    .env("BRIDGE_NTFY_URL", &clean_server)
    .stdin(Stdio::piped())
    .stdout(Stdio::null())
    .stderr(Stdio::piped())
    .kill_on_drop(true);
    #[cfg(windows)]
    {
        #[allow(unused_imports)]
        use std::os::windows::process::CommandExt;
        ps.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = ps
        .spawn()
        .map_err(|e| format!("Failed spawning ntfy HTTPS sender: {}", e))?;
    if let Some(mut stdin) = child.stdin.take() {
        use tokio::io::AsyncWriteExt;
        let _ = stdin.write_all(&json_bytes).await;
        let _ = stdin.shutdown().await;
    }
    match tokio::time::timeout(Duration::from_secs(8), child.wait_with_output()).await {
        Ok(Ok(out)) if out.status.success() => Ok(()),
        Ok(Ok(out)) => Err(format!(
            "Gửi thông báo ntfy thất bại: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )),
        Ok(Err(e)) => Err(format!("Lỗi gửi ntfy: {}", e)),
        Err(_) => Err("Quá thời gian gửi thông báo đẩy ntfy (8s).".to_string()),
    }
}

/// Publishes a silent, encrypted `BTUN1` tunnel discovery envelope to an isolated `ntfy` topic
/// (`priority: 1`, zero title/tags/actions so the user never sees noisy lock-screen alerts).
pub async fn publish_silent_discovery(
    server_url: String,
    discovery_topic: String,
    encrypted_message: String,
) -> Result<(), String> {
    let clean_topic = discovery_topic.trim();
    if clean_topic.is_empty() {
        return Err("Chưa có kênh Discovery.".to_string());
    }
    let clean_server = server_url.trim().trim_end_matches('/').to_string();
    if clean_server.is_empty() {
        return Err("Chưa cấu hình máy chủ Discovery.".to_string());
    }
    let body = serde_json::json!({
        "topic": clean_topic,
        "message": encrypted_message,
        "priority": 1,
    });
    let json_bytes =
        serde_json::to_vec(&body).map_err(|e| format!("Failed serializing discovery JSON: {}", e))?;

    if clean_server.starts_with("http://") {
        return tokio::task::spawn_blocking(move || post_ntfy_plain_http(&clean_server, &json_bytes))
            .await
            .map_err(|e| format!("discovery HTTP worker join error: {}", e))?;
    }

    #[cfg(test)]
    {
        if clean_server.starts_with("https://") {
            return Err("External https:// discovery disabled in offline unit tests (use http://127.0.0.1:<port>).".to_string());
        }
    }

    let mut cmd = tokio::process::Command::new("curl.exe");
    cmd.args([
        "--silent",
        "--show-error",
        "--fail",
        "--max-time",
        "6",
        "-X",
        "POST",
        "-H",
        "Content-Type: application/json; charset=utf-8",
        "--data-binary",
        "@-",
        &clean_server,
    ])
    .stdin(Stdio::piped())
    .stdout(Stdio::piped())
    .stderr(Stdio::piped())
    .kill_on_drop(true);
    #[cfg(windows)]
    {
        #[allow(unused_imports)]
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    if let Ok(mut child) = cmd.spawn() {
        if let Some(mut stdin) = child.stdin.take() {
            use tokio::io::AsyncWriteExt;
            let _ = stdin.write_all(&json_bytes).await;
            let _ = stdin.shutdown().await;
        }
        match tokio::time::timeout(Duration::from_secs(8), child.wait_with_output()).await {
            Ok(Ok(out)) if out.status.success() => return Ok(()),
            Ok(Ok(out)) => {
                let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
                return Err(format!(
                    "Không gửi được bản tin Discovery ({}): {}",
                    out.status,
                    if err.is_empty() { "HTTP error" } else { err.as_str() }
                ));
            }
            Ok(Err(e)) => return Err(format!("Lỗi tiến trình curl Discovery: {}", e)),
            Err(_) => return Err("Quá thời gian gửi bản tin Discovery (8s).".to_string()),
        }
    }
    Err("Không chạy được curl.exe để gửi bản tin Discovery.".to_string())
}
