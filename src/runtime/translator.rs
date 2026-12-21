use crate::adapters::agy::{delete_session, AgyConnection, NativeTurnPermissionPolicy};
use crate::adapters::{
    is_prohibited_agy_orchestrator_model, ModelOption, TurnEndKind, TurnEvent,
};
use crate::orchestration::workspace::sha256_bytes;
use crate::storage::{clamp_translator_timeout_secs, DEFAULT_TRANSLATOR_IDLE_TIMEOUT_SECS};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, oneshot, Mutex as AsyncMutex};

#[cfg(test)]
pub type TestTranslateFn = Arc<dyn Fn(&str) -> Result<String, String> + Send + Sync>;

#[cfg(test)]
pub type TestAnalyzeFn = Arc<dyn Fn(&str, &str) -> Result<(String, String), String> + Send + Sync>;

/// Deterministic SHA-256 content hash used as cache validity token in `message_translations`.
pub fn translation_source_hash(text: &str) -> String {
    sha256_bytes(text.trim().as_bytes())
}

/// Selects the lightest / fastest AGY model available for low-cost UI translation (`Stage 1 §4 Layer 3`).
pub fn pick_lightest_translator_model(models: &[ModelOption]) -> Option<String> {
    if models.is_empty() {
        return None;
    }
    let score = |m: &ModelOption| -> u8 {
        let s = format!("{} {}", m.id, m.display_name).to_ascii_lowercase();
        let has_word = |needle: &str| -> bool {
            s.split(|c: char| !c.is_ascii_alphanumeric())
                .any(|tok| tok == needle)
        };
        if s.contains("flash-lite") || s.contains("flash_lite") {
            1
        } else if has_word("lite") || has_word("mini") || has_word("nano") {
            2
        } else if has_word("flash") || has_word("fast") || has_word("hydrogen") || has_word("haiku") {
            3
        } else {
            10
        }
    };
    models
        .iter()
        .filter(|m| {
            !is_prohibited_agy_orchestrator_model(&m.id)
                && !is_prohibited_agy_orchestrator_model(&m.display_name)
        })
        .min_by_key(|m| score(m))
        .filter(|m| score(m) < 10)
        .map(|m| m.id.clone())
}

/// Selects strictly `Helium` (`gemini-helium`) or `Hydrogen` (`gemini-4-hydrogen`) for lightweight read-only
/// step/turn analysis — NEVER selects Codex, Neon, Carbon, or any Orchestrator model.
pub fn pick_light_analysis_model(
    models: &[ModelOption],
    preferred_target: &str,
) -> Option<(String, String)> {
    let want_hydrogen = preferred_target.trim().eq_ignore_ascii_case("hydrogen");
    let valid: Vec<&ModelOption> = models
        .iter()
        .filter(|m| {
            !is_prohibited_agy_orchestrator_model(&m.id)
                && !is_prohibited_agy_orchestrator_model(&m.display_name)
        })
        .collect();
    let find_helium = || {
        valid
            .iter()
            .find(|m| {
                let s = format!("{} {}", m.id, m.display_name).to_ascii_lowercase();
                s.contains("helium")
            })
            .map(|m| (m.id.clone(), format!("Helium · {}", m.id)))
    };
    let find_hydrogen = || {
        valid
            .iter()
            .find(|m| {
                let s = format!("{} {}", m.id, m.display_name).to_ascii_lowercase();
                s.contains("hydrogen")
            })
            .map(|m| (m.id.clone(), format!("Hydrogen · {}", m.id)))
    };
    if want_hydrogen {
        find_hydrogen().or_else(find_helium)
    } else {
        find_helium().or_else(find_hydrogen)
    }
}

/// Builds a strict, read-only Vietnamese translation prompt that preserves technical identifiers,
/// Markdown formatting, code blocks, file paths, and `VERDICT:` lines verbatim.
pub fn build_translation_prompt(source_text: &str) -> String {
    format!(
        "Bạn là bộ dịch kỹ thuật nội bộ của Bridge V2 (chế độ chỉ-văn-bản, TUYỆT ĐỐI KHÔNG gọi bất kỳ tool/lệnh nào).\n\
Hãy dịch đoạn nội dung kỹ thuật dưới đây sang **Tiếng Việt** tự nhiên, chính xác, dễ hiểu cho kỹ sư phần mềm:\n\
1. GIỮ NGUYÊN 100% cấu trúc Markdown, code block (```...```), inline code (`...`), đường dẫn file, tên biến/hàm/struct/crate, câu lệnh CLI, mã lỗi, mã quy tắc (`CX1..CX4`, `RK1..RK4`, `APM01..APM04`, `PAS01..PAS05`, `HG-01..HG-07`), và dòng máy chấm `VERDICT: ...` nếu có.\n\
2. CHỈ xuất ra đúng bản dịch Tiếng Việt, KHÔNG thêm lời mở đầu, giải thích hay ghi chú ngoài lề.\n\n\
--- NỘI DUNG GỐC ---\n\
{}\n\
--- KẾT THÚC NỘI DUNG GỐC ---",
        source_text.trim()
    )
}

struct SidecarAgyHandle {
    conn: AgyConnection,
    ephemeral_session_id: String,
    last_used: Instant,
}

/// Isolated, lazy, on-demand AGY Sidecar Translator (`Stage 1 §4 Layer 3`):
/// - Runs strictly in `%TEMP%\BridgeV2TranslatorSandbox` with ZERO project workspace access.
/// - Completely isolated from the 5 persistent Agent Slots, `ParticipationRecord`, `WorkspaceOwnershipRecord`,
///   and the shared `5/5/3/3/2` operational budgets.
/// - Auto-shuts down after 180 seconds of inactivity (and cleans its throwaway ACP session) so zero background
///   process lingers when idle.
#[derive(Clone)]
pub struct SidecarTranslator {
    handle: Arc<AsyncMutex<Option<SidecarAgyHandle>>>,
    idle_timeout_secs: Arc<AtomicU64>,
    active_cancel: Arc<std::sync::Mutex<Option<oneshot::Sender<()>>>>,
    #[cfg(test)]
    test_fn: Arc<std::sync::Mutex<Option<TestTranslateFn>>>,
    #[cfg(test)]
    test_analyze_fn: Arc<std::sync::Mutex<Option<TestAnalyzeFn>>>,
}

impl SidecarTranslator {
    #[allow(dead_code)]
    pub fn new() -> Self {
        Self::with_idle_timeout_secs(DEFAULT_TRANSLATOR_IDLE_TIMEOUT_SECS)
    }

    pub fn with_idle_timeout_secs(timeout_secs: u64) -> Self {
        Self {
            handle: Arc::new(AsyncMutex::new(None)),
            idle_timeout_secs: Arc::new(AtomicU64::new(clamp_translator_timeout_secs(timeout_secs))),
            active_cancel: Arc::new(std::sync::Mutex::new(None)),
            #[cfg(test)]
            test_fn: Arc::new(std::sync::Mutex::new(None)),
            #[cfg(test)]
            test_analyze_fn: Arc::new(std::sync::Mutex::new(None)),
        }
    }

    pub fn cancel_active(&self) {
        if let Some(tx) = self.active_cancel.lock().unwrap().take() {
            let _ = tx.send(());
        }
    }

    pub fn set_idle_timeout_secs(&self, timeout_secs: u64) {
        self.idle_timeout_secs
            .store(clamp_translator_timeout_secs(timeout_secs), Ordering::SeqCst);
    }

    #[allow(dead_code)]
    pub fn idle_timeout_secs(&self) -> u64 {
        self.idle_timeout_secs.load(Ordering::SeqCst)
    }

    #[cfg(test)]
    pub fn set_test_translate_fn(&self, f: TestTranslateFn) {
        *self.test_fn.lock().unwrap() = Some(f);
    }

    #[cfg(test)]
    pub fn set_test_analyze_fn(&self, f: TestAnalyzeFn) {
        *self.test_analyze_fn.lock().unwrap() = Some(f);
    }

    fn ensure_isolated_sandbox_dir() -> Result<String, String> {
        let sandbox = std::env::temp_dir().join("BridgeV2TranslatorSandbox");
        std::fs::create_dir_all(&sandbox).map_err(|e| {
            format!(
                "Không thể tạo thư mục sandbox dịch thuật '{}': {}",
                sandbox.display(),
                e
            )
        })?;
        Ok(sandbox.to_string_lossy().to_string())
    }

    pub async fn translate_to_vietnamese(&self, source_text: &str) -> Result<String, String> {
        let trimmed = source_text.trim();
        if trimmed.is_empty() {
            return Err("Nội dung cần dịch đang trống.".to_string());
        }

        #[cfg(test)]
        {
            let maybe_mock = self.test_fn.lock().unwrap().clone();
            if let Some(mock) = maybe_mock {
                return mock(trimmed);
            }
        }

        let sandbox_cwd = Self::ensure_isolated_sandbox_dir()?;
        let prompt = build_translation_prompt(trimmed);

        let result = {
            let mut guard = self.handle.lock().await;
            if guard.is_none() {
                let mut conn = AgyConnection::connect(&sandbox_cwd, None, None, Some("low"))
                    .await
                    .map_err(|e| format!("Không thể khởi tạo phiên dịch AGY sidecar: {}", e.message()))?;
                if let Some(light_model) = pick_lightest_translator_model(conn.available_models()) {
                    if conn.model_observed() != Some(light_model.as_str()) {
                        let _ = conn.apply_model(&light_model).await;
                    }
                }
                if conn.effort_observed() != Some("low") {
                    let _ = conn.apply_effort("low").await;
                }
                let sid = conn.session_id().to_string();
                *guard = Some(SidecarAgyHandle {
                    conn,
                    ephemeral_session_id: sid,
                    last_used: Instant::now(),
                });
            }

            let active = guard.as_mut().expect("sidecar translator initialized");
            active.last_used = Instant::now();
            let (ev_tx, mut ev_rx) = mpsc::channel::<TurnEvent>(32);
            let drain = tokio::spawn(async move { while ev_rx.recv().await.is_some() {} });
            let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
            *self.active_cancel.lock().unwrap() = Some(cancel_tx);
            let active_cancel_for_timer = Arc::clone(&self.active_cancel);
            let timer_jh = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(90)).await;
                if let Some(tx) = active_cancel_for_timer.lock().unwrap().take() {
                    let _ = tx.send(());
                }
            });
            let translator_policy =
                NativeTurnPermissionPolicy::deny_all("SidecarTranslator", true);
            let send_res = tokio::time::timeout(
                Duration::from_secs(95),
                active
                    .conn
                    .send_message(&prompt, None, &translator_policy, None, ev_tx, cancel_rx),
            )
            .await;
            timer_jh.abort();
            let _ = self.active_cancel.lock().unwrap().take();
            let _ = drain.await;

            match send_res {
                Ok(outcome) => {
                    active.last_used = Instant::now();
                    if outcome.process_exited || outcome.end_kind == TurnEndKind::Cancelled {
                        if let Some(dead) = guard.take() {
                            let sid = dead.ephemeral_session_id;
                            dead.conn.shutdown().await;
                            let _ = delete_session(&sid).await;
                        }
                    }

                    match outcome.end_kind {
                        TurnEndKind::Completed if !outcome.final_text.trim().is_empty() => {
                            Ok(outcome.final_text.trim().to_string())
                        }
                        TurnEndKind::Cancelled => {
                            Err("Phiên dịch AGY sidecar đã bị hủy hoặc quá thời gian chờ (90 giây).".into())
                        }
                        _ => Err(outcome
                            .error_detail
                            .unwrap_or_else(|| "Phiên dịch AGY sidecar không trả về văn bản hợp lệ.".into())),
                    }
                }
                Err(_) => {
                    if let Some(dead) = guard.take() {
                        let sid = dead.ephemeral_session_id;
                        dead.conn.shutdown().await;
                        let _ = delete_session(&sid).await;
                    }
                    Err("Phiên dịch AGY sidecar quá thời gian chờ (90 giây) và đã được đặt lại an toàn.".into())
                }
            }
        };

        self.schedule_idle_reaper();
        result
    }

    /// Runs a lightweight, strict read-only analysis strictly on `Helium` (`gemini-helium`) or
    /// `Hydrogen` (`gemini-4-hydrogen`) inside the isolated translator sandbox (ZERO workspace write,
    /// ZERO Codex turn burn). Returns `(agent_badge, analysis_text_vi)`.
    pub async fn analyze_readonly_light(
        &self,
        preferred_target: &str,
        prompt: &str,
    ) -> Result<(String, String), String> {
        let trimmed = prompt.trim();
        if trimmed.is_empty() {
            return Err("Ngữ cảnh phân tích đang trống.".to_string());
        }

        #[cfg(test)]
        {
            let maybe_mock = self.test_analyze_fn.lock().unwrap().clone();
            if let Some(mock) = maybe_mock {
                return mock(preferred_target, trimmed);
            }
        }

        let sandbox_cwd = Self::ensure_isolated_sandbox_dir()?;
        let result = {
            let mut guard = self.handle.lock().await;
            if guard.is_none() {
                let conn = AgyConnection::connect(&sandbox_cwd, None, None, Some("low"))
                    .await
                    .map_err(|e| {
                        format!(
                            "Không thể khởi tạo đặc vụ nhẹ Helium/Hydrogen để phân tích: {}",
                            e.message()
                        )
                    })?;
                let sid = conn.session_id().to_string();
                *guard = Some(SidecarAgyHandle {
                    conn,
                    ephemeral_session_id: sid,
                    last_used: Instant::now(),
                });
            }

            let active = guard.as_mut().expect("sidecar analyzer initialized");
            active.last_used = Instant::now();
            let chosen_model =
                pick_light_analysis_model(active.conn.available_models(), preferred_target)
                    .or_else(|| {
                        let fallback_id = if preferred_target.eq_ignore_ascii_case("hydrogen") {
                            "gemini-4-hydrogen"
                        } else {
                            "gemini-helium"
                        };
                        let fallback_lbl = if preferred_target.eq_ignore_ascii_case("hydrogen") {
                            "Hydrogen · gemini-4-hydrogen"
                        } else {
                            "Helium · gemini-helium"
                        };
                        Some((fallback_id.to_string(), fallback_lbl.to_string()))
                    })
                    .unwrap();
            let (model_id, agent_badge) = chosen_model;
            if active.conn.model_observed() != Some(model_id.as_str()) {
                let _ = active.conn.apply_model(&model_id).await;
            }
            if active.conn.effort_observed() != Some("low") {
                let _ = active.conn.apply_effort("low").await;
            }

            let (ev_tx, mut ev_rx) = mpsc::channel::<TurnEvent>(32);
            let drain = tokio::spawn(async move { while ev_rx.recv().await.is_some() {} });
            let (cancel_tx, cancel_rx) = oneshot::channel::<()>();
            *self.active_cancel.lock().unwrap() = Some(cancel_tx);
            let active_cancel_for_timer = Arc::clone(&self.active_cancel);
            let timer_jh = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_secs(75)).await;
                if let Some(tx) = active_cancel_for_timer.lock().unwrap().take() {
                    let _ = tx.send(());
                }
            });
            let ro_policy = NativeTurnPermissionPolicy::deny_all("LightStepAnalyzer", true);
            let send_res = tokio::time::timeout(
                Duration::from_secs(80),
                active
                    .conn
                    .send_message(trimmed, None, &ro_policy, None, ev_tx, cancel_rx),
            )
            .await;
            timer_jh.abort();
            let _ = self.active_cancel.lock().unwrap().take();
            let _ = drain.await;

            match send_res {
                Ok(outcome) => {
                    active.last_used = Instant::now();
                    if outcome.process_exited || outcome.end_kind == TurnEndKind::Cancelled {
                        if let Some(dead) = guard.take() {
                            let sid = dead.ephemeral_session_id;
                            dead.conn.shutdown().await;
                            let _ = delete_session(&sid).await;
                        }
                    }
                    match outcome.end_kind {
                        TurnEndKind::Completed if !outcome.final_text.trim().is_empty() => {
                            Ok((agent_badge, outcome.final_text.trim().to_string()))
                        }
                        TurnEndKind::Cancelled => Err(
                            "Phiên phân tích Helium/Hydrogen bị hủy hoặc quá thời gian (75 giây)."
                                .into(),
                        ),
                        _ => Err(outcome.error_detail.unwrap_or_else(|| {
                            "Đặc vụ nhẹ Helium/Hydrogen không trả về nội dung phân tích.".into()
                        })),
                    }
                }
                Err(_) => {
                    if let Some(dead) = guard.take() {
                        let sid = dead.ephemeral_session_id;
                        dead.conn.shutdown().await;
                        let _ = delete_session(&sid).await;
                    }
                    Err("Phiên phân tích Helium/Hydrogen quá thời gian (75 giây) và đã được đặt lại an toàn.".into())
                }
            }
        };

        self.schedule_idle_reaper();
        result
    }

    fn schedule_idle_reaper(&self) {
        let handle = Arc::clone(&self.handle);
        let timeout_secs_arc = Arc::clone(&self.idle_timeout_secs);
        let sleep_secs = clamp_translator_timeout_secs(timeout_secs_arc.load(Ordering::SeqCst));
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(sleep_secs) + Duration::from_secs(2)).await;
            let live_timeout = Duration::from_secs(clamp_translator_timeout_secs(
                timeout_secs_arc.load(Ordering::SeqCst),
            ));
            let expired = {
                let mut guard = handle.lock().await;
                if guard
                    .as_ref()
                    .map(|h| h.last_used.elapsed() >= live_timeout)
                    .unwrap_or(false)
                {
                    guard.take()
                } else {
                    None
                }
            };
            if let Some(old) = expired {
                let sid = old.ephemeral_session_id;
                old.conn.shutdown().await;
                let _ = delete_session(&sid).await;
            }
        });
    }

    pub async fn shutdown(&self) {
        self.cancel_active();
        let taken = self.handle.lock().await.take();
        if let Some(old) = taken {
            let sid = old.ephemeral_session_id;
            old.conn.shutdown().await;
            let _ = delete_session(&sid).await;
        }
    }
}
