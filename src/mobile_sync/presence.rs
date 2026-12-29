//! Bridge V2 V4.0 — Centralized Presence Registry, Notification Routing (§14) & Rate Limiter (§13.1).
//!
//! - Tracks PC foreground window state (Win32 `GetForegroundWindow` + `IsIconic`) and Web/Mobile
//!   heartbeats strictly in RAM (zero SQLite writes per heartbeat!).
//! - Active client TTL: 25 seconds (heartbeat interval recommended: 5–10 seconds).
//! - When at least one client is active: `suppress_external_push = true`, `suppress_sound = true`,
//!   `show_in_app_toast = true`, `toast_ttl_ms = 6000`, routed to the most recently active surface
//!   with deduplication by `event_id` / `dedupe_key`.
//! - When no client is active: external push/sound allowed according to user settings & quiet hours.

use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::{AtomicI64, Ordering};
use std::sync::Mutex;

pub const PRESENCE_ACTIVE_TTL_MS: i64 = 25_000;
pub const IN_APP_TOAST_TTL_MS: u64 = 6_000;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClientPresenceRecord {
    pub device_id: String,
    /// `"pc"`, `"web"`, or `"ios"`
    pub surface: String,
    pub visible: bool,
    pub focused: bool,
    pub last_heartbeat_ms: i64,
    pub last_input_ms: i64,
}

impl ClientPresenceRecord {
    pub fn is_actively_used(&self, now_ms: i64) -> bool {
        if !self.visible || now_ms.saturating_sub(self.last_heartbeat_ms) > PRESENCE_ACTIVE_TTL_MS {
            return false;
        }
        // Desktop PC window must be actively focused; Web/mobile requires focus OR recent input (< 15s).
        if self.surface == "pc" {
            self.focused
        } else {
            self.focused || now_ms.saturating_sub(self.last_input_ms) <= 15_000
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotificationRouteDecision {
    pub event_id: String,
    pub any_client_active: bool,
    /// Most recently active surface (`"pc"`, `"web"`, `"ios"`, or `""` when none active).
    pub target_surface: String,
    pub target_device_id: String,
    pub show_in_app_toast: bool,
    pub toast_ttl_ms: u64,
    pub suppress_sound: bool,
    pub suppress_external_push: bool,
    pub duplicate: bool,
}

pub struct PresenceAndNotificationRouter {
    clients: Mutex<HashMap<String, ClientPresenceRecord>>,
    pc_last_input_ms: AtomicI64,
    delivered_event_ids: Mutex<VecDeque<String>>,
    delivered_set: Mutex<HashSet<String>>,
    acked_toast_order: Mutex<VecDeque<String>>,
    acked_toasts: Mutex<HashSet<String>>,
    rate_buckets: Mutex<HashMap<String, VecDeque<i64>>>,
}

impl Default for PresenceAndNotificationRouter {
    fn default() -> Self {
        Self::new()
    }
}

impl PresenceAndNotificationRouter {
    pub fn new() -> Self {
        Self {
            clients: Mutex::new(HashMap::new()),
            pc_last_input_ms: AtomicI64::new(0),
            delivered_event_ids: Mutex::new(VecDeque::new()),
            delivered_set: Mutex::new(HashSet::new()),
            acked_toast_order: Mutex::new(VecDeque::new()),
            acked_toasts: Mutex::new(HashSet::new()),
            rate_buckets: Mutex::new(HashMap::new()),
        }
    }

    pub fn mark_pc_input(&self, now_ms: i64) {
        self.pc_last_input_ms.store(now_ms, Ordering::Relaxed);
    }

    /// Probes whether the Bridge V2 PC native window is currently visible & focused (Windows only).
    pub fn probe_pc_foreground_now(&self, now_ms: i64) -> bool {
        #[cfg(windows)]
        {
            extern "system" {
                fn GetForegroundWindow() -> *mut std::ffi::c_void;
                fn GetWindowThreadProcessId(
                    hwnd: *mut std::ffi::c_void,
                    lpdw_process_id: *mut u32,
                ) -> u32;
                fn IsIconic(hwnd: *mut std::ffi::c_void) -> i32;
            }
            let minimized = unsafe {
                let hwnd = GetForegroundWindow();
                hwnd.is_null() || IsIconic(hwnd) != 0
            };
            let focused = unsafe {
                let hwnd = GetForegroundWindow();
                if hwnd.is_null() || IsIconic(hwnd) != 0 {
                    false
                } else {
                    let mut pid: u32 = 0;
                    GetWindowThreadProcessId(hwnd, &mut pid);
                    pid == std::process::id()
                }
            };
            // Always update `"pc-native"` presence (even when unfocused/minimized!) so Alt-Tab/minimize
            // immediately stops suppressing sound/external ntfy notifications (V4.0 §14, N02/N04).
            self.update_client_presence(ClientPresenceRecord {
                device_id: "pc-native".to_string(),
                surface: "pc".to_string(),
                visible: !minimized && focused,
                focused,
                last_heartbeat_ms: now_ms,
                last_input_ms: if focused {
                    self.pc_last_input_ms.load(Ordering::Relaxed).max(now_ms)
                } else {
                    0
                },
            });
            focused
        }
        #[cfg(not(windows))]
        {
            let _ = now_ms;
            false
        }
    }

    pub fn update_client_presence(&self, rec: ClientPresenceRecord) {
        let mut g = self.clients.lock().unwrap();
        g.insert(rec.device_id.clone(), rec);
    }

    pub fn remove_client_presence(&self, device_id: &str) {
        let mut g = self.clients.lock().unwrap();
        g.remove(device_id);
    }

    pub fn acknowledge_toast(&self, event_id: &str) {
        let mut set = self.acked_toasts.lock().unwrap();
        if set.contains(event_id) {
            return;
        }
        let mut order = self.acked_toast_order.lock().unwrap();
        set.insert(event_id.to_string());
        order.push_back(event_id.to_string());
        while order.len() > 512 {
            if let Some(old) = order.pop_front() {
                set.remove(&old);
            }
        }
    }

    #[allow(dead_code)]
    pub fn is_toast_acknowledged(&self, event_id: &str) -> bool {
        self.acked_toasts.lock().unwrap().contains(event_id)
    }

    /// Computes centralized V4.0 §14 routing decision for a notification event.
    pub fn route_notification(
        &self,
        event_id: &str,
        dedupe_key: &str,
        now_ms: i64,
        include_pc_live_probe: bool,
    ) -> NotificationRouteDecision {
        if include_pc_live_probe {
            let _ = self.probe_pc_foreground_now(now_ms);
        }

        let dkey = if !dedupe_key.trim().is_empty() {
            dedupe_key.trim().to_string()
        } else {
            event_id.trim().to_string()
        };

        let is_dup = {
            let mut set = self.delivered_set.lock().unwrap();
            let mut q = self.delivered_event_ids.lock().unwrap();
            if set.contains(&dkey) {
                true
            } else {
                set.insert(dkey.clone());
                q.push_back(dkey);
                while q.len() > 512 {
                    if let Some(old) = q.pop_front() {
                        set.remove(&old);
                    }
                }
                false
            }
        };

        let active_best = {
            let mut g = self.clients.lock().unwrap();
            // Prune stale disconnected heartbeats older than 4x TTL to keep RAM bounded
            g.retain(|_, v| now_ms.saturating_sub(v.last_heartbeat_ms) <= PRESENCE_ACTIVE_TTL_MS * 4);
            g.values()
                .filter(|v| v.is_actively_used(now_ms))
                .max_by_key(|v| (v.focused as u8, v.last_input_ms.max(v.last_heartbeat_ms)))
                .cloned()
        };

        if let Some(best) = active_best {
            NotificationRouteDecision {
                event_id: event_id.to_string(),
                any_client_active: true,
                target_surface: best.surface,
                target_device_id: best.device_id,
                show_in_app_toast: !is_dup,
                toast_ttl_ms: IN_APP_TOAST_TTL_MS,
                suppress_sound: true,
                suppress_external_push: true,
                duplicate: is_dup,
            }
        } else {
            NotificationRouteDecision {
                event_id: event_id.to_string(),
                any_client_active: false,
                target_surface: String::new(),
                target_device_id: String::new(),
                show_in_app_toast: false,
                toast_ttl_ms: IN_APP_TOAST_TTL_MS,
                suppress_sound: false,
                suppress_external_push: is_dup,
                duplicate: is_dup,
            }
        }
    }

    /// Bounded sliding-window rate limiter keyed by fixed `(ip, class)` to prevent RAM leak DoS.
    pub fn allow_rate(&self, key: &str, max_requests: usize, window_ms: i64, now_ms: i64) -> bool {
        let mut g = self.rate_buckets.lock().unwrap();
        // Evict expired entries when map grows so unauth floods cannot leak RAM indefinitely.
        if g.len() > 128 {
            g.retain(|_, dq| dq.back().is_some_and(|&ts| now_ms.saturating_sub(ts) <= window_ms * 2));
        }
        if !g.contains_key(key) && g.len() >= 256 {
            return false;
        }
        let q = g.entry(key.to_string()).or_default();
        while let Some(&ts) = q.front() {
            if now_ms.saturating_sub(ts) > window_ms {
                q.pop_front();
            } else {
                break;
            }
        }
        if q.len() >= max_requests {
            return false;
        }
        q.push_back(now_ms);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn presence_routing_matrix_n01_to_n05() {
        let router = PresenceAndNotificationRouter::new();
        let t0 = 1_000_000i64;

        // N04: no active client -> external push & sound allowed
        let d4 = router.route_notification("E-4", "K-4", t0, false);
        assert!(!d4.any_client_active);
        assert!(!d4.suppress_external_push);
        assert!(!d4.suppress_sound);

        // N01: PC active, Web background -> in-app 6s toast on PC, zero sound/push
        router.update_client_presence(ClientPresenceRecord {
            device_id: "pc-native".into(),
            surface: "pc".into(),
            visible: true,
            focused: true,
            last_heartbeat_ms: t0,
            last_input_ms: t0,
        });
        router.update_client_presence(ClientPresenceRecord {
            device_id: "web-1".into(),
            surface: "web".into(),
            visible: false,
            focused: false,
            last_heartbeat_ms: t0,
            last_input_ms: t0,
        });
        let d1 = router.route_notification("E-1", "K-1", t0 + 1_000, false);
        assert!(d1.any_client_active);
        assert_eq!(d1.target_surface, "pc");
        assert!(d1.suppress_sound);
        assert!(d1.suppress_external_push);
        assert_eq!(d1.toast_ttl_ms, 6_000);

        // N05: duplicate deduped cleanly
        let dup = router.route_notification("E-1-DUP", "K-1", t0 + 2_000, false);
        assert!(dup.duplicate);
        assert!(!dup.show_in_app_toast);

        // N02: Web active, PC minimized -> routes to web, zero sound/push
        router.update_client_presence(ClientPresenceRecord {
            device_id: "pc-native".into(),
            surface: "pc".into(),
            visible: false,
            focused: false,
            last_heartbeat_ms: t0 + 5_000,
            last_input_ms: t0 + 5_000,
        });
        router.update_client_presence(ClientPresenceRecord {
            device_id: "web-1".into(),
            surface: "web".into(),
            visible: true,
            focused: true,
            last_heartbeat_ms: t0 + 6_000,
            last_input_ms: t0 + 6_000,
        });
        let d2 = router.route_notification("E-2", "K-2", t0 + 7_000, false);
        assert_eq!(d2.target_surface, "web");
        assert!(d2.suppress_external_push);

        // Stale heartbeat after TTL expires -> external push re-enabled
        let d_stale = router.route_notification("E-3", "K-3", t0 + 6_000 + PRESENCE_ACTIVE_TTL_MS + 1, false);
        assert!(!d_stale.any_client_active);
        assert!(!d_stale.suppress_external_push);

        // Rate limiter allows normal burst, rejects excess
        for _ in 0..5 {
            assert!(router.allow_rate("127.0.0.1:/api/v1/command", 5, 10_000, t0));
        }
        assert!(!router.allow_rate("127.0.0.1:/api/v1/command", 5, 10_000, t0));
    }
}
