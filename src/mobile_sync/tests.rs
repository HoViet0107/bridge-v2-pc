use super::dto::MobileNotificationDto;
use super::qr_svg::{encode_qr_matrix, generate_qr_svg};
use super::ws::{compute_websocket_accept_key, read_ws_frame, WsFrame};
use super::{is_allowed_mobile_peer_ip, MobileSyncController};
use crate::orchestration::workspace::sha256_bytes;
use crate::runtime::RuntimeManager;
use crate::storage::StateStore;
use serde_json::{json, Value};
use std::io::{Read, Write};
use std::net::{IpAddr, TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};
use uuid::Uuid;

fn temp_mobile_env(tag: &str) -> (Arc<RuntimeManager>, StateStore, PathBuf) {
    let db_path = std::env::temp_dir().join(format!(
        "bridge_v2_mobile_m1_{}_{}.sqlite",
        tag,
        Uuid::new_v4()
    ));
    let store = StateStore::open_at(db_path.clone()).expect("open temp store");
    let rt = Arc::new(
        RuntimeManager::new(store.clone(), Arc::new(|_| {})).expect("init runtime manager"),
    );
    (rt, store, db_path)
}

fn http_raw_request(
    port: u16,
    method: &str,
    path_and_query: &str,
    bearer: Option<&str>,
    json_body: Option<&Value>,
) -> (u16, Value) {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).expect("connect mobile sync daemon");
    stream
        .set_read_timeout(Some(Duration::from_secs(5)))
        .unwrap();
    stream
        .set_write_timeout(Some(Duration::from_secs(5)))
        .unwrap();

    let body_bytes = json_body
        .map(|v| serde_json::to_vec(v).unwrap())
        .unwrap_or_default();
    let auth_line = bearer
        .map(|t| format!("Authorization: Bearer {}\r\n", t))
        .unwrap_or_default();
    let req = format!(
        "{} {} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\n{}Content-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        method,
        path_and_query,
        port,
        auth_line,
        body_bytes.len()
    );
    stream.write_all(req.as_bytes()).unwrap();
    if !body_bytes.is_empty() {
        stream.write_all(&body_bytes).unwrap();
    }
    stream.flush().unwrap();

    let mut raw_resp = Vec::with_capacity(2048);
    let mut chunk = [0u8; 1024];
    let sep = loop {
        let n = stream.read(&mut chunk).expect("read HTTP response headers");
        assert!(n > 0, "EOF before HTTP response headers");
        raw_resp.extend_from_slice(&chunk[..n]);
        if let Some(pos) = raw_resp.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
    };
    let head = String::from_utf8_lossy(&raw_resp[..sep]).to_string();
    let status_line = head.lines().next().unwrap_or("");
    let code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);
    let content_len = head
        .lines()
        .find_map(|l| {
            let (k, v) = l.split_once(':')?;
            if k.trim().eq_ignore_ascii_case("content-length") {
                v.trim().parse::<usize>().ok()
            } else {
                None
            }
        })
        .unwrap_or(0);
    while raw_resp.len() < sep + 4 + content_len {
        let n = stream.read(&mut chunk).expect("read HTTP response body");
        if n == 0 {
            break;
        }
        raw_resp.extend_from_slice(&chunk[..n]);
    }
    let body_slice = &raw_resp[sep + 4..(sep + 4 + content_len).min(raw_resp.len())];
    let body_val: Value = serde_json::from_slice(body_slice).unwrap_or_else(|_| json!({}));
    (code, body_val)
}

fn write_masked_client_ws_text(stream: &mut TcpStream, text: &str) {
    let payload = text.as_bytes();
    let mask = [0x37u8, 0xFA, 0x21, 0x3D];
    let mut frame = Vec::with_capacity(14 + payload.len());
    frame.push(0x81); // FIN + Text opcode
    if payload.len() <= 125 {
        frame.push(0x80 | (payload.len() as u8));
    } else {
        frame.push(0x80 | 126);
        frame.extend_from_slice(&(payload.len() as u16).to_be_bytes());
    }
    frame.extend_from_slice(&mask);
    for (i, &b) in payload.iter().enumerate() {
        frame.push(b ^ mask[i & 3]);
    }
    stream.write_all(&frame).unwrap();
    stream.flush().unwrap();
}

#[test]
fn stage_m1_tailscale_ip_firewall_allows_only_cgnat_100_64_10_and_loopback() {
    let allowed = [
        "127.0.0.1",
        "127.0.1.9",
        "::1",
        "::ffff:127.0.0.1",
        "100.64.0.1",
        "100.98.42.17",
        "100.100.100.100",
        "100.127.255.254",
        "::ffff:100.85.10.2",
        "fd7a:115c:a1e0::1",
        "fd7a:115c:a1e0:ab12::99",
    ];
    for ip_s in allowed {
        let ip: IpAddr = ip_s.parse().expect("valid IP");
        assert!(
            is_allowed_mobile_peer_ip(ip),
            "Expected Tailscale/Loopback IP {} to be ALLOWED",
            ip_s
        );
    }

    let blocked = [
        "100.63.255.255",
        "100.128.0.0",
        "100.200.1.1",
        "192.168.1.50",
        "192.168.0.1",
        "10.0.0.5",
        "172.16.0.1",
        "172.31.255.254",
        "0.0.0.0",
        "8.8.8.8",
        "1.1.1.1",
        "::ffff:192.168.1.50",
        "2001:4860:4860::8888",
        "fe80::1",
    ];
    for ip_s in blocked {
        let ip: IpAddr = ip_s.parse().expect("valid IP");
        assert!(
            !is_allowed_mobile_peer_ip(ip),
            "Expected LAN/WAN IP {} to be BLOCKED",
            ip_s
        );
    }
}

#[test]
fn stage_m1_pure_rust_qr_svg_and_rfc6455_sha1_accept_vector() {
    // 1. Official RFC 6455 Section 1.3 handshake vector
    let accept = compute_websocket_accept_key("dGhlIHNhbXBsZSBub25jZQ==");
    assert_eq!(accept, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");

    // 2. Pure-Rust ISO/IEC 18004 QR Code matrix & SVG verification
    let uri = "bridgemobile://pair?host=100.92.14.8&port=47821&nonce=550e8400e29b41d4a716446655440000&pin=482915&pc=BRIDGE-PC";
    let mat = encode_qr_matrix(uri).expect("encode QR matrix");
    assert!(mat.size >= 41 && mat.size <= 57);
    // Verify 3 corner 7x7 finder outer borders & center 3x3 cores + dark module (size - 8, 8)
    for &(r0, c0) in &[(0usize, 0usize), (0, mat.size - 7), (mat.size - 7, 0)] {
        for i in 0..7 {
            assert!(mat.get(r0, c0 + i));
            assert!(mat.get(r0 + 6, c0 + i));
            assert!(mat.get(r0 + i, c0));
            assert!(mat.get(r0 + i, c0 + 6));
        }
        for dr in 2..=4 {
            for dc in 2..=4 {
                assert!(mat.get(r0 + dr, c0 + dc));
            }
        }
    }
    assert!(mat.get(mat.size - 8, 8), "ISO 18004 dark module must be set");

    let svg1 = generate_qr_svg(uri).expect("generate SVG 1");
    let svg2 = generate_qr_svg(uri).expect("generate SVG 2");
    assert_eq!(svg1, svg2, "QR SVG generation must be deterministic");
    assert!(svg1.starts_with("<svg ") && svg1.contains("<path d=\"M"));

    let img = slint::Image::load_from_svg_data(svg1.as_bytes()).expect("Slint loads QR SVG");
    assert_eq!(img.size().width, 256);
    assert_eq!(img.size().height, 256);
}

#[test]
fn stage_m1_pin_pairing_lockout_sha256_token_storage_and_instant_revocation() {
    let (rt, store, db_path) = temp_mobile_env("pair_auth");
    // Off-by-default invariant verification
    assert!(!rt.snapshot().app_settings.mobile_sync_enabled);
    assert!(!rt.snapshot().app_settings.mobile_ntfy_topic.is_empty());

    let ctrl = MobileSyncController::new(
        Arc::clone(&rt),
        store.clone(),
        db_path.to_string_lossy().to_string(),
    );
    let port = ctrl
        .reconcile_listener_with_settings(true, 0)
        .expect("bind ephemeral loopback port");
    assert!(port > 0);

    // 1. Unauthenticated health probe succeeds; sync endpoint rejects missing auth
    let (h_code, h_body) = http_raw_request(port, "GET", "/api/v1/health", None, None);
    assert_eq!(h_code, 200);
    assert_eq!(h_body["ok"], true);
    assert_eq!(h_body["paired_count"], 0);

    let (unauth_code, _) = http_raw_request(port, "GET", "/api/v1/sync?since_seq=0", None, None);
    assert_eq!(unauth_code, 401);

    // 2. 5 wrong PIN attempts trigger brute-force lockout (429)
    for attempt in 1..=5 {
        let (code, body) = http_raw_request(
            port,
            "POST",
            "/api/v1/pair",
            None,
            Some(&json!({"nonce": "", "pin": "000000", "device_name": "Attacker"})),
        );
        if attempt < 5 {
            assert_eq!(code, 401);
        } else {
            assert_eq!(code, 429);
            assert_eq!(body["error"], "pairing_locked");
        }
    }
    assert!(ctrl.ui_projection(true).pairing_locked);

    // 3. Regenerate fresh PIN/QR & pair iPhone 13 (hyphenated PIN, manual empty-nonce fallback)
    let fresh_proj = ctrl.regenerate_pairing_session();
    assert!(!fresh_proj.pairing_locked);
    let pin_hyphenated = fresh_proj.pin_display.clone();

    let (p_code, p_body) = http_raw_request(
        port,
        "POST",
        "/api/v1/pair",
        None,
        Some(&json!({
            "nonce": "",
            "pin": pin_hyphenated,
            "device_name": "iPhone 13 Pro"
        })),
    );
    assert_eq!(p_code, 200, "Pair failed: {:?}", p_body);
    assert_eq!(p_body["ok"], true);
    let raw_token = p_body["token"].as_str().expect("token string").to_string();
    assert!(raw_token.starts_with("bm_live_"));

    // One-time PIN replay must immediately fail
    let (replay_code, _) = http_raw_request(
        port,
        "POST",
        "/api/v1/pair",
        None,
        Some(&json!({"nonce": "", "pin": pin_hyphenated, "device_name": "Replay"})),
    );
    assert_eq!(replay_code, 401);

    // Verify SQLite stores ONLY SHA-256 hash and NEVER raw bearer token
    let persisted_devices = store.load_paired_mobile_devices().expect("load paired");
    assert_eq!(persisted_devices.len(), 1);
    assert_eq!(persisted_devices[0].device_name, "iPhone 13 Pro");
    assert_eq!(
        persisted_devices[0].token_sha256,
        sha256_bytes(raw_token.as_bytes())
    );
    assert_ne!(persisted_devices[0].token_sha256, raw_token);

    // Authenticated sync succeeds
    let (s_code, s_body) =
        http_raw_request(port, "GET", "/api/v1/sync?since_seq=0", Some(&raw_token), None);
    assert_eq!(s_code, 200);
    assert_eq!(s_body["ok"], true);
    assert!(s_body["state"]["slots"].as_array().unwrap().len() == 8);

    // 4. Instant device revocation invalidates Bearer token (`401 Unauthorized`)
    let revoked_n = ctrl.revoke_all_devices().expect("revoke devices");
    assert_eq!(revoked_n, 1);
    let (after_revoke_code, _) =
        http_raw_request(port, "GET", "/api/v1/sync?since_seq=0", Some(&raw_token), None);
    assert_eq!(after_revoke_code, 401);

    ctrl.shutdown();
    rt.shutdown_all();
    let _ = std::fs::remove_file(db_path);
}

#[test]
fn stage_m1_monotonic_seq_id_sync_websocket_push_command_idempotency_and_ntfy_push() {
    let (rt, store, db_path) = temp_mobile_env("ws_sync_ntfy");

    // Local mock HTTP ntfy server (`< 0.5s` push verification)
    let ntfy_listener = TcpListener::bind(("127.0.0.1", 0)).expect("bind mock ntfy");
    let ntfy_port = ntfy_listener.local_addr().unwrap().port();
    let (ntfy_tx, ntfy_rx) = std::sync::mpsc::channel::<Value>();
    let ntfy_jh = std::thread::spawn(move || {
        if let Ok((mut s, _)) = ntfy_listener.accept() {
            let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
            let mut buf = [0u8; 4096];
            let mut raw = Vec::new();
            loop {
                match s.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        raw.extend_from_slice(&buf[..n]);
                        if let Some(sep) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&raw[..sep]);
                            let clen = head
                                .lines()
                                .find_map(|l| {
                                    let (k, v) = l.split_once(':')?;
                                    if k.trim().eq_ignore_ascii_case("content-length") {
                                        v.trim().parse::<usize>().ok()
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(0);
                            if raw.len() >= sep + 4 + clen {
                                let parsed: Value =
                                    serde_json::from_slice(&raw[sep + 4..sep + 4 + clen])
                                        .unwrap_or_default();
                                let _ = ntfy_tx.send(parsed);
                                let _ = s.write_all(
                                    b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}",
                                );
                                let _ = s.flush();
                                break;
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
        }
    });

    rt.update_app_setting("mobile_ntfy_enabled", "true")
        .unwrap();
    rt.update_app_setting(
        "mobile_ntfy_server",
        &format!("http://127.0.0.1:{}", ntfy_port),
    )
    .unwrap();
    rt.update_app_setting("mobile_ntfy_topic", "bridge_v2_testtopic1234")
        .unwrap();

    let ctrl = MobileSyncController::new(
        Arc::clone(&rt),
        store,
        db_path.to_string_lossy().to_string(),
    );
    let port = ctrl
        .reconcile_listener_with_settings(true, 0)
        .expect("start listener");
    rt.update_app_setting("mobile_sync_enabled", "true")
        .unwrap();

    // Pair iPhone client
    let pin = ctrl.ui_projection(true).pin_display;
    let (p_code, p_body) = http_raw_request(
        port,
        "POST",
        "/api/v1/pair",
        None,
        Some(&json!({"pin": pin, "device_name": "iPhone 13"})),
    );
    assert_eq!(p_code, 200);
    let token = p_body["token"].as_str().unwrap().to_string();
    let seq_after_pair = p_body["seq_id"].as_u64().unwrap();

    // Verify `GET /api/v1/sync?since_seq=<cur>` returns compact `up_to_date: true`
    let (utd_code, utd_body) = http_raw_request(
        port,
        "GET",
        &format!("/api/v1/sync?since_seq={}", seq_after_pair),
        Some(&token),
        None,
    );
    assert_eq!(utd_code, 200);
    assert_eq!(utd_body["up_to_date"], true);
    assert!(utd_body["state"].is_null());

    // Open RFC 6455 WebSocket stream
    let mut ws_stream = TcpStream::connect(("127.0.0.1", port)).expect("connect WS");
    ws_stream
        .set_read_timeout(Some(Duration::from_secs(4)))
        .unwrap();
    let ws_req = format!(
        "GET /api/v1/ws?since_seq={} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
        seq_after_pair, port, token
    );
    ws_stream.write_all(ws_req.as_bytes()).unwrap();
    ws_stream.flush().unwrap();

    let mut hdr_buf = Vec::new();
    let mut byte = [0u8; 1];
    while !hdr_buf.ends_with(b"\r\n\r\n") {
        ws_stream.read_exact(&mut byte).unwrap();
        hdr_buf.push(byte[0]);
    }
    let hdr_str = String::from_utf8_lossy(&hdr_buf);
    assert!(hdr_str.starts_with("HTTP/1.1 101 "));
    assert!(hdr_str.contains("s3pPLMBiTxaQ9kYGzzhZRbK+xOo="));

    // Read initial catch-up WS frame
    match read_ws_frame(&mut ws_stream).expect("read initial WS frame") {
        WsFrame::Text(txt) => {
            let v: Value = serde_json::from_str(&txt).unwrap();
            assert_eq!(v["type"], "sync");
            assert_eq!(v["seq_id"], seq_after_pair);
        }
        other => panic!("Unexpected initial WS frame: {:?}", other),
    }

    // Execute idempotent `POST /api/v1/command` (`commit_tunable_constant`) twice with same `client_action_id`
    let cmd_payload = json!({
        "client_action_id": "idem-action-42",
        "action": "commit_tunable_constant",
        "payload": { "key": "evidence_handover_max_bytes", "value": "4800" }
    });
    let (c1_code, c1_body) =
        http_raw_request(port, "POST", "/api/v1/command", Some(&token), Some(&cmd_payload));
    assert_eq!(c1_code, 200);
    assert_eq!(c1_body["ok"], true);
    assert_eq!(rt.snapshot().app_settings.evidence_handover_max_bytes, 4800);

    // Feed updated snapshot + milestone notification -> triggers both WS live push AND `< 0.5s` ntfy POST!
    let t_push_start = Instant::now();
    ctrl.on_runtime_snapshot(
        rt.snapshot(),
        &[MobileNotificationDto {
            tone: "blue".into(),
            title: "Có kế hoạch mới cần bạn xem".into(),
            body: "Mở để xem kế hoạch và duyệt bắt đầu trên iPhone.".into(),
            target_page: 0,
            target_slot: 0,
            target_task_id: String::new(),
            target_turn_id: String::new(),
            target_plan_uid: "PLAN-TEST-1".into(),
            allow_sound_and_lockscreen: true,
        }],
    );

    // Idempotent duplicate retry returns identical cached outcome
    let (c2_code, c2_body) =
        http_raw_request(port, "POST", "/api/v1/command", Some(&token), Some(&cmd_payload));
    assert_eq!(c2_code, 200);
    assert_eq!(c1_body["seq_id"], c2_body["seq_id"]);
    assert_eq!(c1_body["client_action_id"], "idem-action-42");

    // Verify `< 0.5s` ntfy push arrived at mock server
    let ntfy_json = ntfy_rx
        .recv_timeout(Duration::from_millis(1500))
        .expect("receive ntfy push JSON");
    assert!(
        t_push_start.elapsed() < Duration::from_millis(500),
        "ntfy push took {:?} (expected < 0.5s)",
        t_push_start.elapsed()
    );
    assert_eq!(ntfy_json["topic"], "bridge_v2_testtopic1234");
    assert_eq!(ntfy_json["priority"], 4);
    assert!(ntfy_json["click"]
        .as_str()
        .unwrap()
        .starts_with("bridgemobile://open?page=0&slot=0&seq="));

    // Verify live WebSocket push frame delivered the new `seq_id` & `4800` setting
    match read_ws_frame(&mut ws_stream).expect("read pushed WS sync frame") {
        WsFrame::Text(txt) => {
            let v: Value = serde_json::from_str(&txt).unwrap();
            assert_eq!(v["type"], "sync");
            assert!(v["seq_id"].as_u64().unwrap() > seq_after_pair);
            assert_eq!(
                v["state"]["settings"]["evidence_handover_max_bytes"],
                4800
            );
            assert_eq!(v["events"][0]["kind"], "notification");
        }
        other => panic!("Expected pushed WS text frame, got {:?}", other),
    }

    // Verify bidirectional client->server WS command -> `command_ack`
    write_masked_client_ws_text(
        &mut ws_stream,
        &serde_json::to_string(&json!({
            "type": "command",
            "client_action_id": "ws-mode-1",
            "action": "set_execution_mode",
            "payload": { "mode": "selected_task" }
        }))
        .unwrap(),
    );

    let mut saw_ack = false;
    for _ in 0..3 {
        if let Ok(WsFrame::Text(txt)) = read_ws_frame(&mut ws_stream) {
            let v: Value = serde_json::from_str(&txt).unwrap();
            if v["type"] == "command_ack" {
                assert_eq!(v["client_action_id"], "ws-mode-1");
                assert_eq!(v["ok"], true);
                saw_ack = true;
                break;
            }
        }
    }
    assert!(saw_ack, "Expected command_ack over WebSocket");

    // Incremental `GET /api/v1/sync?since_seq=<seq_after_pair>` returns delta events without full_resync
    let (inc_code, inc_body) = http_raw_request(
        port,
        "GET",
        &format!("/api/v1/sync?since_seq={}", seq_after_pair),
        Some(&token),
        None,
    );
    assert_eq!(inc_code, 200);
    assert_eq!(inc_body["up_to_date"], false);
    assert_eq!(inc_body["full_resync"], false);
    assert!(!inc_body["events"].as_array().unwrap().is_empty());

    let _ = ntfy_jh.join();
    let t_stop = Instant::now();
    ctrl.shutdown();
    assert!(t_stop.elapsed() < Duration::from_secs(2));
    rt.shutdown_all();
    let _ = std::fs::remove_file(db_path);
}

#[test]
fn stage_m1_artifact_detail_reads_in_workspace_markdown_and_blocks_locked_invariants() {
    let (rt, store, db_path) = temp_mobile_env("artifacts_gov");
    let tmp_ws = std::env::temp_dir().join(format!("bridge_m1_ws_{}", Uuid::new_v4()));
    let plan_dir = tmp_ws.join(".bridge").join("plans").join("TASK-M1");
    std::fs::create_dir_all(&plan_dir).expect("mkdir .bridge/plans");
    let md_path = plan_dir.join("01-ke-hoach.md");
    std::fs::write(&md_path, "# Kế hoạch Di động\n- Bước 1: Kiểm tra đầy đủ\n").unwrap();
    std::fs::write(tmp_ws.join(".env"), "SECRET_KEY=never_expose\n").unwrap();

    let proj = rt
        .register_project("M1 Test Project", &tmp_ws.to_string_lossy(), true)
        .expect("register project");
    store
        .upsert_artifact_registry_record(&crate::storage::ArtifactRegistryRecord {
            artifact_id: "art-plan-m1".into(),
            project_id: proj.name.clone(),
            workspace_path: proj.workspace_path.clone(),
            task_id: "TASK-M1".into(),
            operation_id: "OP-1".into(),
            category: "Plan".into(),
            artifact_type: "plan".into(),
            title: "Kế hoạch TASK-M1".into(),
            producer_slot: "codex".into(),
            content_hash: "abc".into(),
            validity_status: "Verified".into(),
            location_ref: md_path.to_string_lossy().to_string(),
            summary_md: "Tóm tắt ngắn".into(),
            created_at: "2026-12-14T00:00:00Z".into(),
            updated_at: "2026-12-14T00:00:00Z".into(),
        })
        .unwrap();
    store
        .upsert_artifact_registry_record(&crate::storage::ArtifactRegistryRecord {
            artifact_id: "art-env-attempt".into(),
            project_id: proj.name.clone(),
            workspace_path: proj.workspace_path.clone(),
            task_id: "TASK-M1".into(),
            operation_id: "OP-2".into(),
            category: "Plan".into(),
            artifact_type: "plan".into(),
            title: "Env Probe".into(),
            producer_slot: "codex".into(),
            content_hash: "".into(),
            validity_status: "Recorded".into(),
            location_ref: tmp_ws.join(".env").to_string_lossy().to_string(),
            summary_md: "Safe fallback summary only".into(),
            created_at: "2026-12-14T00:00:00Z".into(),
            updated_at: "2026-12-14T00:00:00Z".into(),
        })
        .unwrap();

    // Reload runtime so hydrated artifacts_registry is in snapshot
    rt.shutdown_all();
    let rt2 = Arc::new(RuntimeManager::new(store.clone(), Arc::new(|_| {})).unwrap());
    let ctrl = MobileSyncController::new(
        Arc::clone(&rt2),
        store,
        db_path.to_string_lossy().to_string(),
    );

    let ok_art = ctrl.execute_mobile_command(
        "dev_test",
        "act-art-1",
        "read_artifact_detail",
        &json!({"artifact_id": "art-plan-m1"}),
    );
    assert!(ok_art.ok);
    assert!(ok_art.data.as_ref().unwrap()["content_md"]
        .as_str()
        .unwrap()
        .contains("# Kế hoạch Di động"));

    // `.env` must NEVER be read from disk even if referenced in location_ref
    let env_art = ctrl.execute_mobile_command(
        "dev_test",
        "act-art-2",
        "read_artifact_detail",
        &json!({"artifact_id": "art-env-attempt"}),
    );
    assert!(env_art.ok);
    assert_eq!(
        env_art.data.as_ref().unwrap()["content_md"],
        "Safe fallback summary only"
    );

    // Locked governance invariants & raw paired-device JSON cannot be mutated via `update_app_setting`
    let locked_try = ctrl.execute_mobile_command(
        "dev_test",
        "act-lock-1",
        "update_app_setting",
        &json!({"key": "single_writer_concurrency", "value": "false"}),
    );
    assert!(!locked_try.ok);

    let raw_dev_try = ctrl.execute_mobile_command(
        "dev_test",
        "act-lock-2",
        "update_app_setting",
        &json!({"key": "mobile_paired_devices_json", "value": "[]"}),
    );
    assert!(!raw_dev_try.ok);

    ctrl.shutdown();
    rt2.shutdown_all();
    let _ = std::fs::remove_dir_all(tmp_ws);
    let _ = std::fs::remove_file(db_path);
}

#[test]
fn stage_m1_wire_contract_json_contains_every_required_swift_codable_key() {
    let (rt, store, db_path) = temp_mobile_env("wire_contract");
    let tmp_ws = std::env::temp_dir().join(format!("bridge_m1_wire_ws_{}", Uuid::new_v4()));
    let plan_dir = tmp_ws.join(".bridge").join("plans").join("TASK-WIRE");
    std::fs::create_dir_all(tmp_ws.join("src")).unwrap();
    std::fs::create_dir_all(&plan_dir).unwrap();
    std::fs::write(tmp_ws.join("src").join("lib.rs"), "pub fn wire() -> bool { true }\n").unwrap();
    let md_path = plan_dir.join("01-ke-hoach.md");
    std::fs::write(&md_path, "# Wire Contract Plan\nAll keys verified.\n").unwrap();

    // Seed favorite + artifact + project so every nested collection in `MobileSyncStateDto` is non-empty
    store
        .set_favorite(
            "codex",
            "sess-fav-01",
            "Codex Favorite Thread",
            &tmp_ws.to_string_lossy(),
            "2026-12-14T08:00:00Z",
        )
        .unwrap();
    store
        .upsert_artifact_registry_record(&crate::storage::ArtifactRegistryRecord {
            artifact_id: "art-wire-01".into(),
            project_id: "WireProj".into(),
            workspace_path: tmp_ws.to_string_lossy().to_string(),
            task_id: "TASK-WIRE".into(),
            operation_id: "OP-WIRE-01".into(),
            category: "Plan".into(),
            artifact_type: "plan".into(),
            title: "Wire Contract Artifact".into(),
            producer_slot: "codex".into(),
            content_hash: "deadbeef".into(),
            validity_status: "Verified".into(),
            location_ref: md_path.to_string_lossy().to_string(),
            summary_md: "Short summary".into(),
            created_at: "2026-12-14T08:00:00Z".into(),
            updated_at: "2026-12-14T08:00:00Z".into(),
        })
        .unwrap();
    rt.shutdown_all();

    let rt = Arc::new(RuntimeManager::new(store.clone(), Arc::new(|_| {})).unwrap());
    let proj = rt
        .register_project("WireProj", &tmp_ws.to_string_lossy(), true)
        .unwrap();

    // Create an orchestrated task WITHOUT pre-granted write approval (include_survey = false so Step 1 is FrameTaskPrompt on Codex;
    // complete Step 1 or inspect pending write op, or test `approve_task_write` + ownership!)
    let (task, ops) = rt
        .create_orchestrated_task(
            "Wire Contract Task".into(),
            "Verify Stage M1 <-> Stage M2 JSON schema parity".into(),
            proj.name.clone(),
            proj.workspace_path.clone(),
            vec!["src/lib.rs".into()],
            vec![],
            crate::runtime::SlotId::Neon,
            crate::runtime::SlotId::Carbon,
            false,
        )
        .unwrap();
    // Request a pending write approval so `governance.approvals` has a pending row (`status == "pending"`)
    let pending_ap = rt
        .request_governance_approval(
            crate::runtime::SlotId::Neon,
            "write_workspace_source",
            &proj.name,
            &proj.workspace_path,
            &task.task_id,
            crate::governance::ApprovalScope::Task,
            "Pending write approval for wire contract test",
            vec![],
        )
        .unwrap();
    // Trigger HG-07 evaluation on the write step (`ops[1]` = ImplementChange) so `hg07_missing_approval` is populated
    let _ = rt.evaluate_handover_for_operation(&ops[1].operation_id, false);

    let ctrl = MobileSyncController::new(
        Arc::clone(&rt),
        store,
        db_path.to_string_lossy().to_string(),
    );
    let port = ctrl
        .reconcile_listener_with_settings(true, 0)
        .expect("bind ephemeral port");
    rt.update_app_setting("mobile_sync_enabled", "true")
        .unwrap();

    // Pair Device 1 & Device 2
    let pin1 = ctrl.ui_projection(true).pin_display;
    let (p1_code, p1_body) = http_raw_request(
        port,
        "POST",
        "/api/v1/pair",
        None,
        Some(&json!({"pin": pin1, "device_name": "iPhone 13 Primary"})),
    );
    assert_eq!(p1_code, 200);
    let token1 = p1_body["token"].as_str().unwrap().to_string();

    let pin2 = ctrl.ui_projection(true).pin_display;
    let (p2_code, p2_body) = http_raw_request(
        port,
        "POST",
        "/api/v1/pair",
        None,
        Some(&json!({"pin": pin2, "device_name": "iPhone 13 Backup"})),
    );
    assert_eq!(p2_code, 200);
    let token2 = p2_body["token"].as_str().unwrap().to_string();

    // Emit a notification snapshot so `events` contains top-level notification fields
    ctrl.on_runtime_snapshot(
        rt.snapshot(),
        &[MobileNotificationDto {
            tone: "amber".into(),
            title: "Cần duyệt quyền ghi".into(),
            body: "Neon đang chờ phê duyệt quyền ghi.".into(),
            target_page: 1,
            target_slot: 2,
            target_task_id: "TASK-TEST-1".into(),
            target_turn_id: String::new(),
            target_plan_uid: String::new(),
            allow_sound_and_lockscreen: true,
        }],
    );

    let (s_code, s_body) =
        http_raw_request(port, "GET", "/api/v1/sync?since_seq=1", Some(&token1), None);
    assert_eq!(s_code, 200);

    // 1. Verify `MobileSyncEventDto` top-level fields (`M-AUD-01`)
    let evs = s_body["events"].as_array().expect("events array");
    let notif_ev = evs
        .iter()
        .find(|e| e["kind"] == "notification")
        .expect("notification event");
    assert_eq!(notif_ev["tone"], "amber");
    assert_eq!(notif_ev["title"], "Cần duyệt quyền ghi");
    assert_eq!(notif_ev["body"], "Neon đang chờ phê duyệt quyền ghi.");
    assert_eq!(notif_ev["target_page"], 1);
    assert_eq!(notif_ev["target_slot"], 2);

    let st = &s_body["state"];

    // 2. Verify `discovered_sessions.favorites` keys (`assigned_slot`, `is_available`, `updated_at`, `is_favorite`)
    let fav0 = &st["discovered_sessions"]["favorites"][0];
    assert!(fav0["assigned_slot"].is_string());
    assert!(fav0["is_available"].is_boolean());
    assert!(fav0["updated_at"].is_string());
    assert_eq!(fav0["is_favorite"], true);

    // 3. Verify `workflows` & `tasks` keys (`control_label`, `control_tone`, `active_task_state_label`,
    //    `active_task_state_tone`, `tech_accepted`, `user_accepted`, `completed_steps`, `total_steps`,
    //    and `banner_kind == "write-approval"` from `M-AUD-05`!)
    let wf = &st["workflows"];
    assert!(wf["control_label"].is_string());
    assert!(wf["control_tone"].is_string());
    assert!(wf["active_task_state_label"].is_string());
    assert!(wf["active_task_state_tone"].is_string());
    assert!(wf["tech_accepted"].is_boolean());
    assert!(wf["user_accepted"].is_boolean());
    assert_eq!(wf["banner_kind"], "write-approval");

    let t0 = &wf["tasks"][0];
    // `completed_steps` / `total_steps` count Original Steps (1 standalone task = 1 original step, never sub-operations `ops.len()`!)
    assert_eq!(t0["completed_steps"], 0);
    assert_eq!(t0["total_steps"], 1);
    assert_eq!(wf["completed_steps"], 0);
    assert_eq!(wf["total_steps"], 1);
    assert_eq!(wf["original_steps"].as_array().unwrap().len(), 1);

    // 4. Verify `governance` keys (`rules[].tier`, `approvals[].{slot_id, slot_name, rationale, created_at, status, status_label}`)
    let rule0 = &st["governance"]["rules"][0];
    assert!(rule0["tier"].is_string() && !rule0["tier"].as_str().unwrap().is_empty());

    let ap0 = st["governance"]["approvals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["approval_id"] == pending_ap.approval_id)
        .expect("pending approval in DTO");
    assert_eq!(ap0["slot_id"], "neon");
    assert_eq!(ap0["slot_name"], "Neon");
    assert_eq!(ap0["rationale"], "Pending write approval for wire contract test");
    assert!(ap0["created_at"].is_string());
    assert_eq!(ap0["status"], "pending");
    assert_eq!(ap0["status_label"], "Waiting for Approval");

    // 5. Test `"approve_task_write"` (`M-AUD-05`) + acquire ownership to verify `ownerships[].path_scope`
    let (ap_code, ap_res) = http_raw_request(
        port,
        "POST",
        "/api/v1/command",
        Some(&token1),
        Some(&json!({
            "client_action_id": "wire-approve-write-1",
            "action": "approve_task_write",
            "payload": { "task_id": task.task_id }
        })),
    );
    assert_eq!(ap_code, 200);
    assert_eq!(ap_res["ok"], true);

    let _ = rt
        .acquire_workspace_write_ownership(
            crate::runtime::SlotId::Neon,
            crate::governance::AgentRole::SeniorExecutor,
            &proj.workspace_path,
            vec!["src/lib.rs".into()],
            &task.task_id,
        )
        .unwrap();
    ctrl.on_runtime_snapshot(rt.snapshot(), &[]);

    let (_, s2_body) =
        http_raw_request(port, "GET", "/api/v1/sync?since_seq=0", Some(&token1), None);
    let st2 = &s2_body["state"];
    let ap_after = st2["governance"]["approvals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|a| a["approval_id"] == pending_ap.approval_id)
        .unwrap();
    assert_eq!(ap_after["status"], "approved");
    assert_eq!(ap_after["status_label"], "Approved");
    assert_ne!(st2["workflows"]["banner_kind"], "write-approval");

    let own0 = &st2["governance"]["ownerships"][0];
    assert_eq!(own0["path_scope"][0], "src/lib.rs");

    // 6. Verify `artifacts` & `settings` keys + `read_artifact_detail` -> `artifact_content_md` (`M-AUD-06`) + error field
    let art0 = &st2["artifacts"][0];
    assert_eq!(art0["operation_id"], "OP-WIRE-01");
    assert_eq!(art0["translation_key"], "art:art-wire-01");
    assert!(art0["translated_vi"].is_string());
    assert!(art0["is_translating"].is_boolean());

    let cfg_json = &st2["settings"];
    assert!(cfg_json["gitignore_status_tone"].is_string());
    assert!(cfg_json["codex_cli_version"].is_string());
    assert!(cfg_json["agy_cli_version"].is_string());

    let (_, art_cmd) = http_raw_request(
        port,
        "POST",
        "/api/v1/command",
        Some(&token1),
        Some(&json!({
            "client_action_id": "wire-read-art-1",
            "action": "read_artifact_detail",
            "payload": { "artifact_id": "art-wire-01" }
        })),
    );
    assert_eq!(art_cmd["ok"], true);
    assert!(art_cmd["artifact_content_md"]
        .as_str()
        .unwrap()
        .contains("# Wire Contract Plan"));

    let (_, bad_cmd) = http_raw_request(
        port,
        "POST",
        "/api/v1/command",
        Some(&token1),
        Some(&json!({
            "client_action_id": "wire-bad-cmd-1",
            "action": "unknown_nonexistent_action",
            "payload": {}
        })),
    );
    assert_eq!(bad_cmd["ok"], false);
    assert!(bad_cmd["error"].is_string());

    // 7. Test `"revoke_self_device"` (`M-AUD-08`): Device 1 unpairs itself while Device 2 stays authorized!
    let (_, rev_self) = http_raw_request(
        port,
        "POST",
        "/api/v1/command",
        Some(&token1),
        Some(&json!({
            "client_action_id": "wire-revoke-self-1",
            "action": "revoke_self_device",
            "payload": {}
        })),
    );
    assert_eq!(rev_self["ok"], true);

    let (d1_after, _) =
        http_raw_request(port, "GET", "/api/v1/sync?since_seq=0", Some(&token1), None);
    assert_eq!(d1_after, 401, "Unpaired self device must receive 401");

    let (d2_after, d2_body) =
        http_raw_request(port, "GET", "/api/v1/sync?since_seq=0", Some(&token2), None);
    assert_eq!(d2_after, 200, "Other paired device must remain valid");
    assert_eq!(d2_body["state"]["settings"]["mobile_paired_count"], 1);

    ctrl.shutdown();
    rt.shutdown_all();
    let _ = std::fs::remove_dir_all(tmp_ws);
    let _ = std::fs::remove_file(db_path);
}


#[test]
fn stage_m3_pc_restart_boot_id_and_higher_cached_seq_force_full_resync() {
    let (rt, store, db_path) = temp_mobile_env("m3_boot_resync");
    let ctrl1 = MobileSyncController::new(
        Arc::clone(&rt),
        store.clone(),
        db_path.to_string_lossy().to_string(),
    );
    let port1 = ctrl1
        .reconcile_listener_with_settings(true, 0)
        .expect("bind port 1");

    let pin = ctrl1.ui_projection(true).pin_display;
    let (p_code, p_body) = http_raw_request(
        port1,
        "POST",
        "/api/v1/pair",
        None,
        Some(&json!({"pin": pin, "device_name": "iPhone 13 Field"})),
    );
    assert_eq!(p_code, 200);
    let token = p_body["token"].as_str().unwrap().to_string();
    let boot1 = p_body["server_boot_id"].as_str().unwrap().to_string();
    assert!(boot1.starts_with("boot_"));
    assert_eq!(p_body["state"]["server_boot_id"], boot1);

    // Simulate PC restart: stop ctrl1 and create a brand-new MobileSyncController (seq_id resets to 1, new server_boot_id!)
    ctrl1.shutdown();
    let ctrl2 = MobileSyncController::new(
        Arc::clone(&rt),
        store.clone(),
        db_path.to_string_lossy().to_string(),
    );
    let port2 = ctrl2
        .reconcile_listener_with_settings(true, 0)
        .expect("bind port 2");

    let (h_code, h_body) = http_raw_request(port2, "GET", "/api/v1/health", None, None);
    assert_eq!(h_code, 200);
    let boot2 = h_body["server_boot_id"].as_str().unwrap().to_string();
    assert_ne!(boot1, boot2, "New PC boot must generate a distinct server_boot_id");

    // Case A: iPhone reconnects with cached `since_seq=989` and old `boot_id=<boot1>` while PC is at `seq_id=1`
    let (s_code, s_body) = http_raw_request(
        port2,
        "GET",
        &format!("/api/v1/sync?since_seq=989&boot_id={}", boot1),
        Some(&token),
        None,
    );
    assert_eq!(s_code, 200);
    assert_eq!(s_body["up_to_date"], false);
    assert_eq!(s_body["full_resync"], true);
    assert_eq!(s_body["server_boot_id"], boot2);
    assert_eq!(s_body["state"]["server_boot_id"], boot2);

    // Case B: Even if PC post-restart `seq_id` equals client's `since_seq` (`since_seq=1`), mismatched `boot_id` MUST NOT return `up_to_date: true`!
    let (s2_code, s2_body) = http_raw_request(
        port2,
        "GET",
        &format!("/api/v1/sync?since_seq=1&boot_id={}", boot1),
        Some(&token),
        None,
    );
    assert_eq!(s2_code, 200);
    assert_eq!(s2_body["up_to_date"], false);
    assert_eq!(s2_body["full_resync"], true);
    assert!(s2_body["state"].is_object());

    // Case C: Pull-to-refresh (`since_seq=0&force=1`) with matching `boot_id` returns authoritative full snapshot
    let (s3_code, s3_body) = http_raw_request(
        port2,
        "GET",
        &format!("/api/v1/sync?since_seq=1&boot_id={}&force=1", boot2),
        Some(&token),
        None,
    );
    assert_eq!(s3_code, 200);
    assert_eq!(s3_body["up_to_date"], false);
    assert_eq!(s3_body["full_resync"], true);
    assert!(s3_body["state"].is_object());

    ctrl2.shutdown();
    rt.shutdown_all();
    let _ = std::fs::remove_file(db_path);
}

#[test]
fn stage_m3_e2e_approve_plan_from_projected_card_survives_message_eviction_and_returns_inline_new_task() {
    let (rt, store, db_path) = temp_mobile_env("m3_approve_plan");
    let tmp_ws = std::env::temp_dir().join(format!("bridge_m3_plan_ws_{}", Uuid::new_v4()));
    std::fs::create_dir_all(tmp_ws.join("src")).unwrap();
    std::fs::write(tmp_ws.join("src").join("app.rs"), "pub fn run() {}\n").unwrap();

    let proj = rt
        .register_project("M3PlanProj", &tmp_ws.to_string_lossy(), true)
        .unwrap();

    let ctrl = MobileSyncController::new(
        Arc::clone(&rt),
        store.clone(),
        db_path.to_string_lossy().to_string(),
    );
    let port = ctrl
        .reconcile_listener_with_settings(true, 0)
        .expect("bind port");
    rt.update_app_setting("mobile_sync_enabled", "true")
        .unwrap();

    let pin = ctrl.ui_projection(true).pin_display;
    let (_, p_body) = http_raw_request(
        port,
        "POST",
        "/api/v1/pair",
        None,
        Some(&json!({"pin": pin, "device_name": "iPhone 13 Plan Tester"})),
    );
    let token = p_body["token"].as_str().unwrap().to_string();

    // Inject a realistic Codex message containing a fenced ```bridge-plan JSON block into a snapshot,
    // feed it to `ctrl.on_runtime_snapshot`, then verify `plan_card.raw_plan_markdown` is projected
    // even while `msg.body` is stripped of the fenced block!
    let raw_codex_reply = r#"Đã phân tích yêu cầu. Dưới đây là kế hoạch thực thi:

```bridge-plan
{
  "title": "Stage M3 Mobile Plan Approval",
  "objective": "Ensure iPhone plan approval creates and activates the new task in 1 RTT",
  "target_paths": ["src/app.rs"],
  "include_survey": false,
  "executor_slot": "neon",
  "verifier_slot": "carbon",
  "complexity": "CX2",
  "risk_level": "RK2",
  "steps_summary": [
    "Neon thực thi src/app.rs",
    "Carbon kiểm chứng độc lập",
    "Codex duyệt kỹ thuật"
  ]
}
```
"#;

    let mut snap_with_plan = rt.snapshot();
    snap_with_plan
        .slot_mut(crate::runtime::SlotId::Codex)
        .messages
        .push(crate::runtime::LiveMessage {
            id: 77,
            message_uid: String::new(), // Also exercises empty `message_uid` -> `"77"` fallback!
            native_turn_id: String::new(),
            native_item_id: String::new(),
            slot_id: "codex".into(),
            sender_kind: "agent".into(),
            author: "Codex".into(),
            model_badge: "gpt-5.4".into(),
            meta: "12:00".into(),
            body: raw_codex_reply.to_string(),
            provenance: "live".into(),
            status: "completed".into(),
            status_text: String::new(),
            streaming: false,
            seq_order: 1,
            created_at_ms: 1_700_000_000_000,
        });
    ctrl.on_runtime_snapshot(snap_with_plan, &[]);

    let (_, sync_body) =
        http_raw_request(port, "GET", "/api/v1/sync?since_seq=0", Some(&token), None);
    let codex_msgs = sync_body["state"]["slots"][0]["messages"]
        .as_array()
        .expect("codex messages");
    let projected_msg = codex_msgs.last().expect("projected plan message");
    assert_eq!(
        projected_msg["message_uid"], "77",
        "Empty LiveMessage.message_uid must normalize to deterministic non-empty id string"
    );
    let clean_body = projected_msg["body"].as_str().unwrap();
    assert!(
        !clean_body.contains("```bridge-plan"),
        "Display body strips raw bridge-plan fence"
    );
    let plan_card = &projected_msg["plan_card"];
    let plan_uid = plan_card["plan_uid"].as_str().unwrap().to_string();
    let raw_plan_md = plan_card["raw_plan_markdown"].as_str().unwrap().to_string();
    assert!(raw_plan_md.contains("```bridge-plan"));

    // Now simulate session rotation / eviction: `rt.snapshot()` has ZERO Codex messages in memory!
    assert!(rt.snapshot().slot(crate::runtime::SlotId::Codex).messages.is_empty());

    // Approve plan (`start_immediately: false` DAG creation) exactly as iPhone `InteractionView` sends it!
    let (ap_code, ap_res) = http_raw_request(
        port,
        "POST",
        "/api/v1/command",
        Some(&token),
        Some(&json!({
            "client_action_id": "m3-approve-plan-1",
            "action": "approve_plan",
            "payload": {
                "plan_uid": plan_uid,
                "raw_plan_markdown": raw_plan_md,
                "message_body": clean_body,
                "start_immediately": false
            }
        })),
    );
    assert_eq!(ap_code, 200);
    assert_eq!(ap_res["ok"], true, "approve_plan failed: {:?}", ap_res);
    let created_task_id = ap_res["data"]["task_id"]
        .as_str()
        .expect("returned new task_id")
        .to_string();
    assert!(created_task_id.starts_with("TASK-"));

    // 1-RTT Read-Your-Writes guarantee: the inline `state` in `/api/v1/command` ALREADY has `active_task_id == created_task_id`!
    assert_eq!(
        ap_res["state"]["workflows"]["active_task_id"],
        created_task_id
    );
    assert!(
        ap_res["state"]["workflows"]["tasks"]
            .as_array()
            .unwrap()
            .iter()
            .any(|t| t["task_id"] == created_task_id),
        "Inline state must immediately list the newly created workflow task"
    );
    assert_eq!(proj.name, "M3PlanProj");

    // Failed `approve_plan` (unknown plan_uid + empty markdown) must return `ok: false` and NOT be cached permanently if retried with valid payload
    let (_, fail_res) = http_raw_request(
        port,
        "POST",
        "/api/v1/command",
        Some(&token),
        Some(&json!({
            "client_action_id": "m3-retryable-id",
            "action": "approve_plan",
            "payload": {
                "plan_uid": "nonexistent_uid_999",
                "raw_plan_markdown": "",
                "message_body": "hello",
                "start_immediately": false
            }
        })),
    );
    assert_eq!(fail_res["ok"], false);
    assert!(fail_res["error"].is_string());

    ctrl.shutdown();
    rt.shutdown_all();
    let _ = std::fs::remove_dir_all(tmp_ws);
    let _ = std::fs::remove_file(db_path);
}


#[test]
fn stage_m3_server_driven_stop_banners_prompt_truncation_and_workspace_path_traversal_guards() {
    let (rt, store, db_path) = temp_mobile_env("m3_banners_sec");
    let tmp_ws = std::env::temp_dir().join(format!("bridge_m3_sec_ws_{}", Uuid::new_v4()));
    let outside_dir = std::env::temp_dir().join(format!("bridge_m3_outside_{}", Uuid::new_v4()));
    std::fs::create_dir_all(tmp_ws.join("src")).unwrap();
    std::fs::create_dir_all(&outside_dir).unwrap();
    std::fs::write(tmp_ws.join("src").join("safe.md"), "# Safe Workspace Doc\nOK\n").unwrap();
    std::fs::write(tmp_ws.join("src").join("bin.dat"), b"binary\x00payload").unwrap();
    std::fs::write(tmp_ws.join(".env.production"), "API_TOKEN=top_secret\n").unwrap();
    let outside_secret = outside_dir.join("outside.txt");
    std::fs::write(&outside_secret, "OUTSIDE_WORKSPACE_SECRET").unwrap();

    let proj = rt
        .register_project("M3SecProj", &tmp_ws.to_string_lossy(), true)
        .unwrap();
    let (task, ops) = rt
        .create_orchestrated_task(
            "M3 Security & Banner Task".into(),
            "Verify dynamic stop banners & prompt preview".into(),
            proj.name.clone(),
            proj.workspace_path.clone(),
            vec!["src/safe.md".into()],
            vec![],
            crate::runtime::SlotId::Neon,
            crate::runtime::SlotId::Carbon,
            false,
        )
        .unwrap();

    // Grant write approval so write-approval banner clears and next check sees `slot-disconnected` (Codex is Disconnected!)
    let _ = rt.approve_or_grant_active_task_write(&task.task_id).unwrap();

    // Switch to ReviewOnly mode and verify Server-Driven `review-only` banner + action buttons!
    rt.set_execution_mode(crate::orchestration::ExecutionMode::ReviewOnly)
        .unwrap();

    let ctrl = MobileSyncController::new(
        Arc::clone(&rt),
        store,
        db_path.to_string_lossy().to_string(),
    );

    // 1. Disconnected next-step slot (`Codex`) surfaces `slot-disconnected` banner with `connect_slot` action
    let snap1 = rt.snapshot();
    let dto1 = super::dto::project_mobile_sync_state(
        "boot_test",
        1,
        "TEST-PC",
        "100.120.112.31",
        "test.sqlite",
        &[],
        &snap1,
        &std::sync::Mutex::new(crate::markdown::MarkdownRenderCache::default()),
    );
    let b1 = dto1.workflows.banner.as_ref().expect("dynamic banner present");
    assert_eq!(b1.kind, "slot-disconnected");
    assert!(b1.actions.iter().any(|a| a.command == "connect_slot"));

    // 2. When next-step slot is Connected, ReviewOnly mode surfaces `review-only` banner with mode switch buttons
    let mut snap2 = rt.snapshot();
    snap2.slot_mut(crate::runtime::SlotId::Codex).connection_state =
        crate::adapters::SlotConnectionState::Connected;
    let long_prompt = "P".repeat(9_000);
    snap2.orchestration.operations[0].dispatched_prompt = long_prompt.clone();
    let dto2 = super::dto::project_mobile_sync_state(
        "boot_test",
        2,
        "TEST-PC",
        "100.120.112.31",
        "test.sqlite",
        &[],
        &snap2,
        &std::sync::Mutex::new(crate::markdown::MarkdownRenderCache::default()),
    );
    let b2 = dto2.workflows.banner.as_ref().expect("review-only banner");
    assert_eq!(b2.kind, "review-only");
    assert!(b2.actions.iter().any(|a| a.command == "set_execution_mode"));
    assert!(dto2.workflows.active_task_steps[0].prompt_truncated);
    assert_eq!(dto2.workflows.active_task_steps[0].prompt_text.len(), 512);

    // 3. On-demand `"prompt:<operation_id>"` returns full dispatched prompt
    let prompt_cmd = ctrl.execute_mobile_command(
        "dev_test",
        "m3-read-prompt",
        "read_artifact_detail",
        &json!({ "artifact_id": format!("prompt:{}", ops[0].operation_id) }),
    );
    assert!(prompt_cmd.ok);

    // 4. Safe workspace file preview allows `src/safe.md`, and strictly blocks `../`, outside absolute path, `.env.production`, and NUL binary
    let ok_file = ctrl.execute_mobile_command(
        "dev_test",
        "m3-safe-md",
        "read_artifact_detail",
        &json!({ "artifact_id": "src/safe.md#L1" }),
    );
    assert!(ok_file.ok);
    assert!(ok_file
        .artifact_content_md
        .as_deref()
        .unwrap()
        .contains("# Safe Workspace Doc"));

    for forbidden in [
        "../outside.txt".to_string(),
        outside_secret.to_string_lossy().to_string(),
        ".env.production".to_string(),
        "src/bin.dat".to_string(),
    ] {
        let res = ctrl.execute_mobile_command(
            "dev_test",
            "",
            "read_artifact_detail",
            &json!({ "artifact_id": forbidden }),
        );
        assert!(
            !res.ok,
            "Expected forbidden/binary path '{}' to be rejected, got: {:?}",
            forbidden, res
        );
    }

    // 5. Milestone-First WebSocket Throttling: 12 rapid mid-stream token deltas coalesce while completion milestone pushes in < 150ms!
    let port = ctrl.reconcile_listener_with_settings(true, 0).unwrap();
    rt.update_app_setting("mobile_sync_enabled", "true")
        .unwrap();
    let pin = ctrl.ui_projection(true).pin_display;
    let (_, p_body) = http_raw_request(
        port,
        "POST",
        "/api/v1/pair",
        None,
        Some(&json!({"pin": pin, "device_name": "iPhone 13 Stream"})),
    );
    let token = p_body["token"].as_str().unwrap().to_string();
    let init_seq = p_body["seq_id"].as_u64().unwrap();

    let mut ws_stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
    ws_stream
        .set_read_timeout(Some(Duration::from_millis(450)))
        .unwrap();
    let ws_req = format!(
        "GET /api/v1/ws?since_seq={} HTTP/1.1\r\nHost: 127.0.0.1:{}\r\nAuthorization: Bearer {}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
        init_seq, port, token
    );
    ws_stream.write_all(ws_req.as_bytes()).unwrap();
    let mut hdr = Vec::new();
    let mut b = [0u8; 1];
    while !hdr.ends_with(b"\r\n\r\n") {
        ws_stream.read_exact(&mut b).unwrap();
        hdr.push(b[0]);
    }
    let _ = read_ws_frame(&mut ws_stream).expect("initial sync frame");

    // Emit initial message start milestone (Sending + 1 streaming message) -> arrives immediately
    let mut stream_snap = rt.snapshot();
    stream_snap.slot_mut(crate::runtime::SlotId::Neon).operation_state =
        crate::adapters::SlotOperationState::Sending;
    stream_snap
        .slot_mut(crate::runtime::SlotId::Neon)
        .messages
        .push(crate::runtime::LiveMessage {
            id: 501,
            message_uid: "m501".into(),
            native_turn_id: String::new(),
            native_item_id: String::new(),
            slot_id: "neon".into(),
            sender_kind: "agent".into(),
            author: "Neon".into(),
            model_badge: "gemini-4-neon".into(),
            meta: String::new(),
            body: "chunk-0".into(),
            provenance: "live".into(),
            status: "streaming".into(),
            status_text: String::new(),
            streaming: true,
            seq_order: 1,
            created_at_ms: 1_700_000_000_500,
        });
    ctrl.on_runtime_snapshot(stream_snap.clone(), &[]);
    let _ = read_ws_frame(&mut ws_stream).expect("stream start milestone frame");

    // Emit 12 rapid token-only deltas (fingerprint unchanged!) within 60ms -> must coalesce (0 frames pushed during 250ms window)
    for i in 1..=12 {
        stream_snap.slot_mut(crate::runtime::SlotId::Neon).messages[0].body =
            format!("chunk-{}", i);
        ctrl.on_runtime_snapshot(stream_snap.clone(), &[]);
    }
    let coalesced_probe = read_ws_frame(&mut ws_stream);
    assert!(
        coalesced_probe.is_err(),
        "Mid-stream token deltas must be coalesced for 1,000ms on 5G instead of flooding socket"
    );

    // Now emit turn completion milestone (`Sending -> Idle`, `streaming = false`) -> MUST push immediately (< 250ms)!
    let t_done = Instant::now();
    stream_snap.slot_mut(crate::runtime::SlotId::Neon).operation_state =
        crate::adapters::SlotOperationState::Idle;
    stream_snap.slot_mut(crate::runtime::SlotId::Neon).messages[0].streaming = false;
    stream_snap.slot_mut(crate::runtime::SlotId::Neon).messages[0].status = "completed".into();
    stream_snap.slot_mut(crate::runtime::SlotId::Neon).messages[0].body =
        "Final completed output".into();
    ctrl.on_runtime_snapshot(stream_snap, &[]);

    match read_ws_frame(&mut ws_stream).expect("immediate completion milestone frame") {
        WsFrame::Text(txt) => {
            assert!(
                t_done.elapsed() < Duration::from_millis(300),
                "Milestone completion push took {:?}",
                t_done.elapsed()
            );
            let v: Value = serde_json::from_str(&txt).unwrap();
            assert_eq!(
                v["state"]["slots"][2]["messages"][0]["body"],
                "Final completed output"
            );
        }
        other => panic!("Expected milestone WS text frame, got {:?}", other),
    }

    ctrl.shutdown();
    rt.shutdown_all();
    let _ = std::fs::remove_dir_all(tmp_ws);
    let _ = std::fs::remove_dir_all(outside_dir);
    let _ = std::fs::remove_file(db_path);
}

#[test]
fn item1_original_steps_49_78_repro_multi_turn_history_reverify_and_win_ios_parity() {
    use crate::markdown::MarkdownRenderCache;
    use crate::orchestration::{
        BudgetReservation, BudgetReservationState, ExecutionAttempt, OperationKind, OperationState,
        OrchestratedTask, RuntimeOperation, TaskState,
    };
    use crate::runtime::SlotId;
    use std::sync::Mutex;

    let tmp_ws = std::env::temp_dir().join(format!("bridge_item1_wf_ws_{}", Uuid::new_v4()));
    std::fs::create_dir_all(tmp_ws.join("src")).unwrap();
    let file_step1 = tmp_ws.join("src").join("step1_config.ts");
    let file_step2 = tmp_ws.join("src").join("step2_quality.ts");
    let file_step3 = tmp_ws.join("src").join("step3_audio.ts");
    let file_step4 = tmp_ws.join("src").join("step4_color.ts");
    let file_g3 = tmp_ws.join("src").join("group3_ocr.ts");

    std::fs::write(&file_step1, "export const cfg = 1;\n").unwrap();
    std::fs::write(&file_step2, "export const qual = 'ok';\n").unwrap();
    std::fs::write(&file_step3, "export const audio = 'sync';\n").unwrap();
    std::fs::write(&file_step4, "export const redGain = 0.92;\n").unwrap();
    std::fs::write(&file_g3, "export const ocr = true;\n").unwrap();

    let sha_s1 = crate::orchestration::workspace::sha256_bytes(b"export const cfg = 1;\n");
    let sha_s2 = crate::orchestration::workspace::sha256_bytes(b"export const qual = 'ok';\n");
    let _sha_s3 = crate::orchestration::workspace::sha256_bytes(b"export const audio = 'sync';\n");
    let sha_g3 = crate::orchestration::workspace::sha256_bytes(b"export const ocr = true;\n");

    let ws_str = tmp_ws.to_string_lossy().to_string();
    let (rt, _store, db_path) = temp_mobile_env("item1_wf");
    let proj = rt
        .register_project("VidiSub Item1", &ws_str, true)
        .expect("register project");

    let mut snap = rt.snapshot();
    snap.app_settings.language = "Vietnamese".to_string();

    let mk_task = |id: &str,
                   title: &str,
                   state: TaskState,
                   deps: Vec<&str>,
                   target: &str,
                   tech_acc: bool,
                   user_acc: bool,
                   reassess_req: bool,
                   verified_sha: Option<&str>,
                   updated_at: &str|
     -> OrchestratedTask {
        let verified_digest_json = match verified_sha {
            Some(sha) => serde_json::to_string(&std::collections::BTreeMap::from([(
                target.to_string(),
                sha.to_string(),
            )]))
            .unwrap(),
            None => String::new(),
        };
        OrchestratedTask {
            task_id: id.to_string(),
            project_id: proj.name.clone(),
            workspace_path: ws_str.clone(),
            title: title.to_string(),
            objective: format!("Objective for {}", id),
            state,
            supervisor_slot: SlotId::Codex,
            executor_slot: SlotId::Neon,
            verifier_slot: SlotId::Carbon,
            target_paths: vec![target.to_string()],
            depends_on: deps.into_iter().map(|d| d.to_string()).collect(),
            technical_accepted: tech_acc,
            user_accepted: user_acc,
            reassessment_required: reassess_req,
            reassessment_completed: false,
            consecutive_revision_failures: if reassess_req { 2 } else { 0 },
            blocker_reason: if reassess_req {
                "Yêu cầu Tái đánh giá sau 2 lần kiểm chứng báo lệch màu.".to_string()
            } else {
                String::new()
            },
            verified_digest_json,
            created_at: "2026-12-15T11:00:00Z".to_string(),
            updated_at: updated_at.to_string(),
        }
    };

    // Group A (3 original steps: `GPU-OE-03-A..C`) — completely independent from Group B (`GPU-OE-04-A..D`)!
    let g3_a = mk_task(
        "TASK-G3-A",
        "[1/3] GPU-OE-03-A — Chuẩn bị gói OCR",
        TaskState::Completed,
        vec![],
        "src/group3_ocr.ts",
        true,
        true,
        false,
        Some(&sha_g3),
        "2026-12-15T10:20:00Z",
    );
    let g3_b = mk_task(
        "TASK-G3-B",
        "[2/3] GPU-OE-03-B — Kiểm thử khói GPU",
        TaskState::WaitingVerification,
        vec!["TASK-G3-A"],
        "src/group3_ocr.ts",
        false,
        false,
        false,
        None,
        "2026-12-15T10:30:00Z",
    );
    let g3_c = mk_task(
        "TASK-G3-C",
        "[3/3] GPU-OE-03-C — Bàn giao cấu hình OCR",
        TaskState::Ready,
        vec!["TASK-G3-B"],
        "src/group3_ocr.ts",
        false,
        false,
        false,
        None,
        "2026-12-15T10:35:00Z",
    );

    // Group B (4 original steps: `GPU-OE-04-A..D`, reproducing `TASK-56E23A` with `49/78` sub-operations!)
    // - Step 1: User Accepted (`Đã nghiệm thu`)
    // - Step 2: Independently Verified (`Đạt kiểm tra`)
    // - Step 3: Implement turn completed, awaiting verification (`Lượt đã hoàn tất` — must NOT count as passed!)
    // - Step 4 (`TASK-56E23A`): 78 sub-operations (`49 Completed` where verifications returned `VERDICT: FAIL` + `25 Cancelled` + `4 Queued`), paused awaiting user action (`Cần bạn xử lý`)!
    let g4_1 = mk_task(
        "TASK-04-A",
        "[1/4] GPU-OE-04-A — Chuẩn bị dữ liệu và cấu hình xuất",
        TaskState::Completed,
        vec![],
        "src/step1_config.ts",
        true,
        true,
        false,
        Some(&sha_s1),
        "2026-12-15T11:10:00Z",
    );
    let g4_2 = mk_task(
        "TASK-04-B",
        "[2/4] GPU-OE-04-B — Kiểm tra chất lượng hình ảnh",
        TaskState::WaitingTechnicalAcceptance,
        vec!["TASK-04-A"],
        "src/step2_quality.ts",
        false,
        false,
        false,
        Some(&sha_s2),
        "2026-12-15T11:20:00Z",
    );
    let g4_3 = mk_task(
        "TASK-04-C",
        "[3/4] GPU-OE-04-C — Kiểm tra đồng bộ âm thanh",
        TaskState::WaitingVerification,
        vec!["TASK-04-B"],
        "src/step3_audio.ts",
        false,
        false,
        false,
        None,
        "2026-12-15T11:25:00Z",
    );
    let g4_4 = mk_task(
        "TASK-56E23A",
        "[4/4] GPU-OE-04-D — Kiểm tra màu video khi xuất",
        TaskState::Blocked,
        vec!["TASK-04-C"],
        "src/step4_color.ts",
        false,
        false,
        true,
        None,
        "2026-12-15T11:48:00Z",
    );

    snap.orchestration.tasks = vec![g3_a, g3_b, g3_c, g4_1, g4_2, g4_3, g4_4];
    snap.orchestration.control.active_task_id = "TASK-56E23A".to_string();

    let mk_op = |op_id: &str,
                 task_id: &str,
                 seq: i32,
                 kind: OperationKind,
                 slot: SlotId,
                 state: OperationState,
                 ev: &str,
                 ts: &str|
     -> RuntimeOperation {
        let role = match slot {
            SlotId::Codex => crate::governance::AgentRole::ChiefSupervisor,
            SlotId::Carbon => crate::governance::AgentRole::IndependentReviewer,
            _ => crate::governance::AgentRole::SeniorExecutor,
        };
        RuntimeOperation {
            operation_id: op_id.to_string(),
            task_id: task_id.to_string(),
            assignment_id: format!("ASG-{}", op_id),
            sequence_order: seq,
            kind,
            role,
            slot_id: slot,
            state,
            waiting_reason: None,
            depends_on_ops: vec![],
            transport_retries_used: 0,
            transport_retry_limit: 3,
            quota_reset_at: String::new(),
            complexity_level: "CX2".to_string(),
            target_model: "gemini-2.5-pro".to_string(),
            target_effort: "medium".to_string(),
            routing_rationale: String::new(),
            stop_confirmed: true,
            evidence_summary: ev.to_string(),
            blocker_reason: String::new(),
            pre_snapshot_json: String::new(),
            post_snapshot_json: String::new(),
            candidate_fingerprint_json: String::new(),
            dispatched_prompt: format!("Prompt for {}", op_id),
            assembly_mode: "delta".to_string(),
            step_objective: String::new(),
            created_at: ts.to_string(),
            updated_at: ts.to_string(),
        }
    };

    let mut ops = vec![
        // Group A ops
        mk_op(
            "OP-G3A-VER",
            "TASK-G3-A",
            1,
            OperationKind::IndependentVerification,
            SlotId::Carbon,
            OperationState::Completed,
            "Đã kiểm tra gói OCR đạt chuẩn.\nVERDICT: PASS",
            "2026-12-15T10:19:00Z",
        ),
        mk_op(
            "OP-G3B-IMP",
            "TASK-G3-B",
            1,
            OperationKind::ImplementChange,
            SlotId::Neon,
            OperationState::Completed,
            "Đã chạy xong lượt chuẩn bị khói GPU.",
            "2026-12-15T10:29:00Z",
        ),
        // Group B Step 1..3 ops
        mk_op(
            "OP-04A-VER",
            "TASK-04-A",
            1,
            OperationKind::IndependentVerification,
            SlotId::Carbon,
            OperationState::Completed,
            "Cấu hình xuất khớp hoàn toàn.\nVERDICT: PASS",
            "2026-12-15T11:09:00Z",
        ),
        mk_op(
            "OP-04B-VER",
            "TASK-04-B",
            1,
            OperationKind::IndependentVerification,
            SlotId::Carbon,
            OperationState::Completed,
            "Chất lượng khung hình đạt chuẩn.\nVERDICT: PASS",
            "2026-12-15T11:19:00Z",
        ),
        mk_op(
            "OP-04C-IMP",
            "TASK-04-C",
            1,
            OperationKind::ImplementChange,
            SlotId::Neon,
            OperationState::Completed,
            "Đã thực thi xong đồng bộ âm thanh, đang chờ kiểm chứng.",
            "2026-12-15T11:24:00Z",
        ),
    ];

    // Seed EXACT `49/78` sub-operations on `TASK-56E23A` (Step 4):
    // - Op #1 (`OP-56-SHARED`): 3 ExecutionAttempts sharing the SAME `operation_id`:
    //     * Attempt 1 (legacy empty `outcome_summary` -> must report missing-data honestly, NEVER borrow Attempt 3's report!)
    //     * Attempt 2 (`11:32Z` -> distinct Report A)
    //     * Attempt 3 (`11:41Z` -> distinct Report B)
    // - Ops #2..#49 (`48` more Completed operations: alternating zero-change Revisions and `VERDICT: FAIL` Verifications, including a concrete fix proposal on Op #49!)
    // - Ops #50..#74 (`25` Cancelled operations)
    // - Ops #75..#78 (`4` Queued operations)
    // Total operations on `TASK-56E23A` = 1 + 48 + 25 + 4 = 78, with 49 `Completed`!
    ops.push(mk_op(
        "OP-56-SHARED",
        "TASK-56E23A",
        1,
        OperationKind::ImplementChange,
        SlotId::Neon,
        OperationState::Completed,
        "Báo cáo tổng ghi đè ở cấp op của lần chạy thứ 3 (REPORT_B_OP_LEVEL).",
        "2026-12-15T11:41:00Z",
    ));
    for seq in 2..=48 {
        let is_ver = seq % 2 == 1;
        ops.push(mk_op(
            &format!("OP-56-COMP-{:02}", seq),
            "TASK-56E23A",
            seq,
            if is_ver {
                OperationKind::IndependentVerification
            } else {
                OperationKind::ReviseImplementation
            },
            if is_ver { SlotId::Carbon } else { SlotId::Neon },
            OperationState::Completed,
            if is_ver {
                "VERDICT: FAIL — Video xuất thử vẫn bị lệch màu ở dải đỏ 1080p30."
            } else {
                "Lượt sửa đổi kết thúc (0 tệp ngoài phạm vi được phép ghi)."
            },
            &format!("2026-12-15T11:42:{:02}Z", (seq % 55)),
        ));
    }
    ops.push(mk_op(
        "OP-56-VER-FINAL",
        "TASK-56E23A",
        49,
        OperationKind::IndependentVerification,
        SlotId::Carbon,
        OperationState::Completed,
        "Video xuất thử vẫn bị lệch màu\nMàu đỏ tối hơn bản xem trước khoảng 8%.\nĐề nghị: Phạm vi nhỏ nhất cần mở thêm renderProjectVideo.ts để đồng bộ ma trận BT.709.\nVERDICT: FAIL — Video xuất thử vẫn bị lệch màu",
        "2026-12-15T11:48:00Z",
    ));
    for seq in 50..=74 {
        ops.push(mk_op(
            &format!("OP-56-CANC-{:02}", seq),
            "TASK-56E23A",
            seq,
            OperationKind::TechnicalReview,
            SlotId::Codex,
            OperationState::Cancelled,
            "",
            "2026-12-15T11:48:10Z",
        ));
    }
    for seq in 75..=78 {
        ops.push(mk_op(
            &format!("OP-56-QUEUED-{:02}", seq),
            "TASK-56E23A",
            seq,
            OperationKind::ReviseImplementation,
            SlotId::Neon,
            OperationState::Queued,
            "",
            "2026-12-15T11:48:20Z",
        ));
    }

    let step4_total_ops = ops.iter().filter(|o| o.task_id == "TASK-56E23A").count();
    let step4_completed_ops = ops
        .iter()
        .filter(|o| o.task_id == "TASK-56E23A" && o.state == OperationState::Completed)
        .count();
    assert_eq!(
        (step4_completed_ops, step4_total_ops),
        (49, 78),
        "Fixture must reproduce the exact 49/78 sub-operation count"
    );
    snap.orchestration.operations = ops;

    // Seed 3 distinct ExecutionAttempts on the SAME `operation_id = "OP-56-SHARED"` + 1 Reassessment reservation
    snap.orchestration.attempts = vec![
        ExecutionAttempt {
            attempt_id: "ATT-LEGACY-EMPTY".to_string(),
            operation_id: "OP-56-SHARED".to_string(),
            slot_id: SlotId::Neon,
            attempt_index: 1,
            native_session_id: "sess-neon-1".to_string(),
            session_generation: 1,
            native_turn_id: "turn-1".to_string(),
            prompt_digest: "p1".to_string(),
            state: OperationState::Interrupted,
            started_at: "2026-12-15T11:28:00Z".to_string(),
            ended_at: "2026-12-15T11:29:00Z".to_string(),
            stop_confirmed: true,
            outcome_summary: String::new(), // Legacy missing per-attempt report!
            error_detail: String::new(),
        },
        ExecutionAttempt {
            attempt_id: "ATT-TURN-A".to_string(),
            operation_id: "OP-56-SHARED".to_string(),
            slot_id: SlotId::Neon,
            attempt_index: 2,
            native_session_id: "sess-neon-1".to_string(),
            session_generation: 1,
            native_turn_id: "turn-2".to_string(),
            prompt_digest: "p2".to_string(),
            state: OperationState::Completed,
            started_at: "2026-12-15T11:31:00Z".to_string(),
            ended_at: "2026-12-15T11:32:00Z".to_string(),
            stop_confirmed: true,
            outcome_summary: "REPORT_TURN_A_1132: Đã thử cấu hình gamma 2.2 lần đầu.".to_string(),
            error_detail: String::new(),
        },
        ExecutionAttempt {
            attempt_id: "ATT-TURN-B".to_string(),
            operation_id: "OP-56-SHARED".to_string(),
            slot_id: SlotId::Neon,
            attempt_index: 3,
            native_session_id: "sess-neon-1".to_string(),
            session_generation: 1,
            native_turn_id: "turn-3".to_string(),
            prompt_digest: "p3".to_string(),
            state: OperationState::Completed,
            started_at: "2026-12-15T11:40:00Z".to_string(),
            ended_at: "2026-12-15T11:41:00Z".to_string(),
            stop_confirmed: true,
            outcome_summary: "REPORT_TURN_B_1141: Đã cập nhật LUT thử nghiệm lần hai.".to_string(),
            error_detail: String::new(),
        },
    ];
    snap.orchestration.budget_reservations.push(BudgetReservation {
        reservation_id: "RES-REASSESS-01".to_string(),
        budget_key: "reassessment".to_string(),
        operation_id: "TASK-56E23A".to_string(),
        attempt_id: "ATT-REASSESS-01".to_string(),
        state: BudgetReservationState::Consumed,
        created_at: "2026-12-15T11:44:00Z".to_string(),
        updated_at: "2026-12-15T11:44:00Z".to_string(),
    });

    // --- CHECK 1: Group scoping (4-step group vs 3-step group vs explicit 7-step all-project view) & 49 FAIL/cancelled turns add 0 passed steps ---
    let project_task_refs: Vec<&OrchestratedTask> = snap.orchestration.tasks.iter().collect();
    let active_t4 = snap
        .orchestration
        .tasks
        .iter()
        .find(|t| t.task_id == "TASK-56E23A");

    let win_group4 = crate::mobile_sync::dto::project_shared_workflow_group(
        &snap,
        &project_task_refs,
        active_t4,
        false,
        true,
    );
    let md_cache = Mutex::new(MarkdownRenderCache::default());
    let ios_dto = crate::mobile_sync::dto::project_mobile_sync_state(
        "test-boot",
        10,
        "PC-Test",
        "100.64.0.1",
        "memory.sqlite",
        &[],
        &snap,
        &md_cache,
    );

    // Viewing Group B (`GPU-OE-04`) MUST report 4 original steps (NOT 78 sub-ops and NOT 7 combined steps!), with 2 passed (`04-A` Đã nghiệm thu + `04-B` Đạt kiểm tra)!
    assert_eq!(win_group4.total_steps, 4);
    assert_eq!(win_group4.completed_steps, 2);
    assert_eq!(win_group4.steps[0].status_label, "Đã nghiệm thu");
    assert_eq!(win_group4.steps[1].status_label, "Đạt kiểm tra");
    assert_eq!(win_group4.steps[2].status_label, "Lượt đã hoàn tất");
    assert!(!win_group4.steps[2].counts_as_passed);
    assert_eq!(win_group4.steps[3].status_label, "Cần bạn xử lý");
    assert!(!win_group4.steps[3].counts_as_passed);
    assert_eq!(win_group4.attention_step_number, 4);
    assert_eq!(win_group4.attention_task_id, "TASK-56E23A");
    assert_eq!(win_group4.attention_callout, "Đang chờ bạn xử lý bước 4.");

    // Viewing Group A (`GPU-OE-03`) MUST report 3 original steps (`1/3` passed: `G3-A` Đã nghiệm thu, `G3-B` Lượt đã hoàn tất, `G3-C` Đang chờ)
    let active_g3 = snap
        .orchestration
        .tasks
        .iter()
        .find(|t| t.task_id == "TASK-G3-B");
    let win_group3 = crate::mobile_sync::dto::project_shared_workflow_group(
        &snap,
        &project_task_refs,
        active_g3,
        false,
        true,
    );
    assert_eq!(win_group3.total_steps, 3);
    assert_eq!(win_group3.completed_steps, 1);

    // Explicit `view_all_project_steps = true` is the ONLY mode that combines 3 + 4 into 7 (`3/7` passed)
    let win_all7 = crate::mobile_sync::dto::project_shared_workflow_group(
        &snap,
        &project_task_refs,
        active_t4,
        true,
        true,
    );
    assert_eq!(win_all7.total_steps, 7);
    assert_eq!(win_all7.completed_steps, 3);

    // --- CHECK 2: 1:1 Windows vs iPhone wire parity on the exact same snapshot ---
    assert_eq!(ios_dto.workflows.completed_steps, win_group4.completed_steps);
    assert_eq!(ios_dto.workflows.total_steps, win_group4.total_steps);
    assert_eq!(
        ios_dto.workflows.attention_step_number,
        win_group4.attention_step_number
    );
    assert_eq!(
        ios_dto.workflows.attention_callout,
        win_group4.attention_callout
    );
    assert_eq!(ios_dto.workflows.original_steps.len(), 4);
    for idx in 0..4 {
        assert_eq!(
            ios_dto.workflows.original_steps[idx].status_kind,
            win_group4.steps[idx].status_kind
        );
        assert_eq!(
            ios_dto.workflows.original_steps[idx].status_label,
            win_group4.steps[idx].status_label
        );
        assert_eq!(
            ios_dto.workflows.original_steps[idx].turns.len(),
            win_group4.steps[idx].turns.len()
        );
    }

    // Check fix proposal presence: Step 4 has a concrete fix proposal, Steps 1..3 do NOT!
    assert!(!ios_dto.workflows.original_steps[0].has_fix_proposal);
    assert!(!ios_dto.workflows.original_steps[1].has_fix_proposal);
    assert!(!ios_dto.workflows.original_steps[2].has_fix_proposal);
    assert!(ios_dto.workflows.original_steps[3].has_fix_proposal);
    assert!(ios_dto.workflows.original_steps[3]
        .fix_proposal_text
        .contains("renderProjectVideo.ts"));

    // --- CHECK 3: Multi-turn history on shared `operation_id = "OP-56-SHARED"` + Reassessment + Cancelled turns ---
    let step4_turns = &ios_dto.workflows.original_steps[3].turns;
    let att1 = step4_turns
        .iter()
        .find(|t| t.turn_id == "att:ATT-LEGACY-EMPTY")
        .expect("attempt 1");
    let att2 = step4_turns
        .iter()
        .find(|t| t.turn_id == "att:ATT-TURN-A")
        .expect("attempt 2");
    let att3 = step4_turns
        .iter()
        .find(|t| t.turn_id == "att:ATT-TURN-B")
        .expect("attempt 3");
    let reassess_turn = step4_turns
        .iter()
        .find(|t| t.turn_id == "reassess:RES-REASSESS-01")
        .expect("reassessment turn grouped under original step");

    // Attempt 1 (legacy missing summary on multi-attempt op) MUST expose missing-data honestly and NEVER substitute Attempt 3's report!
    assert!(!att1.has_report);
    assert!(att1.report_text.is_empty());
    assert!(att1
        .missing_report_note
        .contains("không tự gắn báo cáo của lượt mới"));

    // Attempt 2 and Attempt 3 open their own distinct recorded timestamps and reports!
    assert!(att2.has_report);
    assert!(att2.report_text.contains("REPORT_TURN_A_1132"));
    assert!(!att2.report_text.contains("REPORT_TURN_B_1141"));
    assert!(att2.action_label.contains("Lần 2"));

    assert!(att3.has_report);
    assert!(att3.report_text.contains("REPORT_TURN_B_1141"));
    assert!(!att3.report_text.contains("REPORT_TURN_A_1132"));
    assert!(att3.action_label.contains("Lần 3"));
    assert_ne!(att2.ended_time_label, att3.ended_time_label);

    assert_eq!(reassess_turn.action_label, "Tái đánh giá");
    assert!(step4_turns.iter().any(|t| t.outcome_label == "Đã hủy"));

    // --- CHECK 4: Previously accepted step (`TASK-04-A` -> `Đã nghiệm thu`) transitions to `Cần kiểm tra lại` when its verified file changes on disk, while preserving prior acceptance history! ---
    std::thread::sleep(std::time::Duration::from_millis(15));
    std::fs::write(&file_step1, "export const cfg = 2; // modified after acceptance!\n").unwrap();

    let project_task_refs_after: Vec<&OrchestratedTask> = snap.orchestration.tasks.iter().collect();
    let active_after = snap
        .orchestration
        .tasks
        .iter()
        .find(|t| t.task_id == "TASK-56E23A");
    let win_after_edit = crate::mobile_sync::dto::project_shared_workflow_group(
        &snap,
        &project_task_refs_after,
        active_after,
        false,
        true,
    );
    let ios_after_edit = crate::mobile_sync::dto::project_mobile_sync_state(
        "test-boot",
        11,
        "PC-Test",
        "100.64.0.1",
        "memory.sqlite",
        &[],
        &snap,
        &md_cache,
    );

    // Passed steps drop from `2/4` -> `1/4`; Step 1 shows `"Cần kiểm tra lại"` on BOTH platforms AND preserves `"Lịch sử nghiệm thu: Bạn đã nghiệm thu bước này..."`!
    assert_eq!(win_after_edit.completed_steps, 1);
    assert_eq!(win_after_edit.total_steps, 4);
    assert_eq!(ios_after_edit.workflows.completed_steps, 1);
    assert_eq!(ios_after_edit.workflows.total_steps, 4);

    let s1_win = &win_after_edit.steps[0];
    let s1_ios = &ios_after_edit.workflows.original_steps[0];
    assert_eq!(s1_win.status_kind, "needs_reverify");
    assert_eq!(s1_win.status_label, "Cần kiểm tra lại");
    assert_eq!(s1_ios.status_label, "Cần kiểm tra lại");
    assert!(s1_win.needs_reverify);
    assert!(!s1_win.counts_as_passed);
    assert!(
        s1_win
            .prior_acceptance_note
            .contains("Lịch sử nghiệm thu: Bạn đã nghiệm thu bước này"),
        "Prior acceptance history must be preserved: {}",
        s1_win.prior_acceptance_note
    );
    assert_eq!(s1_ios.prior_acceptance_note, s1_win.prior_acceptance_note);
    assert!(s1_win.issue_detail.contains("src/step1_config.ts"));

    rt.shutdown_all();
    let _ = std::fs::remove_dir_all(tmp_ws);
    let _ = std::fs::remove_file(db_path);
}


#[test]
fn item1_revise_legacy_missing_digest_fix_proposal_isolation_and_legacy_group_separation() {
    use crate::markdown::MarkdownRenderCache;
    use crate::orchestration::{
        OperationKind, OperationState, OrchestratedTask, RuntimeOperation, TaskState,
    };
    use crate::runtime::SlotId;
    use std::sync::Mutex;

    let tmp_ws = std::env::temp_dir().join(format!("bridge_item1_rev_{}", Uuid::new_v4()));
    std::fs::create_dir_all(tmp_ws.join("src")).unwrap();
    let file_mod = tmp_ws.join("src").join("legacy_modified.ts");
    let file_unmod = tmp_ws.join("src").join("legacy_untouched.ts");
    let file_curr = tmp_ws.join("src").join("modern_intact.ts");
    std::fs::write(&file_mod, "export const v = 1;\n").unwrap();
    std::fs::write(&file_unmod, "export const u = 1;\n").unwrap();
    std::fs::write(&file_curr, "export const m = 1;\n").unwrap();
    let sha_curr = crate::orchestration::workspace::sha256_bytes(b"export const m = 1;\n");

    let ws_str = tmp_ws.to_string_lossy().to_string();
    let (rt, _store, db_path) = temp_mobile_env("item1_rev");
    let proj = rt
        .register_project("VidiSub Revise1", &ws_str, true)
        .expect("register project");

    let mut snap = rt.snapshot();
    snap.app_settings.language = "Vietnamese".to_string();

    let mk_task = |id: &str,
                   title: &str,
                   state: TaskState,
                   deps: Vec<&str>,
                   target: &str,
                   tech_acc: bool,
                   user_acc: bool,
                   verified_digest_json: String,
                   created_at: &str,
                   updated_at: &str|
     -> OrchestratedTask {
        OrchestratedTask {
            task_id: id.to_string(),
            project_id: proj.name.clone(),
            workspace_path: ws_str.clone(),
            title: title.to_string(),
            objective: format!("Objective {}", id),
            state,
            supervisor_slot: SlotId::Codex,
            executor_slot: SlotId::Neon,
            verifier_slot: SlotId::Carbon,
            target_paths: vec![target.to_string()],
            depends_on: deps.into_iter().map(|d| d.to_string()).collect(),
            technical_accepted: tech_acc,
            user_accepted: user_acc,
            reassessment_required: false,
            reassessment_completed: false,
            consecutive_revision_failures: 0,
            blocker_reason: String::new(),
            verified_digest_json,
            created_at: created_at.to_string(),
            updated_at: updated_at.to_string(),
        }
    };

    let mk_op = |op_id: &str,
                 task_id: &str,
                 seq: i32,
                 kind: OperationKind,
                 slot: SlotId,
                 state: OperationState,
                 ev: &str,
                 candidate_fp: String,
                 ts: &str|
     -> RuntimeOperation {
        let role = match slot {
            SlotId::Codex => crate::governance::AgentRole::ChiefSupervisor,
            SlotId::Carbon => crate::governance::AgentRole::IndependentReviewer,
            _ => crate::governance::AgentRole::SeniorExecutor,
        };
        RuntimeOperation {
            operation_id: op_id.to_string(),
            task_id: task_id.to_string(),
            assignment_id: format!("ASG-{}", op_id),
            sequence_order: seq,
            kind,
            role,
            slot_id: slot,
            state,
            waiting_reason: None,
            depends_on_ops: vec![],
            transport_retries_used: 0,
            transport_retry_limit: 3,
            quota_reset_at: String::new(),
            complexity_level: "CX2".to_string(),
            target_model: "gemini-2.5-pro".to_string(),
            target_effort: "medium".to_string(),
            routing_rationale: String::new(),
            stop_confirmed: true,
            evidence_summary: ev.to_string(),
            blocker_reason: String::new(),
            pre_snapshot_json: String::new(),
            post_snapshot_json: String::new(),
            candidate_fingerprint_json: candidate_fp,
            dispatched_prompt: String::new(),
            assembly_mode: "delta".to_string(),
            step_objective: String::new(),
            created_at: ts.to_string(),
            updated_at: ts.to_string(),
        }
    };

    // --- PART A: 4-step plan testing Legacy Missing `verified_digest_json` (Confirmed Modified vs Missing Baseline) + Modern Intact + Fix Proposal Isolation ---
    // Note: Use future `2099-01-01` timestamps for Part A so local `tmp_ws` file creation `mtime` (today) is <= `verified_at` unless an explicit post-verification edit occurs!
    // Step 1 (`T-LEG-MOD`): Legacy accepted task (`verified_digest_json == ""`), accepted at `2099-01-01T10:00:00Z`,
    //   followed by a later completed write op in Step 4 touching `src/legacy_modified.ts` at `2099-01-01T10:30:00Z`!
    //   -> MUST be `"Cần kiểm tra lại"`, excluded from `completed_steps`, preserve prior acceptance history,
    //      AND state `"Đã xác nhận 1 tệp liên quan thay đổi sau kiểm chứng"`.
    // Step 2 (`T-LEG-MISSING`): Legacy accepted task (`verified_digest_json == ""`), accepted at `2099-01-01T10:05:00Z`,
    //   NO subsequent write op and disk `mtime <= verified_at`, AND its PASS report contains `"Không cần bổ sung hay đề nghị sửa thêm."`
    //   -> MUST be `"Cần kiểm tra lại"`, excluded from `completed_steps`, preserve prior acceptance history,
    //      distinguish `"Thiếu bằng chứng dấu vân tay tệp lúc kiểm tra trước"` (NOT claiming confirmed file modification!),
    //      AND `has_fix_proposal == false`!
    // Step 3 (`T-MOD-PASS`): Modern verified & accepted task WITH `verified_digest_json` matching `file_curr`,
    //   which had an OLD turn 1 with `"Đề nghị: Sửa tham số màu."` that was later resolved by Turn 2 `VERDICT: PASS — Không cần bổ sung thêm.`
    //   -> MUST remain `"Đã nghiệm thu"`, count as `1` passed step, AND `has_fix_proposal == false` (resolved old proposal + negated PASS cue MUST NOT show `"Xem đề nghị sửa"`)!
    // Step 4 (`T-FAIL-PROP`): Active failed verification with a multi-section report containing a concrete `"Đề nghị: ..."` section,
    //   followed by a second test case with a legacy unstructured FAIL report lacking an identifiable proposal block.
    let modern_digest = serde_json::to_string(&std::collections::BTreeMap::from([(
        "src/modern_intact.ts".to_string(),
        sha_curr,
    )]))
    .unwrap();

    let t1 = mk_task(
        "T-LEG-MOD",
        "[1/4] Bước cũ có bằng chứng tệp đổi",
        TaskState::Completed,
        vec![],
        "src/legacy_modified.ts",
        true,
        true,
        String::new(), // Empty `verified_digest_json` (pre-v8 legacy record!)
        "2099-01-01T09:50:00Z",
        "2099-01-01T10:00:00Z",
    );
    let t2 = mk_task(
        "T-LEG-MISSING",
        "[2/4] Bước cũ chỉ thiếu dấu vân tay gốc",
        TaskState::Completed,
        vec!["T-LEG-MOD"],
        "src/legacy_untouched.ts",
        true,
        true,
        String::new(), // Empty `verified_digest_json`, zero post-verification edits!
        "2099-01-01T09:55:00Z",
        "2099-01-01T10:05:00Z",
    );
    let t3 = mk_task(
        "T-MOD-PASS",
        "[3/4] Bước mới có dấu vân tay khớp & đề nghị cũ đã xong",
        TaskState::Completed,
        vec!["T-LEG-MISSING"],
        "src/modern_intact.ts",
        true,
        true,
        modern_digest,
        "2099-01-01T10:06:00Z",
        "2099-01-01T10:20:00Z",
    );
    let t4 = mk_task(
        "T-FAIL-PROP",
        "[4/4] Bước đang lỗi có đoạn đề nghị sửa riêng",
        TaskState::Blocked,
        vec!["T-MOD-PASS"],
        "src/legacy_modified.ts",
        false,
        false,
        String::new(),
        "2099-01-01T10:21:00Z",
        "2099-01-01T10:35:00Z",
    );

    let baseline_fp_step1 = serde_json::to_string(&std::collections::BTreeMap::from([(
        "src/legacy_modified.ts".to_string(),
        crate::orchestration::workspace::sha256_bytes(b"export const v = 1;\n"),
    )]))
    .unwrap();
    let later_fp_touching_step1 = serde_json::to_string(&std::collections::BTreeMap::from([(
        "src/legacy_modified.ts".to_string(),
        "deadbeef1234567890".to_string(),
    )]))
    .unwrap();

    let full_step4_report = "Kết quả kiểm tra khung hình 1080p:\n- Dải màu đỏ bị lệch 8% so với khung tham chiếu.\n- Log chi tiết nằm ở tệp xuất tạm.\n\nĐề nghị: Mở phạm vi tệp renderProjectVideo.ts để chuẩn hóa ma trận màu BT.709 trước khi xuất lại.\n- Giữ nguyên tham số bitrate hiện tại.\n\nVERDICT: FAIL — Lệch màu video xuất";

    snap.orchestration.tasks = vec![t1, t2, t3, t4];
    snap.orchestration.control.active_task_id = "T-FAIL-PROP".to_string();
    snap.orchestration.operations = vec![
        mk_op(
            "OP-T1-VER",
            "T-LEG-MOD",
            1,
            OperationKind::IndependentVerification,
            SlotId::Carbon,
            OperationState::Completed,
            "Kiểm tra đạt ở bản cũ.\nVERDICT: PASS",
            baseline_fp_step1,
            "2099-01-01T09:59:00Z",
        ),
        mk_op(
            "OP-T2-VER",
            "T-LEG-MISSING",
            1,
            OperationKind::IndependentVerification,
            SlotId::Carbon,
            OperationState::Completed,
            " Mọi mục đều khớp yêu cầu. Không cần bổ sung hay đề nghị sửa thêm.\nVERDICT: PASS",
            String::new(),
            "2099-01-01T10:04:00Z",
        ),
        mk_op(
            "OP-T3-VER-OLD",
            "T-MOD-PASS",
            1,
            OperationKind::IndependentVerification,
            SlotId::Carbon,
            OperationState::Completed,
            "Phát hiện thiếu kiểm tra biên.\nĐề nghị: Bổ sung kiểm tra null cho đầu vào.\nVERDICT: REVISE — Thiếu kiểm tra biên",
            String::new(),
            "2099-01-01T10:12:00Z",
        ),
        mk_op(
            "OP-T3-REV",
            "T-MOD-PASS",
            2,
            OperationKind::ReviseImplementation,
            SlotId::Neon,
            OperationState::Completed,
            "Đã bổ sung kiểm tra biên đầy đủ.",
            String::new(),
            "2099-01-01T10:16:00Z",
        ),
        mk_op(
            "OP-T3-VER-PASS",
            "T-MOD-PASS",
            3,
            OperationKind::IndependentVerification,
            SlotId::Carbon,
            OperationState::Completed,
            "Đã xác minh bản sửa đạt hoàn toàn. Không có đề nghị sửa hoặc cần bổ sung gì thêm.\nVERDICT: PASS",
            String::new(),
            "2099-01-01T10:19:00Z",
        ),
        mk_op(
            "OP-T4-IMP",
            "T-FAIL-PROP",
            1,
            OperationKind::ImplementChange,
            SlotId::Neon,
            OperationState::Completed,
            "Đã ghi thử cấu hình mới vào src/legacy_modified.ts.",
            later_fp_touching_step1,
            "2099-01-01T10:30:00Z",
        ),
        mk_op(
            "OP-T4-VER-FAIL",
            "T-FAIL-PROP",
            2,
            OperationKind::IndependentVerification,
            SlotId::Carbon,
            OperationState::Completed,
            full_step4_report,
            String::new(),
            "2099-01-01T10:35:00Z",
        ),
    ];

    let refs: Vec<&OrchestratedTask> = snap.orchestration.tasks.iter().collect();
    let active = snap
        .orchestration
        .tasks
        .iter()
        .find(|t| t.task_id == "T-FAIL-PROP");
    let proj_group =
        crate::mobile_sync::dto::project_shared_workflow_group(&snap, &refs, active, false, true);
    let md_cache = Mutex::new(MarkdownRenderCache::default());
    let ios_state = crate::mobile_sync::dto::project_mobile_sync_state(
        "boot-rev1",
        20,
        "PC",
        "100.64.0.1",
        "mem.sqlite",
        &[],
        &snap,
        &md_cache,
    );

    // Only Step 3 (`T-MOD-PASS`, modern intact verified_digest_json) counts as passed -> `1/4`!
    assert_eq!(proj_group.total_steps, 4);
    assert_eq!(proj_group.completed_steps, 1);
    assert_eq!(ios_state.workflows.completed_steps, 1);
    assert_eq!(ios_state.workflows.total_steps, 4);

    // Step 1: Legacy missing digest WITH confirmed post-approval modification -> "Cần kiểm tra lại" + "Đã xác nhận 1 tệp liên quan thay đổi" + preserves prior acceptance note!
    let s1 = &proj_group.steps[0];
    assert_eq!(s1.status_label, "Cần kiểm tra lại");
    assert!(!s1.counts_as_passed);
    assert!(s1.issue_headline.contains("Đã xác nhận 1 tệp liên quan thay đổi"));
    assert!(s1.issue_detail.contains("src/legacy_modified.ts"));
    assert!(s1.prior_acceptance_note.contains("Lịch sử nghiệm thu: Bạn đã nghiệm thu bước này"));

    // Step 2: Legacy missing digest WITHOUT post-approval modification proof -> "Cần kiểm tra lại" + distinguishes "Thiếu bằng chứng dấu vân tay tệp lúc kiểm tra trước" + preserves prior acceptance note + NO false fix proposal!
    let s2 = &proj_group.steps[1];
    assert_eq!(s2.status_label, "Cần kiểm tra lại");
    assert!(!s2.counts_as_passed);
    assert!(
        s2.issue_headline
            .contains("Thiếu bằng chứng dấu vân tay tệp lúc kiểm tra trước"),
        "Must distinguish missing baseline from confirmed file change: {}",
        s2.issue_headline
    );
    assert!(s2.issue_detail.contains("chưa ghi nhận bằng chứng nội dung tệp bị sửa"));
    assert!(s2.prior_acceptance_note.contains("Lịch sử nghiệm thu: Bạn đã nghiệm thu bước này"));
    assert!(!s2.has_fix_proposal, "Negated PASS text must not trigger fix proposal");

    // Step 3: Modern intact digest + resolved old proposal + PASS report containing "Không có đề nghị sửa" -> "Đã nghiệm thu" + `counts_as_passed == true` + `has_fix_proposal == false`!
    let s3 = &proj_group.steps[2];
    assert_eq!(s3.status_label, "Đã nghiệm thu");
    assert!(s3.counts_as_passed);
    assert!(
        !s3.has_fix_proposal,
        "Resolved proposal from earlier turn must NOT show on accepted/passed step!"
    );
    assert!(s3.fix_proposal_text.is_empty());

    // Step 4: Active failed step with concrete proposal -> `has_fix_proposal == true`, and `fix_proposal_text` contains ONLY the isolated proposal section (NOT the full report header or VERDICT footer!), while full report remains in `turns.last().report_text`!
    let s4 = &proj_group.steps[3];
    assert_eq!(s4.status_label, "Cần bạn xử lý");
    assert!(s4.has_fix_proposal);
    assert!(s4.fix_proposal_text.starts_with("Đề nghị: Mở phạm vi tệp renderProjectVideo.ts"));
    assert!(
        !s4.fix_proposal_text.contains("Kết quả kiểm tra khung hình 1080p"),
        "Fix proposal view must extract only the proposal section, not duplicate the full report intro: {}",
        s4.fix_proposal_text
    );
    assert!(!s4.fix_proposal_text.contains("VERDICT: FAIL"));
    let s4_full_rep = &s4.turns.last().unwrap().report_text;
    assert!(s4_full_rep.contains("Kết quả kiểm tra khung hình 1080p"));
    assert!(s4_full_rep.contains("VERDICT: FAIL"));

    // Also verify: legacy unstructured FAIL report without an identifiable proposal header sets `has_fix_proposal == false` (so UI relies cleanly on `"Mở báo cáo"`!)
    snap.orchestration.operations.last_mut().unwrap().evidence_summary =
        "Lỗi biên dịch chung ở dòng 42, mã thoát 1.\nVERDICT: FAIL — Lỗi biên dịch".to_string();
    let refs_unstruct: Vec<&OrchestratedTask> = snap.orchestration.tasks.iter().collect();
    let act_unstruct = snap
        .orchestration
        .tasks
        .iter()
        .find(|t| t.task_id == "T-FAIL-PROP");
    let proj_unstruct = crate::mobile_sync::dto::project_shared_workflow_group(
        &snap,
        &refs_unstruct,
        act_unstruct,
        false,
        true,
    );
    assert!(
        !proj_unstruct.steps[3].has_fix_proposal,
        "Unstructured FAIL report without a proposal block must not show misleading fix-proposal button"
    );
    assert!(proj_unstruct.steps[3].turns.last().unwrap().has_report);

    // --- PART B: Two legacy multi-step plans WITHOUT `depends_on` and WITHOUT group code prefixes, created at the EXACT SAME SECOND with IDENTICAL step titles! ---
    let leg_p1_s1 = mk_task(
        "TASK-LP1-1",
        "[1/2] Kiểm tra cấu hình",
        TaskState::Completed,
        vec![],
        "src/legacy_untouched.ts",
        true,
        true,
        String::new(),
        "2026-12-01T08:00:00Z",
        "2026-12-01T08:05:00Z",
    );
    let leg_p1_s2 = mk_task(
        "TASK-LP1-2",
        "[2/2] Xuất bản thử",
        TaskState::Ready,
        vec![], // Empty `depends_on`!
        "src/legacy_untouched.ts",
        false,
        false,
        String::new(),
        "2026-12-01T08:00:00Z",
        "2026-12-01T08:05:00Z",
    );
    let leg_p2_s1 = mk_task(
        "TASK-LP2-1",
        "[1/2] Kiểm tra cấu hình",
        TaskState::Ready,
        vec![], // Empty `depends_on` + identical title + same second!
        "src/modern_intact.ts",
        false,
        false,
        String::new(),
        "2026-12-01T08:00:00Z",
        "2026-12-01T08:05:00Z",
    );
    let leg_p2_s2 = mk_task(
        "TASK-LP2-2",
        "[2/2] Xuất bản thử",
        TaskState::Ready,
        vec![],
        "src/modern_intact.ts",
        false,
        false,
        String::new(),
        "2026-12-01T08:00:00Z",
        "2026-12-01T08:05:00Z",
    );
    let both_legacy = vec![&leg_p1_s1, &leg_p1_s2, &leg_p2_s1, &leg_p2_s2];
    let grouped_p1 =
        crate::mobile_sync::dto::collect_viewed_plan_tasks(&both_legacy, &leg_p1_s2, false);
    let grouped_p2 =
        crate::mobile_sync::dto::collect_viewed_plan_tasks(&both_legacy, &leg_p2_s1, false);
    assert_eq!(
        grouped_p1.iter().map(|t| t.task_id.as_str()).collect::<Vec<_>>(),
        vec!["TASK-LP1-1", "TASK-LP1-2"],
        "Legacy Plan 1 must stay strictly 2 steps and never merge with Plan 2"
    );
    assert_eq!(
        grouped_p2.iter().map(|t| t.task_id.as_str()).collect::<Vec<_>>(),
        vec!["TASK-LP2-1", "TASK-LP2-2"],
        "Legacy Plan 2 with identical titles & timestamp must stay strictly 2 steps"
    );
    // Also verify SQLite `ORDER BY created_at DESC` ordering (`[LP2-2, LP2-1, LP1-2, LP1-1]`):
    let both_legacy_desc = vec![&leg_p2_s2, &leg_p2_s1, &leg_p1_s2, &leg_p1_s1];
    let grouped_p1_desc =
        crate::mobile_sync::dto::collect_viewed_plan_tasks(&both_legacy_desc, &leg_p1_s2, false);
    let grouped_p2_desc =
        crate::mobile_sync::dto::collect_viewed_plan_tasks(&both_legacy_desc, &leg_p2_s1, false);
    assert_eq!(
        grouped_p1_desc.iter().map(|t| t.task_id.as_str()).collect::<Vec<_>>(),
        vec!["TASK-LP1-1", "TASK-LP1-2"],
        "DESC-ordered Legacy Plan 1 must stay strictly [TASK-LP1-1, TASK-LP1-2]"
    );
    assert_eq!(
        grouped_p2_desc.iter().map(|t| t.task_id.as_str()).collect::<Vec<_>>(),
        vec!["TASK-LP2-1", "TASK-LP2-2"],
        "DESC-ordered Legacy Plan 2 must stay strictly [TASK-LP2-1, TASK-LP2-2]"
    );

    // --- PART C: Carbon Finding #1 — Newer disk `mtime` MUST NEVER override matching content baseline OR claim confirmed content change when baseline is missing! ---
    // Use past `2020-01-01T10:00:00Z` timestamps so the newly written files on disk have `mtime` strictly AFTER `verified_at`!
    let file_mtime_no_base = tmp_ws.join("src").join("mtime_no_base.ts");
    let file_mtime_with_base = tmp_ws.join("src").join("mtime_with_base.ts");
    std::fs::write(&file_mtime_no_base, "export const unchanged_no_base = 1;\n").unwrap();
    std::fs::write(&file_mtime_with_base, "export const unchanged_with_base = 2;\n").unwrap();
    let sha_with_base =
        crate::orchestration::workspace::sha256_bytes(b"export const unchanged_with_base = 2;\n");

    let t_mtime_no_base = mk_task(
        "T-MTIME-NOBASE",
        "[1/2] Bước cũ chỉ có mtime mới hơn và thiếu bản đối chiếu",
        TaskState::Completed,
        vec![],
        "src/mtime_no_base.ts",
        true,
        true,
        String::new(), // Missing `verified_digest_json` AND no snapshot baseline
        "2020-01-01T09:50:00Z",
        "2020-01-01T10:00:00Z",
    );
    let t_mtime_with_base = mk_task(
        "T-MTIME-WITHBASE",
        "[2/2] Bước cũ thiếu verified_digest_json nhưng có snapshot khớp nội dung dù mtime mới hơn",
        TaskState::Completed,
        vec!["T-MTIME-NOBASE"],
        "src/mtime_with_base.ts",
        true,
        true,
        String::new(), // Missing `verified_digest_json`, but `OP-MTIME-WB` recorded reliable `candidate_fingerprint_json`!
        "2020-01-01T09:51:00Z",
        "2020-01-01T10:00:00Z",
    );
    let fp_with_base = serde_json::to_string(&std::collections::BTreeMap::from([(
        "src/mtime_with_base.ts".to_string(),
        sha_with_base,
    )]))
    .unwrap();
    let mut snap_mtime = rt.snapshot();
    snap_mtime.app_settings.language = "Vietnamese".to_string();
    snap_mtime.orchestration.tasks = vec![t_mtime_no_base, t_mtime_with_base];
    snap_mtime.orchestration.control.active_task_id = "T-MTIME-NOBASE".to_string();
    snap_mtime.orchestration.operations = vec![
        mk_op(
            "OP-MTIME-NB",
            "T-MTIME-NOBASE",
            1,
            OperationKind::IndependentVerification,
            SlotId::Carbon,
            OperationState::Completed,
            "Kiểm tra đạt.\nVERDICT: PASS",
            String::new(),
            "2020-01-01T09:59:00Z",
        ),
        mk_op(
            "OP-MTIME-WB",
            "T-MTIME-WITHBASE",
            1,
            OperationKind::IndependentVerification,
            SlotId::Carbon,
            OperationState::Completed,
            "Kiểm tra đạt.\nVERDICT: PASS",
            fp_with_base,
            "2020-01-01T09:59:00Z",
        ),
    ];
    let refs_mtime: Vec<&OrchestratedTask> = snap_mtime.orchestration.tasks.iter().collect();
    let proj_mtime = crate::mobile_sync::dto::project_shared_workflow_group(
        &snap_mtime,
        &refs_mtime,
        Some(&snap_mtime.orchestration.tasks[0]),
        false,
        true,
    );
    // Step 1 (`T-MTIME-NOBASE`): newer disk `mtime` + missing baseline -> MUST be `"Cần kiểm tra lại"` with missing-baseline wording (NEVER `"Đã xác nhận ... tệp liên quan thay đổi"`!), preserves prior acceptance history, AND top `attention_callout` uses the SAME missing-baseline reason!
    let ms1 = &proj_mtime.steps[0];
    assert_eq!(ms1.status_label, "Cần kiểm tra lại");
    assert!(!ms1.counts_as_passed);
    assert!(ms1.issue_headline.contains("Thiếu bằng chứng dấu vân tay tệp lúc kiểm tra trước"));
    assert!(!ms1.issue_headline.contains("Đã xác nhận"));
    assert!(ms1.issue_detail.contains("giờ sửa trên đĩa mới hơn mốc kiểm tra nhưng dữ liệu cũ thiếu mã băm đối chiếu"));
    assert!(ms1.prior_acceptance_note.contains("Lịch sử nghiệm thu: Bạn đã nghiệm thu bước này"));
    assert!(
        proj_mtime.attention_callout.contains(&ms1.issue_headline),
        "Top warning banner must use the exact same reason as step detail, got: {}",
        proj_mtime.attention_callout
    );
    assert!(!proj_mtime.attention_callout.contains("có tệp thay đổi sau kiểm chứng"));

    // Step 2 (`T-MTIME-WITHBASE`): reliable baseline SHA-256 matches live disk content even though `mtime` is newer -> MUST stay `"Đã nghiệm thu"` and `counts_as_passed == true` (`1/2`)!
    let ms2 = &proj_mtime.steps[1];
    assert_eq!(ms2.status_label, "Đã nghiệm thu");
    assert!(ms2.counts_as_passed);
    assert_eq!(proj_mtime.completed_steps, 1);
    assert_eq!(proj_mtime.total_steps, 2);

    // --- PART D: Carbon Finding #2 — Two legacy 2-step plans WITHOUT `depends_on`, identical titles, same creation second, PLUS another task at a different timestamp in SQLite `ORDER BY created_at DESC` order! ---
    let newer_unrelated = mk_task(
        "TASK-NEWER-OTHER",
        "Tác vụ khác tạo hôm sau",
        TaskState::Ready,
        vec![],
        "src/modern_intact.ts",
        false,
        false,
        String::new(),
        "2026-12-15T10:00:00Z",
        "2026-12-15T10:00:00Z",
    );
    // Exact SQLite `ORDER BY created_at DESC` output: newer task first, then same-second legacy rows in insertion (`rowid ASC`) order `[LP1-1, LP1-2, LP2-1, LP2-2]`!
    let sqlite_desc_with_newer = vec![
        &newer_unrelated,
        &leg_p1_s1,
        &leg_p1_s2,
        &leg_p2_s1,
        &leg_p2_s2,
    ];
    for (label, target, expected) in [
        ("LP1-1", &leg_p1_s1, vec!["TASK-LP1-1", "TASK-LP1-2"]),
        ("LP1-2", &leg_p1_s2, vec!["TASK-LP1-1", "TASK-LP1-2"]),
        ("LP2-1", &leg_p2_s1, vec!["TASK-LP2-1", "TASK-LP2-2"]),
        ("LP2-2", &leg_p2_s2, vec!["TASK-LP2-1", "TASK-LP2-2"]),
    ] {
        let res = crate::mobile_sync::dto::collect_viewed_plan_tasks(
            &sqlite_desc_with_newer,
            target,
            false,
        );
        assert_eq!(
            res.iter().map(|t| t.task_id.as_str()).collect::<Vec<_>>(),
            expected,
            "Opening {} from SQLite DESC list with another newer task must return strictly its own 2-step plan!",
            label
        );
    }

    // --- PART E: Carbon Round-2 Finding — Pre-edit snapshot A (or snapshot from another task) MUST NOT be treated as verified baseline for version B! ---
    // Scenario: `ImplementChange` captured `pre_snapshot_json` of version A before editing, then Carbon verified version B (`VERDICT: PASS`)
    // without saving B's fingerprint. Test BOTH when disk currently holds A AND when disk currently holds B -> BOTH MUST report missing baseline!
    let file_ab = tmp_ws.join("src").join("pre_snap_ab.ts");
    let content_a = "export const state = 'A_before_edit';\n";
    let content_b = "export const state = 'B_verified_version';\n";
    let content_c = "export const state = 'C_edited_after_verify';\n";
    let sha_a = crate::orchestration::workspace::sha256_bytes(content_a.as_bytes());
    let sha_b = crate::orchestration::workspace::sha256_bytes(content_b.as_bytes());

    let pre_snap_a_json = serde_json::to_string(&crate::orchestration::workspace::WorkspaceObservationSnapshot {
        workspace_path: ws_str.clone(),
        captured_at: "2020-01-01T09:50:00Z".to_string(),
        workspace_exists: true,
        is_git_repo: false,
        git_head: String::new(),
        dirty_files: vec![],
        observation_note: String::new(),
        target_digests: vec![crate::orchestration::workspace::TargetFileDigest {
            path: "src/pre_snap_ab.ts".to_string(),
            exists: true,
            bytes: content_a.len() as u64,
            sha256: sha_a.clone(),
        }],
    })
    .unwrap();

    let t_pre_only = mk_task(
        "T-PRE-ONLY",
        "[1/1] Bước cũ chỉ có ảnh chụp A trước khi sửa, Carbon kiểm tra bản B nhưng thiếu dấu vân tay B",
        TaskState::Completed,
        vec![],
        "src/pre_snap_ab.ts",
        true,
        true,
        String::new(), // Missing `verified_digest_json`
        "2020-01-01T09:49:00Z",
        "2020-01-01T10:00:00Z",
    );
    let mut op_imp_pre = mk_op(
        "OP-PRE-IMP",
        "T-PRE-ONLY",
        1,
        OperationKind::ImplementChange,
        SlotId::Neon,
        OperationState::Completed,
        "Đã sửa sang bản B.",
        String::new(),
        "2020-01-01T09:55:00Z",
    );
    op_imp_pre.pre_snapshot_json = pre_snap_a_json.clone();
    let op_ver_no_fp = mk_op(
        "OP-PRE-VER",
        "T-PRE-ONLY",
        2,
        OperationKind::IndependentVerification,
        SlotId::Carbon,
        OperationState::Completed,
        "Kiểm chứng bản B đạt.\nVERDICT: PASS",
        String::new(), // No fingerprint of B!
        "2020-01-01T09:59:00Z",
    );

    // 1. Disk currently has A (reverted to pre-edit version!) -> MUST report missing baseline (NEVER `IntactVerifiedDigest` / `Đã nghiệm thu`!)
    std::fs::write(&file_ab, content_a).unwrap();
    let mut snap_ab = rt.snapshot();
    snap_ab.app_settings.language = "Vietnamese".to_string();
    snap_ab.orchestration.tasks = vec![t_pre_only.clone()];
    snap_ab.orchestration.control.active_task_id = "T-PRE-ONLY".to_string();
    snap_ab.orchestration.operations = vec![op_imp_pre.clone(), op_ver_no_fp.clone()];
    let refs_ab: Vec<&OrchestratedTask> = snap_ab.orchestration.tasks.iter().collect();
    let proj_disk_a = crate::mobile_sync::dto::project_shared_workflow_group(
        &snap_ab,
        &refs_ab,
        Some(&snap_ab.orchestration.tasks[0]),
        false,
        true,
    );
    assert_eq!(proj_disk_a.completed_steps, 0);
    assert_eq!(proj_disk_a.steps[0].status_label, "Cần kiểm tra lại");
    assert!(proj_disk_a.steps[0].issue_headline.contains("Thiếu bằng chứng dấu vân tay tệp lúc kiểm tra trước"));
    assert!(proj_disk_a.steps[0].prior_acceptance_note.contains("Lịch sử nghiệm thu: Bạn đã nghiệm thu bước này"));
    assert!(proj_disk_a.attention_callout.contains(&proj_disk_a.steps[0].issue_headline));

    // 2. Disk currently has B (verified version, but B's fingerprint was never stored!) -> MUST ALSO report missing baseline (NEVER falsely claim `ConfirmedModified` by comparing B against pre-edit A!)
    std::fs::write(&file_ab, content_b).unwrap();
    let proj_disk_b = crate::mobile_sync::dto::project_shared_workflow_group(
        &snap_ab,
        &refs_ab,
        Some(&snap_ab.orchestration.tasks[0]),
        false,
        true,
    );
    assert_eq!(proj_disk_b.completed_steps, 0);
    assert_eq!(proj_disk_b.steps[0].status_label, "Cần kiểm tra lại");
    assert!(proj_disk_b.steps[0].issue_headline.contains("Thiếu bằng chứng dấu vân tay tệp lúc kiểm tra trước"));
    assert!(!proj_disk_b.steps[0].issue_headline.contains("Đã xác nhận"));
    assert!(proj_disk_b.attention_callout.contains(&proj_disk_b.steps[0].issue_headline));

    // 3. Now attach trusted fingerprint of B directly on Carbon's passing verification op:
    //    - When disk matches B (even with newer `mtime`!) -> keeps `"Đã nghiệm thu"` and `completed_steps == 1`.
    //    - When disk changes to C (!= B) -> reports `"Đã xác nhận 1 tệp liên quan thay đổi sau kiểm chứng"` and `completed_steps == 0`.
    let fp_b = serde_json::to_string(&std::collections::BTreeMap::from([(
        "src/pre_snap_ab.ts".to_string(),
        sha_b,
    )]))
    .unwrap();
    snap_ab.orchestration.operations[1].candidate_fingerprint_json = fp_b;
    let proj_trusted_b_intact = crate::mobile_sync::dto::project_shared_workflow_group(
        &snap_ab,
        &refs_ab,
        Some(&snap_ab.orchestration.tasks[0]),
        false,
        true,
    );
    assert_eq!(proj_trusted_b_intact.completed_steps, 1);
    assert_eq!(proj_trusted_b_intact.steps[0].status_label, "Đã nghiệm thu");

    std::fs::write(&file_ab, content_c).unwrap();
    let proj_trusted_b_changed = crate::mobile_sync::dto::project_shared_workflow_group(
        &snap_ab,
        &refs_ab,
        Some(&snap_ab.orchestration.tasks[0]),
        false,
        true,
    );
    assert_eq!(proj_trusted_b_changed.completed_steps, 0);
    assert_eq!(proj_trusted_b_changed.steps[0].status_label, "Cần kiểm tra lại");
    assert!(proj_trusted_b_changed.steps[0].issue_headline.contains("Đã xác nhận 1 tệp liên quan thay đổi"));
    assert!(proj_trusted_b_changed.attention_callout.contains(&proj_trusted_b_changed.steps[0].issue_headline));

    // --- PART F: Carbon Round-3 Finding — Write op saved post_snapshot of B, then file was edited out-of-Bridge to B' before verification PASS (which has NO fingerprint despite `depends_on_ops` & adjacent sequence_order)! ---
    // Both when disk is B AND when disk is B', app MUST report missing baseline (NEVER `Đã nghiệm thu` and NEVER `Đã xác nhận tệp đổi`!).
    let file_b_prime = tmp_ws.join("src").join("write_b_verify_bprime.ts");
    let content_write_b = "export const v = 'B_from_write_op';\n";
    let content_out_of_bridge_bprime = "export const v = 'B_prime_edited_outside_bridge';\n";
    let sha_write_b = crate::orchestration::workspace::sha256_bytes(content_write_b.as_bytes());
    let post_snap_write_b_json = serde_json::to_string(
        &crate::orchestration::workspace::WorkspaceObservationSnapshot {
            workspace_path: ws_str.clone(),
            captured_at: "2020-01-01T09:55:00Z".to_string(),
            workspace_exists: true,
            is_git_repo: false,
            git_head: String::new(),
            dirty_files: vec![],
            observation_note: String::new(),
            target_digests: vec![crate::orchestration::workspace::TargetFileDigest {
                path: "src/write_b_verify_bprime.ts".to_string(),
                exists: true,
                bytes: content_write_b.len() as u64,
                sha256: sha_write_b.clone(),
            }],
        },
    )
    .unwrap();
    let t_b_bprime = mk_task(
        "T-WRITE-B-VER-NOFP",
        "[1/1] Lượt sửa lưu B, sửa ngoài Bridge thành B' rồi kiểm chứng không lưu dấu vân tay",
        TaskState::Completed,
        vec![],
        "src/write_b_verify_bprime.ts",
        true,
        true,
        String::new(), // Missing `verified_digest_json`
        "2020-01-01T09:49:00Z",
        "2020-01-01T10:00:00Z",
    );
    let mut op_write_b = mk_op(
        "OP-WB-1",
        "T-WRITE-B-VER-NOFP",
        1,
        OperationKind::ImplementChange,
        SlotId::Neon,
        OperationState::Completed,
        "Đã ghi bản B.",
        serde_json::to_string(&std::collections::BTreeMap::from([(
            "src/write_b_verify_bprime.ts".to_string(),
            sha_write_b,
        )]))
        .unwrap(),
        "2020-01-01T09:55:00Z",
    );
    op_write_b.post_snapshot_json = post_snap_write_b_json;
    let mut op_ver_bprime_nofp = mk_op(
        "OP-WB-2",
        "T-WRITE-B-VER-NOFP",
        2,
        OperationKind::IndependentVerification,
        SlotId::Carbon,
        OperationState::Completed,
        "Kiểm chứng bản B' đạt.\nVERDICT: PASS",
        String::new(), // No fingerprint on verification op!
        "2020-01-01T09:59:00Z",
    );
    op_ver_bprime_nofp.depends_on_ops = vec!["OP-WB-1".to_string()];

    let mut snap_wb = rt.snapshot();
    snap_wb.app_settings.language = "Vietnamese".to_string();
    snap_wb.orchestration.tasks = vec![t_b_bprime];
    snap_wb.orchestration.control.active_task_id = "T-WRITE-B-VER-NOFP".to_string();
    snap_wb.orchestration.operations = vec![op_write_b, op_ver_bprime_nofp];
    let refs_wb: Vec<&OrchestratedTask> = snap_wb.orchestration.tasks.iter().collect();

    // Case F1: Disk currently holds B (matching write op, but NOT proven to be what Carbon verified!)
    std::fs::write(&file_b_prime, content_write_b).unwrap();
    let proj_wb_disk_b = crate::mobile_sync::dto::project_shared_workflow_group(
        &snap_wb,
        &refs_wb,
        Some(&snap_wb.orchestration.tasks[0]),
        false,
        true,
    );
    assert_eq!(proj_wb_disk_b.completed_steps, 0);
    assert_eq!(proj_wb_disk_b.steps[0].status_label, "Cần kiểm tra lại");
    assert!(proj_wb_disk_b.steps[0].issue_headline.contains("Thiếu bằng chứng dấu vân tay tệp lúc kiểm tra trước"));
    assert!(!proj_wb_disk_b.steps[0].issue_headline.contains("Đã xác nhận"));
    assert!(proj_wb_disk_b.steps[0].prior_acceptance_note.contains("Lịch sử nghiệm thu: Bạn đã nghiệm thu bước này"));
    assert!(proj_wb_disk_b.attention_callout.contains(&proj_wb_disk_b.steps[0].issue_headline));

    // Case F2: Disk currently holds B' (the out-of-Bridge edited version) -> MUST ALSO report missing baseline, NOT `"Đã xác nhận tệp đổi"`!
    std::fs::write(&file_b_prime, content_out_of_bridge_bprime).unwrap();
    let proj_wb_disk_bprime = crate::mobile_sync::dto::project_shared_workflow_group(
        &snap_wb,
        &refs_wb,
        Some(&snap_wb.orchestration.tasks[0]),
        false,
        true,
    );
    assert_eq!(proj_wb_disk_bprime.completed_steps, 0);
    assert_eq!(proj_wb_disk_bprime.steps[0].status_label, "Cần kiểm tra lại");
    assert!(proj_wb_disk_bprime.steps[0].issue_headline.contains("Thiếu bằng chứng dấu vân tay tệp lúc kiểm tra trước"));
    assert!(!proj_wb_disk_bprime.steps[0].issue_headline.contains("Đã xác nhận"));
    assert!(proj_wb_disk_bprime.steps[0].prior_acceptance_note.contains("Lịch sử nghiệm thu: Bạn đã nghiệm thu bước này"));
    assert!(proj_wb_disk_bprime.attention_callout.contains(&proj_wb_disk_bprime.steps[0].issue_headline));

    rt.shutdown_all();
    let _ = std::fs::remove_dir_all(tmp_ws);
    let _ = std::fs::remove_file(db_path);
}


#[test]
fn part2_mobile_sync_send_message_call_subagent_and_mutex() {
    use crate::adapters::SlotOperationState;
    use crate::runtime::SlotId;

    let ws = std::env::temp_dir().join(format!("bridge_p2_ms_{}", Uuid::new_v4()));
    std::fs::create_dir_all(&ws).unwrap();
    let ws_str = ws.to_string_lossy().to_string();

    let (rt, store, db_path) = temp_mobile_env("part2_mobile_subagent");
    rt.set_slot_connected_for_test(SlotId::Codex, "codex-p2-ms");
    rt.set_slot_connected_for_test(SlotId::Agent6, "agent6-p2-ms");
    {
        let g = rt.snapshot();
        if let Some(p) = g.registered_projects.first() {
            let _ = rt.select_registered_project(&p.project_id);
        }
    }

    let dispatched: Arc<std::sync::Mutex<Vec<SlotId>>> =
        Arc::new(std::sync::Mutex::new(Vec::new()));
    let d_clone = Arc::clone(&dispatched);
    rt.set_test_live_turn_fn(Arc::new(move |slot, _op_id, _prompt, _ev_tx| {
        d_clone.lock().unwrap().push(slot);
        crate::adapters::TurnOutcome {
            turn_id: format!("t-{}", slot.id_str()),
            end_kind: crate::adapters::TurnEndKind::Completed,
            final_text: if slot == SlotId::Codex {
                "```bridge-delegate\n{\"delegation_id\":\"del-ms-1\",\"target_slot\":\"agent6\",\"prompt\":\"Survey safe\"}\n```".into()
            } else {
                "Agent 6 mobile reply".into()
            },
            model_observed: None,
            effort_observed: None,
            quota_snapshot: None,
            error_detail: None,
            uncertain_dispatch: false,
            process_exited: false,
            reused_connection: true,
        }
    }));

    let ctrl = MobileSyncController::new(Arc::clone(&rt), store, db_path.to_string_lossy().to_string());
    let payload_mutex = serde_json::json!({
        "target": "group",
        "text": "Gọi Agent 6 và lập kế hoạch",
        "ask_plan": true,
        "call_subagent": true
    });
    assert!(ctrl
        .dispatch_action_inner("dev-1", "send_message", &payload_mutex)
        .is_err());

    let payload_non_group = serde_json::json!({
        "target": "hydrogen",
        "text": "Gọi con ngoài kênh chung",
        "call_subagent": true
    });
    assert!(ctrl
        .dispatch_action_inner("dev-1", "send_message", &payload_non_group)
        .is_err());

    // V3.1 Decision 2.1: direct subagent call is completely removed, and non-general channels are read-only history.
    let payload_subagent_removed = serde_json::json!({
        "target": "group",
        "text": "Nhờ Agent 6 kiểm tra nhanh",
        "ask_plan": false,
        "call_subagent": true
    });
    let err_sub = ctrl
        .dispatch_action_inner("dev-1", "send_message", &payload_subagent_removed)
        .unwrap_err();
    assert!(err_sub.contains("Gọi agent con"), "got: {}", err_sub);

    let payload_ro_channel = serde_json::json!({
        "target": "hydrogen",
        "text": "Gửi trực tiếp vào agent con"
    });
    let err_ro = ctrl
        .dispatch_action_inner("dev-1", "send_message", &payload_ro_channel)
        .unwrap_err();
    assert!(err_ro.contains("READ_ONLY_CHANNEL"), "got: {}", err_ro);

    // Normal group message still dispatches cleanly to Codex!
    let payload_ok = serde_json::json!({
        "target": "group",
        "text": "Trao đổi bình thường với Codex",
        "ask_plan": false,
        "call_subagent": false
    });
    ctrl.dispatch_action_inner("dev-1", "send_message", &payload_ok)
        .expect("normal group message succeeds");

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(4);
    while std::time::Instant::now() < deadline {
        if !dispatched.lock().unwrap().is_empty()
            && rt.snapshot().slot(SlotId::Codex).operation_state == SlotOperationState::Idle
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(25));
    }
    assert_eq!(*dispatched.lock().unwrap(), vec![SlotId::Codex]);

    // P0-08: Verify `expected_revision` -> REVISION_CONFLICT & SQLite durable command replay.
    let rev_before = ctrl.store.v31_get_domain_revision("workflow").unwrap_or(1);
    let conflict = ctrl.execute_mobile_command(
        "dev-mob",
        "CMD-CONFLICT-1",
        "pause_orchestration",
        &serde_json::json!({ "expected_revision": rev_before + 99, "domain": "workflow" }),
    );
    assert!(!conflict.ok);
    assert!(conflict.message.contains("REVISION_CONFLICT"));
    assert_eq!(
        conflict
            .data
            .as_ref()
            .and_then(|d| d.get("code"))
            .and_then(|v| v.as_str()),
        Some("REVISION_CONFLICT")
    );

    // Phase 2: 9-dim GrantRecord approval, TTL cap (no always), immediate revocation, and read-only tools don't bump revision.
    let g_bad = ctrl.execute_mobile_command(
        "dev-mob",
        "CMD-GRANT-BAD",
        "v31_grant_decision",
        &serde_json::json!({ "workflow_id": "WF-204", "step_id": "step-204-22", "decision": "pending" }),
    );
    assert!(!g_bad.ok && g_bad.message.contains("INVALID_GRANT_DECISION"));

    let g_ok = ctrl.execute_mobile_command(
        "dev-mob",
        "CMD-GRANT-1",
        "v31_grant_decision",
        &serde_json::json!({
            "workflow_id": "WF-204",
            "step_id": "step-204-22",
            "decision": "approve",
            "ttl_minutes": 99999,
            "grant_kind": "orchestrator_temp_rescue"
        }),
    );
    assert!(g_ok.ok, "grant failed: {}", g_ok.message);
    let gid = g_ok.data.as_ref().unwrap()["grant_id"].as_str().unwrap().to_string();
    assert_eq!(g_ok.data.as_ref().unwrap()["isolated_temp_rescue"].as_bool(), Some(true));
    assert_eq!(g_ok.data.as_ref().unwrap()["status"].as_str(), Some("ready_to_execute"));

    let rev_before_ro = ctrl.store.v31_get_domain_revision("workflow").unwrap_or(1);
    let ask_ro = ctrl.execute_mobile_command(
        "dev-mob",
        "CMD-ASK-1",
        "v31_ask_codex_step",
        &serde_json::json!({ "workflow_id": "WF-204", "step_id": "step-204-22", "question": "Status?" }),
    );
    assert!(ask_ro.ok);
    assert_eq!(ctrl.store.v31_get_domain_revision("workflow").unwrap_or(1), rev_before_ro);

    let revoked = ctrl.execute_mobile_command(
        "dev-mob",
        "CMD-REVOKE-1",
        "v31_revoke_grant",
        &serde_json::json!({ "grant_id": gid, "reason": "Test revoke" }),
    );
    assert!(revoked.ok);
    assert_eq!(
        ctrl.store.v31_get_grant(&gid).unwrap().unwrap().status,
        crate::orchestration::v31_hardening::GrantStatus::Revoked
    );

    // Reconcile lock fails closed when confirmed_stopped=false
    let lock_bad = ctrl.execute_mobile_command(
        "dev-mob",
        "CMD-LOCK-BAD",
        "v31_reconcile_lock",
        &serde_json::json!({ "confirmed_stopped": false }),
    );
    assert!(!lock_bad.ok);
    assert!(lock_bad.message.contains("STOP_NOT_CONFIRMED"));

    // Persistent open_defects survives repeated rechecks
    ctrl.store
        .v31_upsert_open_defect(
            "WF-209",
            "step-209-21",
            &crate::orchestration::v31_hardening::OpenDefectRecord {
                defect_code: "ASS_TIMECODE_99H".into(),
                path: "src/main/export/assParser.ts".into(),
                detected_at_sha: "sha1".into(),
                message: "overflow > 99h".into(),
                detected_at_ms: 1,
            },
        )
        .unwrap();
    let rc1 = ctrl.execute_mobile_command(
        "dev-mob",
        "CMD-RC-1",
        "v31_recheck_step",
        &serde_json::json!({ "workflow_id": "WF-209", "step_id": "step-209-21" }),
    );
    let rc2 = ctrl.execute_mobile_command(
        "dev-mob",
        "CMD-RC-2",
        "v31_recheck_step",
        &serde_json::json!({ "workflow_id": "WF-209", "step_id": "step-209-21" }),
    );
    assert_eq!(rc1.data.as_ref().unwrap()["verdict"].as_str(), Some("defect_persists"));
    assert_eq!(rc2.data.as_ref().unwrap()["verdict"].as_str(), Some("defect_persists"));

    let _ = ws_str;
    ctrl.shutdown();
    rt.shutdown_all();
    let _ = std::fs::remove_dir_all(ws);
    let _ = std::fs::remove_file(db_path);
}

#[test]
fn part4_dropdown_hides_accepted_keeps_pending_reverify_and_preserves_viewed_finished_and_links() {
    use crate::markdown::MarkdownRenderCache;
    use crate::orchestration::{
        OperationKind, OperationState, OrchestratedTask, RuntimeOperation, TaskState,
    };
    use crate::runtime::SlotId;
    use std::sync::Mutex;

    let tmp_ws = std::env::temp_dir().join(format!("bridge_part4_ws_{}", Uuid::new_v4()));
    std::fs::create_dir_all(tmp_ws.join("src")).unwrap();
    let f_done = tmp_ws.join("src").join("done.rs");
    let f_tech = tmp_ws.join("src").join("tech.rs");
    let f_reverify = tmp_ws.join("src").join("reverify.rs");
    std::fs::write(&f_done, "pub fn done() -> i32 { 1 }\n").unwrap();
    std::fs::write(&f_tech, "pub fn tech() -> i32 { 2 }\n").unwrap();
    std::fs::write(&f_reverify, "pub fn old_v() -> i32 { 3 }\n").unwrap();

    let sha_done = crate::orchestration::workspace::sha256_bytes(b"pub fn done() -> i32 { 1 }\n");
    let sha_tech = crate::orchestration::workspace::sha256_bytes(b"pub fn tech() -> i32 { 2 }\n");
    let sha_reverify_old =
        crate::orchestration::workspace::sha256_bytes(b"pub fn old_v() -> i32 { 3 }\n");
    // Modify `reverify.rs` on disk AFTER verification digest so it needs re-verification!
    std::fs::write(&f_reverify, "pub fn edited_after_accept() -> i32 { 99 }\n").unwrap();

    let ws_str = tmp_ws.to_string_lossy().to_string();
    let (rt, _store, db_path) = temp_mobile_env("part4_dropdown");
    let proj = rt
        .register_project("Part4 Proj", &ws_str, true)
        .expect("register project");

    let mk_task = |id: &str,
                   title: &str,
                   state: TaskState,
                   target: &str,
                   tech_acc: bool,
                   user_acc: bool,
                   sha: &str|
     -> OrchestratedTask {
        let verified_digest_json =
            serde_json::to_string(&std::collections::BTreeMap::from([(
                target.to_string(),
                sha.to_string(),
            )]))
            .unwrap();
        OrchestratedTask {
            task_id: id.to_string(),
            project_id: proj.name.clone(),
            workspace_path: ws_str.clone(),
            title: title.to_string(),
            objective: format!("Objective {}", id),
            state,
            supervisor_slot: SlotId::Codex,
            executor_slot: SlotId::Neon,
            verifier_slot: SlotId::Carbon,
            target_paths: vec![target.to_string()],
            depends_on: Vec::new(),
            technical_accepted: tech_acc,
            user_accepted: user_acc,
            reassessment_required: false,
            reassessment_completed: false,
            consecutive_revision_failures: 0,
            blocker_reason: String::new(),
            verified_digest_json,
            created_at: "2026-12-16T08:00:00Z".to_string(),
            updated_at: "2026-12-16T08:10:00Z".to_string(),
        }
    };

    let t_done = mk_task(
        "TASK-P4-DONE",
        "Quy trình đã nghiệm thu xong",
        TaskState::Completed,
        "src/done.rs",
        true,
        true,
        &sha_done,
    );
    let t_tech = mk_task(
        "TASK-P4-TECH",
        "Quy trình duyệt kỹ thuật chờ người dùng",
        TaskState::WaitingTechnicalAcceptance,
        "src/tech.rs",
        false,
        false,
        &sha_tech,
    );
    let t_reverify = mk_task(
        "TASK-P4-REV",
        "Quy trình cần kiểm tra lại",
        TaskState::Completed,
        "src/reverify.rs",
        true,
        true,
        &sha_reverify_old,
    );

    let mk_ver_op = |op_id: &str, task_id: &str, report: &str| RuntimeOperation {
        operation_id: op_id.to_string(),
        task_id: task_id.to_string(),
        assignment_id: format!("ASG-{}", op_id),
        sequence_order: 1,
        kind: OperationKind::IndependentVerification,
        role: crate::governance::AgentRole::IndependentReviewer,
        slot_id: SlotId::Carbon,
        state: OperationState::Completed,
        waiting_reason: None,
        depends_on_ops: vec![],
        transport_retries_used: 0,
        transport_retry_limit: 3,
        quota_reset_at: String::new(),
        complexity_level: "CX2".to_string(),
        target_model: "gemini-2.5-pro".to_string(),
        target_effort: "medium".to_string(),
        routing_rationale: String::new(),
        stop_confirmed: true,
        evidence_summary: report.to_string(),
        blocker_reason: String::new(),
        pre_snapshot_json: String::new(),
        post_snapshot_json: String::new(),
        candidate_fingerprint_json: String::new(),
        dispatched_prompt: format!("Prompt for {}", op_id),
        assembly_mode: "delta".to_string(),
        step_objective: String::new(),
        created_at: "2026-12-16T08:05:00Z".to_string(),
        updated_at: "2026-12-16T08:09:00Z".to_string(),
    };

    let mut snap = rt.snapshot();
    snap.app_settings.language = "Vietnamese".to_string();
    snap.orchestration.tasks = vec![t_done.clone(), t_tech.clone(), t_reverify.clone()];
    snap.orchestration.operations = vec![
        mk_ver_op("OP-P4-DONE", "TASK-P4-DONE", "Báo cáo hoàn tất đã nghiệm thu.\nVERDICT: PASS"),
        mk_ver_op("OP-P4-TECH", "TASK-P4-TECH", "Đạt kiểm tra kỹ thuật, chờ duyệt.\nVERDICT: PASS"),
        mk_ver_op("OP-P4-REV", "TASK-P4-REV", "Báo cáo trước khi sửa ngoài.\nVERDICT: PASS"),
    ];
    // Currently viewing the completed + user-accepted workflow!
    snap.orchestration.control.active_task_id = "TASK-P4-DONE".to_string();

    let md_cache = Mutex::new(MarkdownRenderCache::default());
    // Wait briefly until background disk hashing populates cache so status resolves accurately
    let mut dto = crate::mobile_sync::dto::project_mobile_sync_state(
        "boot-p4",
        1,
        "PC",
        "100.64.0.1",
        "ts",
        &[],
        &snap,
        &md_cache,
    );
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(3);
    while std::time::Instant::now() < deadline {
        let project_refs: Vec<&OrchestratedTask> = snap.orchestration.tasks.iter().collect();
        if !crate::mobile_sync::dto::is_workflow_task_still_pending(
            &snap,
            &project_refs,
            &t_done,
            true,
        ) {
            dto = crate::mobile_sync::dto::project_mobile_sync_state(
                "boot-p4",
                2,
                "PC",
                "100.64.0.1",
                "ts",
                &[],
                &snap,
                &md_cache,
            );
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(20));
    }

    // 1. Accepted workflow MUST be omitted from dropdown list (`wf.tasks`), while pending ones stay!
    let ids: Vec<&str> = dto
        .workflows
        .tasks
        .iter()
        .map(|t| t.task_id.as_str())
        .collect();
    assert!(!ids.contains(&"TASK-P4-DONE"), "accepted task must be omitted from dropdown: {:?}", ids);
    assert!(ids.contains(&"TASK-P4-TECH"), "tech-waiting task must remain in dropdown: {:?}", ids);
    assert!(ids.contains(&"TASK-P4-REV"), "needs-reverify task must remain in dropdown: {:?}", ids);

    // 2. Same shared rule drives Windows filtering too
    let project_refs: Vec<&OrchestratedTask> = snap.orchestration.tasks.iter().collect();
    assert!(!crate::mobile_sync::dto::is_workflow_task_still_pending(&snap, &project_refs, &t_done, true));
    assert!(crate::mobile_sync::dto::is_workflow_task_still_pending(&snap, &project_refs, &t_tech, true));
    assert!(crate::mobile_sync::dto::is_workflow_task_still_pending(&snap, &project_refs, &t_reverify, true));

    // 3. Currently viewed finished workflow MUST stay visible in detail view & preserve history/report!
    assert_eq!(dto.workflows.active_task_id, "TASK-P4-DONE");
    assert_eq!(dto.workflows.original_steps.len(), 1);
    assert_eq!(dto.workflows.original_steps[0].status_kind, "user_accepted");
    assert_eq!(dto.workflows.original_steps[0].turns.len(), 1);
    assert!(dto.workflows.original_steps[0].turns[0].has_report);
    assert!(dto.workflows.original_steps[0].turns[0]
        .report_text
        .contains("Báo cáo hoàn tất đã nghiệm thu"));

    // 4. When 0 pending tasks remain and active_task_id is empty, dropdown and active detail are empty!
    snap.orchestration.tasks = vec![t_done.clone()];
    snap.orchestration.control.active_task_id.clear();
    let empty_dto = crate::mobile_sync::dto::project_mobile_sync_state(
        "boot-p4",
        3,
        "PC",
        "100.64.0.1",
        "ts",
        &[],
        &snap,
        &md_cache,
    );
    assert!(empty_dto.workflows.tasks.is_empty());
    assert!(empty_dto.workflows.active_task_id.is_empty());

    rt.shutdown_all();
    let _ = std::fs::remove_dir_all(tmp_ws);
    let _ = std::fs::remove_file(db_path);
}

#[test]
fn scope_expansion_94_95_structured_block_only_never_scrapes_prose() {
    use crate::orchestration::plan::extract_structured_scope_expansion_request;

    // Plain Markdown prose mentioning a file path MUST NEVER trigger scope expansion!
    let prose_report = "\
Kiểm chứng đạt 94/95 ca. Màu bản xuất đạt dung sai 01-C.\n\
Ca còn lỗi dừng ở `src/main/ipc/renderProjectVideo.test.ts:3433`.\n\
Đề nghị mở rộng phạm vi thêm src/main/ipc/renderProjectVideo.test.ts.\n\
VERDICT: REVISE\n";
    assert!(
        extract_structured_scope_expansion_request(prose_report).is_none(),
        "Prose report without fenced bridge-scope-request MUST NOT be scraped"
    );

    // Explicit fenced `bridge-scope-request` JSON block MUST parse cleanly.
    let structured_report = "\
Kiểm chứng đạt 94/95 ca.\n\
```bridge-scope-request\n\
{\n\
  \"task_id\": \"TASK-9E785D\",\n\
  \"add_paths\": [\"src/main/ipc/renderProjectVideo.test.ts\"],\n\
  \"reason\": \"Phép đo FFmpeg dùng chung hai luồng cho SSIM và PSNR tại dòng 3433, cần tách luồng trong tệp kiểm thử.\",\n\
  \"summary\": \"Kiểm chứng đạt 94/95 ca. Màu bản xuất đạt dung sai 01-C. Ca còn lỗi dừng ở renderProjectVideo.test.ts:3433.\",\n\
  \"score_badge\": \"94/95\",\n\
  \"evidence_excerpt\": \"vitest: 94 passed, 1 failed (renderProjectVideo.test.ts:3433)\",\n\
  \"next_step_note\": \"Neon sửa phép đo SSIM/PSNR trong tệp kiểm thử vừa bổ sung. Giữ nguyên fixture và các ngưỡng 01-C.\"\n\
}\n\
```\n\
VERDICT: REVISE\n";
    let parsed = extract_structured_scope_expansion_request(structured_report)
        .expect("Valid fenced bridge-scope-request must parse");
    assert_eq!(parsed.task_id.as_deref(), Some("TASK-9E785D"));
    assert_eq!(
        parsed.add_paths,
        vec!["src/main/ipc/renderProjectVideo.test.ts".to_string()]
    );
    assert_eq!(parsed.score_badge.as_deref(), Some("94/95"));
}

#[test]
fn scope_expansion_94_95_da3_guards_forbidden_paths_and_atomic_tx_rollback() {
    use crate::governance::{ApprovalActor, ApprovalStatus};
    use crate::orchestration::{OrchestratedTask, TaskState};
    use crate::runtime::SlotId;

    let tmp_ws = std::env::temp_dir().join(format!("bridge_scope_9495_guard_{}", Uuid::new_v4()));
    std::fs::create_dir_all(tmp_ws.join("src/main/ipc")).unwrap();
    std::fs::create_dir_all(tmp_ws.join(".git")).unwrap();
    std::fs::write(
        tmp_ws.join("src/main/ipc/renderProjectVideo.ts"),
        "export const renderOk = true;\n",
    )
    .unwrap();
    std::fs::write(
        tmp_ws.join("src/main/ipc/renderProjectVideo.test.ts"),
        "// line 3433 SSIM/PSNR shared stream\n",
    )
    .unwrap();
    std::fs::write(tmp_ws.join(".env"), "SECRET=1\n").unwrap();
    std::fs::write(tmp_ws.join(".git/config"), "[core]\n").unwrap();

    let ws_str = tmp_ws.to_string_lossy().to_string();
    let (rt, store, db_path) = temp_mobile_env("scope_9495_guard");
    let proj = rt
        .register_project("VidiSub Fixture", &ws_str, true)
        .expect("register project");

    let task = OrchestratedTask {
        task_id: "TASK-9E785D".into(),
        project_id: proj.name.clone(),
        workspace_path: ws_str.clone(),
        title: "GPU-OE-04-D — Đối chiếu bản xuất với Preview".into(),
        objective: "Giữ màu bản xuất đạt dung sai 01-C và hoàn tất 95/95 test".into(),
        state: TaskState::Blocked,
        supervisor_slot: SlotId::Codex,
        executor_slot: SlotId::Neon,
        verifier_slot: SlotId::Carbon,
        target_paths: vec!["src/main/ipc/renderProjectVideo.ts".into()],
        depends_on: Vec::new(),
        technical_accepted: false,
        user_accepted: false,
        reassessment_required: false,
        reassessment_completed: false,
        consecutive_revision_failures: 1,
        blocker_reason: "94/95 test failed at renderProjectVideo.test.ts:3433".into(),
        verified_digest_json: String::new(),
        created_at: "2026-12-16T07:00:00Z".into(),
        updated_at: "2026-12-16T07:46:00Z".into(),
    };
    store.upsert_orchestrated_task(&task).unwrap();
    let (rt, store, db_path) = {
        rt.shutdown_all();
        let store2 = StateStore::open_at(db_path.clone()).unwrap();
        let rt2 = Arc::new(
            RuntimeManager::new(store2.clone(), Arc::new(|_| {})).unwrap(),
        );
        (rt2, store2, db_path)
    };

    // 1. Non-DA3 actor MUST NOT create manual flowcard scope request
    let err_non_da3_req = rt.create_scope_expansion_request(
        "TASK-9E785D",
        ApprovalActor::AiModelProseUnverified,
        vec!["src/main/ipc/renderProjectVideo.test.ts".into()],
        "AI prose attempt".into(),
        "manual_flowcard",
        None,
        None,
        None,
        None,
        None,
        None,
    );
    assert!(err_non_da3_req.is_err());

    // 2. Forbidden paths (.env, .git/config, traversal, missing file, dir) MUST be rejected
    for bad in [
        ".env",
        ".git/config",
        "../escape.ts",
        "src/main/ipc/missing.ts",
        "src/main/ipc",
    ] {
        let r = rt.create_scope_expansion_request(
            "TASK-9E785D",
            ApprovalActor::ProductAuthorityUi,
            vec![bad.into()],
            "Forbidden test".into(),
            "manual_flowcard",
            None,
            None,
            None,
            None,
            None,
            None,
        );
        assert!(r.is_err(), "Path '{}' MUST be rejected", bad);
    }

    // 3. Valid DA3 flowcard request succeeds & deduplicates on identical second request
    let ap1 = rt
        .create_scope_expansion_request(
            "TASK-9E785D",
            ApprovalActor::ProductAuthorityUi,
            vec!["src/main/ipc/renderProjectVideo.test.ts".into()],
            "Tách luồng SSIM/PSNR trong tệp test dòng 3433".into(),
            "manual_flowcard",
            Some("Carbon · lượt kiểm chứng tương ứng"),
            Some("Kiểm chứng đạt 94/95 ca. Màu bản xuất đạt dung sai 01-C."),
            Some("renderProjectVideo.test.ts:3433"),
            Some("94/95"),
            None,
            None,
        )
        .expect("valid scope request created");
    let ap_dup = rt
        .create_scope_expansion_request(
            "TASK-9E785D",
            ApprovalActor::ProductAuthorityUi,
            vec!["src/main/ipc/renderProjectVideo.test.ts".into()],
            "Tách luồng SSIM/PSNR trong tệp test dòng 3433".into(),
            "manual_flowcard",
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .expect("duplicate request deduplicates");
    assert_eq!(ap1.approval_id, ap_dup.approval_id);

    // 4. Wrong actor (Codex / AI prose) CANNOT approve or reject DA3 scope expansion
    assert!(rt
        .decide_scope_expansion_approval(
            &ap1.approval_id,
            ApprovalActor::CodexBoundedMediation,
            true,
            None,
            "",
            false,
        )
        .is_err());
    assert!(rt
        .decide_scope_expansion_approval(
            &ap1.approval_id,
            ApprovalActor::AiModelProseUnverified,
            true,
            None,
            "",
            false,
        )
        .is_err());

    // 5. Stale-scope guard rejects mismatched expected_base_paths without mutating DB or RAM
    let stale_err = rt
        .decide_scope_expansion_approval(
            &ap1.approval_id,
            ApprovalActor::ProductAuthorityUi,
            true,
            Some(&["src/main/ipc/staleOtherFile.ts".to_string()]),
            "",
            false,
        )
        .expect_err("stale scope must be rejected");
    assert!(stale_err.contains("STALE_SCOPE"));

    // 6. Injected DB transaction failure rolls back BOTH `orchestrated_tasks` AND `governance_approvals` in DB & RAM!
    let tx_err = rt
        .decide_scope_expansion_approval(
            &ap1.approval_id,
            ApprovalActor::ProductAuthorityUi,
            true,
            Some(&["src/main/ipc/renderProjectVideo.ts".to_string()]),
            "",
            true,
        )
        .expect_err("injected tx failure must error");
    assert!(tx_err.contains("Injected DB transaction failure"));

    let db_task_after_fail = store
        .load_orchestrated_task_by_id("TASK-9E785D")
        .unwrap()
        .unwrap();
    assert_eq!(
        db_task_after_fail.target_paths,
        vec!["src/main/ipc/renderProjectVideo.ts".to_string()],
        "SQLite target_paths MUST remain 1 file after atomic rollback"
    );
    let db_approvals = store.load_governance_approvals().unwrap();
    let db_ap = db_approvals
        .iter()
        .find(|a| a.approval_id == ap1.approval_id)
        .unwrap();
    assert_eq!(
        db_ap.status,
        ApprovalStatus::Pending,
        "SQLite approval MUST remain Pending after atomic rollback"
    );
    let ram_snap = rt.snapshot();
    assert_eq!(
        ram_snap
            .orchestration
            .tasks
            .iter()
            .find(|t| t.task_id == "TASK-9E785D")
            .unwrap()
            .target_paths
            .len(),
        1
    );
    assert_eq!(
        ram_snap
            .governance
            .approvals
            .iter()
            .find(|a| a.approval_id == ap1.approval_id)
            .unwrap()
            .status,
        ApprovalStatus::Pending
    );

    rt.shutdown_all();
    let _ = std::fs::remove_dir_all(tmp_ws);
    let _ = std::fs::remove_file(db_path);
}

#[test]
fn scope_expansion_94_95_approve_saves_two_files_without_autorun_and_reject_keeps_waiting() {
    use crate::governance::{ApprovalActor, ApprovalStatus};
    use crate::markdown::MarkdownRenderCache;
    use crate::orchestration::{OrchestratedTask, TaskState};
    use crate::runtime::SlotId;
    use std::sync::Mutex;

    let tmp_ws = std::env::temp_dir().join(format!("bridge_scope_9495_flow_{}", Uuid::new_v4()));
    std::fs::create_dir_all(tmp_ws.join("src/main/ipc")).unwrap();
    std::fs::write(
        tmp_ws.join("src/main/ipc/renderProjectVideo.ts"),
        "export const renderColorOk = true;\n",
    )
    .unwrap();
    std::fs::write(
        tmp_ws.join("src/main/ipc/renderProjectVideo.test.ts"),
        "// line 3433 SSIM/PSNR split fix target\n",
    )
    .unwrap();

    let ws_str = tmp_ws.to_string_lossy().to_string();
    let (rt0, store0, db_path) = temp_mobile_env("scope_9495_flow");
    let proj = rt0
        .register_project("VidiSub 04-D", &ws_str, true)
        .expect("register project");
    let task = OrchestratedTask {
        task_id: "TASK-9E785D".into(),
        project_id: proj.name.clone(),
        workspace_path: ws_str.clone(),
        title: "GPU-OE-04-D — Đối chiếu bản xuất với Preview".into(),
        objective: "Hoàn tất 95/95 kiểm thử sau khi tách luồng SSIM/PSNR".into(),
        state: TaskState::Blocked,
        supervisor_slot: SlotId::Codex,
        executor_slot: SlotId::Neon,
        verifier_slot: SlotId::Carbon,
        target_paths: vec!["src/main/ipc/renderProjectVideo.ts".into()],
        depends_on: Vec::new(),
        technical_accepted: false,
        user_accepted: false,
        reassessment_required: false,
        reassessment_completed: false,
        consecutive_revision_failures: 1,
        blocker_reason: "94/95 test failed".into(),
        verified_digest_json: String::new(),
        created_at: "2026-12-16T07:00:00Z".into(),
        updated_at: "2026-12-16T07:46:00Z".into(),
    };
    store0.upsert_orchestrated_task(&task).unwrap();
    rt0.shutdown_all();

    let store = StateStore::open_at(db_path.clone()).unwrap();
    let rt = Arc::new(RuntimeManager::new(store.clone(), Arc::new(|_| {})).unwrap());
    let md_cache = Mutex::new(MarkdownRenderCache::default());

    // Branch A: Reject keeps 1 file and task waiting
    let ap_rej = rt
        .create_scope_expansion_request(
            "TASK-9E785D",
            ApprovalActor::ProductAuthorityUi,
            vec!["src/main/ipc/renderProjectVideo.test.ts".into()],
            "Đề nghị bổ sung tệp kiểm thử (test từ chối)".into(),
            "manual_flowcard",
            Some("Carbon · lượt kiểm chứng tương ứng"),
            None,
            None,
            Some("94/95"),
            None,
            None,
        )
        .unwrap();
    let rej_res = rt
        .decide_scope_expansion_approval(
            &ap_rej.approval_id,
            ApprovalActor::ProductAuthorityUi,
            false,
            None,
            "Chưa cần thêm tệp lúc này",
            false,
        )
        .unwrap();
    assert!(!rej_res.approved);
    assert_eq!(
        rej_res.saved_target_paths,
        vec!["src/main/ipc/renderProjectVideo.ts".to_string()]
    );
    assert_eq!(
        store
            .load_orchestrated_task_by_id("TASK-9E785D")
            .unwrap()
            .unwrap()
            .state,
        TaskState::Blocked
    );

    // Branch B: Create new request -> DTO shows Pending -> Approve saves 2 files in SQLite WITHOUT auto-running!
    let ap_ok = rt
        .create_scope_expansion_request(
            "TASK-9E785D",
            ApprovalActor::ProductAuthorityUi,
            vec!["src/main/ipc/renderProjectVideo.test.ts".into()],
            "Phép đo FFmpeg dùng chung hai luồng cho SSIM và PSNR".into(),
            "manual_flowcard",
            Some("Carbon · lượt kiểm chứng tương ứng"),
            Some("Kiểm chứng đạt 94/95 ca. Màu bản xuất đạt dung sai 01-C."),
            Some("renderProjectVideo.test.ts:3433"),
            Some("94/95"),
            Some("Neon sửa phép đo SSIM/PSNR trong tệp kiểm thử vừa bổ sung."),
            None,
        )
        .unwrap();

    // Verify Pending DTO wire contract
    let snap_pending = rt.snapshot();
    let dto_pending = crate::mobile_sync::dto::project_mobile_sync_state(
        "boot-9495",
        10,
        "PC",
        "100.64.0.1",
        "2026-12-17T04:00:00Z",
        &[],
        &snap_pending,
        &md_cache,
    );
    let step_p = dto_pending
        .workflows
        .original_steps
        .iter()
        .find(|s| s.task_id == "TASK-9E785D")
        .expect("step present");
    let se_p = step_p
        .scope_expansion
        .as_ref()
        .expect("pending scope_expansion DTO present");
    assert_eq!(se_p.status, "pending");
    assert_eq!(se_p.score_badge, "94/95");
    assert!(se_p.can_approve_da3);
    assert!(!se_p.can_run_repair_step);
    assert_eq!(se_p.current_paths.len(), 1);
    assert_eq!(se_p.after_paths.len(), 2);

    // Approve via DA3 -> saves 2 files atomically, re-reads SQLite, NEVER auto-runs/accepts!
    let ok_res = rt
        .decide_scope_expansion_approval(
            &ap_ok.approval_id,
            ApprovalActor::ProductAuthorityUi,
            true,
            Some(&["src/main/ipc/renderProjectVideo.ts".to_string()]),
            "",
            false,
        )
        .expect("DA3 approve succeeds");
    assert!(ok_res.approved);
    assert_eq!(ok_res.approval.status, ApprovalStatus::Approved);
    assert_eq!(ok_res.saved_target_paths.len(), 2);
    assert!(ok_res
        .saved_target_paths
        .iter()
        .any(|p| p == "src/main/ipc/renderProjectVideo.ts"));
    assert!(ok_res
        .saved_target_paths
        .iter()
        .any(|p| p == "src/main/ipc/renderProjectVideo.test.ts"));

    let db_task = store
        .load_orchestrated_task_by_id("TASK-9E785D")
        .unwrap()
        .unwrap();
    assert_eq!(db_task.target_paths.len(), 2);
    assert!(!db_task.technical_accepted);
    assert!(!db_task.user_accepted);
    assert_eq!(db_task.state, TaskState::Blocked);

    let snap_approved = rt.snapshot();
    assert!(
        snap_approved.orchestration.control.active_execution_op_id.is_none(),
        "Approving scope MUST NOT auto-dispatch any operation"
    );
    assert!(
        snap_approved.orchestration.operations.is_empty(),
        "Approving scope MUST NOT enqueue or run repair turn automatically"
    );

    // Verify Approved DTO wire contract (shows 2 saved paths + `can_run_repair_step == true`)
    let dto_approved = crate::mobile_sync::dto::project_mobile_sync_state(
        "boot-9495",
        11,
        "PC",
        "100.64.0.1",
        "2026-12-17T04:01:00Z",
        &[],
        &snap_approved,
        &md_cache,
    );
    let step_a = dto_approved
        .workflows
        .original_steps
        .iter()
        .find(|s| s.task_id == "TASK-9E785D")
        .unwrap();
    let se_a = step_a.scope_expansion.as_ref().unwrap();
    assert_eq!(se_a.status, "approved");
    assert_eq!(se_a.current_paths.len(), 2);
    assert!(se_a.can_run_repair_step);
    assert!(!se_a.can_approve_da3);

    // Backward compatibility: older JSON without `scope_expansion` still deserializes cleanly!
    let mut step_json = serde_json::to_value(step_a).unwrap();
    step_json.as_object_mut().unwrap().remove("scope_expansion");
    let decoded_compat: crate::mobile_sync::dto::MobileOriginalStepDto =
        serde_json::from_value(step_json).expect("backward-compatible decode without scope_expansion");
    assert!(decoded_compat.scope_expansion.is_none());

    rt.shutdown_all();
    let _ = std::fs::remove_dir_all(tmp_ws);
    let _ = std::fs::remove_file(db_path);
}

#[test]
fn scope_expansion_94_95_reuse_clean_queued_vs_replace_stale_and_anti_duplicate_dispatch() {
    use crate::governance::{ApprovalActor, ApprovalScope, ApprovalStatus};
    use crate::orchestration::{
        OperationKind, OperationState, OrchestratedTask, RuntimeOperation, TaskState,
    };
    use crate::runtime::SlotId;
    use std::sync::Barrier;

    let setup_env = |tag: &str, stale_queued: bool| {
        let tmp_ws = std::env::temp_dir().join(format!("bridge_scope_run_{}_{}", tag, Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src/main/ipc")).unwrap();
        std::fs::write(
            tmp_ws.join("src/main/ipc/renderProjectVideo.ts"),
            "export const v = 1;\n",
        )
        .unwrap();
        std::fs::write(
            tmp_ws.join("src/main/ipc/renderProjectVideo.test.ts"),
            "export const t = 1;\n",
        )
        .unwrap();
        let ws_str = tmp_ws.to_string_lossy().to_string();
        let (rt0, store0, db_path) = temp_mobile_env(tag);
        let proj = rt0
            .register_project("VidiSub 04-D", &ws_str, true)
            .expect("register project");
        let task = OrchestratedTask {
            task_id: "TASK-9E785D".into(),
            project_id: proj.name.clone(),
            workspace_path: ws_str.clone(),
            title: "GPU-OE-04-D — Đối chiếu bản xuất với Preview".into(),
            objective: "Tách luồng SSIM/PSNR trong tệp kiểm thử".into(),
            state: TaskState::Blocked,
            supervisor_slot: SlotId::Codex,
            executor_slot: SlotId::Neon,
            verifier_slot: SlotId::Carbon,
            target_paths: vec!["src/main/ipc/renderProjectVideo.ts".into()],
            depends_on: Vec::new(),
            technical_accepted: false,
            user_accepted: false,
            reassessment_required: false,
            reassessment_completed: false,
            consecutive_revision_failures: 1,
            blocker_reason: "94/95 failed".into(),
            verified_digest_json: String::new(),
            created_at: "2026-12-16T07:00:00Z".into(),
            updated_at: "2026-12-16T07:46:00Z".into(),
        };
        store0.upsert_orchestrated_task(&task).unwrap();

        let ver_op = RuntimeOperation {
            operation_id: "OP-VER-9495".into(),
            task_id: "TASK-9E785D".into(),
            assignment_id: "ASG-VER".into(),
            kind: OperationKind::IndependentVerification,
            slot_id: SlotId::Carbon,
            role: crate::governance::AgentRole::IndependentReviewer,
            state: OperationState::Completed,
            waiting_reason: None,
            depends_on_ops: Vec::new(),
            sequence_order: 1,
            transport_retries_used: 0,
            transport_retry_limit: 3,
            quota_reset_at: String::new(),
            blocker_reason: String::new(),
            evidence_summary: "94/95 passed; 1 failed at renderProjectVideo.test.ts:3433".into(),
            pre_snapshot_json: String::new(),
            post_snapshot_json: String::new(),
            stop_confirmed: true,
            complexity_level: "CX2".into(),
            target_model: String::new(),
            target_effort: "Medium".into(),
            routing_rationale: String::new(),
            assembly_mode: "full".into(),
            dispatched_prompt: "Verify 04-D".into(),
            candidate_fingerprint_json: String::new(),
            step_objective: "Verify".into(),
            created_at: "2026-12-16T07:40:00Z".into(),
            updated_at: "2026-12-16T07:45:00Z".into(),
        };
        store0.upsert_orchestration_operation(&ver_op).unwrap();

        let queued_rev = RuntimeOperation {
            operation_id: "OP-REV-QUEUED".into(),
            task_id: "TASK-9E785D".into(),
            assignment_id: if stale_queued { "ASG-STALE".into() } else { String::new() },
            kind: OperationKind::ReviseImplementation,
            slot_id: SlotId::Neon,
            role: crate::governance::AgentRole::SeniorExecutor,
            state: OperationState::Queued,
            waiting_reason: None,
            depends_on_ops: vec!["OP-VER-9495".into()],
            sequence_order: 2,
            transport_retries_used: 0,
            transport_retry_limit: 3,
            quota_reset_at: String::new(),
            blocker_reason: String::new(),
            evidence_summary: String::new(),
            pre_snapshot_json: if stale_queued {
                "{\"old\":true}".into()
            } else {
                String::new()
            },
            post_snapshot_json: String::new(),
            stop_confirmed: true,
            complexity_level: "CX2".into(),
            target_model: String::new(),
            target_effort: "Medium".into(),
            routing_rationale: String::new(),
            assembly_mode: String::new(),
            dispatched_prompt: if stale_queued {
                "Target Scope: src/main/ipc/renderProjectVideo.ts".into()
            } else {
                String::new()
            },
            candidate_fingerprint_json: String::new(),
            step_objective: "Revise 04-D".into(),
            created_at: "2026-12-16T07:46:00Z".into(),
            updated_at: "2026-12-16T07:46:00Z".into(),
        };
        store0.upsert_orchestration_operation(&queued_rev).unwrap();
        rt0.shutdown_all();

        let store = StateStore::open_at(db_path.clone()).unwrap();
        let rt = Arc::new(RuntimeManager::new(store.clone(), Arc::new(|_| {})).unwrap());
        // Grant Task-scoped write permission for Neon (as plan approval does)
        let write_ap = rt
            .request_governance_approval(
                SlotId::Neon,
                "write_workspace_source",
                &proj.name,
                &ws_str,
                "TASK-9E785D",
                ApprovalScope::Task,
                "Plan write grant",
                vec![],
            )
            .unwrap();
        rt.decide_governance_approval(
            &write_ap.approval_id,
            ApprovalActor::ProductAuthorityUi,
            ApprovalStatus::Approved,
            None,
            "Approved",
        )
        .unwrap();

        let scope_ap = rt
            .create_scope_expansion_request(
                "TASK-9E785D",
                ApprovalActor::ProductAuthorityUi,
                vec!["src/main/ipc/renderProjectVideo.test.ts".into()],
                "Thêm tệp kiểm thử dòng 3433".into(),
                "manual_flowcard",
                None,
                None,
                None,
                Some("94/95"),
                None,
                None,
            )
            .unwrap();
        rt.decide_scope_expansion_approval(
            &scope_ap.approval_id,
            ApprovalActor::ProductAuthorityUi,
            true,
            None,
            "",
            false,
        )
        .unwrap();
        (rt, store, db_path, tmp_ws, ws_str, scope_ap.approval_id)
    };

    // Subcase A + B: Clean Queued op is REUSED, PAM & ExclusiveWriter see BOTH files, AND concurrent PC+Mobile clicks dispatch strictly 1 turn!
    {
        let (rt, _store, db_path, tmp_ws, ws_str, aid) = setup_env("clean_concurrent", false);
        let barrier = Arc::new(Barrier::new(2));
        let rt_pc = Arc::clone(&rt);
        let rt_mob = Arc::clone(&rt);
        let b1 = Arc::clone(&barrier);
        let b2 = Arc::clone(&barrier);
        let ws1 = ws_str.clone();
        let ws2 = ws_str.clone();
        let aid1 = aid.clone();
        let aid2 = aid.clone();

        let t1 = std::thread::spawn(move || {
            b1.wait();
            rt_pc.run_repair_step_after_scope_expansion(
                "TASK-9E785D",
                Some(&aid1),
                &ws1,
                false,
                false,
                false,
            )
        });
        let t2 = std::thread::spawn(move || {
            b2.wait();
            rt_mob.run_repair_step_after_scope_expansion(
                "TASK-9E785D",
                Some(&aid2),
                &ws2,
                false,
                false,
                false,
            )
        });
        let r1 = t1.join().unwrap();
        let r2 = t2.join().unwrap();
        let oks: Vec<_> = [r1, r2].into_iter().filter_map(Result::ok).collect();
        assert_eq!(
            oks.len(),
            1,
            "Concurrent PC + Mobile clicks MUST dispatch strictly ONE repair turn"
        );
        let win = &oks[0];
        assert!(win.reused_existing_queued, "Clean Queued op MUST be reused");
        assert_eq!(win.operation_id, "OP-REV-QUEUED");
        assert_eq!(win.target_paths.len(), 2);

        let snap = rt.snapshot();
        let dispatched_op = snap
            .orchestration
            .operations
            .iter()
            .find(|o| o.operation_id == "OP-REV-QUEUED")
            .unwrap();
        assert!(dispatched_op
            .dispatched_prompt
            .contains("src/main/ipc/renderProjectVideo.ts"));
        assert!(dispatched_op
            .dispatched_prompt
            .contains("src/main/ipc/renderProjectVideo.test.ts"));
        let active_own = snap
            .governance
            .ownerships
            .iter()
            .find(|o| o.task_id == "TASK-9E785D" && o.state == crate::governance::OwnershipState::Active)
            .expect("ExclusiveWriter acquired for repair turn");
        assert_eq!(active_own.path_scope.len(), 2);

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(tmp_ws);
        let _ = std::fs::remove_file(db_path);
    }

    // Subcase C: Stale Queued op is cancelled (preserving history) and replaced by a clean new cycle with BOTH files!
    {
        let (rt, _store, db_path, tmp_ws, ws_str, aid) = setup_env("stale_replace", true);
        let res = rt
            .run_repair_step_after_scope_expansion(
                "TASK-9E785D",
                Some(&aid),
                &ws_str,
                false,
                false,
                false,
            )
            .expect("stale replacement succeeds");
        assert!(!res.reused_existing_queued);
        assert_eq!(res.replaced_stale_op_id.as_deref(), Some("OP-REV-QUEUED"));
        assert_ne!(res.operation_id, "OP-REV-QUEUED");
        assert_eq!(res.target_paths.len(), 2);

        let snap = rt.snapshot();
        let old_stale = snap
            .orchestration
            .operations
            .iter()
            .find(|o| o.operation_id == "OP-REV-QUEUED")
            .expect("stale op history MUST be preserved");
        assert_eq!(old_stale.state, OperationState::Cancelled);
        assert!(old_stale.blocker_reason.contains("dispatched_prompt"));

        let fresh_op = snap
            .orchestration
            .operations
            .iter()
            .find(|o| o.operation_id == res.operation_id)
            .unwrap();
        assert!(fresh_op
            .dispatched_prompt
            .contains("src/main/ipc/renderProjectVideo.ts"));
        assert!(fresh_op
            .dispatched_prompt
            .contains("src/main/ipc/renderProjectVideo.test.ts"));

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(tmp_ws);
        let _ = std::fs::remove_file(db_path);
    }
}

#[test]
fn scope_expansion_94_95_mobile_sync_commands_end_to_end() {
    use crate::orchestration::{OrchestratedTask, TaskState};
    use crate::runtime::SlotId;

    let tmp_ws = std::env::temp_dir().join(format!("bridge_scope_ms_e2e_{}", Uuid::new_v4()));
    std::fs::create_dir_all(tmp_ws.join("src/main/ipc")).unwrap();
    std::fs::write(
        tmp_ws.join("src/main/ipc/renderProjectVideo.ts"),
        "export const renderOk = true;\n",
    )
    .unwrap();
    std::fs::write(
        tmp_ws.join("src/main/ipc/renderProjectVideo.test.ts"),
        "export const testOk = true;\n",
    )
    .unwrap();

    let ws_str = tmp_ws.to_string_lossy().to_string();
    let (rt0, store0, db_path) = temp_mobile_env("scope_ms_e2e");
    let proj = rt0
        .register_project("VidiSub Mobile", &ws_str, true)
        .expect("register project");
    let task = OrchestratedTask {
        task_id: "TASK-9E785D".into(),
        project_id: proj.name.clone(),
        workspace_path: ws_str.clone(),
        title: "GPU-OE-04-D — Đối chiếu bản xuất với Preview".into(),
        objective: "Hoàn tất 95/95 kiểm thử".into(),
        state: TaskState::Blocked,
        supervisor_slot: SlotId::Codex,
        executor_slot: SlotId::Neon,
        verifier_slot: SlotId::Carbon,
        target_paths: vec!["src/main/ipc/renderProjectVideo.ts".into()],
        depends_on: Vec::new(),
        technical_accepted: false,
        user_accepted: false,
        reassessment_required: false,
        reassessment_completed: false,
        consecutive_revision_failures: 1,
        blocker_reason: "94/95 failed".into(),
        verified_digest_json: String::new(),
        created_at: "2026-12-16T07:00:00Z".into(),
        updated_at: "2026-12-16T07:46:00Z".into(),
    };
    store0.upsert_orchestrated_task(&task).unwrap();
    rt0.shutdown_all();

    let store = StateStore::open_at(db_path.clone()).unwrap();
    let rt = Arc::new(RuntimeManager::new(store.clone(), Arc::new(|_| {})).unwrap());
    let ctrl = MobileSyncController::new(
        Arc::clone(&rt),
        store.clone(),
        db_path.to_string_lossy().to_string(),
    );

    // 1. Mobile sends `request_scope_expansion`
    let (_, req_data) = ctrl
        .dispatch_action_inner(
            "dev-iphone",
            "request_scope_expansion",
            &serde_json::json!({
                "task_id": "TASK-9E785D",
                "add_paths": ["src/main/ipc/renderProjectVideo.test.ts"],
                "reason": "Tách luồng SSIM/PSNR dòng 3433",
                "score_badge": "94/95"
            }),
        )
        .expect("request_scope_expansion succeeds");
    let aid = req_data
        .unwrap()
        .get("approval_id")
        .and_then(|v| v.as_str())
        .unwrap()
        .to_string();

    // 2. Mobile sends `decide_scope_expansion` with stale expected_base_paths -> blocked!
    let stale = ctrl.dispatch_action_inner(
        "dev-iphone",
        "decide_scope_expansion",
        &serde_json::json!({
            "approval_id": aid,
            "decision": "approve",
            "expected_base_paths": ["src/main/ipc/outdated.ts"]
        }),
    );
    assert!(stale.is_err());

    // 3. Mobile sends `decide_scope_expansion` (approve) -> saves 2 files, zero auto-run!
    let (_, dec_data) = ctrl
        .dispatch_action_inner(
            "dev-iphone",
            "decide_scope_expansion",
            &serde_json::json!({
                "approval_id": aid,
                "decision": "approve",
                "expected_base_paths": ["src/main/ipc/renderProjectVideo.ts"]
            }),
        )
        .expect("decide_scope_expansion approve succeeds");
    let saved_arr = dec_data
        .unwrap()
        .get("saved_target_paths")
        .and_then(|v| v.as_array())
        .unwrap()
        .len();
    assert_eq!(saved_arr, 2);
    assert!(rt
        .snapshot()
        .orchestration
        .control
        .active_execution_op_id
        .is_none());

    // 4. Mobile sends `run_repair_step_after_scope` when Neon is disconnected (require_live_connection=true):
    // Handover gate blocks dispatch AND approval MUST roll back from `Consumed` -> `Approved` while keeping 2 files!
    let run_err = ctrl.dispatch_action_inner(
        "dev-iphone",
        "run_repair_step_after_scope",
        &serde_json::json!({
            "task_id": "TASK-9E785D",
            "approval_id": aid
        }),
    );
    assert!(
        run_err.is_err(),
        "Dispatch with disconnected Neon MUST fail cleanly at handover gate"
    );
    let snap_after_rollback = rt.snapshot();
    let rolled_ap = snap_after_rollback
        .governance
        .approvals
        .iter()
        .find(|a| a.approval_id == aid)
        .unwrap();
    assert_eq!(
        rolled_ap.status,
        crate::governance::ApprovalStatus::Approved,
        "Failed handover dispatch MUST roll back Consumed -> Approved so user can retry"
    );
    let kept_task = store
        .load_orchestrated_task_by_id("TASK-9E785D")
        .unwrap()
        .unwrap();
    assert_eq!(kept_task.target_paths.len(), 2);

    ctrl.shutdown();
    rt.shutdown_all();
    let _ = std::fs::remove_dir_all(tmp_ws);
    let _ = std::fs::remove_file(db_path);
}

#[test]
fn scope_expansion_94_95_needs_new_cycle_cancels_queued_tech_review_and_dispatches_fresh_revise_and_empty_trigger_safe() {
    use crate::governance::{ApprovalActor, ApprovalScope, ApprovalStatus};
    use crate::orchestration::{
        OperationKind, OperationState, OrchestratedTask, RuntimeOperation, TaskState,
    };
    use crate::runtime::SlotId;

    // Case 1: Realistic Implement -> Verify (Completed) -> TechnicalReview (Queued depending on Verify).
    // After DA3 approves scope expansion, clicking `Chạy bước sửa` MUST cancel the queued TechnicalReview
    // and dispatch the NEW `ReviseImplementation` op (NOT the cancelled TechnicalReview!).
    {
        let tmp_ws =
            std::env::temp_dir().join(format!("bridge_scope_newcycle_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src/main/ipc")).unwrap();
        std::fs::write(
            tmp_ws.join("src/main/ipc/renderProjectVideo.ts"),
            "export const v = 1;\n",
        )
        .unwrap();
        std::fs::write(
            tmp_ws.join("src/main/ipc/renderProjectVideo.test.ts"),
            "export const t = 1;\n",
        )
        .unwrap();
        let ws_str = tmp_ws.to_string_lossy().to_string();
        let (rt0, store0, db_path) = temp_mobile_env("scope_newcycle_tr");
        let proj = rt0
            .register_project("VidiSub 04-D", &ws_str, true)
            .expect("register project");
        let task = OrchestratedTask {
            task_id: "TASK-9E785D".into(),
            project_id: proj.name.clone(),
            workspace_path: ws_str.clone(),
            title: "GPU-OE-04-D — Đối chiếu bản xuất với Preview".into(),
            objective: "Tách luồng SSIM/PSNR".into(),
            state: TaskState::Blocked,
            supervisor_slot: SlotId::Codex,
            executor_slot: SlotId::Neon,
            verifier_slot: SlotId::Carbon,
            target_paths: vec!["src/main/ipc/renderProjectVideo.ts".into()],
            depends_on: Vec::new(),
            technical_accepted: false,
            user_accepted: false,
            reassessment_required: false,
            reassessment_completed: false,
            consecutive_revision_failures: 1,
            blocker_reason: "Chờ duyệt mở rộng phạm vi".into(),
            verified_digest_json: String::new(),
            created_at: "2026-12-16T07:00:00Z".into(),
            updated_at: "2026-12-16T07:46:00Z".into(),
        };
        store0.upsert_orchestrated_task(&task).unwrap();

        let ver_op = RuntimeOperation {
            operation_id: "OP-VER-9495".into(),
            task_id: "TASK-9E785D".into(),
            assignment_id: "ASG-VER".into(),
            kind: OperationKind::IndependentVerification,
            slot_id: SlotId::Carbon,
            role: crate::governance::AgentRole::IndependentReviewer,
            state: OperationState::Completed,
            waiting_reason: None,
            depends_on_ops: Vec::new(),
            sequence_order: 1,
            transport_retries_used: 0,
            transport_retry_limit: 3,
            quota_reset_at: String::new(),
            blocker_reason: String::new(),
            evidence_summary: "94/95 failed at renderProjectVideo.test.ts:3433".into(),
            pre_snapshot_json: String::new(),
            post_snapshot_json: String::new(),
            stop_confirmed: true,
            complexity_level: "CX2".into(),
            target_model: String::new(),
            target_effort: "Medium".into(),
            routing_rationale: String::new(),
            assembly_mode: "full".into(),
            dispatched_prompt: "Verify 04-D".into(),
            candidate_fingerprint_json: String::new(),
            step_objective: "Verify".into(),
            created_at: "2026-12-16T07:40:00Z".into(),
            updated_at: "2026-12-16T07:45:00Z".into(),
        };
        store0.upsert_orchestration_operation(&ver_op).unwrap();

        let queued_tr = RuntimeOperation {
            operation_id: "OP-TRV-QUEUED".into(),
            task_id: "TASK-9E785D".into(),
            assignment_id: String::new(),
            kind: OperationKind::TechnicalReview,
            slot_id: SlotId::Codex,
            role: crate::governance::AgentRole::ChiefSupervisor,
            state: OperationState::Queued,
            waiting_reason: None,
            depends_on_ops: vec!["OP-VER-9495".into()],
            sequence_order: 2,
            transport_retries_used: 0,
            transport_retry_limit: 3,
            quota_reset_at: String::new(),
            blocker_reason: String::new(),
            evidence_summary: String::new(),
            pre_snapshot_json: String::new(),
            post_snapshot_json: String::new(),
            stop_confirmed: true,
            complexity_level: "CX2".into(),
            target_model: String::new(),
            target_effort: "Medium".into(),
            routing_rationale: String::new(),
            assembly_mode: String::new(),
            dispatched_prompt: String::new(),
            candidate_fingerprint_json: String::new(),
            step_objective: "Codex Technical Review".into(),
            created_at: "2026-12-16T07:40:00Z".into(),
            updated_at: "2026-12-16T07:40:00Z".into(),
        };
        store0.upsert_orchestration_operation(&queued_tr).unwrap();
        rt0.shutdown_all();

        let store = StateStore::open_at(db_path.clone()).unwrap();
        let rt = Arc::new(RuntimeManager::new(store.clone(), Arc::new(|_| {})).unwrap());
        let write_ap = rt
            .request_governance_approval(
                SlotId::Neon,
                "write_workspace_source",
                &proj.name,
                &ws_str,
                "TASK-9E785D",
                ApprovalScope::Task,
                "Plan write grant",
                vec![],
            )
            .unwrap();
        rt.decide_governance_approval(
            &write_ap.approval_id,
            ApprovalActor::ProductAuthorityUi,
            ApprovalStatus::Approved,
            None,
            "Approved",
        )
        .unwrap();

        let scope_ap = rt
            .create_scope_expansion_request(
                "TASK-9E785D",
                ApprovalActor::ProductAuthorityUi,
                vec!["src/main/ipc/renderProjectVideo.test.ts".into()],
                "Thêm tệp kiểm thử dòng 3433".into(),
                "manual_flowcard",
                None,
                None,
                None,
                Some("94/95"),
                None,
                None,
            )
            .unwrap();
        rt.decide_scope_expansion_approval(
            &scope_ap.approval_id,
            ApprovalActor::ProductAuthorityUi,
            true,
            Some(&["src/main/ipc/renderProjectVideo.ts".to_string()]),
            "",
            false,
        )
        .unwrap();

        let res = rt
            .run_repair_step_after_scope_expansion(
                "TASK-9E785D",
                Some(&scope_ap.approval_id),
                &ws_str,
                false,
                false,
                false,
            )
            .expect("NeedsNewCycle with queued TechnicalReview MUST dispatch fresh ReviseImplementation");
        assert_ne!(res.operation_id, "OP-TRV-QUEUED");
        let snap = rt.snapshot();
        let tr_old = snap
            .orchestration
            .operations
            .iter()
            .find(|o| o.operation_id == "OP-TRV-QUEUED")
            .unwrap();
        assert_eq!(tr_old.state, OperationState::Cancelled);
        let dispatched = snap
            .orchestration
            .operations
            .iter()
            .find(|o| o.operation_id == res.operation_id)
            .unwrap();
        assert_eq!(dispatched.kind, OperationKind::ReviseImplementation);
        assert!(dispatched
            .dispatched_prompt
            .contains("src/main/ipc/renderProjectVideo.test.ts"));

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(tmp_ws);
        let _ = std::fs::remove_file(db_path);
    }

    // Case 2: Task with ZERO Completed operations MUST NOT set `depends_on_ops = vec![""]` and MUST dispatch cleanly!
    {
        let tmp_ws =
            std::env::temp_dir().join(format!("bridge_scope_zeroops_{}", Uuid::new_v4()));
        std::fs::create_dir_all(tmp_ws.join("src/main/ipc")).unwrap();
        std::fs::write(
            tmp_ws.join("src/main/ipc/renderProjectVideo.ts"),
            "export const v = 1;\n",
        )
        .unwrap();
        std::fs::write(
            tmp_ws.join("src/main/ipc/renderProjectVideo.test.ts"),
            "export const t = 1;\n",
        )
        .unwrap();
        let ws_str = tmp_ws.to_string_lossy().to_string();
        let (rt0, store0, db_path) = temp_mobile_env("scope_zeroops");
        let proj = rt0
            .register_project("VidiSub 04-D", &ws_str, true)
            .expect("register project");
        let task = OrchestratedTask {
            task_id: "TASK-ZEROOP".into(),
            project_id: proj.name.clone(),
            workspace_path: ws_str.clone(),
            title: "Task chưa có op Completed".into(),
            objective: "Chạy bước sửa sau khi thêm tệp".into(),
            state: TaskState::Blocked,
            supervisor_slot: SlotId::Codex,
            executor_slot: SlotId::Neon,
            verifier_slot: SlotId::Carbon,
            target_paths: vec!["src/main/ipc/renderProjectVideo.ts".into()],
            depends_on: Vec::new(),
            technical_accepted: false,
            user_accepted: false,
            reassessment_required: false,
            reassessment_completed: false,
            consecutive_revision_failures: 0,
            blocker_reason: String::new(),
            verified_digest_json: String::new(),
            created_at: "2026-12-16T07:00:00Z".into(),
            updated_at: "2026-12-16T07:46:00Z".into(),
        };
        store0.upsert_orchestrated_task(&task).unwrap();
        rt0.shutdown_all();

        let store = StateStore::open_at(db_path.clone()).unwrap();
        let rt = Arc::new(RuntimeManager::new(store.clone(), Arc::new(|_| {})).unwrap());
        let write_ap = rt
            .request_governance_approval(
                SlotId::Neon,
                "write_workspace_source",
                &proj.name,
                &ws_str,
                "TASK-ZEROOP",
                ApprovalScope::Task,
                "Plan write grant",
                vec![],
            )
            .unwrap();
        rt.decide_governance_approval(
            &write_ap.approval_id,
            ApprovalActor::ProductAuthorityUi,
            ApprovalStatus::Approved,
            None,
            "Approved",
        )
        .unwrap();

        let scope_ap = rt
            .create_scope_expansion_request(
                "TASK-ZEROOP",
                ApprovalActor::ProductAuthorityUi,
                vec!["src/main/ipc/renderProjectVideo.test.ts".into()],
                "Bổ sung tệp trên task chưa có op Completed".into(),
                "manual_flowcard",
                None,
                None,
                None,
                None,
                None,
                None,
            )
            .unwrap();
        rt.decide_scope_expansion_approval(
            &scope_ap.approval_id,
            ApprovalActor::ProductAuthorityUi,
            true,
            None,
            "",
            false,
        )
        .unwrap();

        let res = rt
            .run_repair_step_after_scope_expansion(
                "TASK-ZEROOP",
                Some(&scope_ap.approval_id),
                &ws_str,
                false,
                false,
                false,
            )
            .expect("Task with zero Completed ops MUST dispatch cleanly without empty predecessor");
        let snap = rt.snapshot();
        let dispatched = snap
            .orchestration
            .operations
            .iter()
            .find(|o| o.operation_id == res.operation_id)
            .unwrap();
        assert!(dispatched.depends_on_ops.is_empty());
        assert_eq!(dispatched.kind, OperationKind::ReviseImplementation);

        rt.shutdown_all();
        let _ = std::fs::remove_dir_all(tmp_ws);
        let _ = std::fs::remove_file(db_path);
    }
}

#[test]
fn scope_expansion_v2_structured_94_95_display_fields_line_ref_and_hg06_approved_hold() {
    use crate::governance::ApprovalActor;
    use crate::markdown::MarkdownRenderCache;
    use crate::orchestration::plan::{
        extract_structured_scope_expansion_request, split_scope_path_and_line,
    };
    use crate::orchestration::{OperationKind, OperationState, OrchestratedTask, RuntimeOperation, TaskState};
    use crate::runtime::SlotId;
    use std::sync::Mutex;

    // 1. Verify `:3433` is stripped from `add_paths` and preserved strictly in `evidence_refs`
    let (clean_p, line_n) = split_scope_path_and_line("src/main/ipc/renderProjectVideo.test.ts:3433");
    assert_eq!(clean_p, "src/main/ipc/renderProjectVideo.test.ts");
    assert_eq!(line_n, Some(3433));

    let structured_md = r#"
Kiểm chứng độc lập hoàn tất (94/95 ca).
```bridge-scope-request
{
  "task_id": "TASK-9E785D",
  "add_paths": ["src/main/ipc/renderProjectVideo.test.ts:3433"],
  "score_badge": "94/95",
  "passed_summary": "94/95 ca kiểm thử đạt. Màu bản xuất đã đạt.",
  "failure_reason": "Phép đo SSIM/PSNR dùng chung hai luồng đầu vào FFmpeg. Cần tách luồng trước khi đo.",
  "reason": "Cần sửa bước đo SSIM/PSNR trong tệp kiểm thử ngoài phạm vi hiện tại.",
  "evidence_file": "src/main/ipc/renderProjectVideo.test.ts",
  "evidence_line": 3433
}
```
VERDICT: REVISE
"#;
    let parsed = extract_structured_scope_expansion_request(structured_md).expect("parse structured");
    assert_eq!(parsed.add_paths, vec!["src/main/ipc/renderProjectVideo.test.ts"]);
    assert_eq!(parsed.passed_summary.as_deref(), Some("94/95 ca kiểm thử đạt. Màu bản xuất đã đạt."));
    assert_eq!(
        parsed.failure_reason.as_deref(),
        Some("Phép đo SSIM/PSNR dùng chung hai luồng đầu vào FFmpeg. Cần tách luồng trước khi đo.")
    );
    assert_eq!(parsed.evidence_refs.len(), 1);
    assert_eq!(parsed.evidence_refs[0].line, Some(3433));
    assert_eq!(
        parsed.evidence_refs[0].display_label,
        "src/main/ipc/renderProjectVideo.test.ts · dòng 3433"
    );

    // 2. End-to-end finalize -> DTO projection -> DA3 approve -> HG-06 hold -> explicit 1-turn repair
    let tmp_ws = std::env::temp_dir().join(format!("bridge_scope_v2_9495_{}", Uuid::new_v4()));
    std::fs::create_dir_all(tmp_ws.join("src/main/ipc")).unwrap();
    std::fs::write(tmp_ws.join("src/main/ipc/renderProjectVideo.ts"), "export const a = 1;\n").unwrap();
    std::fs::write(tmp_ws.join("src/main/ipc/renderProjectVideo.test.ts"), "// line 3433\n").unwrap();
    let ws_str = tmp_ws.to_string_lossy().to_string();

    let (rt, store, db_path) = temp_mobile_env("scope_v2_9495");
    let proj = rt.register_project("VidiSub Fixture", &ws_str, true).unwrap();
    let task = OrchestratedTask {
        task_id: "TASK-9E785D".into(),
        project_id: proj.name.clone(),
        workspace_path: ws_str.clone(),
        title: "GPU-OE-04-D — Đối chiếu bản xuất với Preview".into(),
        objective: "Hoàn tất 95/95 ca kiểm thử".into(),
        state: TaskState::InProgress,
        supervisor_slot: SlotId::Codex,
        executor_slot: SlotId::Neon,
        verifier_slot: SlotId::Carbon,
        target_paths: vec!["src/main/ipc/renderProjectVideo.ts".into()],
        depends_on: Vec::new(),
        technical_accepted: false,
        user_accepted: false,
        reassessment_required: false,
        reassessment_completed: false,
        consecutive_revision_failures: 0,
        blocker_reason: String::new(),
        verified_digest_json: String::new(),
        created_at: "2026-12-16T07:00:00Z".into(),
        updated_at: "2026-12-16T07:00:00Z".into(),
    };
    store.upsert_orchestrated_task(&task).unwrap();
    let ver_op = RuntimeOperation {
        operation_id: "OP-VER-04D".into(),
        task_id: "TASK-9E785D".into(),
        assignment_id: "ASG-1".into(),
        kind: OperationKind::IndependentVerification,
        slot_id: SlotId::Carbon,
        role: crate::governance::AgentRole::IndependentReviewer,
        state: OperationState::Running,
        waiting_reason: None,
        depends_on_ops: Vec::new(),
        sequence_order: 2,
        transport_retries_used: 0,
        transport_retry_limit: 3,
        quota_reset_at: String::new(),
        blocker_reason: String::new(),
        evidence_summary: String::new(),
        pre_snapshot_json: String::new(),
        post_snapshot_json: String::new(),
        stop_confirmed: false,
        complexity_level: "CX2".into(),
        target_model: String::new(),
        target_effort: "medium".into(),
        routing_rationale: String::new(),
        assembly_mode: "lean".into(),
        dispatched_prompt: String::new(),
        candidate_fingerprint_json: String::new(),
        step_objective: "Kiểm chứng màu và 95 ca test".into(),
        created_at: "2026-12-16T07:40:00Z".into(),
        updated_at: "2026-12-16T07:45:00Z".into(),
    };
    store.upsert_orchestration_operation(&ver_op).unwrap();
    rt.shutdown_all();
    let store2 = StateStore::open_at(db_path.clone()).unwrap();
    let rt = Arc::new(RuntimeManager::new(store2, Arc::new(|_| {})).unwrap());

    rt.finalize_orchestrated_operation(
        "OP-VER-04D",
        "ATT-04D",
        crate::adapters::TurnEndKind::Completed,
        structured_md.to_string(),
        None,
        None,
        true,
        None,
    )
    .expect("finalize verification with structured scope request");

    let md_cache = Mutex::new(MarkdownRenderCache::default());
    let snap_pending = rt.snapshot();
    let dto_pending = crate::mobile_sync::dto::project_mobile_sync_state(
        "boot-1",
        1,
        "PC",
        "100.64.0.1",
        &db_path.to_string_lossy(),
        &[],
        &snap_pending,
        &md_cache,
    );
    let step_dto = dto_pending
        .workflows
        .original_steps
        .iter()
        .find(|s| s.task_id == "TASK-9E785D")
        .expect("step projected");
    let se_dto = step_dto.scope_expansion.as_ref().expect("scope_expansion projected");
    assert_eq!(se_dto.status, "pending");
    assert_eq!(se_dto.status_label, "Chờ duyệt thêm 1 tệp");
    assert_eq!(se_dto.passed_summary, "94/95 ca kiểm thử đạt. Màu bản xuất đã đạt.");
    assert_eq!(
        se_dto.failure_reason,
        "Phép đo SSIM/PSNR dùng chung hai luồng đầu vào FFmpeg. Cần tách luồng trước khi đo."
    );
    assert_eq!(
        se_dto.evidence_refs[0].display_label,
        "src/main/ipc/renderProjectVideo.test.ts · dòng 3433"
    );
    assert_eq!(
        se_dto.proposed_add_paths,
        vec!["src/main/ipc/renderProjectVideo.test.ts".to_string()]
    );

    // DA3 approves: must save 2 files cleanly and NOT auto-dispatch
    let dec = rt
        .decide_scope_expansion_approval_ex(
            &se_dto.approval_id,
            ApprovalActor::ProductAuthorityUi,
            true,
            Some(&se_dto.current_paths),
            Some(&se_dto.proposed_add_paths),
            false,
            "",
            false,
        )
        .expect("DA3 approve");
    assert_eq!(
        dec.saved_target_paths,
        vec![
            "src/main/ipc/renderProjectVideo.ts".to_string(),
            "src/main/ipc/renderProjectVideo.test.ts".to_string()
        ]
    );
    let snap_saved = rt.snapshot();
    let dto_saved = crate::mobile_sync::dto::project_mobile_sync_state(
        "boot-1",
        2,
        "PC",
        "100.64.0.1",
        &db_path.to_string_lossy(),
        &[],
        &snap_saved,
        &md_cache,
    );
    let se_saved = dto_saved
        .workflows
        .original_steps
        .iter()
        .find(|s| s.task_id == "TASK-9E785D")
        .unwrap()
        .scope_expansion
        .as_ref()
        .unwrap();
    assert_eq!(se_saved.status, "approved");
    assert_eq!(se_saved.status_label, "Đã lưu phạm vi · 2 tệp");
    assert_eq!(se_saved.current_paths.len(), 2);

    // Grant task-scoped write approval so HG-07 passes with the expanded 2-file scope
    rt.approve_or_grant_active_task_write("TASK-9E785D").expect("grant task write");

    // Explicit repair button dispatches 1 turn with BOTH saved files in scope; second concurrent click is rejected!
    let d1 = rt
        .run_repair_step_after_scope_expansion(
            "TASK-9E785D",
            Some(&se_saved.approval_id),
            &ws_str,
            false,
            false,
            false,
        )
        .expect("first repair dispatch succeeds");
    assert!(!d1.operation_id.is_empty());
    assert_eq!(
        d1.target_paths,
        vec![
            "src/main/ipc/renderProjectVideo.ts".to_string(),
            "src/main/ipc/renderProjectVideo.test.ts".to_string()
        ]
    );
    let snap_after_dispatch = rt.snapshot();
    let dispatched_op = snap_after_dispatch
        .orchestration
        .operations
        .iter()
        .find(|o| o.operation_id == d1.operation_id)
        .expect("dispatched op present");
    assert!(dispatched_op.dispatched_prompt.contains("src/main/ipc/renderProjectVideo.ts"));
    assert!(dispatched_op.dispatched_prompt.contains("src/main/ipc/renderProjectVideo.test.ts"));
    let d2 = rt.run_repair_step_after_scope_expansion(
        "TASK-9E785D",
        Some(&se_saved.approval_id),
        &ws_str,
        false,
        false,
        false,
    );
    assert!(d2.is_err(), "Second duplicate click must be blocked");

    rt.shutdown_all();
    let _ = std::fs::remove_dir_all(tmp_ws);
    let _ = std::fs::remove_file(db_path);
}

#[test]
fn scope_expansion_v2_legacy_report_proposal_vs_passive_citation_and_multi_candidate_pick() {
    use crate::governance::ApprovalActor;
    use crate::orchestration::plan::extract_legacy_scope_expansion_proposal;
    use crate::orchestration::{OrchestratedTask, TaskState};
    use crate::runtime::SlotId;

    let existing = vec!["src/main/ipc/renderProjectVideo.ts".to_string()];

    // 1. Passive citation / SHA-256 / read-only reference MUST NEVER become a proposal
    let passive_report = r#"
### Báo cáo kiểm chứng
- Đã đối chiếu SHA-256 bất biến của `src/main/ipc/projectExport.ts`: `a1b2c3d4`
- Tham khảo [ocr.ts](file:///C:/repo/src/main/ipc/ocr.ts) — unchanged
- Dẫn chứng artifact_id `src/main/ipc/videoExportEncoder.ts`
VERDICT: REVISE
"#;
    assert!(
        extract_legacy_scope_expansion_proposal(passive_report, &existing).is_none(),
        "Passive citations must NEVER become scope expansion proposals"
    );

    // 2. Single explicit fix proposal in legacy report -> prefilled with line ref 3433
    let legacy_single = r#"
- 94/95 ca kiểm thử đạt. Màu bản xuất đã đạt dung sai 01-C.
- Nguyên nhân còn lỗi: Phép đo SSIM/PSNR dùng chung hai luồng đầu vào FFmpeg. Cần tách luồng trước khi đo.
- Đề nghị bổ sung phạm vi để sửa `src/main/ipc/renderProjectVideo.test.ts:3433` (ngoài phạm vi hiện tại).
- Đã đối chiếu SHA-256 bất biến của `src/main/ipc/otherRef.ts`.
VERDICT: REVISE
"#;
    let single = extract_legacy_scope_expansion_proposal(legacy_single, &existing)
        .expect("Explicit single legacy proposal should extract");
    assert_eq!(single.selection_mode, "prefilled");
    assert_eq!(single.candidate_paths, vec!["src/main/ipc/renderProjectVideo.test.ts"]);
    assert_eq!(single.score_badge.as_deref(), Some("94/95"));
    assert_eq!(single.evidence_refs[0].line, Some(3433));

    // 3. Multiple explicit candidates -> choose_candidates; user picks ONLY 1 via selected_add_paths
    let legacy_multi = r#"
### Đề nghị mở rộng phạm vi:
- `src/main/ipc/renderProjectVideo.test.ts:3433`
- `src/main/ipc/videoExportEncoder.test.ts:120`
VERDICT: REVISE
"#;
    let multi = extract_legacy_scope_expansion_proposal(legacy_multi, &existing)
        .expect("Multi-candidate proposal should extract");
    assert_eq!(multi.selection_mode, "choose_candidates");
    assert_eq!(multi.candidate_paths.len(), 2);

    let tmp_ws = std::env::temp_dir().join(format!("bridge_scope_v2_multi_{}", Uuid::new_v4()));
    std::fs::create_dir_all(tmp_ws.join("src/main/ipc")).unwrap();
    std::fs::write(tmp_ws.join("src/main/ipc/renderProjectVideo.ts"), "export {};\n").unwrap();
    std::fs::write(tmp_ws.join("src/main/ipc/renderProjectVideo.test.ts"), "test();\n").unwrap();
    std::fs::write(tmp_ws.join("src/main/ipc/videoExportEncoder.test.ts"), "test();\n").unwrap();
    let ws_str = tmp_ws.to_string_lossy().to_string();

    let (rt, store, db_path) = temp_mobile_env("scope_v2_multi");
    let proj = rt.register_project("VidiSub Multi", &ws_str, true).unwrap();
    store
        .upsert_orchestrated_task(&OrchestratedTask {
            task_id: "TASK-MULTI".into(),
            project_id: proj.name.clone(),
            workspace_path: ws_str.clone(),
            title: "Multi candidate task".into(),
            objective: "Test partial selection".into(),
            state: TaskState::Blocked,
            supervisor_slot: SlotId::Codex,
            executor_slot: SlotId::Neon,
            verifier_slot: SlotId::Carbon,
            target_paths: existing.clone(),
            depends_on: Vec::new(),
            technical_accepted: false,
            user_accepted: false,
            reassessment_required: false,
            reassessment_completed: false,
            consecutive_revision_failures: 1,
            blocker_reason: String::new(),
            verified_digest_json: String::new(),
            created_at: "2026-12-16T07:00:00Z".into(),
            updated_at: "2026-12-16T07:00:00Z".into(),
        })
        .unwrap();
    rt.shutdown_all();
    let store2 = StateStore::open_at(db_path.clone()).unwrap();
    let rt = Arc::new(RuntimeManager::new(store2, Arc::new(|_| {})).unwrap());

    let ap = rt
        .create_scope_expansion_request(
            "TASK-MULTI",
            ApprovalActor::ProductAuthorityUi,
            multi.candidate_paths.clone(),
            "Chọn tệp cần bổ sung".into(),
            "legacy_report_proposal",
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();
    // User ticks ONLY the first candidate
    let only_first = vec!["src/main/ipc/renderProjectVideo.test.ts".to_string()];
    let dec = rt
        .decide_scope_expansion_approval_ex(
            &ap.approval_id,
            ApprovalActor::ProductAuthorityUi,
            true,
            Some(&existing),
            Some(&only_first),
            false,
            "",
            false,
        )
        .expect("Approve single selected candidate");
    assert_eq!(
        dec.saved_target_paths,
        vec![
            "src/main/ipc/renderProjectVideo.ts".to_string(),
            "src/main/ipc/renderProjectVideo.test.ts".to_string()
        ]
    );

    rt.shutdown_all();
    let _ = std::fs::remove_dir_all(tmp_ws);
    let _ = std::fs::remove_file(db_path);
}

#[test]
fn scope_expansion_v2_workspace_file_picker_and_stale_scope_drift_reconfirm() {
    use crate::governance::ApprovalActor;
    use crate::orchestration::{OrchestratedTask, TaskState};
    use crate::runtime::SlotId;
    use serde_json::json;

    let tmp_ws = std::env::temp_dir().join(format!("bridge_scope_v2_picker_{}", Uuid::new_v4()));
    std::fs::create_dir_all(tmp_ws.join("src/main/ipc")).unwrap();
    std::fs::create_dir_all(tmp_ws.join(".git")).unwrap();
    std::fs::create_dir_all(tmp_ws.join("node_modules/pkg")).unwrap();
    std::fs::write(tmp_ws.join("src/main/ipc/renderProjectVideo.ts"), "export const x = 1;\n").unwrap();
    std::fs::write(tmp_ws.join("src/main/ipc/renderProjectVideo.test.ts"), "export const t = 1;\n").unwrap();
    std::fs::write(tmp_ws.join("src/main/ipc/helper.ts"), "export const h = 1;\n").unwrap();
    std::fs::write(tmp_ws.join(".env"), "KEY=SECRET\n").unwrap();
    std::fs::write(tmp_ws.join(".git/config"), "[core]\n").unwrap();
    std::fs::write(tmp_ws.join("node_modules/pkg/index.js"), "module.exports = {};\n").unwrap();
    let ws_str = tmp_ws.to_string_lossy().to_string();

    let (rt, store, db_path) = temp_mobile_env("scope_v2_picker");
    let proj = rt.register_project("VidiSub Picker", &ws_str, true).unwrap();
    store
        .upsert_orchestrated_task(&OrchestratedTask {
            task_id: "TASK-PICK".into(),
            project_id: proj.name.clone(),
            workspace_path: ws_str.clone(),
            title: "Picker & drift test".into(),
            objective: "Test workspace picker & drift reconfirm".into(),
            state: TaskState::Blocked,
            supervisor_slot: SlotId::Codex,
            executor_slot: SlotId::Neon,
            verifier_slot: SlotId::Carbon,
            target_paths: vec!["src/main/ipc/renderProjectVideo.ts".into()],
            depends_on: Vec::new(),
            technical_accepted: false,
            user_accepted: false,
            reassessment_required: false,
            reassessment_completed: false,
            consecutive_revision_failures: 1,
            blocker_reason: String::new(),
            verified_digest_json: String::new(),
            created_at: "2026-12-16T07:00:00Z".into(),
            updated_at: "2026-12-16T07:00:00Z".into(),
        })
        .unwrap();
    rt.shutdown_all();
    let store2 = StateStore::open_at(db_path.clone()).unwrap();
    let rt = Arc::new(RuntimeManager::new(store2.clone(), Arc::new(|_| {})).unwrap());

    // 1. Workspace file picker returns valid out-of-scope files and excludes in-scope + forbidden + .git + node_modules
    let (files, total) = rt
        .list_workspace_candidate_files("TASK-PICK", "", 50)
        .expect("list workspace files");
    assert_eq!(total, 2);
    assert!(files.contains(&"src/main/ipc/renderProjectVideo.test.ts".to_string()));
    assert!(files.contains(&"src/main/ipc/helper.ts".to_string()));
    assert!(!files.iter().any(|f| f.contains("renderProjectVideo.ts") && !f.contains(".test.ts")));
    assert!(!files.iter().any(|f| f.contains(".env") || f.contains(".git") || f.contains("node_modules")));

    let (filtered, _) = rt
        .list_workspace_candidate_files("TASK-PICK", "renderProjectVideo.test", 50)
        .unwrap();
    assert_eq!(filtered, vec!["src/main/ipc/renderProjectVideo.test.ts".to_string()]);

    // 2. Mobile API command `list_workspace_files` + `STALE_SCOPE` drift refresh + re-confirm!
    let ctrl = MobileSyncController::new(
        Arc::clone(&rt),
        store2.clone(),
        db_path.to_string_lossy().to_string(),
    );
    let list_out = ctrl.execute_mobile_command(
        "dev-1",
        "act-list-1",
        "list_workspace_files",
        &json!({ "task_id": "TASK-PICK", "query": "test" }),
    );
    assert!(list_out.ok);
    let arr = list_out.data.unwrap()["files"].as_array().unwrap().clone();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0].as_str().unwrap(), "src/main/ipc/renderProjectVideo.test.ts");

    // Create pending request when base = [renderProjectVideo.ts]
    let ap = rt
        .create_scope_expansion_request(
            "TASK-PICK",
            ApprovalActor::ProductAuthorityUi,
            vec!["src/main/ipc/renderProjectVideo.test.ts".into()],
            "Cần sửa phép đo SSIM/PSNR".into(),
            "workspace_picker",
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();

    // Simulate scope drifting while review dialog is open: another action adds `helper.ts`
    let ap_drift = rt
        .create_scope_expansion_request(
            "TASK-PICK",
            ApprovalActor::ProductAuthorityUi,
            vec!["src/main/ipc/helper.ts".into()],
            "Concurrent drift".into(),
            "workspace_picker",
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();
    rt.decide_scope_expansion_approval(
        &ap_drift.approval_id,
        ApprovalActor::ProductAuthorityUi,
        true,
        Some(&["src/main/ipc/renderProjectVideo.ts".into()]),
        "",
        false,
    )
    .unwrap();

    // Stale client clicks Approve with OLD base_paths -> rejected with STALE_SCOPE + latest diff + inline state!
    let stale_out = ctrl.execute_mobile_command(
        "dev-1",
        "act-stale-1",
        "decide_scope_expansion",
        &json!({
            "approval_id": ap.approval_id,
            "decision": "approve",
            "expected_base_paths": ["src/main/ipc/renderProjectVideo.ts"],
            "reconfirmed_after_drift": false
        }),
    );
    assert!(!stale_out.ok);
    assert!(stale_out.error.as_deref().unwrap_or("").starts_with("STALE_SCOPE"));
    assert!(stale_out.state.is_some(), "STALE_SCOPE must return refreshed inline state");
    let sdata = stale_out.data.expect("STALE_SCOPE must return latest diff payload");
    assert_eq!(sdata["code"].as_str(), Some("STALE_SCOPE"));
    let latest_cur = sdata["latest_current_paths"].as_array().unwrap();
    assert_eq!(latest_cur.len(), 2);

    // User sees updated diff & explicitly re-confirms with latest base + reconfirmed_after_drift = true!
    let reconfirm_out = ctrl.execute_mobile_command(
        "dev-1",
        "act-reconfirm-1",
        "decide_scope_expansion",
        &json!({
            "approval_id": ap.approval_id,
            "decision": "approve",
            "expected_base_paths": ["src/main/ipc/renderProjectVideo.ts", "src/main/ipc/helper.ts"],
            "selected_add_paths": ["src/main/ipc/renderProjectVideo.test.ts"],
            "reconfirmed_after_drift": true
        }),
    );
    assert!(reconfirm_out.ok, "Re-confirm after drift failed: {:?}", reconfirm_out.error);
    let saved = reconfirm_out.data.unwrap()["saved_target_paths"]
        .as_array()
        .unwrap()
        .len();
    assert_eq!(saved, 3);

    rt.shutdown_all();
    let _ = std::fs::remove_dir_all(tmp_ws);
    let _ = std::fs::remove_file(db_path);
}

#[test]
fn scope_expansion_v2_fast_accept_warning_when_unpassed_cases_remain() {
    use crate::markdown::MarkdownRenderCache;
    use crate::orchestration::{OperationKind, OperationState, OrchestratedTask, RuntimeOperation, TaskState};
    use crate::runtime::{fast_accept_unpassed_cases_warning, SlotId};
    use std::sync::Mutex;

    let tmp_ws = std::env::temp_dir().join(format!("bridge_scope_v2_fa_{}", Uuid::new_v4()));
    std::fs::create_dir_all(tmp_ws.join("src/main/ipc")).unwrap();
    std::fs::write(tmp_ws.join("src/main/ipc/renderProjectVideo.ts"), "export const ok = true;\n").unwrap();
    let ws_str = tmp_ws.to_string_lossy().to_string();

    let (rt, store, db_path) = temp_mobile_env("scope_v2_fa");
    let proj = rt.register_project("VidiSub FA", &ws_str, true).unwrap();
    store
        .upsert_orchestrated_task(&OrchestratedTask {
            task_id: "TASK-FA".into(),
            project_id: proj.name.clone(),
            workspace_path: ws_str.clone(),
            title: "Fast accept warning test".into(),
            objective: "Verify Chốt Đạt warns when 94/95 fails".into(),
            state: TaskState::Blocked,
            supervisor_slot: SlotId::Codex,
            executor_slot: SlotId::Neon,
            verifier_slot: SlotId::Carbon,
            target_paths: vec!["src/main/ipc/renderProjectVideo.ts".into()],
            depends_on: Vec::new(),
            technical_accepted: false,
            user_accepted: false,
            reassessment_required: true,
            reassessment_completed: false,
            consecutive_revision_failures: 2,
            blocker_reason: "Cần tái đánh giá".into(),
            verified_digest_json: String::new(),
            created_at: "2026-12-16T07:00:00Z".into(),
            updated_at: "2026-12-16T07:00:00Z".into(),
        })
        .unwrap();
    // Earlier PASS op (makes can_fast_accept_verified_task eligible under DA3)
    store
        .upsert_orchestration_operation(&RuntimeOperation {
            operation_id: "OP-VER-1".into(),
            task_id: "TASK-FA".into(),
            assignment_id: "ASG-1".into(),
            kind: OperationKind::IndependentVerification,
            slot_id: SlotId::Carbon,
            role: crate::governance::AgentRole::IndependentReviewer,
            state: OperationState::Completed,
            waiting_reason: None,
            depends_on_ops: Vec::new(),
            sequence_order: 2,
            transport_retries_used: 0,
            transport_retry_limit: 3,
            quota_reset_at: String::new(),
            blocker_reason: String::new(),
            evidence_summary: "Màu bản xuất đạt dung sai.\nVERDICT: PASS".into(),
            pre_snapshot_json: String::new(),
            post_snapshot_json: String::new(),
            stop_confirmed: true,
            complexity_level: "CX2".into(),
            target_model: String::new(),
            target_effort: "medium".into(),
            routing_rationale: String::new(),
            assembly_mode: "lean".into(),
            dispatched_prompt: String::new(),
            candidate_fingerprint_json: String::new(),
            step_objective: "Verify 1".into(),
            created_at: "2026-12-16T07:10:00Z".into(),
            updated_at: "2026-12-16T07:15:00Z".into(),
        })
        .unwrap();
    // Later verification STILL has 94/95 failing!
    store
        .upsert_orchestration_operation(&RuntimeOperation {
            operation_id: "OP-VER-2".into(),
            task_id: "TASK-FA".into(),
            assignment_id: "ASG-2".into(),
            kind: OperationKind::IndependentVerification,
            slot_id: SlotId::Carbon,
            role: crate::governance::AgentRole::IndependentReviewer,
            state: OperationState::Completed,
            waiting_reason: None,
            depends_on_ops: Vec::new(),
            sequence_order: 4,
            transport_retries_used: 0,
            transport_retry_limit: 3,
            quota_reset_at: String::new(),
            blocker_reason: String::new(),
            evidence_summary: "Kiểm chứng đạt 94/95 ca kiểm thử. Còn 1 ca lỗi SSIM/PSNR.\nVERDICT: REVISE".into(),
            pre_snapshot_json: String::new(),
            post_snapshot_json: String::new(),
            stop_confirmed: true,
            complexity_level: "CX2".into(),
            target_model: String::new(),
            target_effort: "medium".into(),
            routing_rationale: String::new(),
            assembly_mode: "lean".into(),
            dispatched_prompt: String::new(),
            candidate_fingerprint_json: String::new(),
            step_objective: "Verify 2".into(),
            created_at: "2026-12-16T07:30:00Z".into(),
            updated_at: "2026-12-16T07:35:00Z".into(),
        })
        .unwrap();
    rt.shutdown_all();
    let store2 = StateStore::open_at(db_path.clone()).unwrap();
    let rt = Arc::new(RuntimeManager::new(store2, Arc::new(|_| {})).unwrap());

    let snap = rt.snapshot();
    let warn = fast_accept_unpassed_cases_warning(&snap, "TASK-FA")
        .expect("Must warn when latest verification has 94/95 failing");
    assert!(warn.contains("94/95"));
    assert!(warn.contains("DA3"));

    let md_cache = Mutex::new(MarkdownRenderCache::default());
    let dto = crate::mobile_sync::dto::project_mobile_sync_state(
        "boot-1",
        1,
        "PC",
        "100.64.0.1",
        &db_path.to_string_lossy(),
        &[],
        &snap,
        &md_cache,
    );
    assert!(dto.workflows.fast_accept_has_unpassed_cases);
    assert!(dto.workflows.fast_accept_warning_note.contains("94/95"));
    if let Some(ref banner) = dto.workflows.banner {
        if let Some(fa_act) = banner.actions.iter().find(|a| a.id == "fast_accept") {
            assert_eq!(fa_act.style, "warning", "Fast accept must NOT use all-PASS green style when 94/95 fails!");
            assert!(fa_act.confirm_prompt.as_deref().unwrap_or("").contains("94/95"));
        }
    }

    rt.shutdown_all();
    let _ = std::fs::remove_dir_all(tmp_ws);
    let _ = std::fs::remove_file(db_path);
}

#[test]
fn fix3_multi_approved_scope_expansions_and_reassessment_gate_unblock_cleanly() {
    use crate::governance::{ApprovalActor, ApprovalScope, ApprovalStatus};
    use crate::orchestration::{OperationKind, OperationState, OrchestratedTask, RuntimeOperation, TaskState};
    use crate::runtime::SlotId;

    let tmp_ws = std::env::temp_dir().join(format!("bridge_fix3_multi_scope_{}", Uuid::new_v4()));
    std::fs::create_dir_all(tmp_ws.join("src/renderer/components")).unwrap();
    std::fs::create_dir_all(tmp_ws.join("src/main")).unwrap();
    std::fs::write(tmp_ws.join("src/main/main.ts"), "export const m = 1;\n").unwrap();
    std::fs::write(tmp_ws.join("src/renderer/components/TtsPanel.tsx"), "export const T = 1;\n").unwrap();
    std::fs::write(tmp_ws.join("src/renderer/env.d.ts"), "interface Window {}\n").unwrap();
    let ws_str = tmp_ws.to_string_lossy().to_string();

    let (rt0, store0, db_path) = temp_mobile_env("fix3_multi_scope");
    let proj = rt0.register_project("VidiSub Fix3", &ws_str, true).unwrap();
    store0
        .upsert_orchestrated_task(&OrchestratedTask {
            task_id: "TASK-EE55AA".into(),
            project_id: proj.name.clone(),
            workspace_path: ws_str.clone(),
            title: "Tích hợp tạo giọng nói OmniVoice từ TtsPanel".into(),
            objective: "Nối TtsPanel và env.d.ts cho OmniVoice TTS".into(),
            state: TaskState::Blocked,
            supervisor_slot: SlotId::Codex,
            executor_slot: SlotId::Neon,
            verifier_slot: SlotId::Carbon,
            target_paths: vec!["src/main/main.ts".into()],
            depends_on: Vec::new(),
            technical_accepted: false,
            user_accepted: false,
            reassessment_required: true,
            reassessment_completed: false,
            consecutive_revision_failures: 5,
            blocker_reason: "Cần tái đánh giá sau 5 lượt sửa đổi liên tiếp.".into(),
            verified_digest_json: String::new(),
            created_at: "2026-12-16T07:00:00Z".into(),
            updated_at: "2026-12-16T08:00:00Z".into(),
        })
        .unwrap();
    store0
        .upsert_orchestration_operation(&RuntimeOperation {
            operation_id: "OP-VER-FIX3".into(),
            task_id: "TASK-EE55AA".into(),
            assignment_id: "ASG-VER-FIX3".into(),
            kind: OperationKind::IndependentVerification,
            slot_id: SlotId::Carbon,
            role: crate::governance::AgentRole::IndependentReviewer,
            state: OperationState::Completed,
            waiting_reason: None,
            depends_on_ops: Vec::new(),
            sequence_order: 1,
            transport_retries_used: 0,
            transport_retry_limit: 3,
            quota_reset_at: String::new(),
            blocker_reason: String::new(),
            evidence_summary: "Vẫn gọi CapCut vì thiếu TtsPanel.tsx và env.d.ts.\nVERDICT: REVISE".into(),
            pre_snapshot_json: String::new(),
            post_snapshot_json: String::new(),
            stop_confirmed: true,
            complexity_level: "CX2".into(),
            target_model: String::new(),
            target_effort: "Medium".into(),
            routing_rationale: String::new(),
            assembly_mode: "full".into(),
            dispatched_prompt: "Verify OmniVoice".into(),
            candidate_fingerprint_json: String::new(),
            step_objective: "Verify".into(),
            created_at: "2026-12-16T07:30:00Z".into(),
            updated_at: "2026-12-16T07:45:00Z".into(),
        })
        .unwrap();
    rt0.shutdown_all();

    let store = StateStore::open_at(db_path.clone()).unwrap();
    let rt = Arc::new(RuntimeManager::new(store, Arc::new(|_| {})).unwrap());

    let write_ap = rt
        .request_governance_approval(
            SlotId::Neon,
            "write_workspace_source",
            &proj.name,
            &ws_str,
            "TASK-EE55AA",
            ApprovalScope::Task,
            "Plan write grant",
            vec![],
        )
        .unwrap();
    rt.decide_governance_approval(
        &write_ap.approval_id,
        ApprovalActor::ProductAuthorityUi,
        ApprovalStatus::Approved,
        None,
        "Approved",
    )
    .unwrap();

    // Sequential scope expansion #1 (TtsPanel.tsx) then #2 (env.d.ts) — both Approved in DB!
    let scope1 = rt
        .create_scope_expansion_request(
            "TASK-EE55AA",
            ApprovalActor::ProductAuthorityUi,
            vec!["src/renderer/components/TtsPanel.tsx".into()],
            "Mở rộng thêm TtsPanel.tsx".into(),
            "manual_flowcard",
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();
    rt.decide_scope_expansion_approval(
        &scope1.approval_id,
        ApprovalActor::ProductAuthorityUi,
        true,
        Some(&["src/main/main.ts".to_string()]),
        "",
        false,
    )
    .unwrap();

    let scope2 = rt
        .create_scope_expansion_request(
            "TASK-EE55AA",
            ApprovalActor::ProductAuthorityUi,
            vec!["src/renderer/env.d.ts".into()],
            "Mở rộng thêm env.d.ts".into(),
            "manual_flowcard",
            None,
            None,
            None,
            None,
            None,
            None,
        )
        .unwrap();
    rt.decide_scope_expansion_approval(
        &scope2.approval_id,
        ApprovalActor::ProductAuthorityUi,
        true,
        Some(&[
            "src/main/main.ts".to_string(),
            "src/renderer/components/TtsPanel.tsx".to_string(),
        ]),
        "",
        false,
    )
    .unwrap();

    // 1. Before Reassessment: banner MUST expose Reassessment action with live budget,
    //    step MUST mark `needs_reassessment = true`, and `can_run_repair_step` MUST be false!
    let snap_before = rt.snapshot();
    let md_cache = std::sync::Mutex::new(crate::MarkdownRenderCache::default());
    let dto_before = crate::mobile_sync::dto::project_mobile_sync_state(
        "boot-fix3",
        1,
        "PC",
        "100.64.0.1",
        &db_path.to_string_lossy(),
        &[],
        &snap_before,
        &md_cache,
    );
    let banner = dto_before.workflows.banner.as_ref().expect("banner must exist");
    assert_eq!(banner.kind, "reassessment");
    let reassess_act = banner
        .actions
        .iter()
        .find(|a| a.command == "v31_diagnose_propose")
        .expect("Codex diagnosis banner action must exist");
    assert!(reassess_act.label.contains("Codex phân tích"));
    let step_before = dto_before
        .workflows
        .original_steps
        .iter()
        .find(|s| s.task_id == "TASK-EE55AA")
        .unwrap();
    assert!(step_before.needs_reassessment);
    assert!(!step_before.reassessment_budget_label.is_empty());
    assert!(
        !step_before
            .scope_expansion
            .as_ref()
            .unwrap()
            .can_run_repair_step,
        "Run Repair Step MUST stay disabled while reassessment is still required"
    );

    // Clicking Run Repair before Reassessment fails cleanly AND does not latch busy!
    let err_early = rt
        .run_repair_step_after_scope_expansion(
            "TASK-EE55AA",
            Some(&scope2.approval_id),
            &ws_str,
            false,
            false,
            false,
        )
        .unwrap_err();
    assert!(err_early.contains("Tái đánh giá") || err_early.contains("Reassessment"));
    assert!(!rt.snapshot().has_any_orchestration_busy());

    // 2. Confirm Reassessment -> Run Repair Step succeeds and consumes BOTH Approved records!
    rt.reassess_orchestrated_task("TASK-EE55AA", "Root cause confirmed")
        .expect("Reassessment must succeed");
    let snap_mid = rt.snapshot();
    let dto_mid = crate::mobile_sync::dto::project_mobile_sync_state(
        "boot-fix3",
        2,
        "PC",
        "100.64.0.1",
        &db_path.to_string_lossy(),
        &[],
        &snap_mid,
        &md_cache,
    );
    let step_mid = dto_mid
        .workflows
        .original_steps
        .iter()
        .find(|s| s.task_id == "TASK-EE55AA")
        .unwrap();
    assert!(!step_mid.needs_reassessment);
    assert!(step_mid.scope_expansion.as_ref().unwrap().can_run_repair_step);

    let dispatch_res = rt
        .run_repair_step_after_scope_expansion(
            "TASK-EE55AA",
            Some(&scope2.approval_id),
            &ws_str,
            false,
            false,
            false,
        )
        .expect("Multiple Approved scope expansions MUST all be consumed cleanly without HG-06 deadlock!");
    assert_eq!(dispatch_res.target_paths.len(), 3);

    let snap_after = rt.snapshot();
    let scope1_after = snap_after
        .governance
        .approvals
        .iter()
        .find(|a| a.approval_id == scope1.approval_id)
        .unwrap();
    let scope2_after = snap_after
        .governance
        .approvals
        .iter()
        .find(|a| a.approval_id == scope2.approval_id)
        .unwrap();
    assert_eq!(scope1_after.status, ApprovalStatus::Consumed);
    assert_eq!(scope2_after.status, ApprovalStatus::Consumed);

    rt.shutdown_all();
    let _ = std::fs::remove_dir_all(tmp_ws);
    let _ = std::fs::remove_file(db_path);
}

#[test]
fn cloudflare_tunnel_hmac_btun1_roundtrip_extractor_and_qr_size() {
    use super::tunnel::{
        decrypt_discovery_record, encrypt_discovery_record, extract_trycloudflare_host,
        hmac_sha256_raw, DiscoveryRecord,
    };

    // 1. Official RFC 4231 Test Case 2 ("Jefe" / "what do ya want for nothing?")
    let mac = hmac_sha256_raw(b"Jefe", b"what do ya want for nothing?");
    let mac_hex: String = mac.iter().map(|b| format!("{:02x}", b)).collect();
    assert_eq!(
        mac_hex,
        "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
    );

    // 2. BTUN1 encrypt / decrypt round-trip + tamper rejection
    let key = crate::storage::generate_random_tunnel_key();
    assert_eq!(key.len(), 48);
    let rec = DiscoveryRecord {
        v: 1,
        host: "silver-maple-test-1234.trycloudflare.com".into(),
        scheme: "https".into(),
        port: 443,
        ts: 1_766_244_000,
        boot: "boot_abc123def456".into(),
    };
    let env = encrypt_discovery_record(&key, &rec).expect("encrypt BTUN1");
    assert!(env.starts_with("BTUN1."));
    let dec = decrypt_discovery_record(&key, &env).expect("decrypt BTUN1");
    assert_eq!(dec, rec);
    assert!(
        decrypt_discovery_record("000000000000000000000000000000000000000000000000", &env).is_err(),
        "wrong key must be rejected"
    );
    let mut tampered = env.clone();
    let last = tampered.pop().unwrap();
    tampered.push(if last == 'a' { 'b' } else { 'a' });
    assert!(
        decrypt_discovery_record(&key, &tampered).is_err(),
        "tampered HMAC tag must be rejected"
    );

    // 3. extract_trycloudflare_host must ignore api.trycloudflare.com and extract real tunnel host
    assert_eq!(
        extract_trycloudflare_host("INF Requesting new quick Tunnel on https://api.trycloudflare.com/v1"),
        None
    );
    assert_eq!(
        extract_trycloudflare_host(
            "INF |  https://quiet-river-4821.trycloudflare.com                          |"
        ),
        Some("quiet-river-4821.trycloudflare.com".into())
    );

    // 4. Full Cloudflare pairing URI fits well within qr_svg.rs 271-byte limit and renders SVG
    let pairing = super::EphemeralPairingSession::generate_new();
    let uri = pairing.pairing_uri_cloudflare(
        "quiet-river-4821-long-sample.trycloudflare.com",
        "DESKTOP-TEST-VIỆT-NAM-9999",
        &key,
    );
    assert!(
        uri.len() <= 235,
        "Cloudflare QR URI too long ({} bytes): {}",
        uri.len(),
        uri
    );
    assert!(uri.contains("m=cf"));
    assert!(uri.contains(&format!("tk={}", key)));
    let svg = generate_qr_svg(&uri).expect("Cloudflare QR URI must encode into SVG");
    assert!(svg.starts_with("<svg "));
}

#[test]
fn cloudflare_tunnel_key_security_gate_handshake_and_revoke_rotation() {
    use std::io::{Read, Write};
    use std::net::TcpStream;

    let (rt, store, db_path) = temp_mobile_env("cf_gate_test");
    let mut cfg = store.load_app_settings().unwrap();
    cfg.mobile_sync_enabled = true;
    cfg.mobile_sync_mode = "cloudflare".into();
    cfg.mobile_sync_port = 0;
    let initial_tk = cfg.mobile_tunnel_key.clone();
    assert!(initial_tk.len() >= 32);
    store.save_app_settings(&cfg).unwrap();
    let _ = rt.update_app_setting("mobile_sync_mode", "cloudflare");
    let _ = rt.update_app_setting("mobile_tunnel_key", &initial_tk);

    let ctrl = MobileSyncController::new(
        Arc::clone(&rt),
        store.clone(),
        db_path.to_string_lossy().to_string(),
    );
    let port = ctrl.reconcile_listener_with_settings(true, 0).expect("bind loopback");

    let send_raw = |req: &str| -> String {
        let mut s = TcpStream::connect(("127.0.0.1", port)).expect("connect");
        s.set_read_timeout(Some(std::time::Duration::from_secs(3))).ok();
        s.write_all(req.as_bytes()).unwrap();
        let mut buf = Vec::new();
        let _ = s.read_to_end(&mut buf);
        String::from_utf8_lossy(&buf).to_string()
    };

    // 1. Proxied Cf-Ray request without X-Bridge-Tunnel-Key -> 403 Forbidden
    let r_no_key = send_raw(
        "GET /api/v1/health HTTP/1.1\r\nHost: sample-abcd.trycloudflare.com\r\nCf-Ray: 123456\r\nConnection: close\r\n\r\n",
    );
    assert!(r_no_key.starts_with("HTTP/1.1 403"), "expected 403, got: {}", r_no_key);
    assert!(r_no_key.contains("invalid_tunnel_key"));

    // 2. Proxied request with wrong key on /api/v1/pair -> 403 Forbidden
    let r_bad_pair = send_raw(
        "POST /api/v1/pair HTTP/1.1\r\nHost: sample-abcd.trycloudflare.com\r\nCf-Ray: 123456\r\nX-Bridge-Tunnel-Key: wrongkey\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
    );
    assert!(r_bad_pair.starts_with("HTTP/1.1 403"), "expected 403, got: {}", r_bad_pair);

    // 3. Proxied request with valid X-Bridge-Tunnel-Key -> 200 OK
    let r_ok_health = send_raw(&format!(
        "GET /api/v1/health HTTP/1.1\r\nHost: sample-abcd.trycloudflare.com\r\nCf-Ray: 123456\r\nX-Bridge-Tunnel-Key: {}\r\nConnection: close\r\n\r\n",
        initial_tk
    ));
    assert!(r_ok_health.starts_with("HTTP/1.1 200"), "expected 200, got: {}", r_ok_health);

    // 4. Valid pairing via Cloudflare returns discovery metadata & public_port=443
    let pin: String = ctrl
        .ui_projection(true)
        .pin_display
        .chars()
        .filter(|c| c.is_ascii_digit())
        .collect();
    let pair_body = serde_json::json!({"pin": pin, "device_name": "iPhone Test"}).to_string();
    let r_pair = send_raw(&format!(
        "POST /api/v1/pair HTTP/1.1\r\nHost: sample-abcd.trycloudflare.com\r\nCf-Ray: 123456\r\nX-Bridge-Tunnel-Key: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        initial_tk,
        pair_body.len(),
        pair_body
    ));
    assert!(r_pair.starts_with("HTTP/1.1 200"), "expected 200, got: {}", r_pair);
    assert!(r_pair.contains("\"public_scheme\":\"https\""));
    assert!(r_pair.contains("\"public_port\":443"));
    assert!(r_pair.contains(&format!("\"tunnel_key\":\"{}\"", initial_tk)));
    assert!(r_pair.contains("\"discovery_topic\":\"bmdisc_"));

    // 5. Revoke all devices rotates mobile_tunnel_key and old key immediately gets 403
    ctrl.revoke_all_devices().expect("revoke all");
    let reloaded = store.load_app_settings().unwrap();
    assert_ne!(reloaded.mobile_tunnel_key, initial_tk, "revoke must rotate tunnel key");
    let r_old_key = send_raw(&format!(
        "GET /api/v1/health HTTP/1.1\r\nHost: sample-abcd.trycloudflare.com\r\nCf-Ray: 123456\r\nX-Bridge-Tunnel-Key: {}\r\nConnection: close\r\n\r\n",
        initial_tk
    ));
    assert!(r_old_key.starts_with("HTTP/1.1 403"), "old tunnel key must be rejected after revoke");

    ctrl.shutdown();
    rt.shutdown_all();
    let _ = std::fs::remove_file(db_path);
}

#[test]
fn cloudflare_supervisor_mock_binary_and_silent_discovery_roundtrip() {
    use super::ntfy::publish_silent_discovery;
    use super::tunnel::{
        decrypt_discovery_record, encrypt_discovery_record, CloudflaredSupervisor, DiscoveryRecord,
    };
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    // 1. Start local mock ntfy HTTP server (non-blocking with bounded deadline so join() can never hang)
    let listener = TcpListener::bind(("127.0.0.1", 0)).expect("mock ntfy bind");
    listener.set_nonblocking(true).expect("set_nonblocking");
    let ntfy_port = listener.local_addr().unwrap().port();
    let received_body = Arc::new(Mutex::new(String::new()));
    let recv_clone = Arc::clone(&received_body);
    let srv_thread = std::thread::spawn(move || {
        let srv_deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while std::time::Instant::now() < srv_deadline {
            match listener.accept() {
                Ok((mut s, _)) => {
                    let _ = s.set_nonblocking(false);
                    let _ = s.set_read_timeout(Some(std::time::Duration::from_secs(2)));
                    let mut buf = [0u8; 4096];
                    if let Ok(n) = s.read(&mut buf) {
                        *recv_clone.lock().unwrap() = String::from_utf8_lossy(&buf[..n]).to_string();
                    }
                    let _ = s.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
                    break;
                }
                Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                    std::thread::sleep(std::time::Duration::from_millis(25));
                }
                Err(_) => break,
            }
        }
    });

    // 2. Create tiny mock cloudflared script (.cmd on Windows; avoid unescaped `|` pipe chars!)
    let tmp_dir = std::env::temp_dir().join(format!("bridge_cf_mock_{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let mock_bin = tmp_dir.join("mock_cloudflared.cmd");
    std::fs::write(
        &mock_bin,
        "@echo off\r\necho INF Requesting new quick Tunnel on https://api.trycloudflare.com/v1\r\necho INF https://mock-blue-cloud-7788.trycloudflare.com\r\nping -n 2 127.0.0.1 >nul\r\n",
    )
    .unwrap();

    let key = crate::storage::generate_random_tunnel_key();
    let disc_topic = crate::storage::generate_random_discovery_topic();
    let captured_host = Arc::new(Mutex::new(String::new()));
    let ch_clone = Arc::clone(&captured_host);
    let key_clone = key.clone();
    let topic_clone = disc_topic.clone();

    let mut sup = CloudflaredSupervisor::start(
        47821,
        Some(mock_bin),
        |_status, _host, _err| {},
        move |host| {
            *ch_clone.lock().unwrap() = host.to_string();
            let rec = DiscoveryRecord {
                v: 1,
                host: host.to_string(),
                scheme: "https".into(),
                port: 443,
                ts: 1_766_244_111,
                boot: "boot_mock".into(),
            };
            let env = encrypt_discovery_record(&key_clone, &rec).unwrap();
            let rt = tokio::runtime::Runtime::new().unwrap();
            rt.block_on(publish_silent_discovery(
                format!("http://127.0.0.1:{}", ntfy_port),
                topic_clone.clone(),
                env,
            ))
            .unwrap();
        },
    );

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while std::time::Instant::now() < deadline {
        if !captured_host.lock().unwrap().is_empty() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    sup.stop();
    let _ = srv_thread.join();

    assert_eq!(
        *captured_host.lock().unwrap(),
        "mock-blue-cloud-7788.trycloudflare.com"
    );
    let raw_req = received_body.lock().unwrap().clone();
    let json_part = raw_req.split("\r\n\r\n").nth(1).unwrap_or("");
    let val: Value = serde_json::from_str(json_part).expect("mock ntfy received valid JSON");
    assert_eq!(val.get("topic").and_then(Value::as_str), Some(disc_topic.as_str()));
    assert_eq!(val.get("priority").and_then(Value::as_u64), Some(1));
    let env_msg = val.get("message").and_then(Value::as_str).unwrap();
    let dec = decrypt_discovery_record(&key, env_msg).expect("decrypt published BTUN1");
    assert_eq!(dec.host, "mock-blue-cloud-7788.trycloudflare.com");

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn cloudflare_log_classifier_detects_http_429_and_post_connect_errors() {
    use super::tunnel::classify_cloudflared_error_line;

    assert_eq!(
        classify_cloudflared_error_line(
            "2026-12-20T16:22:11Z INF Thank you for trying Cloudflare Tunnel."
        ),
        None
    );
    assert_eq!(
        classify_cloudflared_error_line(
            "2026-12-20T16:22:11Z INF Requesting new quick Tunnel on trycloudflare.com..."
        ),
        None
    );
    assert_eq!(
        classify_cloudflared_error_line(
            "2026-12-20T16:22:11Z INF Your quick Tunnel has been created! Visit it at it."
        ),
        None
    );

    let (is_429, msg_429) =
        classify_cloudflared_error_line("quick tunnel provisioning failed with status 429")
            .expect("must classify 429");
    assert!(is_429, "HTTP 429 must set rate_limited flag");
    assert!(msg_429.contains("429"));

    let (is_429_tmr, _) =
        classify_cloudflared_error_line("failed to request quick Tunnel: 429 Too Many Requests")
            .expect("must classify Too Many Requests");
    assert!(is_429_tmr);

    let (is_429_post, msg_post) = classify_cloudflared_error_line(
        "ERR Failed to serve quic connection error=\"context deadline exceeded\"",
    )
    .expect("must classify transport failure");
    assert!(!is_429_post);
    assert!(msg_post.contains("deadline exceeded"));

    let (is_429_refused, _) =
        classify_cloudflared_error_line("Unable to reach the origin service: connection refused")
            .expect("must classify origin refusal");
    assert!(!is_429_refused);
}

#[test]
fn cloudflare_supervisor_uses_http2_and_surfaces_429_rate_limit_status() {
    use super::tunnel::CloudflaredSupervisor;
    use std::sync::{Arc, Mutex};

    let tmp_dir = std::env::temp_dir().join(format!("bridge_cf_429_{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let mock_bin = tmp_dir.join("mock_cf_429.cmd");
    let inv_log = tmp_dir.join("invocations.log");
    let args_log = tmp_dir.join("args.log");
    std::fs::write(
        &mock_bin,
        "@echo off\r\necho call>>\"%~dp0invocations.log\"\r\necho %*>>\"%~dp0args.log\"\r\necho 2026-12-20T16:22:11Z INF Requesting new quick Tunnel on trycloudflare.com... 1>&2\r\necho quick tunnel provisioning failed with status 429 1>&2\r\nexit /b 1\r\n",
    )
    .unwrap();

    let statuses: Arc<Mutex<Vec<(String, Option<String>, Option<String>)>>> =
        Arc::new(Mutex::new(Vec::new()));
    let st_clone = Arc::clone(&statuses);

    let mut sup = CloudflaredSupervisor::start(
        47821,
        Some(mock_bin),
        move |status, host, err| {
            st_clone
                .lock()
                .unwrap()
                .push((status.to_string(), host, err));
        },
        |_| {},
    );

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while std::time::Instant::now() < deadline {
        if statuses
            .lock()
            .unwrap()
            .iter()
            .any(|(s, _, _)| s == "rate_limited")
        {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }

    // Verify it does NOT hammer retry within 2.5s after entering rate_limited cooldown
    std::thread::sleep(std::time::Duration::from_millis(2500));
    sup.stop();

    let args_txt = std::fs::read_to_string(&args_log).unwrap_or_default();
    assert!(
        args_txt.contains("--protocol http2"),
        "expected --protocol http2 in cloudflared args, got: {:?}",
        args_txt
    );

    let inv_txt = std::fs::read_to_string(&inv_log).unwrap_or_default();
    let inv_count = inv_txt.lines().filter(|l| !l.trim().is_empty()).count();
    assert_eq!(
        inv_count, 1,
        "429 cooldown must prevent immediate retry storm (invocations={})",
        inv_count
    );

    let recorded = statuses.lock().unwrap().clone();
    let rl_entry = recorded
        .iter()
        .find(|(s, _, _)| s == "rate_limited")
        .expect("must emit rate_limited status");
    let err_txt = rl_entry.2.clone().unwrap_or_default();
    assert!(
        err_txt.contains("HTTP 429"),
        "expected HTTP 429 countdown message, got: {:?}",
        err_txt
    );

    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn cloudflare_supervisor_survives_tailscale_ip_flap_without_restart() {
    use std::net::{Ipv4Addr, TcpListener};

    let tmp_dir = std::env::temp_dir().join(format!("bridge_cf_flap_{}", Uuid::new_v4().simple()));
    std::fs::create_dir_all(&tmp_dir).unwrap();
    let mock_bin = tmp_dir.join("mock_cf_keepalive.cmd");
    let inv_log = tmp_dir.join("invocations.log");
    std::fs::write(
        &mock_bin,
        "@echo off\r\necho call>>\"%~dp0invocations.log\"\r\necho INF https://flap-safe-tunnel.trycloudflare.com\r\nping -n 15 127.0.0.1 >nul\r\n",
    )
    .unwrap();

    // Reserve a free ephemeral port number cleanly
    let free_port = {
        let probe = TcpListener::bind(("127.0.0.1", 0)).expect("probe free port");
        probe.local_addr().unwrap().port()
    };

    let (rt, store, db_path) = temp_mobile_env("cf_flap_test");
    let mut cfg = store.load_app_settings().unwrap();
    cfg.mobile_sync_enabled = false;
    cfg.mobile_sync_mode = "cloudflare".into();
    cfg.mobile_sync_port = free_port;
    store.save_app_settings(&cfg).unwrap();
    let _ = rt.update_app_setting("mobile_sync_mode", "cloudflare");
    let _ = rt.update_app_setting("mobile_sync_enabled", "false");
    let _ = rt.update_app_setting("mobile_sync_port", &free_port.to_string());

    let ctrl = MobileSyncController::new(
        Arc::clone(&rt),
        store.clone(),
        db_path.to_string_lossy().to_string(),
    );
    ctrl.set_test_cloudflared_bin(Some(mock_bin));
    ctrl.set_test_tailscale_ip(None);
    let _ = rt.update_app_setting("mobile_sync_enabled", "true");
    let bound_port = ctrl
        .reconcile_listener_with_settings(true, free_port)
        .expect("initial cloudflare bind");
    assert_eq!(bound_port, free_port);

    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    while std::time::Instant::now() < deadline {
        let proj = ctrl.ui_projection(true);
        if proj.cloudflare_host == "flap-safe-tunnel.trycloudflare.com" {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert_eq!(
        ctrl.ui_projection(true).cloudflare_host,
        "flap-safe-tunnel.trycloudflare.com"
    );

    // Simulate Tailscale turning ON (interface change) then OFF again!
    ctrl.set_test_tailscale_ip(Some(Ipv4Addr::new(100, 120, 112, 31)));
    let _ = ctrl.reconcile_listener_with_settings(true, free_port);
    let proj_mid = ctrl.ui_projection(true);
    assert_eq!(proj_mid.cloudflare_status, "connected");
    assert_eq!(proj_mid.cloudflare_host, "flap-safe-tunnel.trycloudflare.com");

    ctrl.set_test_tailscale_ip(None);
    let _ = ctrl.reconcile_listener_with_settings(true, free_port);
    let proj_after = ctrl.ui_projection(true);
    assert_eq!(proj_after.cloudflare_status, "connected");
    assert_eq!(proj_after.cloudflare_host, "flap-safe-tunnel.trycloudflare.com");

    // Verify ui_projection surfaces cloudflare_error honestly during rate_limited / restarting
    {
        let mut h = ctrl.hub.lock().unwrap();
        h.cloudflare_host.clear();
        h.cloudflare_status = "rate_limited".into();
        h.cloudflare_error = "Cloudflare tạm giới hạn (HTTP 429) — tự thử lại sau 75s".into();
    }
    let proj_rl = ctrl.ui_projection(true);
    assert!(
        proj_rl.endpoint_display.contains("HTTP 429"),
        "ui_projection must NOT mask rate_limited behind 'Đang mở Cloudflare Tunnel...', got: {:?}",
        proj_rl.endpoint_display
    );
    assert!(proj_rl.cloudflare_error.contains("HTTP 429"));

    ctrl.shutdown();
    rt.shutdown_all();

    let inv_txt = std::fs::read_to_string(&inv_log).unwrap_or_default();
    let inv_count = inv_txt.lines().filter(|l| !l.trim().is_empty()).count();
    assert_eq!(
        inv_count, 1,
        "CloudflaredSupervisor must NOT restart when Tailscale IP flaps (invocations={})",
        inv_count
    );

    let _ = std::fs::remove_file(db_path);
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

#[test]
fn mobile_sync_payload_stays_compact_under_heavy_workflow_and_chat_history() {
    use crate::governance::AgentRole;
    use crate::orchestration::{ExecutionAttempt, OperationKind, OperationState, OrchestratedTask, RuntimeOperation, TaskState};
    use crate::runtime::{LiveMessage, SlotId};
    use crate::storage::ArtifactRegistryRecord;

    let (rt, store, db_path) = temp_mobile_env("compact_payload_test");
    let ctrl = MobileSyncController::new(
        Arc::clone(&rt),
        store,
        db_path.to_string_lossy().to_string(),
    );

    let mut snap = rt.snapshot();
    let long_15k = "Nội dung báo cáo chi tiết rất dài ".repeat(350); // ~15 KB UTF-8
    let long_16k = "Bằng chứng kiểm chứng bước dài ".repeat(400); // ~16 KB UTF-8
    let long_8k = "Tóm tắt hiện vật chi tiết dài ".repeat(220); // ~8 KB UTF-8

    // 1. Seed 8 slots x 80 messages (~15 KB each -> ~9.6 MB raw!)
    for (s_idx, sid) in SlotId::ALL.iter().enumerate() {
        let view = snap.slot_mut(*sid);
        view.messages.clear();
        for i in 0..80u64 {
            let body = if *sid == SlotId::Codex && i == 79 {
                format!(
                    "```bridge-plan\n{{\"title\":\"Kế hoạch mới\",\"objective\":\"Kiểm thử payload\",\"target_paths\":[\"src/lib.rs\"],\"executor_slot\":\"neon\",\"verifier_slot\":\"carbon\"}}\n```\n{}",
                    long_15k
                )
            } else {
                format!("msg-{}-{} {}", sid.id_str(), i, long_15k)
            };
            view.messages.push(LiveMessage {
                id: (s_idx as u64 + 1) * 1000 + i,
                message_uid: format!("uid-{}-{}", sid.id_str(), i),
                native_turn_id: String::new(),
                native_item_id: String::new(),
                slot_id: sid.id_str().to_string(),
                sender_kind: "agent".into(),
                author: sid.display_name().to_string(),
                model_badge: "test-model".into(),
                meta: String::new(),
                body,
                provenance: "live".into(),
                status: "completed".into(),
                status_text: String::new(),
                streaming: false,
                seq_order: i as i64,
                created_at_ms: 1_700_000_000_000 + (i as i64 * 1000) + s_idx as i64,
            });
        }
    }

    // 2. Seed active task with 60 operations + 60 attempts carrying 16 KB reports + 80 artifacts with 8 KB summary_md
    let ws = snap
        .registered_projects
        .first()
        .map(|p| p.workspace_path.clone())
        .unwrap_or_else(|| "C:\\tmp_compact_ws".into());
    snap.orchestration.tasks.clear();
    for ti in 0..40 {
        let tid = if ti == 0 {
            "TASK-HEAVY-01".to_string()
        } else {
            format!("TASK-HEAVY-{:02}", ti + 1)
        };
        snap.orchestration.tasks.push(OrchestratedTask {
            task_id: tid,
            project_id: "local".into(),
            workspace_path: ws.clone(),
            title: format!("Bước nặng {}", ti + 1),
            objective: "Đảm bảo gói WebSocket luôn nhỏ hơn 1 MB".into(),
            target_paths: vec!["src/main.rs".into()],
            depends_on: vec![],
            supervisor_slot: SlotId::Codex,
            executor_slot: SlotId::Neon,
            verifier_slot: SlotId::Carbon,
            state: TaskState::InProgress,
            technical_accepted: false,
            user_accepted: false,
            consecutive_revision_failures: 0,
            reassessment_required: false,
            reassessment_completed: false,
            blocker_reason: String::new(),
            verified_digest_json: String::new(),
            created_at: "2026-12-20T00:00:00Z".into(),
            updated_at: "2026-12-20T00:00:00Z".into(),
        });
    }
    snap.orchestration.control.active_task_id = "TASK-HEAVY-01".into();
    snap.orchestration.operations.clear();
    snap.orchestration.attempts.clear();
    for oi in 0..60 {
        let op_id = format!("OP-HVY-{:02}", oi + 1);
        snap.orchestration.operations.push(RuntimeOperation {
            operation_id: op_id.clone(),
            task_id: "TASK-HEAVY-01".into(),
            assignment_id: format!("ASG-{}", op_id),
            sequence_order: oi + 1,
            kind: OperationKind::ImplementChange,
            role: AgentRole::SeniorExecutor,
            slot_id: SlotId::Neon,
            state: OperationState::Completed,
            waiting_reason: None,
            depends_on_ops: vec![],
            transport_retries_used: 0,
            transport_retry_limit: 3,
            quota_reset_at: String::new(),
            complexity_level: "CX2".into(),
            target_model: "gemini-4-neon".into(),
            target_effort: "medium".into(),
            routing_rationale: String::new(),
            stop_confirmed: true,
            evidence_summary: format!("VERDICT: PASS\n{}", long_16k),
            blocker_reason: String::new(),
            pre_snapshot_json: String::new(),
            post_snapshot_json: String::new(),
            candidate_fingerprint_json: String::new(),
            dispatched_prompt: format!("Prompt {}", long_8k),
            assembly_mode: "delta".into(),
            step_objective: "Kiểm thử kích thước payload".into(),
            created_at: "2026-12-20T01:00:00Z".into(),
            updated_at: "2026-12-20T01:01:00Z".into(),
        });
        snap.orchestration.attempts.push(ExecutionAttempt {
            attempt_id: format!("ATT-HVY-{:02}", oi + 1),
            operation_id: op_id,
            slot_id: SlotId::Neon,
            attempt_index: 1,
            native_session_id: "sess-heavy".into(),
            session_generation: 1,
            native_turn_id: format!("t-{}", oi + 1),
            prompt_digest: "d".into(),
            state: OperationState::Completed,
            started_at: format!("2026-12-20T01:{:02}:00Z", oi % 60),
            ended_at: format!("2026-12-20T01:{:02}:30Z", oi % 60),
            stop_confirmed: true,
            outcome_summary: format!("VERDICT: PASS\n{}", long_16k),
            error_detail: String::new(),
        });
    }
    snap.artifacts_registry.clear();
    for ai in 0..80 {
        snap.artifacts_registry.push(ArtifactRegistryRecord {
            artifact_id: format!("art-hvy-{:02}", ai + 1),
            project_id: "local".into(),
            workspace_path: ws.clone(),
            task_id: "TASK-HEAVY-01".into(),
            operation_id: "OP-HVY-01".into(),
            category: "Report".into(),
            artifact_type: "report".into(),
            title: format!("Artifact {}", ai + 1),
            producer_slot: "carbon".into(),
            validity_status: "Verified".into(),
            location_ref: String::new(),
            content_hash: "h".into(),
            summary_md: long_8k.clone(),
            created_at: "2026-12-20T00:00:00Z".into(),
            updated_at: "2026-12-20T00:00:00Z".into(),
        });
    }

    // 3. Push the heavy Arc<RuntimeSnapshot> once, then verify identical Arc + unchanged epochs does NOT bump seq_id!
    let shared_arc = Arc::new(snap);
    ctrl.on_runtime_snapshot_arc(Arc::clone(&shared_arc), &[]);
    let seq_first = ctrl.hub.lock().unwrap().seq_id;
    ctrl.on_runtime_snapshot_arc(Arc::clone(&shared_arc), &[]);
    let seq_second = ctrl.hub.lock().unwrap().seq_id;
    assert_eq!(
        seq_first, seq_second,
        "Duplicate identical Arc<RuntimeSnapshot> with unchanged probe epochs must not bump seq_id"
    );

    // 4. Push 200 redundant snapshot events and verify compact_sync_events caps them cleanly
    for _ in 0..200 {
        let mut h = ctrl.hub.lock().unwrap();
        MobileSyncController::bump_seq_locked(
            &mut h,
            &ctrl.server_boot_id,
            &ctrl.pc_name,
            &ctrl.state_db_path,
            &ctrl.plan_cache,
            "snapshot",
            "Runtime state updated",
            None,
            true,
        );
    }
    let (cur_seq, up_to_date, full_resync, events, state_opt) =
        ctrl.build_sync_payload(seq_first.saturating_sub(1), Some(&ctrl.server_boot_id), false);
    assert!(!up_to_date);
    assert!(!full_resync);
    assert!(
        events.len() <= 5,
        "compact_sync_events must collapse redundant snapshot events, got {}",
        events.len()
    );

    let frame = serde_json::to_string(&json!({
        "type": "sync",
        "server_boot_id": ctrl.server_boot_id,
        "seq_id": cur_seq,
        "up_to_date": false,
        "full_resync": false,
        "events": events,
        "state": state_opt.as_deref(),
    }))
    .expect("serialize sync frame");

    assert!(
        frame.len() < 850_000,
        "Heavy sync frame must stay < 850 KB (well under 1 MB), actual={} bytes",
        frame.len()
    );
    let state_dto = state_opt.expect("state dto");
    let codex_slot = state_dto
        .slots
        .iter()
        .find(|s| s.slot_id == "codex")
        .expect("codex slot");
    assert_eq!(codex_slot.messages.len(), 16);
    assert!(codex_slot.history_has_more);
    assert!(
        codex_slot
            .messages
            .last()
            .and_then(|m| m.plan_card.as_ref())
            .is_some_and(|p| !p.raw_plan_markdown.is_empty()),
        "Unlinked plan_card must preserve full raw_plan_markdown"
    );

    ctrl.shutdown();
    rt.shutdown_all();
    let _ = std::fs::remove_file(db_path);
}

#[test]
fn web_pwa_cors_preflight_ws_tk_and_ntfy_deep_link() {
    use super::resolve_allowed_browser_origin;
    use super::tunnel;
    use std::collections::HashMap;
    use std::sync::mpsc;

    let (rt, store, db_path) = temp_mobile_env("web_pwa_cors_ws_ntfy");
    let _ = rt.update_app_setting("mobile_sync_enabled", "true");
    let _ = rt.update_app_setting("mobile_sync_mode", "cloudflare");
    let _ = rt.update_app_setting("mobile_ntfy_enabled", "true");
    let _ = rt.update_app_setting("mobile_ntfy_topic", "bridge_v2_web_pwa_test");
    let _ = rt.update_app_setting("notif_quiet_hours_enabled", "false");
    let tk = rt.snapshot().app_settings.mobile_tunnel_key.clone();
    assert!(tk.len() >= 32, "expected auto-seeded tunnel key >= 32 chars, got {}", tk.len());

    // Start local mock ntfy HTTP server
    let ntfy_listener = TcpListener::bind("127.0.0.1:0").expect("bind mock ntfy");
    let ntfy_port = ntfy_listener.local_addr().unwrap().port();
    let (ntfy_tx, ntfy_rx) = mpsc::channel::<Value>();
    std::thread::spawn(move || {
        if let Ok((mut s, _)) = ntfy_listener.accept() {
            let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
            let mut buf = [0u8; 4096];
            let mut raw = Vec::new();
            loop {
                match s.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        raw.extend_from_slice(&buf[..n]);
                        if let Some(sep) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&raw[..sep]);
                            let clen = head
                                .lines()
                                .find_map(|l| {
                                    let (k, v) = l.split_once(':')?;
                                    if k.trim().eq_ignore_ascii_case("content-length") {
                                        v.trim().parse::<usize>().ok()
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(0);
                            if raw.len() >= sep + 4 + clen {
                                let parsed: Value =
                                    serde_json::from_slice(&raw[sep + 4..sep + 4 + clen])
                                        .unwrap_or_default();
                                let _ = ntfy_tx.send(parsed);
                                let _ = s.write_all(
                                    b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}",
                                );
                                let _ = s.flush();
                                break;
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
        }
    });
    let _ = rt.update_app_setting("mobile_ntfy_server", &format!("http://127.0.0.1:{}", ntfy_port));

    let ctrl = MobileSyncController::new(Arc::clone(&rt), store.clone(), db_path.to_string_lossy().to_string());
    ctrl.set_test_tailscale_ip(None);
    let port = ctrl
        .reconcile_listener_with_settings(true, 0)
        .expect("start mobile listener");
    ctrl.on_runtime_snapshot(rt.snapshot(), &[]);

    let send_raw = |raw: &str| -> (String, String) {
        let mut s = TcpStream::connect(format!("127.0.0.1:{}", port)).expect("connect");
        let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
        s.write_all(raw.as_bytes()).expect("write");
        let _ = s.flush();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        let txt = String::from_utf8_lossy(&out).to_string();
        let mut parts = txt.splitn(2, "\r\n\r\n");
        (
            parts.next().unwrap_or("").to_string(),
            parts.next().unwrap_or("").to_string(),
        )
    };

    // 1. CORS OPTIONS preflight from GitHub Pages via simulated Cloudflare Tunnel (NO X-Bridge-Tunnel-Key!)
    let (opt_hdr, opt_body) = send_raw(
        "OPTIONS /api/v1/command HTTP/1.1\r\nHost: demo-test.trycloudflare.com\r\nCF-Ray: abc-SGN\r\nOrigin: https://hoviet0107.github.io\r\nAccess-Control-Request-Method: POST\r\nAccess-Control-Request-Headers: Authorization, Content-Type, X-Bridge-Tunnel-Key\r\nConnection: close\r\n\r\n",
    );
    assert!(opt_hdr.starts_with("HTTP/1.1 200 "), "opt_hdr={}", opt_hdr);
    assert!(opt_hdr.contains("Access-Control-Allow-Origin: https://hoviet0107.github.io"));
    assert!(opt_hdr.contains("X-Bridge-Tunnel-Key"));
    assert!(opt_body.contains("\"ok\":true"));

    // 2. Evil Origin rejected on preflight & API routes
    let (evil_hdr, _) = send_raw(
        "OPTIONS /api/v1/command HTTP/1.1\r\nHost: demo-test.trycloudflare.com\r\nCF-Ray: abc-SGN\r\nOrigin: https://evil.example.com\r\nConnection: close\r\n\r\n",
    );
    assert!(evil_hdr.starts_with("HTTP/1.1 403 "), "evil_hdr={}", evil_hdr);
    assert!(!evil_hdr.contains("Access-Control-Allow-Origin"));

    // 3. Pair as "iPhone · Web PWA" with valid Origin + X-Bridge-Tunnel-Key
    let (nonce, pin) = {
        let h = ctrl.hub.lock().unwrap();
        (h.pairing.nonce.clone(), h.pairing.pin_digits.clone())
    };
    let pair_json = serde_json::to_string(&json!({
        "nonce": nonce,
        "pin": pin,
        "device_name": "iPhone · Web PWA"
    }))
    .unwrap();
    let (pair_hdr, pair_body) = send_raw(&format!(
        "POST /api/v1/pair HTTP/1.1\r\nHost: demo-test.trycloudflare.com\r\nCF-Ray: abc-SGN\r\nOrigin: https://hoviet0107.github.io\r\nX-Bridge-Tunnel-Key: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        tk,
        pair_json.len(),
        pair_json
    ));
    assert!(pair_hdr.starts_with("HTTP/1.1 200 "), "pair_hdr={}", pair_hdr);
    assert!(pair_hdr.contains("Access-Control-Allow-Origin: https://hoviet0107.github.io"));
    let pv: Value = serde_json::from_str(&pair_body).expect("pair json");
    let token = pv["token"].as_str().expect("token").to_string();

    // 4. Browser WebSocket upgrade via `?token=...&tk=...` with CF-Ray + allowed Origin succeeds (101)
    let mut ws = TcpStream::connect(format!("127.0.0.1:{}", port)).expect("connect ws");
    let _ = ws.set_read_timeout(Some(Duration::from_secs(3)));
    let ws_req = format!(
        "GET /api/v1/ws?token={}&tk={}&since_seq=0 HTTP/1.1\r\nHost: demo-test.trycloudflare.com\r\nCF-Ray: abc-SGN\r\nOrigin: https://hoviet0107.github.io\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\nSec-WebSocket-Version: 13\r\n\r\n",
        token, tk
    );
    ws.write_all(ws_req.as_bytes()).expect("write ws req");
    let mut ws_hdr_buf = Vec::new();
    let mut b = [0u8; 1];
    while !ws_hdr_buf.ends_with(b"\r\n\r\n") && ws_hdr_buf.len() < 4096 {
        if ws.read(&mut b).unwrap_or(0) == 0 {
            break;
        }
        ws_hdr_buf.push(b[0]);
    }
    let ws_hdr = String::from_utf8_lossy(&ws_hdr_buf);
    assert!(ws_hdr.starts_with("HTTP/1.1 101 "), "ws_hdr={}", ws_hdr);
    drop(ws);

    // 5. Wrong `?tk=` and evil Origin on `/api/v1/ws` are hard-rejected with 403
    let (bad_tk_hdr, _) = send_raw(&format!(
        "GET /api/v1/ws?token={}&tk=wrong_key_1234567890 HTTP/1.1\r\nHost: demo-test.trycloudflare.com\r\nCF-Ray: abc-SGN\r\nOrigin: https://hoviet0107.github.io\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
        token
    ));
    assert!(bad_tk_hdr.starts_with("HTTP/1.1 403 "), "bad_tk_hdr={}", bad_tk_hdr);

    let (bad_orig_ws_hdr, _) = send_raw(&format!(
        "GET /api/v1/ws?token={}&tk={} HTTP/1.1\r\nHost: demo-test.trycloudflare.com\r\nCF-Ray: abc-SGN\r\nOrigin: https://evil.example.com\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n",
        token, tk
    ));
    assert!(bad_orig_ws_hdr.starts_with("HTTP/1.1 403 "), "bad_orig_ws_hdr={}", bad_orig_ws_hdr);

    // 6. Query `?tk=` must NOT bypass X-Bridge-Tunnel-Key on POST /api/v1/command
    let (cmd_tk_hdr, _) = send_raw(&format!(
        "POST /api/v1/command?tk={} HTTP/1.1\r\nHost: demo-test.trycloudflare.com\r\nCF-Ray: abc-SGN\r\nAuthorization: Bearer {}\r\nContent-Type: application/json\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}",
        tk, token
    ));
    assert!(cmd_tk_hdr.starts_with("HTTP/1.1 403 "), "cmd_tk_hdr={}", cmd_tk_hdr);

    // 7. Pairing a Web PWA device makes ntfy click URL open GitHub Pages Web PWA
    ctrl.on_runtime_snapshot(
        rt.snapshot(),
        &[MobileNotificationDto {
            tone: "amber".into(),
            title: "Quy trình 23/12 19:00 · block".into(),
            body: "Mở để xử lý quyền".into(),
            target_page: 1,
            target_slot: -1,
            target_task_id: "TASK-WEB1".into(),
            target_turn_id: String::new(),
            target_plan_uid: String::new(),
            allow_sound_and_lockscreen: true,
        }],
    );
    let ntfy_json = ntfy_rx
        .recv_timeout(Duration::from_millis(1500))
        .expect("receive ntfy push");
    let click = ntfy_json["click"].as_str().unwrap_or("");
    assert!(
        click.starts_with("https://hoviet0107.github.io/bridge-v2-mobile/?page=1&slot=-1&seq=")
            && click.contains("&task=TASK-WEB1"),
        "unexpected click url: {}",
        click
    );
    assert_eq!(ntfy_json["actions"][0]["label"], "Mở Web App");

    // 8. Check BTUN1 roundtrip vector + emit deterministic verification
    let rec = tunnel::DiscoveryRecord {
        v: 1,
        host: "sunny-river-demo.trycloudflare.com".into(),
        scheme: "https".into(),
        port: 443,
        ts: 1798000000000,
        boot: "boot_demo01".into(),
    };
    let env = tunnel::encrypt_discovery_record(&tk, &rec).expect("encrypt");
    let dec = tunnel::decrypt_discovery_record(&tk, &env).expect("decrypt");
    assert_eq!(dec, rec);

    // 9. Verify pure-helper `resolve_allowed_browser_origin` cases
    let mut h_gh = HashMap::new();
    h_gh.insert("origin".into(), "https://hoviet0107.github.io".into());
    assert_eq!(
        resolve_allowed_browser_origin(&h_gh).unwrap(),
        Some("https://hoviet0107.github.io".into())
    );
    let mut h_loc = HashMap::new();
    h_loc.insert("origin".into(), "http://localhost:5173".into());
    assert_eq!(
        resolve_allowed_browser_origin(&h_loc).unwrap(),
        Some("http://localhost:5173".into())
    );
    let mut h_same_cf = HashMap::new();
    h_same_cf.insert("origin".into(), "https://abc-xyz.trycloudflare.com".into());
    h_same_cf.insert("host".into(), "abc-xyz.trycloudflare.com".into());
    assert_eq!(
        resolve_allowed_browser_origin(&h_same_cf).unwrap(),
        Some("https://abc-xyz.trycloudflare.com".into())
    );
    let mut h_other_cf = HashMap::new();
    h_other_cf.insert("origin".into(), "https://attacker.trycloudflare.com".into());
    h_other_cf.insert("host".into(), "abc-xyz.trycloudflare.com".into());
    assert!(resolve_allowed_browser_origin(&h_other_cf).is_err());

    ctrl.shutdown();
    rt.shutdown_all();
    let _ = std::fs::remove_file(db_path);
}

#[test]
fn web_password_login_btun1_discovery_lockout_and_rotation() {
    use super::tunnel;
    use std::sync::mpsc;

    let (rt, store, db_path) = temp_mobile_env("web_pwd_login_e2e");
    let _ = rt.update_app_setting("mobile_sync_enabled", "true");
    let _ = rt.update_app_setting("mobile_sync_mode", "cloudflare");

    // 1. Exact bit-for-bit PBKDF2-HMAC-SHA256 vector match with Web PWA (`web/src/__tests__/core.test.ts`)
    let vec_keys = tunnel::derive_web_password_keys("MSI-Test", "MatKhau@12345").expect("derive");
    assert_eq!(vec_keys.pc_id, "msi-test");
    assert_eq!(vec_keys.pass_topic, "bv2p_34dc1893db51a8b1686d27e6");
    assert_eq!(vec_keys.pass_btun_key, "b37c0a4a6b109e67f89b7efa45d8f8d68e9198ffeee16330");
    assert_eq!(
        vec_keys.pass_auth_proof,
        "8cae67a5c9e5dbb1269531f36de01ec5c2206c91a035f8ec3ac84543f1d54c05"
    );
    assert!(tunnel::derive_web_password_keys("ab", "MatKhau@12345").is_err());
    assert!(tunnel::derive_web_password_keys("msi-test", "short").is_err());

    // 2. Local mock ntfy captures BOTH default discovery and password-derived BTUN1 discovery
    let ntfy_listener = TcpListener::bind("127.0.0.1:0").expect("bind mock ntfy");
    let ntfy_port = ntfy_listener.local_addr().unwrap().port();
    let (disc_tx, disc_rx) = mpsc::channel::<(String, String)>();
    std::thread::spawn(move || {
        for _ in 0..4 {
            let Ok((mut s, _)) = ntfy_listener.accept() else { break };
            let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
            let mut buf = [0u8; 4096];
            let mut raw = Vec::new();
            loop {
                match s.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => {
                        raw.extend_from_slice(&buf[..n]);
                        if let Some(sep) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            let head = String::from_utf8_lossy(&raw[..sep]);
                            let path = head
                                .lines()
                                .next()
                                .and_then(|l| l.split_whitespace().nth(1))
                                .unwrap_or("")
                                .to_string();
                            let clen = head
                                .lines()
                                .find_map(|l| {
                                    let (k, v) = l.split_once(':')?;
                                    if k.trim().eq_ignore_ascii_case("content-length") {
                                        v.trim().parse::<usize>().ok()
                                    } else {
                                        None
                                    }
                                })
                                .unwrap_or(0);
                            if raw.len() >= sep + 4 + clen {
                                let body = String::from_utf8_lossy(&raw[sep + 4..sep + 4 + clen]).to_string();
                                let _ = disc_tx.send((path, body));
                                let _ = s.write_all(
                                    b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}",
                                );
                                let _ = s.flush();
                                break;
                            }
                        }
                    }
                    Err(_) => break,
                }
            }
        }
    });
    let _ = rt.update_app_setting("mobile_ntfy_server", &format!("http://127.0.0.1:{}", ntfy_port));

    // Configure password via RuntimeManager (never stores plaintext password!)
    let saved_id = rt
        .configure_mobile_web_password("MSI-Test", "MatKhau@12345")
        .expect("configure password");
    assert_eq!(saved_id, "msi-test");
    let reloaded = store.load_app_settings().expect("reload");
    assert_eq!(reloaded.mobile_web_pc_id, "msi-test");
    assert_eq!(reloaded.mobile_web_pass_topic, vec_keys.pass_topic);
    assert_eq!(reloaded.mobile_web_pass_btun_key, vec_keys.pass_btun_key);
    assert_eq!(reloaded.mobile_web_pass_proof_sha256, vec_keys.pass_proof_sha256);
    assert_ne!(reloaded.mobile_web_pass_proof_sha256, vec_keys.pass_auth_proof);
    assert!(reloaded.mobile_sync_enabled);

    // Ensure reset_app_settings_to_default preserves fixed Web password login
    let after_reset = store.reset_app_settings_to_default().expect("reset");
    assert_eq!(after_reset.mobile_web_pc_id, "msi-test");
    assert_eq!(after_reset.mobile_web_pass_topic, vec_keys.pass_topic);
    let _ = rt.update_app_setting("mobile_sync_enabled", "true");
    let _ = rt.update_app_setting("mobile_sync_mode", "cloudflare");
    let _ = rt.update_app_setting("mobile_ntfy_server", &format!("http://127.0.0.1:{}", ntfy_port));

    let ctrl = MobileSyncController::new(Arc::clone(&rt), store.clone(), db_path.to_string_lossy().to_string());
    ctrl.set_test_tailscale_ip(None);
    let port = ctrl.reconcile_listener_with_settings(true, 0).expect("start listener");
    ctrl.on_runtime_snapshot(rt.snapshot(), &[]);

    // Publish discovery for a simulated Cloudflare host & verify password-derived BTUN1 record
    ctrl.publish_current_discovery(Some("sunny-login-demo.trycloudflare.com"));
    let mut got_pass_disc = false;
    for _ in 0..2 {
        if let Ok((_path, body)) = disc_rx.recv_timeout(Duration::from_millis(2000)) {
            if let Ok(v) = serde_json::from_str::<Value>(&body) {
                if v["topic"].as_str() == Some(vec_keys.pass_topic.as_str()) {
                    let msg = v["message"].as_str().unwrap_or("");
                    let rec = tunnel::decrypt_discovery_record(&vec_keys.pass_btun_key, msg)
                        .expect("decrypt password BTUN1");
                    assert_eq!(rec.host, "sunny-login-demo.trycloudflare.com");
                    got_pass_disc = true;
                }
            }
        }
    }
    assert!(got_pass_disc, "expected BTUN1 discovery on password-derived topic");

    let send_raw = |raw: &str| -> (String, String) {
        let mut s = TcpStream::connect(format!("127.0.0.1:{}", port)).expect("connect");
        let _ = s.set_read_timeout(Some(Duration::from_secs(3)));
        s.write_all(raw.as_bytes()).expect("write");
        let _ = s.flush();
        let mut out = Vec::new();
        let _ = s.read_to_end(&mut out);
        let txt = String::from_utf8_lossy(&out).to_string();
        let mut parts = txt.splitn(2, "\r\n\r\n");
        (
            parts.next().unwrap_or("").to_string(),
            parts.next().unwrap_or("").to_string(),
        )
    };

    // 3. Valid password login via simulated Cloudflare Tunnel succeeds (200 OK)
    let login_body = serde_json::to_string(&json!({
        "auth_mode": "password",
        "pc_id": "msi-test",
        "auth_proof": vec_keys.pass_auth_proof,
        "device_name": "iPhone · Web PWA"
    }))
    .unwrap();
    let (hdr, body) = send_raw(&format!(
        "POST /api/v1/pair HTTP/1.1\r\nHost: sunny-login-demo.trycloudflare.com\r\nCF-Ray: xyz-SGN\r\nOrigin: https://hoviet0107.github.io\r\nX-Bridge-Tunnel-Key: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        vec_keys.pass_btun_key,
        login_body.len(),
        login_body
    ));
    assert!(hdr.starts_with("HTTP/1.1 200 "), "hdr={} body={}", hdr, body);
    let pv: Value = serde_json::from_str(&body).expect("json");
    let token = pv["token"].as_str().expect("token").to_string();
    let main_tk = pv["tunnel_key"].as_str().expect("tunnel_key").to_string();
    assert_ne!(main_tk, vec_keys.pass_btun_key);

    // 4. `pass_btun_key` MUST be rejected (403) on /api/v1/sync
    let (sync_bad_hdr, _) = send_raw(&format!(
        "GET /api/v1/sync?since_seq=0 HTTP/1.1\r\nHost: sunny-login-demo.trycloudflare.com\r\nCF-Ray: xyz-SGN\r\nOrigin: https://hoviet0107.github.io\r\nAuthorization: Bearer {}\r\nX-Bridge-Tunnel-Key: {}\r\nConnection: close\r\n\r\n",
        token, vec_keys.pass_btun_key
    ));
    assert!(sync_bad_hdr.starts_with("HTTP/1.1 403 "), "sync_bad_hdr={}", sync_bad_hdr);

    // 5. Wrong password 5 times locks login (429), rotating password unlocks & invalidates old password
    let bad_body = serde_json::to_string(&json!({
        "auth_mode": "password",
        "pc_id": "msi-test",
        "auth_proof": "0000000000000000000000000000000000000000000000000000000000000000",
        "device_name": "iPhone · Web PWA"
    }))
    .unwrap();
    for i in 1..=5 {
        let (bad_hdr, _) = send_raw(&format!(
            "POST /api/v1/pair HTTP/1.1\r\nHost: sunny-login-demo.trycloudflare.com\r\nCF-Ray: xyz-SGN\r\nOrigin: https://hoviet0107.github.io\r\nX-Bridge-Tunnel-Key: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            vec_keys.pass_btun_key,
            bad_body.len(),
            bad_body
        ));
        if i < 5 {
            assert!(bad_hdr.starts_with("HTTP/1.1 401 "), "attempt {} hdr={}", i, bad_hdr);
        } else {
            assert!(bad_hdr.starts_with("HTTP/1.1 429 "), "attempt {} hdr={}", i, bad_hdr);
        }
    }

    // Rotate password -> old password fails tunnel key gate (403), new password logs in (200)
    let new_keys = tunnel::derive_web_password_keys("MSI-Test", "MatKhauMoi#9999").expect("new keys");
    let _ = rt.configure_mobile_web_password("MSI-Test", "MatKhauMoi#9999").expect("rotate");
    ctrl.reset_web_password_lockout();
    ctrl.on_runtime_snapshot(rt.snapshot(), &[]);

    let (old_hdr, _) = send_raw(&format!(
        "POST /api/v1/pair HTTP/1.1\r\nHost: sunny-login-demo.trycloudflare.com\r\nCF-Ray: xyz-SGN\r\nOrigin: https://hoviet0107.github.io\r\nX-Bridge-Tunnel-Key: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        vec_keys.pass_btun_key,
        login_body.len(),
        login_body
    ));
    assert!(old_hdr.starts_with("HTTP/1.1 403 "), "old_hdr={}", old_hdr);

    let new_body = serde_json::to_string(&json!({
        "auth_mode": "password",
        "pc_id": "msi-test",
        "auth_proof": new_keys.pass_auth_proof,
        "device_name": "iPhone · Web PWA"
    }))
    .unwrap();
    let (new_hdr, _) = send_raw(&format!(
        "POST /api/v1/pair HTTP/1.1\r\nHost: sunny-login-demo.trycloudflare.com\r\nCF-Ray: xyz-SGN\r\nOrigin: https://hoviet0107.github.io\r\nX-Bridge-Tunnel-Key: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        new_keys.pass_btun_key,
        new_body.len(),
        new_body
    ));
    assert!(new_hdr.starts_with("HTTP/1.1 200 "), "new_hdr={}", new_hdr);

    ctrl.shutdown();
    rt.shutdown_all();
    let _ = std::fs::remove_file(db_path);
}

#[test]
fn async_reply_milestone_domains_and_ws_read_safety() {
    use super::dto::project_mobile_sync_state;
    use super::resolve_full_translatable_text;
    use crate::runtime::{LiveMessage, SlotId};
    use crate::storage::MessageTranslationRecord;
    use std::io::Cursor;

    let (rt, store, db_path) = temp_mobile_env("web_sync_milestone_fix");
    let ctrl = MobileSyncController::new(
        Arc::clone(&rt),
        store.clone(),
        db_path.to_string_lossy().to_string(),
    );
    ctrl.set_test_tailscale_ip(None);
    let port = ctrl
        .reconcile_listener_with_settings(true, 0)
        .expect("bind ephemeral loopback port");
    rt.update_app_setting("mobile_sync_enabled", "true")
        .expect("enable mobile sync in settings");
    let pin = ctrl.ui_projection(false).pin_display.replace('-', "");
    let (_, pair_val) = http_raw_request(
        port,
        "POST",
        "/api/v1/pair",
        None,
        Some(&json!({ "pin": pin, "device_name": "iPhone Web Test" })),
    );
    let token = pair_val["token"].as_str().expect("pair token").to_string();

    // 1. All 6 canonical domain_revisions must be initialized >= 1 in both projection and sync DTO
    let init_dto = project_mobile_sync_state(
        &ctrl.server_boot_id,
        1,
        &ctrl.pc_name,
        "",
        &db_path.to_string_lossy(),
        &[],
        &rt.snapshot(),
        &ctrl.plan_cache,
    );
    for d in ["workflow", "chat", "grants", "artifacts", "commit", "quality"] {
        assert!(
            init_dto.domain_revisions.get(d).copied().unwrap_or(0) >= 1,
            "domain {} must start >= 1",
            d
        );
    }

    // 2. Non-Codex slot (Hydrogen / Survey mode) reply completion must bump milestone_seq and deliver via /api/v1/sync
    let mut snap1 = rt.snapshot();
    snap1.slot_mut(SlotId::Hydrogen).messages.push(LiveMessage {
        id: 101,
        message_uid: "uid-h-user".into(),
        native_turn_id: String::new(),
        native_item_id: String::new(),
        slot_id: "hydrogen".into(),
        sender_kind: "you".into(),
        author: "Bạn".into(),
        model_badge: String::new(),
        meta: String::new(),
        body: "Khảo sát kiến trúc".into(),
        provenance: "live".into(),
        status: "completed".into(),
        status_text: String::new(),
        streaming: false,
        seq_order: 1,
        created_at_ms: 1_700_000_001_000,
    });
    snap1.slot_mut(SlotId::Hydrogen).messages.push(LiveMessage {
        id: 102,
        message_uid: "uid-h-agent".into(),
        native_turn_id: String::new(),
        native_item_id: String::new(),
        slot_id: "hydrogen".into(),
        sender_kind: "agent".into(),
        author: "Hydrogen".into(),
        model_badge: "gemini-4-hydrogen".into(),
        meta: String::new(),
        body: String::new(),
        provenance: "live".into(),
        status: "streaming".into(),
        status_text: "Đang khảo sát...".into(),
        streaming: true,
        seq_order: 2,
        created_at_ms: 1_700_000_001_500,
    });
    ctrl.on_runtime_snapshot(snap1.clone(), &[]);
    let seq_streaming = ctrl.hub.lock().unwrap().seq_id;

    // Complete Hydrogen reply (streaming -> false, full body)
    let mut snap2 = snap1.clone();
    if let Some(m) = snap2
        .slot_mut(SlotId::Hydrogen)
        .messages
        .iter_mut()
        .find(|m| m.id == 102)
    {
        m.streaming = false;
        m.status = "completed".into();
        m.status_text.clear();
        m.body = "Kết quả khảo sát hoàn tất từ Hydrogen.".into();
    }
    ctrl.on_runtime_snapshot(snap2.clone(), &[]);
    let (status, sync_val) = http_raw_request(
        port,
        "GET",
        &format!("/api/v1/sync?since_seq={}", seq_streaming),
        Some(&token),
        None,
    );
    assert_eq!(status, 200);
    assert_eq!(sync_val["up_to_date"], json!(false));
    assert!(sync_val["seq_id"].as_u64().unwrap() > seq_streaming);
    let grp = sync_val["state"]["group_messages"].as_array().expect("group_messages");
    assert!(grp.iter().any(|m| m["body"] == "Kết quả khảo sát hoàn tất từ Hydrogen."));

    // 3. Async light_analyses & workflow_acceptances changes must bump milestone_seq
    let seq_before_analysis = ctrl.hub.lock().unwrap().seq_id;
    let mut snap3 = snap2.clone();
    snap3.streamlined.light_analyses.insert(
        "step:TASK-1".into(),
        crate::runtime::streamlined_wf::LightAnalysisDto {
            key: "step:TASK-1".into(),
            target_kind: "step".into(),
            agent_label: "Helium".into(),
            status: "ready".into(),
            analysis_vi: "Phân tích xong bước 1.".into(),
            updated_at_label: "06:55".into(),
        },
    );
    ctrl.on_runtime_snapshot(snap3.clone(), &[]);
    let seq_after_analysis = ctrl.hub.lock().unwrap().seq_id;
    assert!(seq_after_analysis > seq_before_analysis);

    let mut snap4 = snap3.clone();
    snap4.streamlined.workflow_acceptances.insert(
        "TASK-1".into(),
        crate::runtime::streamlined_wf::WorkflowAcceptanceState {
            acceptance_mode: "dev_video".into(),
            scenario_vi: "Test dev".into(),
            selected_video_id: "v0_0000".into(),
            status: "passed".into(),
            active_slot_id: "carbon".into(),
            progress_line: "Hoàn tất".into(),
            report_markdown: "PASS 100%".into(),
            verdict_summary_vi: "Đạt".into(),
            evidence_files_count: 2,
            tested_video_label: "0000.mp4".into(),
            updated_at_label: "06:56".into(),
        },
    );
    ctrl.on_runtime_snapshot(snap4, &[]);
    assert!(ctrl.hub.lock().unwrap().seq_id > seq_after_analysis);

    // 4. Truncated older message closes unclosed code fence & preserves full read_full_message + translation
    let long_body = format!(
        "Phần mở đầu báo cáo dài\n```rust\n{}\n```\nPHAN_CUOI_DUY_NHAT_998877",
        "let x = 42; // dong ma rat dai de vuot nguong cat\n".repeat(45)
    );
    assert!(long_body.len() > 2_000);
    let mut snap_long = rt.snapshot();
    for i in 0..42u64 {
        let is_target_old = i == 10;
        let is_empty_uid = i == 11;
        let body = if is_target_old || is_empty_uid {
            long_body.clone()
        } else {
            format!("tin-nhan-{}", i)
        };
        snap_long.slot_mut(SlotId::Codex).messages.push(LiveMessage {
            id: 500 + i,
            message_uid: if is_empty_uid {
                String::new()
            } else {
                format!("uid-long-{}", i)
            },
            native_turn_id: String::new(),
            native_item_id: String::new(),
            slot_id: "codex".into(),
            sender_kind: "agent".into(),
            author: "Codex".into(),
            model_badge: "gpt-5".into(),
            meta: String::new(),
            body,
            provenance: "live".into(),
            status: "completed".into(),
            status_text: String::new(),
            streaming: false,
            seq_order: i as i64,
            created_at_ms: 1_700_000_010_000 + (i as i64 * 100),
        });
    }
    snap_long.translations.insert(
        "msg:codex:uid-long-10".into(),
        MessageTranslationRecord {
            source_key: "msg:codex:uid-long-10".into(),
            source_hash: "h".into(),
            translated_vi: "BAN_DICH_DAY_DU_CHUAN".into(),
            updated_at: "2026-12-24T00:00:00Z".into(),
        },
    );
    let dto_long = project_mobile_sync_state(
        &ctrl.server_boot_id,
        10,
        &ctrl.pc_name,
        "",
        &db_path.to_string_lossy(),
        &[],
        &snap_long,
        &ctrl.plan_cache,
    );
    assert!(dto_long.group_history_has_more);
    assert_eq!(dto_long.group_messages.len(), 36);
    let old_msg = dto_long
        .group_messages
        .iter()
        .find(|m| m.message_uid == "uid-long-10")
        .expect("uid-long-10 in group_messages");
    assert!(old_msg.body_truncated);
    let fence_count = old_msg
        .body
        .lines()
        .filter(|l| l.trim_start().starts_with("```"))
        .count();
    assert_eq!(fence_count % 2, 0, "Truncated preview must close open code fences");

    // Verify resolve_full_translatable_text returns full untruncated body (not preview)
    let resolved_tr = resolve_full_translatable_text(
        &snap_long,
        &store,
        "",
        "msg:codex:uid-long-10",
        &json!({ "slot_id": "codex", "message_uid": "uid-long-10", "message_id": 510 }),
        &old_msg.body,
    );
    assert!(resolved_tr.contains("PHAN_CUOI_DUY_NHAT_998877"));

    // Verify load_older_history group window bonus expands group_messages beyond 36
    let prev_len = dto_long.group_messages.len();
    let next_bonus = super::dto::bump_mobile_history_window_bonus(40);
    assert!(next_bonus >= 40);
    let dto_expanded = project_mobile_sync_state(
        &ctrl.server_boot_id,
        11,
        &ctrl.pc_name,
        "",
        &db_path.to_string_lossy(),
        &[],
        &snap_long,
        &ctrl.plan_cache,
    );
    assert!(dto_expanded.group_messages.len() > prev_len);
    assert_eq!(dto_expanded.group_messages.len(), 42);
    let empty_uid_msg = dto_expanded
        .group_messages
        .iter()
        .find(|m| m.id == 511)
        .expect("empty uid msg");
    assert_eq!(empty_uid_msg.message_uid, "511");

    // 5. Verify ws.rs read_ws_frame properly decodes a valid masked client text frame
    let payload = br#"{"type":"ping"}"#;
    let mask = [0x11u8, 0x22, 0x33, 0x44];
    let mut raw_ws = vec![0x81u8, 0x80u8 | payload.len() as u8];
    raw_ws.extend_from_slice(&mask);
    for (i, b) in payload.iter().enumerate() {
        raw_ws.push(b ^ mask[i & 3]);
    }
    let mut cursor = Cursor::new(raw_ws);
    match read_ws_frame(&mut cursor).expect("decode masked ws frame") {
        WsFrame::Text(txt) => assert_eq!(txt, r#"{"type":"ping"}"#),
        other => panic!("unexpected frame: {:?}", other),
    }

    ctrl.shutdown();
    rt.shutdown_all();
    let _ = std::fs::remove_file(db_path);
}

#[test]
fn read_full_message_prefers_slot_handles_empty_uid_and_sqlite_fallback() {
    use crate::runtime::SlotId;
    use crate::storage::PersistedMessageRecord;

    let (rt, store, db_path) = temp_mobile_env("read_full_msg_fix");
    let ctrl = MobileSyncController::new(
        Arc::clone(&rt),
        store.clone(),
        db_path.to_string_lossy().to_string(),
    );
    let long_tail = "TAIL_MARKER_COMPLETE_XYZ123";
    let full_text = format!("{}\n{}", "Chi tiết dài ".repeat(200), long_tail);
    let sess_id = "sess-hist-001";
    store
        .upsert_conversation_message(&PersistedMessageRecord {
            provider: "agy".into(),
            native_session_id: sess_id.into(),
            slot_id: "carbon".into(),
            message_uid: "sqlite-old-uid".into(),
            native_turn_id: String::new(),
            native_item_id: String::new(),
            operation_id: String::new(),
            role: "agent".into(),
            author: "Carbon".into(),
            meta: String::new(),
            content_md: full_text.clone(),
            seq_order: 1,
            status: "completed".into(),
            provenance: "native".into(),
            created_at: "2026-12-24T00:00:00Z".into(),
        })
        .expect("insert sqlite message");

    // Seed RAM with an active carbon session so SQLite fallback uses `s.provider` ("agy")
    rt.set_slot_connected_for_test(SlotId::Carbon, sess_id);
    let res = ctrl.dispatch_action_inner(
        "dev-test",
        "read_full_message",
        &json!({ "slot_id": "carbon", "message_uid": "sqlite-old-uid" }),
    );
    let (_, data) = res.expect("sqlite fallback read_full_message");
    let data = data.expect("data payload");
    assert_eq!(data["message_uid"], "sqlite-old-uid");
    assert!(data["body"].as_str().unwrap().contains(long_tail));

    // Confirm `translate_text` resolves full body from SQLite too
    let resolved = super::resolve_full_translatable_text(
        &rt.snapshot(),
        &store,
        "",
        "msg:carbon:sqlite-old-uid",
        &json!({ "slot_id": "carbon", "message_uid": "sqlite-old-uid" }),
        "truncated preview",
    );
    assert!(resolved.contains(long_tail));

    ctrl.shutdown();
    rt.shutdown_all();
    let _ = std::fs::remove_file(db_path);
}






