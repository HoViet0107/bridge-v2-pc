//! Cloudflare Quick Tunnel supervisor, `BTUN1` encrypted discovery envelope (`HMAC-SHA256` +
//! SHA-256/HMAC counter stream cipher), and `cloudflared.exe` locator/installer.
//!
//! Zero external crate dependencies (`DEC-144`: pure Rust using existing `sha256_bytes` and `uuid`).

use crate::orchestration::workspace::sha256_bytes;
use serde::{Deserialize, Serialize};
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use uuid::Uuid;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

pub const DISCOVERY_HEARTBEAT_INTERVAL: Duration = Duration::from_secs(4 * 60 * 60);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryRecord {
    pub v: u8,
    pub host: String,
    pub scheme: String,
    pub port: u16,
    pub ts: i64,
    pub boot: String,
}

fn hex_lower(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn hex_decode(s: &str) -> Result<Vec<u8>, String> {
    let trimmed = s.trim();
    if trimmed.len() % 2 != 0 {
        return Err("Hex length must be even".into());
    }
    let bytes = trimmed.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    let nibble = |c: u8| -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            b'A'..=b'F' => Some(c - b'A' + 10),
            _ => None,
        }
    };
    let mut i = 0;
    while i < bytes.len() {
        let hi = nibble(bytes[i]).ok_or_else(|| "Invalid hex character".to_string())?;
        let lo = nibble(bytes[i + 1]).ok_or_else(|| "Invalid hex character".to_string())?;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Ok(out)
}

#[cfg(test)]
pub fn constant_time_eq_bytes(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}

pub fn sha256_raw(data: &[u8]) -> [u8; 32] {
    let hex = sha256_bytes(data);
    let decoded = hex_decode(&hex).unwrap_or_default();
    let mut out = [0u8; 32];
    if decoded.len() == 32 {
        out.copy_from_slice(&decoded);
    }
    out
}

/// RFC 2104 HMAC-SHA256 using pure-Rust `sha256_raw`.
pub fn hmac_sha256_raw(key: &[u8], msg: &[u8]) -> [u8; 32] {
    const BLOCK_SIZE: usize = 64;
    let mut key_block = [0u8; BLOCK_SIZE];
    if key.len() > BLOCK_SIZE {
        let hashed = sha256_raw(key);
        key_block[..32].copy_from_slice(&hashed);
    } else {
        key_block[..key.len()].copy_from_slice(key);
    }

    let mut inner = Vec::with_capacity(BLOCK_SIZE + msg.len());
    for &b in &key_block {
        inner.push(b ^ 0x36);
    }
    inner.extend_from_slice(msg);
    let inner_hash = sha256_raw(&inner);

    let mut outer = [0u8; BLOCK_SIZE + 32];
    for i in 0..BLOCK_SIZE {
        outer[i] = key_block[i] ^ 0x5c;
    }
    outer[BLOCK_SIZE..].copy_from_slice(&inner_hash);
    sha256_raw(&outer)
}

pub fn is_safe_tunnel_hostname(host: &str) -> bool {
    let h = host.trim().to_ascii_lowercase();
    if h.len() < 8 || h.len() > 120 {
        return false;
    }
    if h.contains("..") || h == "api.trycloudflare.com" {
        return false;
    }
    if !h
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'.')
    {
        return false;
    }
    if h.starts_with('.') || h.ends_with('.') || h.starts_with('-') || h.ends_with('-') {
        return false;
    }
    true
}

/// Extracts a valid Quick Tunnel hostname (`<prefix>.trycloudflare.com`, rejecting `api.trycloudflare.com`).
pub fn extract_trycloudflare_host(line: &str) -> Option<String> {
    let mut search = line;
    while let Some(idx) = search.find("https://") {
        let rest = &search[idx + "https://".len()..];
        let host: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-')
            .collect();
        let lower = host.to_ascii_lowercase();
        if let Some(prefix) = lower.strip_suffix(".trycloudflare.com") {
            if prefix.len() >= 4
                && lower != "api.trycloudflare.com"
                && is_safe_tunnel_hostname(&lower)
            {
                return Some(lower);
            }
        }
        let advance = idx + "https://".len();
        if advance >= search.len() {
            break;
        }
        search = &search[advance..];
    }
    None
}

fn keystream_xor(key_bytes: &[u8], nonce_hex: &str, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(data.len());
    let mut offset = 0usize;
    let mut counter: u32 = 0;
    while offset < data.len() {
        let mut msg = Vec::with_capacity(4 + nonce_hex.len() + 1 + 4);
        msg.extend_from_slice(b"enc|");
        msg.extend_from_slice(nonce_hex.as_bytes());
        msg.push(b'|');
        msg.extend_from_slice(&counter.to_be_bytes());
        let block = hmac_sha256_raw(key_bytes, &msg);
        let take = (data.len() - offset).min(32);
        for i in 0..take {
            out.push(data[offset + i] ^ block[i]);
        }
        offset += take;
        counter = counter.wrapping_add(1);
    }
    out
}

/// Encrypts and authenticates a `DiscoveryRecord` into `BTUN1.<nonce_hex>.<ct_hex>.<tag_hex>`.
pub fn encrypt_discovery_record(tunnel_key: &str, rec: &DiscoveryRecord) -> Result<String, String> {
    let key_trimmed = tunnel_key.trim();
    if key_trimmed.len() < 16 {
        return Err("Tunnel key too short".into());
    }
    let key_bytes = key_trimmed.as_bytes();
    let nonce_hex = Uuid::new_v4().simple().to_string().to_ascii_lowercase();
    let plaintext = serde_json::to_vec(rec)
        .map_err(|e| format!("Failed serializing discovery record: {}", e))?;
    let ct = keystream_xor(key_bytes, &nonce_hex, &plaintext);
    let ct_hex = hex_lower(&ct);
    let mac_input = format!("BTUN1.{}.{}", nonce_hex, ct_hex);
    let tag_hex = hex_lower(&hmac_sha256_raw(key_bytes, mac_input.as_bytes()));
    Ok(format!("BTUN1.{}.{}.{}", nonce_hex, ct_hex, tag_hex))
}

/// Verifies `HMAC-SHA256` tag in constant time before decrypting and validating the `DiscoveryRecord`.
#[cfg(test)]
pub fn decrypt_discovery_record(tunnel_key: &str, envelope: &str) -> Result<DiscoveryRecord, String> {
    let key_trimmed = tunnel_key.trim();
    if key_trimmed.len() < 16 {
        return Err("Tunnel key too short".into());
    }
    let parts: Vec<&str> = envelope.trim().split('.').collect();
    if parts.len() != 4 || parts[0] != "BTUN1" {
        return Err("Invalid BTUN1 envelope format".into());
    }
    let nonce_hex = parts[1];
    let ct_hex = parts[2];
    let tag_hex = parts[3];
    if nonce_hex.len() != 32 || !nonce_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid BTUN1 nonce".into());
    }
    if tag_hex.len() != 64 || !tag_hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("Invalid BTUN1 tag length".into());
    }
    let key_bytes = key_trimmed.as_bytes();
    let mac_input = format!("BTUN1.{}.{}", nonce_hex, ct_hex);
    let expected_tag = hex_lower(&hmac_sha256_raw(key_bytes, mac_input.as_bytes()));
    if !constant_time_eq_bytes(
        expected_tag.as_bytes(),
        tag_hex.to_ascii_lowercase().as_bytes(),
    ) {
        return Err("BTUN1 HMAC verification failed".into());
    }
    let ct = hex_decode(ct_hex)?;
    let pt = keystream_xor(key_bytes, nonce_hex, &ct);
    let rec: DiscoveryRecord = serde_json::from_slice(&pt)
        .map_err(|e| format!("Failed parsing decrypted discovery JSON: {}", e))?;
    if !is_safe_tunnel_hostname(&rec.host) {
        return Err(format!("Unsafe tunnel hostname rejected: {}", rec.host));
    }
    Ok(rec)
}

pub const WEB_PASSWORD_PBKDF2_ITERS: u32 = 60_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DerivedWebPasswordKeys {
    pub pc_id: String,
    pub pass_topic: String,
    pub pass_btun_key: String,
    pub pass_auth_proof: String,
    pub pass_proof_sha256: String,
}

/// Normalizes a user-chosen Web login PC ID: lowercased, keeping only `[a-z0-9._-]`, max 32 chars.
pub fn normalize_web_pc_id(raw: &str) -> String {
    raw.trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        .take(32)
        .collect()
}

/// Standard RFC 2898 PBKDF2-HMAC-SHA256 returning a single 32-byte block (`dkLen = 32`).
pub fn pbkdf2_hmac_sha256_32(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    let iters = iterations.max(1);
    let mut salt_block = Vec::with_capacity(salt.len() + 4);
    salt_block.extend_from_slice(salt);
    salt_block.extend_from_slice(&1u32.to_be_bytes());
    let mut u = hmac_sha256_raw(password, &salt_block);
    let mut t = u;
    for _ in 1..iters {
        u = hmac_sha256_raw(password, &u);
        for (ti, ui) in t.iter_mut().zip(u.iter()) {
            *ti ^= *ui;
        }
    }
    t
}

/// Derives domain-separated discovery topic, `BTUN1` envelope key, and login proof from `(pc_id, password)`.
/// Bit-for-bit identical to `web/src/core/btun1.ts:deriveWebPasswordKeys`.
pub fn derive_web_password_keys(
    raw_pc_id: &str,
    password: &str,
) -> Result<DerivedWebPasswordKeys, String> {
    let pc_id = normalize_web_pc_id(raw_pc_id);
    if pc_id.len() < 3 {
        return Err("Mã định danh PC phải có từ 3 đến 32 ký tự (chữ không dấu, số, -, _, .).".into());
    }
    if password.chars().count() < 8 {
        return Err("Mật khẩu cố định phải có ít nhất 8 ký tự.".into());
    }
    let salt = format!("bridge-v2-pass-v1|{}", pc_id);
    let master = pbkdf2_hmac_sha256_32(
        password.as_bytes(),
        salt.as_bytes(),
        WEB_PASSWORD_PBKDF2_ITERS,
    );
    let topic_mac = hex_lower(&hmac_sha256_raw(&master, b"discovery-topic"));
    let btun_mac = hex_lower(&hmac_sha256_raw(&master, b"btun1-envelope-key"));
    let proof_mac = hex_lower(&hmac_sha256_raw(&master, b"pair-login-proof"));
    let pass_proof_sha256 = sha256_bytes(proof_mac.as_bytes());
    Ok(DerivedWebPasswordKeys {
        pc_id,
        pass_topic: format!("bv2p_{}", &topic_mac[..24]),
        pass_btun_key: btun_mac[..48].to_string(),
        pass_auth_proof: proof_mac,
        pass_proof_sha256,
    })
}

pub fn bridge_local_cloudflared_path() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));
    base.join("BridgeV2").join("bin").join("cloudflared.exe")
}

/// Locates an installed `cloudflared` binary across standard Windows locations and `PATH`.
pub fn find_cloudflared_binary() -> Option<PathBuf> {
    if let Ok(custom) = std::env::var("BRIDGE_CLOUDFLARED_BIN") {
        let p = PathBuf::from(custom.trim());
        if p.is_file() {
            return Some(p);
        }
    }
    let local_bridge = bridge_local_cloudflared_path();
    if local_bridge.is_file() {
        return Some(local_bridge);
    }
    if let Some(local_app) = std::env::var_os("LOCALAPPDATA").map(PathBuf::from) {
        let winget_link = local_app
            .join("Microsoft")
            .join("WinGet")
            .join("Links")
            .join("cloudflared.exe");
        if winget_link.is_file() {
            return Some(winget_link);
        }
        let pkg_root = local_app.join("Microsoft").join("WinGet").join("Packages");
        if let Ok(entries) = std::fs::read_dir(pkg_root) {
            for ent in entries.flatten() {
                let name = ent.file_name().to_string_lossy().to_string();
                if name.starts_with("Cloudflare.cloudflared") {
                    let cand = ent.path().join("cloudflared.exe");
                    if cand.is_file() {
                        return Some(cand);
                    }
                    let cand2 = ent.path().join("cloudflared-windows-amd64.exe");
                    if cand2.is_file() {
                        return Some(cand2);
                    }
                }
            }
        }
    }
    for pf_var in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(pf) = std::env::var_os(pf_var).map(PathBuf::from) {
            let cand = pf.join("cloudflared").join("cloudflared.exe");
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    if let Some(paths) = std::env::var_os("PATH") {
        for dir in std::env::split_paths(&paths) {
            let cand = dir.join(if cfg!(windows) {
                "cloudflared.exe"
            } else {
                "cloudflared"
            });
            if cand.is_file() {
                return Some(cand);
            }
        }
    }
    None
}

/// Verifies `cloudflared` exists, or installs it via `winget` with direct GitHub release fallback.
pub fn install_or_verify_cloudflared() -> Result<PathBuf, String> {
    if let Some(bin) = find_cloudflared_binary() {
        return Ok(bin);
    }
    // 1. Try winget silently
    let mut wg = Command::new("winget");
    wg.args([
        "install",
        "--id",
        "Cloudflare.cloudflared",
        "--accept-source-agreements",
        "--accept-package-agreements",
        "--silent",
    ])
    .stdout(Stdio::null())
    .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        wg.creation_flags(CREATE_NO_WINDOW);
    }
    let _ = wg.status();
    if let Some(bin) = find_cloudflared_binary() {
        return Ok(bin);
    }

    // 2. Fallback: download official release directly into %LOCALAPPDATA%\BridgeV2\bin\cloudflared.exe
    let dst = bridge_local_cloudflared_path();
    if let Some(parent) = dst.parent() {
        std::fs::create_dir_all(parent)
            .map_err(|e| format!("Không tạo được thư mục lưu cloudflared: {}", e))?;
    }
    let mut dl = Command::new("curl.exe");
    dl.args([
        "-fsSL",
        "-o",
        &dst.to_string_lossy(),
        "https://github.com/cloudflare/cloudflared/releases/latest/download/cloudflared-windows-amd64.exe",
    ])
    .stdout(Stdio::null())
    .stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        dl.creation_flags(CREATE_NO_WINDOW);
    }
    let out = dl
        .output()
        .map_err(|e| format!("Không chạy được curl.exe tải cloudflared: {}", e))?;
    if out.status.success() && dst.is_file() {
        Ok(dst)
    } else {
        let err = String::from_utf8_lossy(&out.stderr).trim().to_string();
        Err(format!(
            "Không cài đặt được cloudflared tự động: {}",
            if err.is_empty() {
                "Lỗi tải xuống"
            } else {
                &err
            }
        ))
    }
}

pub struct CloudflaredSupervisor {
    pub port: u16,
    stop_flag: Arc<AtomicBool>,
    child_slot: Arc<Mutex<Option<Child>>>,
    worker: Option<JoinHandle<()>>,
}

/// Returns `Some((is_rate_limited, summary))` when a `cloudflared` output line indicates a
/// provisioning or transport failure.
pub fn classify_cloudflared_error_line(line: &str) -> Option<(bool, String)> {
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lower = trimmed.to_ascii_lowercase();
    if lower.contains("thank you for trying cloudflare tunnel")
        || lower.contains("requesting new quick tunnel")
        || lower.contains("your quick tunnel has been created")
    {
        return None;
    }
    let summary: String = trimmed.chars().take(180).collect();
    if lower.contains("status 429")
        || lower.contains("too many requests")
        || lower.contains("rate limit")
        || (lower.contains("quick tunnel") && lower.contains("429"))
    {
        return Some((true, summary));
    }
    if trimmed.contains("ERR")
        || lower.contains("error")
        || lower.contains("failed")
        || lower.contains("unable to")
        || lower.contains("connection refused")
        || lower.contains("context deadline exceeded")
    {
        return Some((false, summary));
    }
    None
}

fn shorten_err_summary(s: &str, max_chars: usize) -> String {
    let count = s.chars().count();
    if count <= max_chars {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max_chars.saturating_sub(1)).collect();
        out.push('…');
        out
    }
}

impl CloudflaredSupervisor {
    #[allow(clippy::too_many_arguments)]
    pub fn start<F, P>(
        port: u16,
        mock_bin_for_test: Option<PathBuf>,
        on_status: F,
        on_heartbeat: P,
    ) -> Self
    where
        F: Fn(&str, Option<String>, Option<String>) + Send + Sync + 'static,
        P: Fn(&str) + Send + Sync + 'static,
    {
        let stop_flag = Arc::new(AtomicBool::new(false));
        let child_slot: Arc<Mutex<Option<Child>>> = Arc::new(Mutex::new(None));

        #[cfg(test)]
        if mock_bin_for_test.is_none() {
            return Self {
                port,
                stop_flag,
                child_slot,
                worker: None,
            };
        }

        let stop_bg = Arc::clone(&stop_flag);
        let child_bg = Arc::clone(&child_slot);
        let worker = std::thread::Builder::new()
            .name("bridge-cloudflared".into())
            .spawn(move || {
                let normal_backoffs = [4u64, 10, 25, 60];
                let rate_limit_cooldowns = [75u64, 135, 210];
                let mut normal_attempt = 0usize;
                let mut rate_limit_attempt = 0usize;
                while !stop_bg.load(Ordering::SeqCst) {
                    let bin_path = match mock_bin_for_test.clone().or_else(find_cloudflared_binary) {
                        Some(p) => p,
                        None => {
                            on_status(
                                "missing",
                                None,
                                Some("Chưa cài cloudflared trên máy tính.".to_string()),
                            );
                            break;
                        }
                    };
                    on_status("starting", None, None);

                    let mut cmd = Command::new(&bin_path);
                    cmd.args([
                        "tunnel",
                        "--no-autoupdate",
                        "--protocol",
                        "http2",
                        "--url",
                        &format!("http://127.0.0.1:{}", port),
                    ])
                    .stdin(Stdio::null())
                    .stdout(Stdio::piped())
                    .stderr(Stdio::piped());
                    #[cfg(windows)]
                    {
                        use std::os::windows::process::CommandExt;
                        cmd.creation_flags(CREATE_NO_WINDOW);
                    }

                    let mut child = match cmd.spawn() {
                        Ok(c) => c,
                        Err(e) => {
                            let wait_secs =
                                normal_backoffs[normal_attempt.min(normal_backoffs.len() - 1)];
                            normal_attempt = normal_attempt.saturating_add(1);
                            on_status(
                                "error",
                                None,
                                Some(format!(
                                    "Không chạy được cloudflared: {} — thử lại sau {}s",
                                    e, wait_secs
                                )),
                            );
                            let wait = Duration::from_secs(wait_secs);
                            let start = Instant::now();
                            while start.elapsed() < wait && !stop_bg.load(Ordering::SeqCst) {
                                std::thread::sleep(Duration::from_millis(200));
                            }
                            continue;
                        }
                    };

                    let (line_tx, line_rx) = mpsc::channel::<String>();
                    if let Some(stdout) = child.stdout.take() {
                        let tx = line_tx.clone();
                        std::thread::spawn(move || {
                            let reader = BufReader::new(stdout);
                            for line in reader.lines().map_while(Result::ok) {
                                if tx.send(line).is_err() {
                                    break;
                                }
                            }
                        });
                    }
                    if let Some(stderr) = child.stderr.take() {
                        let tx = line_tx.clone();
                        std::thread::spawn(move || {
                            let reader = BufReader::new(stderr);
                            for line in reader.lines().map_while(Result::ok) {
                                if tx.send(line).is_err() {
                                    break;
                                }
                            }
                        });
                    }
                    drop(line_tx);

                    *child_bg.lock().unwrap() = Some(child);
                    let mut active_host: Option<String> = None;
                    let mut connected_at: Option<Instant> = None;
                    let mut last_heartbeat = Instant::now();
                    let mut last_err_line = String::new();
                    let mut saw_rate_limit = false;

                    while !stop_bg.load(Ordering::SeqCst) {
                        match line_rx.recv_timeout(Duration::from_millis(500)) {
                            Ok(line) => {
                                if active_host.is_none() {
                                    if let Some(host) = extract_trycloudflare_host(&line) {
                                        active_host = Some(host.clone());
                                        connected_at = Some(Instant::now());
                                        saw_rate_limit = false;
                                        rate_limit_attempt = 0;
                                        last_err_line.clear();
                                        last_heartbeat = Instant::now();
                                        on_status("connected", Some(host.clone()), None);
                                        on_heartbeat(&host);
                                        continue;
                                    }
                                }
                                if let Some((is_429, summary)) = classify_cloudflared_error_line(&line)
                                {
                                    last_err_line = summary;
                                    if is_429 {
                                        saw_rate_limit = true;
                                    }
                                }
                            }
                            Err(mpsc::RecvTimeoutError::Timeout) => {
                                if let Some(ref host) = active_host {
                                    if last_heartbeat.elapsed() >= DISCOVERY_HEARTBEAT_INTERVAL {
                                        last_heartbeat = Instant::now();
                                        on_heartbeat(host);
                                    }
                                }
                                let exited = {
                                    let mut guard = child_bg.lock().unwrap();
                                    match guard.as_mut() {
                                        Some(c) => matches!(c.try_wait(), Ok(Some(_)) | Err(_)),
                                        None => true,
                                    }
                                };
                                if exited {
                                    break;
                                }
                            }
                            Err(mpsc::RecvTimeoutError::Disconnected) => {
                                break;
                            }
                        }
                    }

                    // Ensure child is fully reaped
                    if let Some(mut c) = child_bg.lock().unwrap().take() {
                        let _ = c.kill();
                        let _ = c.wait();
                    }

                    if stop_bg.load(Ordering::SeqCst) {
                        break;
                    }

                    if connected_at.is_some_and(|t| t.elapsed() >= Duration::from_secs(45))
                        && !saw_rate_limit
                    {
                        normal_attempt = 0;
                    }

                    let (status_code, wait_secs) = if saw_rate_limit {
                        let w = rate_limit_cooldowns
                            [rate_limit_attempt.min(rate_limit_cooldowns.len() - 1)];
                        rate_limit_attempt = rate_limit_attempt.saturating_add(1);
                        ("rate_limited", w)
                    } else {
                        let w = normal_backoffs[normal_attempt.min(normal_backoffs.len() - 1)];
                        normal_attempt = normal_attempt.saturating_add(1);
                        ("restarting", w)
                    };

                    let start = Instant::now();
                    let wait = Duration::from_secs(wait_secs);
                    let mut last_reported_rem = u64::MAX;
                    let short_err = shorten_err_summary(&last_err_line, 72);
                    loop {
                        let elapsed = start.elapsed();
                        if elapsed >= wait || stop_bg.load(Ordering::SeqCst) {
                            break;
                        }
                        let rem = wait.saturating_sub(elapsed).as_secs().saturating_add(1).min(wait_secs);
                        if rem != last_reported_rem && (rem == wait_secs || rem % 5 == 0) {
                            last_reported_rem = rem;
                            let err_msg = if status_code == "rate_limited" {
                                format!(
                                    "Cloudflare tạm giới hạn (HTTP 429) — tự thử lại sau {}s",
                                    rem
                                )
                            } else if short_err.is_empty() {
                                format!("Tunnel vừa ngắt — tự kết nối lại sau {}s...", rem)
                            } else {
                                format!("Tunnel ngắt ({}) — thử lại sau {}s", short_err, rem)
                            };
                            on_status(status_code, None, Some(err_msg));
                        }
                        std::thread::sleep(Duration::from_millis(200));
                    }
                }
            })
            .ok();

        Self {
            port,
            stop_flag,
            child_slot,
            worker,
        }
    }

    pub fn stop(&mut self) {
        self.stop_flag.store(true, Ordering::SeqCst);
        if let Ok(mut guard) = self.child_slot.lock() {
            if let Some(mut child) = guard.take() {
                let _ = child.kill();
                let _ = child.wait();
            }
        }
        if let Some(jh) = self.worker.take() {
            let _ = jh.join();
        }
    }
}

impl Drop for CloudflaredSupervisor {
    fn drop(&mut self) {
        self.stop();
    }
}

#[allow(dead_code)]
fn _assert_path_ref(_p: &Path) {}
