//! Bridge V2 — Streamlined Permanent Workflow Engine (PC & Mobile Unified).
//!
//! Enforces the permanent 4-pillar operating model across ALL projects & workflows:
//! 1. Unified 4-State Step Truth (`Đã xong`, `Đang chạy`, `Cần bạn xử lý`, `Đang chờ`) — zero contradictory boxes.
//! 2. 3-Ring Scope Discipline:
//!    - Ring 1 (Safe companion `.test`/`.spec`/`.d.ts`/same-feature-subfolder files): Codex auto-approves & continues silently.
//!    - Ring 2 (Sensitive/cross-module/config/GUI/command): Pauses cleanly with 3 direct buttons (`Nhờ Codex giải thích`, `Cho phép & Chạy tiếp`, `Tạm dừng`).
//!    - Ring 3 (Outside workspace / destructive Git / live DB): Hard-blocked; user's unrelated files are silently left untouched.
//! 3. Carbon Real Runtime Verification (`npm run dev`) & Step Media/File Attachments (`.png`, `.wav`, `.mp3`, `.mp4`, reports) delivered directly to PC & iPhone Flowcards.
//! 4. Forward-Only Workflow Replan (`Sửa lộ trình các bước sau`): Strictly locks 100% of completed earlier steps (`1..k-1`) and rewrites only `k..M` (can expand 4 steps -> 5 or 6 steps) grounded in completed work.
//! 5. Codex Commit Suggestion + 1-Click Luna Selective Designated-File Commit:
//!    - Commits ONLY designated target files of the completed step/workflow.
//!    - Files already in `git staged` with no unstaged working-tree diff are NOT re-added.
//!    - Protects unrelated user-staged files without `USER_STAGED_INDEX_PRESENT` red banners.
//!    - Local `git commit` ONLY — NEVER runs `git push` or `git pull`.

use super::*;
use crate::orchestration::plan::{PlannedSubTaskProposal, WorkflowPlanProposal};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex as StdMutex, OnceLock};

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct StreamlinedRuntimeState {
    pub codex_explanations: HashMap<String, String>,
    pub forward_replans: HashMap<String, ForwardReplanSuggestionDto>,
    pub dismissed_replans: HashSet<String>,
    pub committed_hashes: HashMap<String, String>,
    pub dismissed_commits: HashSet<String>,
    #[serde(default)]
    pub commit_errors: HashMap<String, String>,
    #[serde(default)]
    pub light_analyses: HashMap<String, LightAnalysisDto>,
    #[serde(default)]
    pub rejected_permissions: HashMap<String, RejectedPermissionState>,
    #[serde(default)]
    pub plan_adjustment_status: HashMap<String, String>,
    #[serde(default)]
    pub workflow_acceptances: HashMap<String, WorkflowAcceptanceState>,
}

pub const ACCEPTANCE_VIDEO_0_ID: &str = "v0_0000";
pub const ACCEPTANCE_VIDEO_0_LABEL: &str = "0000.mp4 (Ngắn · 2.7 MB — Nhẹ CPU)";
pub const ACCEPTANCE_VIDEO_0_PATH: &str = r"C:\Users\ADMIN\Videos\VidiSub\videos\oi\0000.mp4";
pub const ACCEPTANCE_VIDEO_1_ID: &str = "v1_spring_corridor";
pub const ACCEPTANCE_VIDEO_1_LABEL: &str = "春日走廊 1.21.1.mp4 (16 MB)";
pub const ACCEPTANCE_VIDEO_1_PATH: &str = r"C:\Users\ADMIN\Videos\VidiSub\videos\oi\【我的世界建筑教程】春日走廊 游戏版本：1.21.1 光影：photon 材质包：stay_true #我的世界 #我的世界建筑 #我的世界建筑教程 #抖音精选 #用我的世界打开地球ol.mp4";

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowAcceptanceState {
    pub acceptance_mode: String,   // "dev_video" | "dev_only" | "no_dev"
    pub scenario_vi: String,
    pub selected_video_id: String, // "v0_0000" | "v1_spring_corridor"
    pub status: String,            // "idle" | "running" | "passed" | "failed" | "needs_review"
    pub active_slot_id: String,    // "carbon_orchestrator" | "carbon"
    pub progress_line: String,
    pub report_markdown: String,
    pub verdict_summary_vi: String,
    pub evidence_files_count: usize,
    pub tested_video_label: String,
    pub updated_at_label: String,
}

pub fn resolve_acceptance_video_info(video_id: &str) -> (&'static str, &'static str, &'static str) {
    match video_id.trim() {
        ACCEPTANCE_VIDEO_1_ID => (
            ACCEPTANCE_VIDEO_1_ID,
            ACCEPTANCE_VIDEO_1_LABEL,
            ACCEPTANCE_VIDEO_1_PATH,
        ),
        _ => (
            ACCEPTANCE_VIDEO_0_ID,
            ACCEPTANCE_VIDEO_0_LABEL,
            ACCEPTANCE_VIDEO_0_PATH,
        ),
    }
}

pub fn infer_workflow_acceptance_plan(group: &[&OrchestratedTask]) -> (String, String) {
    let mut blob = String::new();
    let mut touches_ui = false;
    for t in group {
        blob.push(' ');
        blob.push_str(&t.title.to_ascii_lowercase());
        blob.push(' ');
        blob.push_str(&t.objective.to_ascii_lowercase());
        for p in &t.target_paths {
            let low = p.replace('\\', "/").to_ascii_lowercase();
            blob.push(' ');
            blob.push_str(&low);
            if low.contains("src/renderer")
                || low.ends_with(".tsx")
                || low.ends_with(".jsx")
                || low.ends_with(".slint")
                || low.ends_with(".swift")
                || low.starts_with("ui/")
                || low.contains("/ui/")
            {
                touches_ui = true;
            }
        }
    }
    let media_keywords = [
        "tts", "voice", "omnivoice", "ocr", "subtitle", "caption", "timeline", "video",
        "player", "export", "ffmpeg", "mp4", "wav", "audio", "gpu",
    ];
    let touches_media = media_keywords.iter().any(|k| blob.contains(k));
    let touches_app_runtime = touches_ui
        || blob.contains("src/main")
        || blob.contains("src/preload")
        || blob.contains("electron");
    if touches_media && touches_app_runtime {
        (
            "dev_video".to_string(),
            "Khởi chạy môi trường dev thực tế (npm run dev), nạp video mẫu đã chọn, thao tác kiểm chứng trực tiếp tính năng vừa hoàn thiện và lưu bằng chứng (ảnh chụp/âm thanh/log) vào thư mục bằng chứng.".to_string(),
        )
    } else if touches_ui {
        (
            "dev_only".to_string(),
            "Khởi chạy môi trường dev thực tế để kiểm chứng giao diện và luồng tương tác vừa thay đổi (không bắt buộc nạp video).".to_string(),
        )
    } else {
        (
            "no_dev".to_string(),
            "Quy trình này tác động tới mã nguồn/cấu hình/script kỹ thuật không cần chạy giao diện npm run dev; đã được kiểm chứng bằng test/lệnh chuyên biệt.".to_string(),
        )
    }
}

pub fn build_default_acceptance_state(
    mode_raw: &str,
    scenario_raw: &str,
    group: &[&OrchestratedTask],
) -> WorkflowAcceptanceState {
    let norm_mode = crate::orchestration::plan::normalize_acceptance_mode(mode_raw);
    let (inferred_mode, inferred_scenario) = infer_workflow_acceptance_plan(group);
    let mode = if norm_mode.is_empty() {
        inferred_mode
    } else {
        norm_mode.to_string()
    };
    let scenario_vi = if scenario_raw.trim().is_empty() {
        inferred_scenario
    } else {
        scenario_raw.trim().to_string()
    };
    WorkflowAcceptanceState {
        acceptance_mode: mode,
        scenario_vi,
        selected_video_id: ACCEPTANCE_VIDEO_0_ID.to_string(),
        status: "idle".to_string(),
        ..Default::default()
    }
}

fn parse_carbon_acceptance_verdict(report_text: &str) -> Option<&'static str> {
    for line in report_text.lines().rev() {
        let clean = line
            .trim()
            .trim_matches(|c| matches!(c, '*' | '`' | '#' | '-' | '>'))
            .trim()
            .to_ascii_uppercase();
        if clean.starts_with("VERDICT:") {
            let rest = clean.trim_start_matches("VERDICT:").trim();
            if rest.starts_with("PASS") {
                return Some("passed");
            } else if rest.starts_with("BLOCKED") {
                return Some("blocked");
            } else if rest.starts_with("UNVERIFIED") {
                return Some("unverified");
            } else if rest.starts_with("FAIL") {
                return Some("failed");
            }
        }
    }
    None
}

fn is_substantive_acceptance_report(report_text: &str) -> bool {
    let trimmed = report_text.trim();
    if trimmed.len() < 180 {
        return false;
    }
    let low = trimmed.to_ascii_lowercase();
    let has_env_or_cmd = low.contains("### 1")
        || low.contains("môi trường")
        || low.contains("lệnh")
        || low.contains("npm ")
        || low.contains("node ")
        || low.contains("cargo ")
        || low.contains("exit");
    let has_result_or_evidence = low.contains("### 3")
        || low.contains("### 4")
        || low.contains("kết quả")
        || low.contains("bằng chứng")
        || low.contains(".png")
        || low.contains(".wav")
        || low.contains(".mp4")
        || low.contains(".txt")
        || low.contains(".log");
    has_env_or_cmd && has_result_or_evidence
}

fn count_files_in_dir(dir: &Path) -> usize {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return 0;
    };
    rd.filter_map(Result::ok)
        .filter(|e| e.path().is_file())
        .count()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionItemDto {
    pub item_id: String,
    /// `"scope_file"` | `"command"` | `"file_delete"` | `"gui_or_tool"`
    pub kind: String,
    pub title: String,
    pub actor_label: String,
    pub reason_vi: String,
    pub selected_by_default: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LightAnalysisDto {
    /// `"step:<task_id>"` or `"turn:<task_id>:<turn_id>"`
    pub key: String,
    /// `"step"` | `"turn"`
    pub target_kind: String,
    /// e.g. `"Helium · gemini-helium"` or `"Hydrogen · gemini-4-hydrogen"`
    pub agent_label: String,
    /// `"loading"` | `"ready"` | `"error"`
    pub status: String,
    pub analysis_vi: String,
    pub updated_at_label: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct RejectedPermissionState {
    pub rejected_items_summary: String,
    pub rejected_paths: Vec<String>,
    pub rejected_at_ms: i64,
}

pub fn url_encode_query_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 8);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            out.push_str(&format!("{:02X}", b));
        }
    }
    out
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct StepAttachmentDto {
    pub attachment_id: String,
    pub task_id: String,
    pub file_name: String,
    /// `"image"` | `"audio"` | `"video"` | `"file"`
    pub media_kind: String,
    pub mime_type: String,
    pub size_bytes: u64,
    pub size_label: String,
    pub local_path: String,
    pub download_url: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProposedTailStepDto {
    pub step_number: usize,
    pub title: String,
    pub objective: String,
    pub target_paths: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ForwardReplanSuggestionDto {
    pub anchor_task_id: String,
    pub from_step_number: usize,
    pub old_total_steps: usize,
    pub new_total_steps: usize,
    pub locked_completed_steps: Vec<String>,
    pub reason_vi: String,
    pub proposed_tail_steps: Vec<ProposedTailStepDto>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommitSuggestionDto {
    pub task_id: String,
    pub scope_label: String,
    pub commit_message: String,
    pub designated_files: Vec<String>,
    pub already_staged_files: Vec<String>,
    #[serde(default)]
    pub deleted_files: Vec<String>,
    pub luna_available: bool,
    pub committed_hash: String,
    #[serde(default)]
    pub commit_error: String,
    #[serde(default)]
    pub excluded_junk_count: usize,
    #[serde(default)]
    pub suggested_ignore_rules: Vec<String>,
}

fn git_cmd_quiet(repo: &Path) -> Command {
    if IN_UI_PROJECTION_SCOPE.with(|c| c.get()) {
        UI_PROJ_GIT_SPAWN_COUNT.fetch_add(1, Ordering::Relaxed);
    }
    let mut cmd = Command::new("git");
    cmd.current_dir(repo);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

fn truncate_utf8_bytes(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn build_luna_commit_verification_evidence(
    repo: &Path,
    designated_files: &[String],
    digests: &std::collections::BTreeMap<String, String>,
) -> String {
    let mut out = String::new();
    out.push_str("SHA-256 ứng viên:\n");
    for (p, h) in digests {
        out.push_str(&format!("- {}: {}\n", p, h));
    }
    if designated_files.is_empty() {
        return out;
    }

    let mut stat_cmd = git_cmd_quiet(repo);
    stat_cmd.args(["diff", "HEAD", "--stat", "--"]);
    for f in designated_files {
        stat_cmd.arg(f);
    }
    if let Ok(stat_out) = stat_cmd.output() {
        let stat_txt = String::from_utf8_lossy(&stat_out.stdout).trim().to_string();
        if !stat_txt.is_empty() {
            out.push_str("\ngit diff HEAD --stat:\n");
            out.push_str(truncate_utf8_bytes(&stat_txt, 1500));
            out.push('\n');
        }
    }

    let mut diff_cmd = git_cmd_quiet(repo);
    diff_cmd.args(["diff", "HEAD", "--no-color", "--"]);
    for f in designated_files {
        diff_cmd.arg(f);
    }
    let mut diff_has_content = false;
    if let Ok(diff_out) = diff_cmd.output() {
        let diff_txt = String::from_utf8_lossy(&diff_out.stdout).trim().to_string();
        if !diff_txt.is_empty() {
            diff_has_content = true;
            out.push_str("\ngit diff HEAD (rút gọn tối đa 6000 bytes):\n");
            let slice = truncate_utf8_bytes(&diff_txt, 6000);
            out.push_str(slice);
            if diff_txt.len() > slice.len() {
                out.push_str("\n...(đã rút gọn phần diff còn lại)...");
            }
            out.push('\n');
        }
    }

    if !diff_has_content {
        for f in designated_files.iter().take(4) {
            let mut st_cmd = git_cmd_quiet(repo);
            st_cmd.args(["status", "--porcelain", "--", f]);
            let st_txt = st_cmd
                .output()
                .ok()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
            if st_txt.starts_with("??") {
                let abs = repo.join(f);
                let excerpt = std::fs::read_to_string(&abs)
                    .map(|c| {
                        let sl = truncate_utf8_bytes(&c, 1500);
                        if c.len() > sl.len() {
                            format!("{}...(đã rút gọn)...", sl)
                        } else {
                            sl.to_string()
                        }
                    })
                    .unwrap_or_else(|_| "(tệp nhị phân hoặc không đọc được dạng UTF-8)".into());
                out.push_str(&format!("\nTệp mới chưa theo dõi ({}):\n{}\n", f, excerpt));
            } else if !st_txt.is_empty() {
                out.push_str(&format!("\ngit status: {}\n", st_txt));
            }
        }
    }

    out
}

/// Ring 1 vs Ring 2 classifier:
/// Returns `true` ONLY when every proposed file is a safe direct companion inside the workspace
/// (e.g. `.test.*`, `.spec.*`, `.d.ts`, `__tests__/`, or a sibling file in the exact same feature subfolder
/// as an already-approved target file, max 3 files, non-root, non-sensitive config/auth/db/package manifest).
pub fn is_safe_companion_scope_addition(
    workspace_path: &str,
    existing_targets: &[String],
    proposed_add: &[String],
) -> bool {
    if proposed_add.is_empty() || proposed_add.len() > 3 || existing_targets.is_empty() {
        return false;
    }
    if !crate::governance::paths_within_workspace(workspace_path, proposed_add) {
        return false;
    }
    let norm = |s: &str| s.trim().replace('\\', "/").trim_start_matches("./").to_string();
    let existing_norms: Vec<String> = existing_targets
        .iter()
        .map(|e| norm(e))
        .filter(|e| !e.is_empty())
        .collect();
    if existing_norms.is_empty() {
        return false;
    }

    let existing_dirs: Vec<String> = existing_norms
        .iter()
        .filter_map(|p| {
            Path::new(p)
                .parent()
                .map(|d| d.to_string_lossy().replace('\\', "/"))
                .filter(|d| !d.is_empty() && d != "." && d.contains('/'))
        })
        .collect();

    let existing_stems: Vec<String> = existing_norms
        .iter()
        .filter_map(|p| {
            Path::new(p)
                .file_name()
                .and_then(|n| n.to_str())
                .map(|name| {
                    name.split('.')
                        .next()
                        .unwrap_or(name)
                        .to_ascii_lowercase()
                })
                .filter(|s| !s.is_empty())
        })
        .collect();

    let sensitive_tokens = [
        "package.json",
        "package-lock.json",
        "pnpm-lock.yaml",
        "yarn.lock",
        "cargo.toml",
        "cargo.lock",
        ".env",
        ".git",
        "migration",
        "sqlite",
        "database",
        "payment",
        "billing",
        "secret",
        "credential",
    ];

    for raw in proposed_add {
        let p = norm(raw);
        let low = p.to_ascii_lowercase();
        if p.is_empty() || !p.contains('/') {
            // Root-level workspace files always require explicit user decision (Ring 2).
            return false;
        }
        if sensitive_tokens.iter().any(|tok| low.contains(tok)) {
            return false;
        }
        let is_test_or_types = low.contains(".test.")
            || low.contains(".spec.")
            || low.ends_with(".d.ts")
            || low.contains("/__tests__/");
        let stem_matches = Path::new(&low)
            .file_name()
            .and_then(|n| n.to_str())
            .and_then(|n| n.split('.').next())
            .is_some_and(|st| existing_stems.iter().any(|es| es == st));
        let same_feature_subdir = Path::new(&p)
            .parent()
            .map(|d| d.to_string_lossy().replace('\\', "/"))
            .is_some_and(|dir| existing_dirs.iter().any(|ed| ed.eq_ignore_ascii_case(&dir)));

        if !(same_feature_subdir || (is_test_or_types && (stem_matches || low.ends_with("/env.d.ts")))) {
            return false;
        }
    }
    true
}

fn classify_output_media_extension(path: &Path) -> Option<(&'static str, &'static str)> {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())?;
    match ext.as_str() {
        "png" => Some(("image", "image/png")),
        "jpg" | "jpeg" => Some(("image", "image/jpeg")),
        "webp" => Some(("image", "image/webp")),
        "gif" => Some(("image", "image/gif")),
        "bmp" => Some(("image", "image/bmp")),
        "wav" => Some(("audio", "audio/wav")),
        "mp3" => Some(("audio", "audio/mpeg")),
        "m4a" => Some(("audio", "audio/mp4")),
        "ogg" => Some(("audio", "audio/ogg")),
        "flac" => Some(("audio", "audio/flac")),
        "mp4" => Some(("video", "video/mp4")),
        "mov" => Some(("video", "video/quicktime")),
        "webm" => Some(("video", "video/webm")),
        "pdf" => Some(("file", "application/pdf")),
        "zip" => Some(("file", "application/zip")),
        "csv" => Some(("file", "text/csv; charset=utf-8")),
        "log" | "txt" => Some(("file", "text/plain; charset=utf-8")),
        _ => None,
    }
}

fn format_human_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{} B", bytes)
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", (bytes as f64) / 1024.0)
    } else {
        format!("{:.2} MB", (bytes as f64) / (1024.0 * 1024.0))
    }
}

fn extract_candidate_media_paths_from_text(text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for raw_token in text.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '`' | '"' | '\'' | '(' | ')' | '[' | ']' | '<' | '>' | ',' | ';' | '|'
            )
    }) {
        let mut cleaned = raw_token.trim().trim_end_matches('.').trim_end_matches(':');
        if let Some(rest) = cleaned.strip_prefix("file:///") {
            cleaned = rest;
        } else if let Some(rest) = cleaned.strip_prefix("file://") {
            cleaned = rest;
        }
        if cleaned.len() < 5 {
            continue;
        }
        if classify_output_media_extension(Path::new(cleaned)).is_some() {
            found.push(cleaned.to_string());
        }
    }
    found
}

/// Telemetry counters & background probe wakeup hook (for zero-I/O UI projection verification).
static UI_PROJ_GIT_SPAWN_COUNT: AtomicU64 = AtomicU64::new(0);
static UI_PROJ_FS_SCAN_COUNT: AtomicU64 = AtomicU64::new(0);
static GIT_PROBE_COMPLETED_EPOCH: AtomicU64 = AtomicU64::new(0);
static ATTACHMENT_PROBE_COMPLETED_EPOCH: AtomicU64 = AtomicU64::new(0);
static MANUAL_REFRESH_EPOCH: AtomicU64 = AtomicU64::new(0);
#[cfg(test)]
static BG_PROBES_FORCE_ASYNC_IN_TEST: AtomicBool = AtomicBool::new(false);

thread_local! {
    static IN_UI_PROJECTION_SCOPE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

pub struct UiProjectionScopeGuard(bool);

impl Drop for UiProjectionScopeGuard {
    fn drop(&mut self) {
        IN_UI_PROJECTION_SCOPE.with(|c| c.set(self.0));
    }
}

pub fn enter_ui_projection_scope() -> UiProjectionScopeGuard {
    let prev = IN_UI_PROJECTION_SCOPE.with(|c| {
        let p = c.get();
        c.set(true);
        p
    });
    UiProjectionScopeGuard(prev)
}

#[cfg(test)]
pub fn set_bg_probes_force_async_in_test(v: bool) {
    BG_PROBES_FORCE_ASYNC_IN_TEST.store(v, Ordering::Relaxed);
}

static BG_PROBE_LISTENER: OnceLock<StdMutex<Option<Arc<dyn Fn() + Send + Sync>>>> = OnceLock::new();
static BG_PROBE_NOTIFY_PENDING: AtomicBool = AtomicBool::new(false);

pub fn set_background_probe_completed_listener(cb: Arc<dyn Fn() + Send + Sync>) {
    let slot = BG_PROBE_LISTENER.get_or_init(|| StdMutex::new(None));
    if let Ok(mut g) = slot.lock() {
        *g = Some(cb);
    }
}

pub fn git_probe_completed_epoch() -> u64 {
    GIT_PROBE_COMPLETED_EPOCH.load(Ordering::Relaxed)
}

pub fn attachment_probe_completed_epoch() -> u64 {
    ATTACHMENT_PROBE_COMPLETED_EPOCH.load(Ordering::Relaxed)
}

pub fn manual_refresh_epoch() -> u64 {
    MANUAL_REFRESH_EPOCH.load(Ordering::Relaxed)
}

#[allow(dead_code)]
pub fn ui_proj_git_spawn_count() -> u64 {
    UI_PROJ_GIT_SPAWN_COUNT.load(Ordering::Relaxed)
}

#[allow(dead_code)]
pub fn ui_proj_fs_scan_count() -> u64 {
    UI_PROJ_FS_SCAN_COUNT.load(Ordering::Relaxed)
}

#[allow(dead_code)]
pub fn reset_ui_proj_io_counters() {
    UI_PROJ_GIT_SPAWN_COUNT.store(0, Ordering::Relaxed);
    UI_PROJ_FS_SCAN_COUNT.store(0, Ordering::Relaxed);
}

fn schedule_background_probe_notify() {
    if BG_PROBE_NOTIFY_PENDING
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
        .is_err()
    {
        return;
    }
    std::thread::spawn(|| {
        std::thread::sleep(std::time::Duration::from_millis(40));
        BG_PROBE_NOTIFY_PENDING.store(false, Ordering::Release);
        let cb = BG_PROBE_LISTENER
            .get()
            .and_then(|s| s.lock().ok().and_then(|g| g.clone()));
        if let Some(f) = cb {
            f();
        }
    });
}

fn fast_hash_str(s: &str) -> u64 {
    let mut h: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100000001b3);
    }
    h
}

#[derive(Clone)]
struct CachedStepAttachments {
    key_hash: u64,
    generation: u64,
    items: Vec<StepAttachmentDto>,
}

struct AttachmentCacheState {
    entries: HashMap<(String, String), CachedStepAttachments>,
    in_flight_gen: HashMap<(String, String), u64>,
    min_valid_gen: u64,
    next_gen: u64,
}

fn step_attachment_cache() -> &'static StdMutex<AttachmentCacheState> {
    static CACHE: OnceLock<StdMutex<AttachmentCacheState>> = OnceLock::new();
    CACHE.get_or_init(|| {
        StdMutex::new(AttachmentCacheState {
            entries: HashMap::new(),
            in_flight_gen: HashMap::new(),
            min_valid_gen: 1,
            next_gen: 1,
        })
    })
}

pub fn invalidate_step_attachment_cache() {
    if let Ok(mut g) = step_attachment_cache().lock() {
        g.entries.clear();
        g.in_flight_gen.clear();
        g.next_gen = g.next_gen.wrapping_add(1).max(2);
        g.min_valid_gen = g.next_gen;
    }
}

/// Non-blocking reader for UI/DTO projection: returns cached attachments in `< 5 µs` with ZERO `std::fs`
/// calls on the caller thread, and enqueues a deduplicated generation-guarded background scan on cache miss.
pub fn collect_step_attachments_nonblocking(
    workspace_path: &str,
    task_id: &str,
    reports_fingerprint: u64,
    turn_reports_owned: impl FnOnce() -> Vec<String>,
    extra_paths: &[String],
) -> Vec<StepAttachmentDto> {
    let ws_trim = workspace_path.trim();
    let tid_trim = task_id.trim();
    if ws_trim.is_empty() || tid_trim.is_empty() {
        return Vec::new();
    }
    let ws_norm = crate::governance::normalize_workspace_path(ws_trim);
    let mut key_h = fast_hash_str(&ws_norm);
    key_h = key_h.wrapping_mul(0x100000001b3) ^ fast_hash_str(tid_trim);
    key_h = key_h.wrapping_mul(0x100000001b3) ^ reports_fingerprint;
    for p in extra_paths {
        key_h = key_h.wrapping_mul(0x100000001b3) ^ fast_hash_str(p);
    }
    key_h = key_h.wrapping_mul(0x100000001b3) ^ manual_refresh_epoch();

    let cache_key = (ws_norm, tid_trim.to_string());
    let (stale_items, spawn_job) = {
        let Ok(mut g) = step_attachment_cache().lock() else {
            return Vec::new();
        };
        if let Some(hit) = g.entries.get(&cache_key) {
            if hit.key_hash == key_h {
                return hit.items.clone();
            }
        }
        let stale = g
            .entries
            .get(&cache_key)
            .map(|h| h.items.clone())
            .unwrap_or_default();
        if g.in_flight_gen.contains_key(&cache_key) {
            return stale;
        }
        let next_gen = g.next_gen;
        g.next_gen = g.next_gen.wrapping_add(1).max(1);
        g.in_flight_gen.insert(cache_key.clone(), next_gen);
        (stale, Some(next_gen))
    };

    if let Some(my_gen) = spawn_job {
        #[cfg(not(test))]
        let run_async = true;
        #[cfg(test)]
        let run_async = BG_PROBES_FORCE_ASYNC_IN_TEST.load(Ordering::Relaxed);
        let ws_bg = ws_trim.to_string();
        let tid_bg = tid_trim.to_string();
        let reports_bg = turn_reports_owned();
        let extras_bg = extra_paths.to_vec();
        let ck_bg = cache_key;
        if !run_async {
            let items = collect_step_attachments(
                &ws_bg,
                &tid_bg,
                reports_bg.iter().map(String::as_str),
                &extras_bg,
            );
            if let Ok(mut g) = step_attachment_cache().lock() {
                if g.in_flight_gen.get(&ck_bg).is_some_and(|&fg| fg == my_gen) {
                    g.in_flight_gen.remove(&ck_bg);
                }
                if g.entries.get(&ck_bg).is_none_or(|old| my_gen >= old.generation) {
                    if g.entries.len() > 256 {
                        g.entries.clear();
                    }
                    g.entries.insert(
                        ck_bg,
                        CachedStepAttachments {
                            key_hash: key_h,
                            generation: my_gen,
                            items: items.clone(),
                        },
                    );
                }
            }
            return items;
        }
        std::thread::spawn(move || {
            let items = collect_step_attachments(
                &ws_bg,
                &tid_bg,
                reports_bg.iter().map(String::as_str),
                &extras_bg,
            );
            let mut changed = false;
            if let Ok(mut g) = step_attachment_cache().lock() {
                let is_latest_flight = g
                    .in_flight_gen
                    .get(&ck_bg)
                    .is_some_and(|&fg| fg == my_gen);
                if is_latest_flight {
                    g.in_flight_gen.remove(&ck_bg);
                }
                let can_write = my_gen >= g.min_valid_gen
                    && g.entries
                        .get(&ck_bg)
                        .is_none_or(|old| my_gen >= old.generation);
                if can_write {
                    if g.entries.len() > 256 {
                        g.entries.clear();
                    }
                    let prev_same = g
                        .entries
                        .get(&ck_bg)
                        .is_some_and(|old| old.items == items && old.key_hash == key_h);
                    g.entries.insert(
                        ck_bg,
                        CachedStepAttachments {
                            key_hash: key_h,
                            generation: my_gen,
                            items,
                        },
                    );
                    changed = !prev_same;
                }
            }
            if changed {
                ATTACHMENT_PROBE_COMPLETED_EPOCH.fetch_add(1, Ordering::Relaxed);
                schedule_background_probe_notify();
            }
        });
    }

    stale_items
}

/// Collects real output/evidence files (images, WAV/MP3 audio, video, reports) produced during
/// Carbon's `npm run dev` verification or Neon's execution for `task_id`.
/// Strictly validates containment inside `workspace_path` and real non-empty file existence on disk.
pub fn collect_step_attachments<'a>(
    workspace_path: &str,
    task_id: &str,
    turn_reports: impl IntoIterator<Item = &'a str>,
    extra_paths: &[String],
) -> Vec<StepAttachmentDto> {
    if IN_UI_PROJECTION_SCOPE.with(|c| c.get()) {
        UI_PROJ_FS_SCAN_COUNT.fetch_add(1, Ordering::Relaxed);
    }
    let ws_trim = workspace_path.trim();
    if ws_trim.is_empty() || task_id.trim().is_empty() {
        return Vec::new();
    }
    let ws_root = Path::new(ws_trim);
    if !ws_root.is_dir() {
        return Vec::new();
    }
    let Ok(canon_ws) = std::fs::canonicalize(ws_root) else {
        return Vec::new();
    };

    let mut raw_candidates: Vec<PathBuf> = Vec::new();

    // 1. Dedicated evidence directory `.bridge/evidence/<task_id>/`
    let ev_dir = ws_root.join(".bridge").join("evidence").join(task_id.trim());
    if ev_dir.is_dir() {
        if let Ok(entries) = std::fs::read_dir(&ev_dir) {
            let mut dir_paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
            dir_paths.sort();
            raw_candidates.extend(dir_paths);
        }
    }

    // 2. Explicit extra artifact paths from recovery/verification records
    for p in extra_paths {
        let pt = Path::new(p.trim());
        raw_candidates.push(if pt.is_absolute() {
            pt.to_path_buf()
        } else {
            ws_root.join(pt)
        });
    }

    // 3. Any media/output file paths cited in step/turn reports
    for rep in turn_reports {
        for tok in extract_candidate_media_paths_from_text(rep) {
            let normalized = tok.replace("%20", " ");
            let pt = Path::new(&normalized);
            raw_candidates.push(if pt.is_absolute() {
                pt.to_path_buf()
            } else {
                ws_root.join(pt)
            });
        }
    }

    let mut seen_canon: HashSet<PathBuf> = HashSet::new();
    let mut out: Vec<StepAttachmentDto> = Vec::new();

    for cand in raw_candidates {
        let Some((media_kind, mime_type)) = classify_output_media_extension(&cand) else {
            continue;
        };
        let Ok(canon_file) = std::fs::canonicalize(&cand) else {
            continue;
        };
        if !canon_file.starts_with(&canon_ws) || !seen_canon.insert(canon_file.clone()) {
            continue;
        }
        let Ok(meta) = std::fs::metadata(&canon_file) else {
            continue;
        };
        if !meta.is_file() || meta.len() == 0 {
            continue;
        }
        let file_name = canon_file
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("evidence.bin")
            .to_string();
        let rel_path = canon_file
            .strip_prefix(&canon_ws)
            .ok()
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|| file_name.clone());
        // Best-effort durable copy into `.bridge/evidence/<task_id>/<file_name>` for files < 16 MB
        // so subsequent cleanup by dev/test runners never breaks iPhone playback (`NSURLError -1011`).
        let mut final_local = cand.to_string_lossy().replace('\\', "/");
        let mut final_rel = rel_path.clone();
        let in_evidence_dir = final_rel.to_ascii_lowercase().starts_with(".bridge/evidence/");
        if !in_evidence_dir && meta.len() <= 16 * 1024 * 1024 {
            let durable_dir = canon_ws.join(".bridge").join("evidence").join(task_id.trim());
            let durable_path = durable_dir.join(&file_name);
            if !durable_path.exists() {
                if std::fs::create_dir_all(&durable_dir).is_ok()
                    && std::fs::copy(&canon_file, &durable_path).is_ok()
                {
                    final_local = durable_path.to_string_lossy().replace('\\', "/");
                    final_rel = format!(".bridge/evidence/{}/{}", task_id.trim(), file_name);
                }
            } else {
                final_local = durable_path.to_string_lossy().replace('\\', "/");
                final_rel = format!(".bridge/evidence/{}/{}", task_id.trim(), file_name);
            }
        }
        let idx = out.len();
        out.push(StepAttachmentDto {
            attachment_id: format!("{}-att-{}", task_id.trim(), idx),
            task_id: task_id.trim().to_string(),
            file_name,
            media_kind: media_kind.to_string(),
            mime_type: mime_type.to_string(),
            size_bytes: meta.len(),
            size_label: format_human_bytes(meta.len()),
            local_path: final_local,
            download_url: format!(
                "/api/v1/step-file?task_id={}&idx={}&rel={}",
                url_encode_query_component(task_id.trim()),
                idx,
                url_encode_query_component(&final_rel)
            ),
        });
        if out.len() >= 12 {
            break;
        }
    }
    out
}

#[derive(Clone)]
#[allow(dead_code)]
struct CachedCommitProbe {
    key: String,
    designated_files: Vec<String>,
    already_staged_files: Vec<String>,
    excluded_junk_count: usize,
    suggested_ignore_rules: Vec<String>,
}

fn commit_probe_cache() -> &'static StdMutex<HashMap<String, CachedCommitProbe>> {
    static CACHE: OnceLock<StdMutex<HashMap<String, CachedCommitProbe>>> = OnceLock::new();
    CACHE.get_or_init(|| StdMutex::new(HashMap::new()))
}

/// Per-workspace mutex serializing live Git commit / `.gitignore` mutations across PC & Mobile
/// WITHOUT ever holding `RuntimeManager::inner`.
pub(crate) fn workspace_commit_mutex(workspace_path: &str) -> Arc<StdMutex<()>> {
    static MAP: OnceLock<StdMutex<HashMap<String, Arc<StdMutex<()>>>>> = OnceLock::new();
    let norm = crate::governance::normalize_workspace_path(workspace_path);
    let m = MAP.get_or_init(|| StdMutex::new(HashMap::new()));
    let mut g = m.lock().unwrap_or_else(|e| e.into_inner());
    g.entry(norm)
        .or_insert_with(|| Arc::new(StdMutex::new(())))
        .clone()
}

/// Batched workspace-level Git snapshot computed strictly on a background worker thread.
#[derive(Clone, Debug, Default)]
pub struct WorkspaceGitStatusSnapshot {
    pub ws_norm: String,
    pub generation: u64,
    pub is_git_repo: bool,
    pub has_head: bool,
    /// Map of normalized repo-relative path -> `(x, y)` from `git status --porcelain -uall`
    pub status_entries: Vec<(char, char, String)>,
    /// Set of tracked paths that actually differ from `HEAD` (from ONE batched `git diff --name-only HEAD`)
    pub diff_from_head_paths: HashSet<String>,
    /// Cached workspace-wide junk ignore rules detected via shallow walk of collapsed `?? dir/` entries
    pub workspace_junk_rules: Vec<String>,
    pub workspace_junk_count: usize,
    /// Repo-relative paths containing a sibling `Cargo.lock` next to `Cargo.toml`
    pub existing_cargo_locks: HashSet<String>,
}

struct WorkspaceGitCacheState {
    desired_epoch: HashMap<String, u64>,
    snapshots: HashMap<String, Arc<WorkspaceGitStatusSnapshot>>,
    in_flight_gen: HashMap<String, u64>,
}

fn workspace_git_cache() -> &'static StdMutex<WorkspaceGitCacheState> {
    static CACHE: OnceLock<StdMutex<WorkspaceGitCacheState>> = OnceLock::new();
    CACHE.get_or_init(|| {
        StdMutex::new(WorkspaceGitCacheState {
            desired_epoch: HashMap::new(),
            snapshots: HashMap::new(),
            in_flight_gen: HashMap::new(),
        })
    })
}

pub fn bump_workspace_git_epoch(workspace_path: &str) -> u64 {
    let norm = crate::governance::normalize_workspace_path(workspace_path);
    let next = if let Ok(mut g) = workspace_git_cache().lock() {
        let e = g.desired_epoch.entry(norm.clone()).or_insert(1);
        *e = e.wrapping_add(1).max(2);
        *e
    } else {
        1
    };
    if let Ok(mut g) = commit_probe_cache().lock() {
        g.clear();
    }
    next
}

pub fn invalidate_commit_probe_cache() {
    if let Ok(mut g) = commit_probe_cache().lock() {
        g.clear();
    }
    if let Ok(mut g) = workspace_git_cache().lock() {
        for val in g.desired_epoch.values_mut() {
            *val = val.wrapping_add(1).max(2);
        }
        g.snapshots.clear();
        g.in_flight_gen.clear();
    }
}

/// Inserts a completed `WorkspaceGitStatusSnapshot` with strict out-of-order generation rejection.
/// Exposed for deterministic unit testing of stale-generation protection.
pub(crate) fn commit_workspace_git_snapshot_if_newer(snap: WorkspaceGitStatusSnapshot) -> bool {
    let Ok(mut g) = workspace_git_cache().lock() else {
        return false;
    };
    let ws = snap.ws_norm.clone();
    let gen = snap.generation;
    if g.in_flight_gen.get(&ws).is_some_and(|&fg| fg == gen) {
        g.in_flight_gen.remove(&ws);
    }
    if let Some(desired) = g.desired_epoch.get(&ws).copied() {
        if gen < desired {
            return false;
        }
    }
    if let Some(existing) = g.snapshots.get(&ws) {
        if gen < existing.generation {
            return false;
        }
    }
    g.snapshots.insert(ws, Arc::new(snap));
    true
}

fn read_gitignore_lines(repo: &Path) -> HashSet<String> {
    std::fs::read_to_string(repo.join(".gitignore"))
        .unwrap_or_default()
        .lines()
        .map(|l| l.trim().to_string())
        .filter(|l| !l.is_empty() && !l.starts_with('#'))
        .collect()
}

fn gitignore_already_covers(existing_lines: &HashSet<String>, rule: &str) -> bool {
    let trimmed = rule.trim();
    if trimmed.is_empty() || existing_lines.contains(trimmed) {
        return true;
    }
    let norm = trimmed.replace('\\', "/");
    let equiv: &[&str] = match norm.as_str() {
        "**/target/" => &["**/target/", "**/target", "target/", "/target/", "target"],
        "__pycache__/" => &["__pycache__/", "**/__pycache__/", "__pycache__", "**/__pycache__"],
        "node_modules/" => &["node_modules/", "**/node_modules/", "node_modules", "**/node_modules"],
        "*.py[cod]" => &["*.py[cod]", "*.pyc", "*.pyo", "*.pyd"],
        "*.tsbuildinfo" => &["*.tsbuildinfo", "**/*.tsbuildinfo"],
        ".eslintcache" => &[".eslintcache", "**/.eslintcache"],
        ".nyc_output/" => &[".nyc_output/", "**/.nyc_output/", ".nyc_output"],
        "/.json" => &["/.json", ".json"],
        ".bridge/" => &[".bridge/", "/.bridge/", ".bridge"],
        _ => &[],
    };
    equiv.iter().any(|cand| existing_lines.contains(*cand))
}

fn refresh_workspace_git_snapshot_now(workspace_path: &str) {
    let post_gen = bump_workspace_git_epoch(workspace_path);
    let fresh = collect_workspace_git_snapshot_batched(workspace_path, post_gen);
    let _ = commit_workspace_git_snapshot_if_newer(fresh);
    GIT_PROBE_COMPLETED_EPOCH.fetch_add(1, Ordering::Relaxed);
}

/// Collects an authoritative batched `WorkspaceGitStatusSnapshot` using at most 3 Git commands total
/// (`rev-parse --verify HEAD`, `status --porcelain -uall`, `diff --name-only HEAD`) instead of N per-file calls!
pub(crate) fn collect_workspace_git_snapshot_batched(
    workspace_path: &str,
    generation: u64,
) -> WorkspaceGitStatusSnapshot {
    let ws = workspace_path.trim();
    let ws_norm = crate::governance::normalize_workspace_path(ws);
    let repo = Path::new(ws);
    if ws.is_empty() || !repo.join(".git").exists() {
        return WorkspaceGitStatusSnapshot {
            ws_norm,
            generation,
            is_git_repo: false,
            ..Default::default()
        };
    }

    let existing_ignore_lines = read_gitignore_lines(repo);
    let has_head = crate::runtime::commit_luna::git_head_sha(repo).is_ok();
    let mut diff_from_head_paths = HashSet::new();
    if has_head {
        if let Ok(out) = git_cmd_quiet(repo)
            .args(["diff", "--name-only", "HEAD"])
            .output()
        {
            if out.status.success() {
                for line in String::from_utf8_lossy(&out.stdout).lines() {
                    let p = line.trim().replace('\\', "/").trim_start_matches("./").to_string();
                    if !p.is_empty() {
                        diff_from_head_paths.insert(p);
                    }
                }
            }
        }
    }

    let mut status_entries = Vec::new();
    let mut existing_cargo_locks = HashSet::new();
    let mut junk_rules = BTreeSet::new();
    let mut junk_count = 0usize;

    if let Ok(out) = git_cmd_quiet(repo)
        .args(["status", "--porcelain", "-uall"])
        .output()
    {
        if out.status.success() {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                if line.len() < 4 {
                    continue;
                }
                let xy = &line[..2];
                let x = xy.chars().next().unwrap_or(' ');
                let y = xy.chars().nth(1).unwrap_or(' ');
                let raw_path = line[3..].trim();
                let final_path = raw_path
                    .rsplit(" -> ")
                    .next()
                    .unwrap_or(raw_path)
                    .trim_matches('"')
                    .replace('\\', "/");
                if final_path.is_empty() || final_path.starts_with(".bridge/") {
                    continue;
                }
                if final_path.ends_with("/Cargo.toml") || final_path == "Cargo.toml" {
                    let lock_p = format!("{}lock", &final_path[..final_path.len() - 4]);
                    if repo.join(&lock_p).is_file() {
                        existing_cargo_locks.insert(lock_p);
                    }
                }
                if let Some(rule) = classify_build_cache_junk_pattern(repo, &final_path) {
                    if x == '?'
                        && y == '?'
                        && rule != ".bridge/"
                        && !gitignore_already_covers(&existing_ignore_lines, rule)
                    {
                        junk_count += 1;
                        junk_rules.insert(rule.to_string());
                    }
                    continue;
                }
                status_entries.push((x, y, final_path));
            }
        }
    }

    WorkspaceGitStatusSnapshot {
        ws_norm,
        generation,
        is_git_repo: true,
        has_head,
        status_entries,
        diff_from_head_paths,
        workspace_junk_rules: junk_rules.into_iter().collect(),
        workspace_junk_count: junk_count,
        existing_cargo_locks,
    }
}

fn path_matches_any_target(rel_path: &str, targets: &[String]) -> bool {
    targets.iter().any(|t| {
        let tn = t.trim_end_matches('/');
        !tn.is_empty()
            && (rel_path.eq_ignore_ascii_case(tn)
                || rel_path
                    .to_ascii_lowercase()
                    .starts_with(&format!("{}/", tn.to_ascii_lowercase())))
    })
}

fn filter_snapshot_for_targets_with_deletions(
    snap: &WorkspaceGitStatusSnapshot,
    target_paths: &[String],
) -> (Vec<String>, Vec<String>, Vec<String>, usize, Vec<String>) {
    if !snap.is_git_repo || target_paths.is_empty() {
        return (Vec::new(), Vec::new(), Vec::new(), 0, Vec::new());
    }
    let mut expanded_targets: Vec<String> = Vec::new();
    for raw in target_paths {
        let p = raw.trim().replace('\\', "/").trim_start_matches("./").to_string();
        if p.is_empty() || p.starts_with(".bridge/") {
            continue;
        }
        if p.ends_with("/Cargo.toml") || p == "Cargo.toml" {
            let lock_p = format!("{}lock", &p[..p.len() - 4]);
            if snap.existing_cargo_locks.contains(&lock_p) && !expanded_targets.contains(&lock_p) {
                expanded_targets.push(lock_p);
            }
        }
        if !expanded_targets.contains(&p) {
            expanded_targets.push(p);
        }
    }
    if expanded_targets.is_empty() {
        return (Vec::new(), Vec::new(), Vec::new(), 0, Vec::new());
    }

    let mut designated = BTreeSet::new();
    let mut already_staged = BTreeSet::new();
    let mut deleted = BTreeSet::new();
    for (x, y, rel_path) in &snap.status_entries {
        if !path_matches_any_target(rel_path, &expanded_targets) {
            continue;
        }
        // Guard against ghost `MM` index entries whose working tree already matches `HEAD`!
        if snap.has_head && *x != '?' && *y != '?' && !snap.diff_from_head_paths.contains(rel_path) {
            continue;
        }
        if *x != ' ' && *y == ' ' && *x != '?' {
            already_staged.insert(rel_path.clone());
        }
        if *x == 'D' || *y == 'D' {
            deleted.insert(rel_path.clone());
        }
        designated.insert(rel_path.clone());
    }
    (
        designated.into_iter().collect(),
        already_staged.into_iter().collect(),
        deleted.into_iter().collect(),
        snap.workspace_junk_count,
        snap.workspace_junk_rules.clone(),
    )
}

fn filter_snapshot_for_targets(
    snap: &WorkspaceGitStatusSnapshot,
    target_paths: &[String],
) -> (Vec<String>, Vec<String>, usize, Vec<String>) {
    let (d, s, _, j, r) = filter_snapshot_for_targets_with_deletions(snap, target_paths);
    (d, s, j, r)
}

/// Non-blocking UI/DTO Git probe that also reports deleted designated files (`x == 'D' || y == 'D'`).
pub fn probe_designated_git_changes_with_deletions_nonblocking(
    workspace_path: &str,
    target_paths: &[String],
) -> (Vec<String>, Vec<String>, Vec<String>, usize, Vec<String>) {
    let ws = workspace_path.trim();
    if ws.is_empty() || target_paths.is_empty() {
        return (Vec::new(), Vec::new(), Vec::new(), 0, Vec::new());
    }
    let ws_norm = crate::governance::normalize_workspace_path(ws);
    let (cached_snap, spawn_gen) = {
        let Ok(mut g) = workspace_git_cache().lock() else {
            return (Vec::new(), Vec::new(), Vec::new(), 0, Vec::new());
        };
        let desired = *g.desired_epoch.entry(ws_norm.clone()).or_insert(1);
        let snap_opt = g.snapshots.get(&ws_norm).cloned();
        let fresh = snap_opt
            .as_ref()
            .is_some_and(|s| s.generation >= desired);
        if fresh {
            (snap_opt, None)
        } else {
            let in_flight = g.in_flight_gen.get(&ws_norm).copied().unwrap_or(0);
            if in_flight >= desired {
                (snap_opt, None)
            } else {
                g.in_flight_gen.insert(ws_norm.clone(), desired);
                (snap_opt, Some(desired))
            }
        }
    };

    if let Some(gen) = spawn_gen {
        #[cfg(not(test))]
        let run_async = true;
        #[cfg(test)]
        let run_async = BG_PROBES_FORCE_ASYNC_IN_TEST.load(Ordering::Relaxed);
        let ws_bg = ws.to_string();
        if !run_async {
            let snap = collect_workspace_git_snapshot_batched(&ws_bg, gen);
            let res = filter_snapshot_for_targets_with_deletions(&snap, target_paths);
            let _ = commit_workspace_git_snapshot_if_newer(snap);
            return res;
        }
        std::thread::spawn(move || {
            let snap = collect_workspace_git_snapshot_batched(&ws_bg, gen);
            let stored = commit_workspace_git_snapshot_if_newer(snap);
            if stored {
                GIT_PROBE_COMPLETED_EPOCH.fetch_add(1, Ordering::Relaxed);
                schedule_background_probe_notify();
            }
        });
    }

    match cached_snap {
        Some(snap) => filter_snapshot_for_targets_with_deletions(&snap, target_paths),
        None => (Vec::new(), Vec::new(), Vec::new(), 0, Vec::new()),
    }
}

/// Non-blocking UI/DTO Git probe: NEVER spawns `git.exe` or scans disk on the caller thread!
/// On cache miss or stale epoch, enqueues a single deduplicated background worker job per workspace
/// and returns stale-while-revalidate display data (or empty until background probe notifies UI).
pub fn probe_designated_git_changes_nonblocking(
    workspace_path: &str,
    target_paths: &[String],
) -> (Vec<String>, Vec<String>, usize, Vec<String>) {
    let ws = workspace_path.trim();
    if ws.is_empty() || target_paths.is_empty() {
        return (Vec::new(), Vec::new(), 0, Vec::new());
    }
    let ws_norm = crate::governance::normalize_workspace_path(ws);
    let (cached_snap, spawn_gen) = {
        let Ok(mut g) = workspace_git_cache().lock() else {
            return (Vec::new(), Vec::new(), 0, Vec::new());
        };
        let desired = *g.desired_epoch.entry(ws_norm.clone()).or_insert(1);
        let snap_opt = g.snapshots.get(&ws_norm).cloned();
        let fresh = snap_opt
            .as_ref()
            .is_some_and(|s| s.generation >= desired);
        if fresh {
            (snap_opt, None)
        } else {
            let in_flight = g.in_flight_gen.get(&ws_norm).copied().unwrap_or(0);
            if in_flight >= desired {
                (snap_opt, None)
            } else {
                g.in_flight_gen.insert(ws_norm.clone(), desired);
                (snap_opt, Some(desired))
            }
        }
    };

    if let Some(gen) = spawn_gen {
        #[cfg(not(test))]
        let run_async = true;
        #[cfg(test)]
        let run_async = BG_PROBES_FORCE_ASYNC_IN_TEST.load(Ordering::Relaxed);
        let ws_bg = ws.to_string();
        if !run_async {
            let snap = collect_workspace_git_snapshot_batched(&ws_bg, gen);
            let res = filter_snapshot_for_targets(&snap, target_paths);
            let _ = commit_workspace_git_snapshot_if_newer(snap);
            return res;
        }
        std::thread::spawn(move || {
            let snap = collect_workspace_git_snapshot_batched(&ws_bg, gen);
            let stored = commit_workspace_git_snapshot_if_newer(snap);
            if stored {
                GIT_PROBE_COMPLETED_EPOCH.fetch_add(1, Ordering::Relaxed);
                schedule_background_probe_notify();
            }
        });
    }

    match cached_snap {
        Some(snap) => filter_snapshot_for_targets(&snap, target_paths),
        None => (Vec::new(), Vec::new(), 0, Vec::new()),
    }
}

/// Authoritative uncached batched live Git probe strictly for commit execution, `.gitignore` hygiene,
/// and manual Refresh (NEVER called during UI projection!).
pub fn probe_designated_git_changes_live_for_commit(
    workspace_path: &str,
    target_paths: &[String],
) -> (Vec<String>, Vec<String>, usize, Vec<String>) {
    let ws = workspace_path.trim();
    if ws.is_empty() || target_paths.is_empty() {
        return (Vec::new(), Vec::new(), 0, Vec::new());
    }
    let gen = bump_workspace_git_epoch(ws);
    let snap = collect_workspace_git_snapshot_batched(ws, gen);
    let res = filter_snapshot_for_targets(&snap, target_paths);
    let _ = commit_workspace_git_snapshot_if_newer(snap);
    GIT_PROBE_COMPLETED_EPOCH.fetch_add(1, Ordering::Relaxed);
    res
}

/// Classifies generated build/cache junk paths that MUST NEVER be staged or committed,
/// returning the canonical `.gitignore` rule to add when unignored junk is detected.
pub fn classify_build_cache_junk_pattern(repo: &Path, rel_path: &str) -> Option<&'static str> {
    let norm = rel_path.trim().replace('\\', "/");
    let clean = norm.trim_start_matches("./").trim_end_matches('/');
    if clean.is_empty() {
        return None;
    }
    let low = clean.to_ascii_lowercase();
    if low == ".bridge" || low.starts_with(".bridge/") {
        return Some(".bridge/");
    }
    if low == "node_modules"
        || low.starts_with("node_modules/")
        || low.contains("/node_modules/")
        || low.ends_with("/node_modules")
    {
        return Some("node_modules/");
    }
    if low == "__pycache__"
        || low.starts_with("__pycache__/")
        || low.contains("/__pycache__/")
        || low.ends_with("/__pycache__")
    {
        return Some("__pycache__/");
    }
    if low.ends_with(".pyc") || low.ends_with(".pyo") || low.ends_with(".pyd") {
        return Some("*.py[cod]");
    }
    if low.ends_with(".tsbuildinfo") {
        return Some("*.tsbuildinfo");
    }
    if low == ".eslintcache" || low.ends_with("/.eslintcache") {
        return Some(".eslintcache");
    }
    if low == ".nyc_output"
        || low.starts_with(".nyc_output/")
        || low.contains("/.nyc_output/")
        || low.ends_with("/.nyc_output")
    {
        return Some(".nyc_output/");
    }
    if low == ".json" {
        return Some("/.json");
    }
    if low.ends_with(".rlib") || low.ends_with(".rmeta") || low.ends_with(".pdb") {
        return Some("**/target/");
    }
    // Check `target` segment when it belongs to a Rust/Cargo build directory!
    let segments: Vec<&str> = clean.split('/').collect();
    for (idx, seg) in segments.iter().enumerate() {
        if seg.eq_ignore_ascii_case("target") {
            let parent_rel = segments[..idx].join("/");
            let parent_dir = if parent_rel.is_empty() {
                repo.to_path_buf()
            } else {
                repo.join(&parent_rel)
            };
            let target_dir = parent_dir.join(seg);
            let is_cargo_target = parent_dir.join("Cargo.toml").exists()
                || target_dir.join("CACHEDIR.TAG").exists()
                || target_dir.join(".rustc_info.json").exists()
                || segments
                    .get(idx + 1)
                    .is_some_and(|next| {
                        next.eq_ignore_ascii_case("debug") || next.eq_ignore_ascii_case("release")
                    });
            if is_cargo_target {
                return Some("**/target/");
            }
        }
    }
    None
}

fn strip_ansi_escape_codes(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut chars = input.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\x1b' {
            if chars.peek() == Some(&'[') {
                let _ = chars.next();
                while let Some(&c) = chars.peek() {
                    let _ = chars.next();
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
                continue;
            }
        }
        out.push(ch);
    }
    out
}

fn format_git_failure_clear_vi(action_vi: &str, out: &std::process::Output) -> String {
    let stderr = strip_ansi_escape_codes(&String::from_utf8_lossy(&out.stderr));
    let stdout = strip_ansi_escape_codes(&String::from_utf8_lossy(&out.stdout));
    let mut combined = String::new();
    if !stderr.trim().is_empty() {
        combined.push_str(stderr.trim());
    }
    if !stdout.trim().is_empty() {
        if !combined.is_empty() {
            combined.push('\n');
        }
        combined.push_str(stdout.trim());
    }
    let low = combined.to_ascii_lowercase();
    let reason_header = if low.contains("husky")
        || low.contains("lint-staged")
        || low.contains("pre-commit")
        || low.contains("eslint")
        || low.contains("error ts")
    {
        format!(
            "{} — bị chặn bởi kiểm tra trước commit (Husky / ESLint / TypeScript):",
            action_vi
        )
    } else if low.contains("index.lock") {
        format!(
            "{} — kho Git đang bận do tồn tại tệp khóa '.git/index.lock' (có tiến trình Git khác đang chạy). Chờ vài giây rồi bấm lại:",
            action_vi
        )
    } else if low.contains("please tell me who you are")
        || low.contains("author identity unknown")
        || low.contains("unable to auto-detect email")
    {
        format!(
            "{} — Git trên máy chưa cấu hình user.name / user.email:",
            action_vi
        )
    } else if low.contains("ignored by one of your .gitignore") {
        format!(
            "{} — có đường dẫn đang nằm trong .gitignore nên Git từ chối đưa vào commit:",
            action_vi
        )
    } else if low.contains("nothing to commit") || low.contains("working tree clean") {
        format!(
            "{} — các tệp chỉ định đã khớp với commit hiện tại (không còn dòng thay đổi mới):",
            action_vi
        )
    } else {
        format!(
            "{} (mã thoát Git {}):",
            action_vi,
            out.status.code().unwrap_or(1)
        )
    };

    let clean_detail: String = combined
        .lines()
        .map(str::trim_end)
        .filter(|l| !l.trim().is_empty())
        .take(18)
        .collect::<Vec<_>>()
        .join("\n");
    let mut clipped: String = clean_detail.chars().take(1100).collect();
    if clean_detail.chars().count() > 1100 {
        clipped.push_str("\n...");
    }
    if clipped.is_empty() {
        reason_header
    } else {
        format!("{}\n{}", reason_header, clipped)
    }
}

/// Inspects Git status strictly for `target_paths` inside `workspace_path` (memoized per task update epoch).
/// Automatically excludes generated build/cache junk (`target/`, `__pycache__/`, `node_modules/`, etc.),
/// skips ghost `MM` index entries whose working-tree bytes already match `HEAD`, and reports suggested `.gitignore` rules.
#[allow(dead_code)]
pub fn probe_designated_git_changes_full_cached(
    workspace_path: &str,
    cache_id: &str,
    updated_marker: &str,
    target_paths: &[String],
) -> (Vec<String>, Vec<String>, usize, Vec<String>) {
    let ws = workspace_path.trim();
    if ws.is_empty() || target_paths.is_empty() {
        return (Vec::new(), Vec::new(), 0, Vec::new());
    }
    let repo = Path::new(ws);
    if !repo.join(".git").exists() {
        return (Vec::new(), Vec::new(), 0, Vec::new());
    }
    let mut expanded_targets: Vec<String> = Vec::new();
    for raw in target_paths {
        let p = raw.trim().replace('\\', "/").trim_start_matches("./").to_string();
        if p.is_empty() || p.starts_with(".bridge/") {
            continue;
        }
        if p.ends_with("/Cargo.toml") || p == "Cargo.toml" {
            let lock_p = format!("{}lock", &p[..p.len() - 4]);
            if repo.join(&lock_p).is_file() && !expanded_targets.contains(&lock_p) {
                expanded_targets.push(lock_p);
            }
        }
        if !expanded_targets.contains(&p) {
            expanded_targets.push(p);
        }
    }
    if expanded_targets.is_empty() {
        return (Vec::new(), Vec::new(), 0, Vec::new());
    }

    let full_key = format!("{}|{}|{}|{}", ws, cache_id, updated_marker, expanded_targets.join(";"));
    if let Ok(guard) = commit_probe_cache().lock() {
        if let Some(hit) = guard.get(cache_id) {
            if hit.key == full_key {
                return (
                    hit.designated_files.clone(),
                    hit.already_staged_files.clone(),
                    hit.excluded_junk_count,
                    hit.suggested_ignore_rules.clone(),
                );
            }
        }
    }

    let existing_ignore_lines = read_gitignore_lines(repo);
    let has_head = crate::runtime::commit_luna::git_head_sha(repo).is_ok();
    let mut cmd = git_cmd_quiet(repo);
    cmd.args(["status", "--porcelain", "-uall", "--"]);
    for t in &expanded_targets {
        cmd.arg(t);
    }
    let mut designated: BTreeSet<String> = BTreeSet::new();
    let mut already_staged: BTreeSet<String> = BTreeSet::new();
    let mut ignore_rules: BTreeSet<String> = BTreeSet::new();
    let mut excluded_junk_count = 0usize;

    if let Ok(out) = cmd.output() {
        if out.status.success() {
            let text = String::from_utf8_lossy(&out.stdout);
            for line in text.lines() {
                if line.len() < 4 {
                    continue;
                }
                let xy = &line[..2];
                let raw_path = line[3..].trim();
                let final_path = raw_path
                    .rsplit(" -> ")
                    .next()
                    .unwrap_or(raw_path)
                    .trim_matches('"')
                    .replace('\\', "/");
                if final_path.is_empty() || final_path.starts_with(".bridge/") {
                    continue;
                }
                if let Some(rule) = classify_build_cache_junk_pattern(repo, &final_path) {
                    let x = xy.chars().next().unwrap_or(' ');
                    let y = xy.chars().nth(1).unwrap_or(' ');
                    if x == '?'
                        && y == '?'
                        && rule != ".bridge/"
                        && !gitignore_already_covers(&existing_ignore_lines, rule)
                    {
                        excluded_junk_count += 1;
                        ignore_rules.insert(rule.to_string());
                    }
                    continue;
                }
                let x = xy.chars().next().unwrap_or(' ');
                let y = xy.chars().nth(1).unwrap_or(' ');
                // Guard against ghost `MM` index drift where working tree already equals `HEAD`!
                if has_head && x != '?' && y != '?' {
                    let matches_head = git_cmd_quiet(repo)
                        .args(["diff", "--quiet", "HEAD", "--", &final_path])
                        .output()
                        .map(|o| o.status.success())
                        .unwrap_or(false);
                    if matches_head {
                        continue;
                    }
                }
                if x != ' ' && y == ' ' && x != '?' {
                    already_staged.insert(final_path.clone());
                }
                designated.insert(final_path);
            }
        }
    }

    // Also do a fast non-`-uall` top-level `git status --porcelain` check (plus shallow walk into
    // collapsed `?? dir/` untracked directories) to surface any unignored `target/` or `__pycache__/`
    // or `node_modules/` directories anywhere in the workspace!
    if let Ok(ws_out) = git_cmd_quiet(repo).args(["status", "--porcelain"]).output() {
        if ws_out.status.success() {
            let text = String::from_utf8_lossy(&ws_out.stdout);
            for line in text.lines() {
                if line.len() < 4 {
                    continue;
                }
                let xy = &line[..2];
                let raw_path = line[3..].trim().trim_matches('"').replace('\\', "/");
                if let Some(rule) = classify_build_cache_junk_pattern(repo, &raw_path) {
                    if xy == "??"
                        && rule != ".bridge/"
                        && !gitignore_already_covers(&existing_ignore_lines, rule)
                    {
                        excluded_junk_count = excluded_junk_count.max(1);
                        ignore_rules.insert(rule.to_string());
                    }
                } else if xy == "??" && raw_path.ends_with('/') {
                    // Collapsed untracked directory (e.g. `?? src/main/tts/omnivoice-sidecar/`):
                    // shallowly inspect subdirectories up to depth 4, stopping immediately at any junk dir!
                    let mut stack: Vec<(String, usize)> =
                        vec![(raw_path.trim_end_matches('/').to_string(), 0)];
                    while let Some((rel_dir, depth)) = stack.pop() {
                        if depth >= 4 {
                            continue;
                        }
                        let Ok(entries) = std::fs::read_dir(repo.join(&rel_dir)) else {
                            continue;
                        };
                        for entry in entries.flatten() {
                            let name = entry.file_name().to_string_lossy().to_string();
                            if name == ".git" || name == ".bridge" {
                                continue;
                            }
                            let child_rel = format!("{}/{}", rel_dir, name);
                            if let Some(rule) = classify_build_cache_junk_pattern(repo, &child_rel) {
                                if rule != ".bridge/"
                                    && !gitignore_already_covers(&existing_ignore_lines, rule)
                                {
                                    excluded_junk_count += 1;
                                    ignore_rules.insert(rule.to_string());
                                }
                                // Do not descend into `target/` or `node_modules/` or `__pycache__/`!
                                continue;
                            }
                            if entry.file_type().map(|ft| ft.is_dir()).unwrap_or(false) {
                                stack.push((child_rel, depth + 1));
                            }
                        }
                    }
                }
            }
        }
    }

    let designated_vec: Vec<String> = designated.into_iter().collect();
    let staged_vec: Vec<String> = already_staged.into_iter().collect();
    let rules_vec: Vec<String> = ignore_rules.into_iter().collect();
    if let Ok(mut guard) = commit_probe_cache().lock() {
        if guard.len() > 128 {
            guard.clear();
        }
        guard.insert(
            cache_id.to_string(),
            CachedCommitProbe {
                key: full_key,
                designated_files: designated_vec.clone(),
                already_staged_files: staged_vec.clone(),
                excluded_junk_count,
                suggested_ignore_rules: rules_vec.clone(),
            },
        );
    }
    (designated_vec, staged_vec, excluded_junk_count, rules_vec)
}

#[allow(dead_code)]
pub fn probe_designated_git_changes_cached(
    workspace_path: &str,
    cache_id: &str,
    updated_marker: &str,
    target_paths: &[String],
) -> (Vec<String>, Vec<String>) {
    let (d, s, _, _) =
        probe_designated_git_changes_full_cached(workspace_path, cache_id, updated_marker, target_paths);
    (d, s)
}

/// Builds a Codex Commit Suggestion Card when a completed step (or completed workflow) has
/// uncommitted changes in its designated `target_paths`.
pub fn build_commit_suggestion_for_completed_step(
    snap: &RuntimeSnapshot,
    task_id: &str,
    step_number: usize,
    total_steps: usize,
    step_clean_title: &str,
    step_is_passed: bool,
    all_steps_passed: bool,
    group_target_paths: &[String],
    step_target_paths: &[String],
) -> Option<CommitSuggestionDto> {
    if !step_is_passed || task_id.trim().is_empty() {
        return None;
    }
    if snap.streamlined.dismissed_commits.contains(task_id) {
        return None;
    }
    let task = snap.orchestration.tasks.iter().find(|t| t.task_id == task_id)?;
    if !snap
        .cached_fs
        .git_workspaces
        .contains(&crate::governance::normalize_workspace_path(&task.workspace_path))
        && !Path::new(task.workspace_path.trim()).join(".git").exists()
    {
        return None;
    }

    let luna_available = snap.codex_env.availability.as_ref().is_some_and(|a| {
        a.available
            && (a.available_models.is_empty()
                || a.available_models.iter().any(|m| {
                    let id_low = m.id.to_ascii_lowercase();
                    let name_low = m.display_name.to_ascii_lowercase();
                    id_low == crate::orchestration::v31_hardening::LUNA_MODEL_ID
                        || id_low.contains("luna")
                        || name_low.contains("luna")
                }))
    });

    if let Some(committed_sha) = snap.streamlined.committed_hashes.get(task_id) {
        return Some(CommitSuggestionDto {
            task_id: task_id.to_string(),
            scope_label: if all_steps_passed && total_steps > 1 {
                "Đã lưu code toàn bộ quy trình".to_string()
            } else {
                format!("Đã lưu code Bước {}/{}", step_number, total_steps.max(1))
            },
            commit_message: String::new(),
            designated_files: Vec::new(),
            already_staged_files: Vec::new(),
            deleted_files: Vec::new(),
            luna_available,
            committed_hash: committed_sha.clone(),
            commit_error: String::new(),
            excluded_junk_count: 0,
            suggested_ignore_rules: Vec::new(),
        });
    }

    let scope_targets = if all_steps_passed && !group_target_paths.is_empty() {
        group_target_paths
    } else {
        step_target_paths
    };
    // P0-01: Non-blocking background Git probe keyed by `(workspace_norm, workspace_git_epoch)` —
    // NEVER invalidates on `disk_sha_completed_epoch()` and NEVER spawns `git.exe` on the UI thread!
    let (designated, already_staged, deleted_files, excluded_junk_count, suggested_ignore_rules) =
        probe_designated_git_changes_with_deletions_nonblocking(&task.workspace_path, scope_targets);
    let commit_error = snap
        .streamlined
        .commit_errors
        .get(task_id)
        .cloned()
        .unwrap_or_default();
    if designated.is_empty() && commit_error.is_empty() && suggested_ignore_rules.is_empty() {
        return None;
    }

    let scope_label = if designated.is_empty() && !suggested_ignore_rules.is_empty() {
        format!(
            "Phát hiện {} mục rác build/cache chưa có trong .gitignore",
            suggested_ignore_rules.len()
        )
    } else if all_steps_passed && total_steps > 1 {
        format!(
            "Codex gợi ý lưu code toàn quy trình ({}/{} bước đã xong · {} tệp)",
            total_steps,
            total_steps,
            designated.len()
        )
    } else {
        format!(
            "Codex gợi ý lưu mốc Bước {}/{} ({} tệp chỉ định)",
            step_number,
            total_steps.max(1),
            designated.len()
        )
    };
    let clean_msg_title = step_clean_title.trim().trim_end_matches('.');
    let commit_message = if all_steps_passed && total_steps > 1 {
        format!("feat({}): hoàn tất {}", task_id, clean_msg_title)
    } else {
        format!(
            "feat({} · bước {}/{}): {}",
            task_id,
            step_number,
            total_steps.max(1),
            clean_msg_title
        )
    };

    Some(CommitSuggestionDto {
        task_id: task_id.to_string(),
        scope_label,
        commit_message,
        designated_files: designated,
        already_staged_files: already_staged,
        deleted_files,
        luna_available,
        committed_hash: String::new(),
        commit_error,
        excluded_junk_count,
        suggested_ignore_rules,
    })
}

/// Heals ghost `MM` entries in `.git/index` whose working-tree bytes on disk already match `HEAD`
/// byte-for-byte (left behind by old temp-index commits). Never touches working-tree files or real staged changes!
pub fn heal_ghost_index_entries_matching_head(repo: &Path) -> usize {
    if crate::runtime::commit_luna::git_head_sha(repo).is_err() {
        return 0;
    }
    let Ok(all_staged) = crate::runtime::commit_luna::git_staged_paths(repo) else {
        return 0;
    };
    let mut ghosts = Vec::new();
    for s in all_staged {
        let matches_head = git_cmd_quiet(repo)
            .args(["diff", "--quiet", "HEAD", "--", &s])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false);
        if matches_head {
            ghosts.push(s);
        }
    }
    if !ghosts.is_empty() {
        let mut cmd = git_cmd_quiet(repo);
        cmd.args(["reset", "-q", "HEAD", "--"]);
        for g in &ghosts {
            cmd.arg(g);
        }
        let _ = cmd.output();
    }
    ghosts.len()
}

fn resolve_git_index_path(repo: &Path) -> PathBuf {
    if let Ok(out) = git_cmd_quiet(repo)
        .args(["rev-parse", "--git-path", "index"])
        .output()
    {
        if out.status.success() {
            let rel = String::from_utf8_lossy(&out.stdout).trim().to_string();
            if !rel.is_empty() {
                let p = PathBuf::from(&rel);
                return if p.is_absolute() { p } else { repo.join(p) };
            }
        }
    }
    repo.join(".git").join("index")
}

/// RAII transaction guard for the repository's Git index (`.git/index`).
/// Snapshots exact index bytes before any staging/healing/hook mutation and restores them
/// byte-for-byte on Drop unless `mark_committed()` is called after `git commit` succeeds.
/// Never touches working-tree files on disk.
pub(crate) struct GitIndexRollbackGuard {
    index_path: PathBuf,
    orig_bytes: Option<Vec<u8>>,
    committed: bool,
}

impl GitIndexRollbackGuard {
    pub(crate) fn capture(repo: &Path) -> Result<Self, String> {
        let index_path = resolve_git_index_path(repo);
        let orig_bytes = if index_path.exists() {
            Some(std::fs::read(&index_path).map_err(|e| {
                format!(
                    "Không thể chụp bản sao lưu tạm Git index để bảo đảm rollback: {}",
                    e
                )
            })?)
        } else {
            None
        };
        Ok(Self {
            index_path,
            orig_bytes,
            committed: false,
        })
    }

    pub(crate) fn index_dir(&self) -> PathBuf {
        self.index_path
            .parent()
            .map(Path::to_path_buf)
            .unwrap_or_else(|| PathBuf::from(".git"))
    }

    pub(crate) fn mark_committed(&mut self) {
        self.committed = true;
    }
}

impl Drop for GitIndexRollbackGuard {
    fn drop(&mut self) {
        if self.committed {
            return;
        }
        match &self.orig_bytes {
            Some(bytes) => {
                let tmp = self
                    .index_path
                    .with_extension(format!("bridge_rb_{}", Uuid::new_v4().simple()));
                if std::fs::write(&tmp, bytes).is_ok() {
                    if std::fs::rename(&tmp, &self.index_path).is_err() {
                        let _ = std::fs::write(&self.index_path, bytes);
                        let _ = std::fs::remove_file(&tmp);
                    }
                } else {
                    let _ = std::fs::write(&self.index_path, bytes);
                }
            }
            None => {
                let _ = std::fs::remove_file(&self.index_path);
            }
        }
    }
}

struct CleanDesignatedFile {
    rel: String,
    tracked_in_index: bool,
    in_head: bool,
}

/// Executes local Git commit strictly for `designated_files` ONLY:
/// - Never runs `git add .`, `git push`, `git pull`, or `git reset --hard`.
/// - Automatically excludes generated build/cache junk (`target/`, `__pycache__/`, `node_modules/`, etc.)
///   and untracked `.gitignore`-matched paths (so `.future/...` in `target_paths` never triggers exit code 1).
/// - Stages already-tracked files with `git add -u -- <rel>` so tracked files inside `.gitignore`-matched
///   directories (e.g. `/scripts/`) commit cleanly without ever adding untracked ignored siblings.
/// - Protects `.git/index` with `GitIndexRollbackGuard` so any staging/hook/commit failure atomically
///   restores `.git/index` byte-for-byte while preserving 100% of working-tree source edits.
/// - Heals ghost `MM` entries in `.git/index` whose working-tree bytes already match `HEAD`.
/// - If a designated file is ALREADY in `staged` with zero unstaged working-tree edits,
///   it is NOT re-added ("nếu có sẵn trong staged thì không cần thêm vào").
/// - Captures BOTH `stderr` and `stdout` on failure so Husky / `lint-staged` / ESLint / TypeScript errors are shown in full!
pub fn execute_selective_designated_git_commit(
    repo: &Path,
    designated_files: &[String],
    commit_message: &str,
) -> Result<String, String> {
    if !repo.join(".git").exists() {
        return Err("Thư mục dự án chưa phải kho Git nên không thể commit.".into());
    }
    let raw_candidates: Vec<String> = designated_files
        .iter()
        .map(|f| f.trim().replace('\\', "/").trim_start_matches("./").to_string())
        .filter(|f| !f.is_empty() && classify_build_cache_junk_pattern(repo, f).is_none())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    if raw_candidates.is_empty() {
        return Err("Không có tệp mã nguồn hợp lệ nào cần commit (đã loại trừ tệp rác build/cache).".into());
    }
    if !crate::governance::paths_within_workspace(&repo.to_string_lossy(), &raw_candidates) {
        return Err("Phát hiện đường dẫn nằm ngoài thư mục dự án — đã chặn commit an toàn.".into());
    }
    let msg = commit_message.trim();
    if msg.is_empty() {
        return Err("Nội dung commit message không được để trống.".into());
    }

    // Arm atomic `.git/index` rollback BEFORE healing ghost entries or touching staging!
    let mut index_rollback_guard = GitIndexRollbackGuard::capture(repo)?;

    // First auto-heal any ghost `MM` index entries where working-tree bytes already match `HEAD`!
    let _ = heal_ghost_index_entries_matching_head(repo);
    let has_head = crate::runtime::commit_luna::git_head_sha(repo).is_ok();

    let is_tracked = |rel: &str| -> bool {
        git_cmd_quiet(repo)
            .args(["ls-files", "--error-unmatch", "--", rel])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };
    let is_in_head = |rel: &str| -> bool {
        git_cmd_quiet(repo)
            .args(["ls-tree", "HEAD", "--", rel])
            .output()
            .map(|o| o.status.success() && !o.stdout.is_empty())
            .unwrap_or(false)
    };
    let is_git_ignored = |rel: &str| -> bool {
        git_cmd_quiet(repo)
            .args(["check-ignore", "-q", "--", rel])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };

    // Filter out untracked `.gitignore`-matched paths and tracked files that already equal `HEAD`
    let mut clean_files: Vec<CleanDesignatedFile> = Vec::new();
    for rel in raw_candidates {
        let tracked_in_index = is_tracked(&rel);
        if !tracked_in_index {
            if !repo.join(&rel).exists() || is_git_ignored(&rel) {
                continue;
            }
        } else if has_head {
            let matches_head = git_cmd_quiet(repo)
                .args(["diff", "--quiet", "HEAD", "--", &rel])
                .output()
                .map(|o| o.status.success())
                .unwrap_or(false);
            if matches_head {
                continue;
            }
        }
        let in_head = has_head && is_in_head(&rel);
        clean_files.push(CleanDesignatedFile {
            rel,
            tracked_in_index,
            in_head,
        });
    }
    if clean_files.is_empty() {
        return Err(
            "Các tệp chỉ định của bước này đều đã khớp với HEAD hoặc nằm trong .gitignore — không còn thay đổi mới cần commit."
                .into(),
        );
    }

    let all_staged = crate::runtime::commit_luna::git_staged_paths(repo)?;
    let designated_set: HashSet<&str> = clean_files.iter().map(|f| f.rel.as_str()).collect();
    let has_unrelated_staged = all_staged
        .iter()
        .any(|s| !designated_set.contains(s.as_str()));

    let has_unstaged_diff = |rel: &str, tracked_in_index: bool| -> bool {
        let full = repo.join(rel);
        if !tracked_in_index {
            return full.exists();
        }
        !git_cmd_quiet(repo)
            .args(["diff", "--quiet", "--", rel])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };

    if !has_unrelated_staged {
        // Fast clean path: `.git/index` has zero unrelated staged files!
        for item in &clean_files {
            let rel = item.rel.as_str();
            let is_in_staged = all_staged.iter().any(|s| s == rel);
            if is_in_staged && !has_unstaged_diff(rel, item.tracked_in_index) {
                // Already in staged and matches working tree -> DO NOT re-add!
                continue;
            }
            let add_out = if item.tracked_in_index {
                // Use `-u` so already-tracked files inside `.gitignore`-matched dirs (e.g. `/scripts/`)
                // stage cleanly without ever adding untracked ignored siblings.
                git_cmd_quiet(repo).args(["add", "-u", "--", rel]).output()
            } else {
                git_cmd_quiet(repo).args(["add", "--", rel]).output()
            }
            .map_err(|e| format!("Lỗi chạy git add cho '{}': {}", rel, e))?;
            if !add_out.status.success() {
                return Err(format_git_failure_clear_vi(
                    &format!("Không thể chuẩn bị tệp '{}'", rel),
                    &add_out,
                ));
            }
        }
        let has_anything_to_commit = !git_cmd_quiet(repo)
            .args(["diff", "--cached", "--quiet"])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(true);
        if !has_anything_to_commit {
            return Err("Các tệp chỉ định không còn thay đổi mới nào so với HEAD.".into());
        }
        let commit_out = git_cmd_quiet(repo)
            .args(["commit", "-m", msg])
            .output()
            .map_err(|e| format!("Lỗi chạy git commit: {}", e))?;
        if !commit_out.status.success() {
            return Err(format_git_failure_clear_vi("Commit thất bại", &commit_out));
        }
        index_rollback_guard.mark_committed();
    } else {
        // Isolated temporary index path: preserves 100% of unrelated user-staged files in `.git/index`!
        let tmp_index = index_rollback_guard
            .index_dir()
            .join(format!("bridge_designated_idx_{}", Uuid::new_v4().simple()));
        let _cleanup = TempFileDropGuard(tmp_index.clone());

        if has_head {
            let rt_out = git_cmd_quiet(repo)
                .env("GIT_INDEX_FILE", &tmp_index)
                .args(["read-tree", "HEAD"])
                .output()
                .map_err(|e| format!("Lỗi khởi tạo chỉ mục tạm từ HEAD: {}", e))?;
            if !rt_out.status.success() {
                return Err(format_git_failure_clear_vi(
                    "Không đọc được cây HEAD",
                    &rt_out,
                ));
            }
        }

        for item in &clean_files {
            let rel = item.rel.as_str();
            let is_in_staged = all_staged.iter().any(|s| s == rel);
            if is_in_staged && !has_unstaged_diff(rel, item.tracked_in_index) {
                // Copy the exact already-staged entry from real index without re-adding from disk!
                let ls_out = git_cmd_quiet(repo)
                    .args(["ls-files", "--stage", "--", rel])
                    .output()
                    .map_err(|e| format!("Lỗi đọc staged entry '{}': {}", rel, e))?;
                let ls_line = String::from_utf8_lossy(&ls_out.stdout);
                if let Some(first_line) = ls_line.lines().next() {
                    let parts: Vec<&str> = first_line.split_whitespace().collect();
                    if parts.len() >= 4 {
                        let mode = parts[0];
                        let blob_sha = parts[1];
                        let cacheinfo = format!("{},{},{}", mode, blob_sha, rel);
                        let ui_out = git_cmd_quiet(repo)
                            .env("GIT_INDEX_FILE", &tmp_index)
                            .args(["update-index", "--add", "--cacheinfo", &cacheinfo])
                            .output()
                            .map_err(|e| format!("Lỗi sao chép staged blob '{}': {}", rel, e))?;
                        if !ui_out.status.success() {
                            return Err(format_git_failure_clear_vi(
                                &format!("Không sao chép được staged entry '{}'", rel),
                                &ui_out,
                            ));
                        }
                        continue;
                    }
                }
                let _ = git_cmd_quiet(repo)
                    .env("GIT_INDEX_FILE", &tmp_index)
                    .args(["update-index", "--force-remove", "--", rel])
                    .output();
            } else {
                let add_out = if item.in_head {
                    // `tmp_index` is seeded from `HEAD`, so `git add -u` updates/deletes tracked files
                    // even inside `.gitignore`-matched directories without adding untracked siblings.
                    git_cmd_quiet(repo)
                        .env("GIT_INDEX_FILE", &tmp_index)
                        .args(["add", "-u", "--", rel])
                        .output()
                } else if item.tracked_in_index {
                    // Rare `AM` case: brand-new file not yet in `HEAD` that was explicitly tracked in
                    // real `.git/index` and has unstaged edits on disk.
                    let full = repo.join(rel);
                    let is_symlink = std::fs::symlink_metadata(&full)
                        .map(|m| m.file_type().is_symlink())
                        .unwrap_or(false);
                    if full.is_file() || is_symlink {
                        git_cmd_quiet(repo)
                            .env("GIT_INDEX_FILE", &tmp_index)
                            .args(["add", "-f", "--", rel])
                            .output()
                    } else {
                        let _ = git_cmd_quiet(repo)
                            .env("GIT_INDEX_FILE", &tmp_index)
                            .args(["update-index", "--force-remove", "--", rel])
                            .output();
                        continue;
                    }
                } else {
                    git_cmd_quiet(repo)
                        .env("GIT_INDEX_FILE", &tmp_index)
                        .args(["add", "--", rel])
                        .output()
                }
                .map_err(|e| format!("Lỗi stage tệp chỉ định '{}': {}", rel, e))?;
                if !add_out.status.success() {
                    return Err(format_git_failure_clear_vi(
                        &format!("Không thể chuẩn bị tệp '{}'", rel),
                        &add_out,
                    ));
                }
            }
        }

        let commit_out = git_cmd_quiet(repo)
            .env("GIT_INDEX_FILE", &tmp_index)
            .args(["commit", "-m", msg])
            .output()
            .map_err(|e| format!("Lỗi chạy git commit chỉ mục riêng: {}", e))?;
        if !commit_out.status.success() {
            return Err(format_git_failure_clear_vi("Commit thất bại", &commit_out));
        }

        // Sync real index ONLY for the committed designated files so unrelated user-staged files remain 100% staged!
        let mut sync_cmd = git_cmd_quiet(repo);
        sync_cmd.args(["reset", "-q", "HEAD", "--"]);
        for item in &clean_files {
            sync_cmd.arg(&item.rel);
        }
        let _ = sync_cmd.output();
        index_rollback_guard.mark_committed();
    }

    invalidate_commit_probe_cache();
    crate::runtime::commit_luna::git_head_sha(repo)
}

struct TempFileDropGuard(PathBuf);
impl Drop for TempFileDropGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn strip_step_prefix_clean(title: &str) -> String {
    let trimmed = title.trim();
    if let Some(after_open) = trimmed.strip_prefix('[') {
        if let Some((inside, rest)) = after_open.split_once(']') {
            if inside.contains('/') {
                return rest.trim().to_string();
            }
        }
    }
    trimmed.to_string()
}

impl RuntimeManager {
    /// Case A Button 1: `Nhờ Codex giải thích` — explains right on the Flowcard in plain Vietnamese
    /// why the permission/file is requested, whether it touches sensitive areas, and what happens if declined.
    pub fn streamlined_explain_permission(&self, task_id: &str) -> Result<String, String> {
        let tid = task_id.trim();
        let explanation = {
            let mut g = self.inner.lock().unwrap();
            let target_tid = if tid.is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                tid.to_string()
            };
            let task = g
                .orchestration
                .task(&target_tid)
                .cloned()
                .ok_or_else(|| "Không tìm thấy bước đang chọn.".to_string())?;

            let pending_scope = g
                .governance
                .snapshot()
                .approvals
                .into_iter()
                .rev()
                .find(|a| {
                    a.action_kind == "modify_task_target_scope"
                        && a.task_id == target_tid
                        && a.status == ApprovalStatus::Pending
                });
            let pending_delete = g
                .governance
                .snapshot()
                .approvals
                .into_iter()
                .rev()
                .find(|a| {
                    a.action_kind == "delete_workspace_file"
                        && a.task_id == target_tid
                        && a.status == ApprovalStatus::Pending
                });
            let mut blocked_delete_paths: Vec<String> = g
                .orchestration
                .operations
                .iter()
                .filter(|o| o.task_id == target_tid)
                .flat_map(|o| {
                    g.snapshot
                        .blocked_tool_requests
                        .get(&o.operation_id)
                        .cloned()
                        .unwrap_or_default()
                })
                .filter(|r| r.action_class == "delete_workspace_file" && !r.hard_da4)
                .flat_map(|r| r.extracted_paths)
                .collect();
            if let Some(ref ap) = pending_delete {
                for p in ap.conditions.iter().flat_map(|c| c.allowed_path_prefixes.iter().cloned()) {
                    if !blocked_delete_paths.contains(&p) {
                        blocked_delete_paths.push(p);
                    }
                }
            }
            blocked_delete_paths.sort();
            blocked_delete_paths.dedup();
            let pending_write = g
                .governance
                .snapshot()
                .approvals
                .into_iter()
                .rev()
                .find(|a| {
                    a.action_kind == "write_workspace_source"
                        && (a.task_id.is_empty() || a.task_id == target_tid)
                        && a.status == ApprovalStatus::Pending
                });
            let pending_v31 = g
                .snapshot
                .v31
                .permission_requests
                .iter()
                .find(|p| p.workflow_id == target_tid && (p.status == "pending" || p.status == "needs_info"))
                .cloned();

            let msg = if !blocked_delete_paths.is_empty() {
                format!(
                    "Giải thích của Codex:\n• Vì sao cần xóa tệp lẻ [{}]: Bước \"{}\" cần gỡ bỏ tệp cũ này để tránh lỗi biên dịch hoặc còn sót mã cũ.\n• Bảo hiểm an toàn: Ngay khi bạn bấm \"Cho phép & Chạy tiếp\", Bridge PC tự động sao lưu bản gốc vào `.bridge/trash/{}/` trước khi cho phép xóa. Thư mục, `.git`, `.env` và tệp ngoài dự án vẫn bị cấm cứng (DA4).\n• Sau khi bước xong, Luna Commit sẽ ghi nhận xóa đúng tệp này trong Git (không cần sửa `.gitignore`).",
                    blocked_delete_paths.join(", "),
                    strip_step_prefix_clean(&task.title),
                    target_tid
                )
            } else if let Some(ap) = pending_scope {
                let add_files: Vec<String> = ap
                    .conditions
                    .iter()
                    .flat_map(|c| c.allowed_path_prefixes.iter().cloned())
                    .collect();
                let meta_opt = ap
                    .conditions
                    .first()
                    .and_then(|c| ScopeExpansionMetadata::decode_from_description(&c.description));
                let reason = meta_opt
                    .as_ref()
                    .map(|m| {
                        if !m.failure_reason.trim().is_empty() {
                            m.failure_reason.trim().to_string()
                        } else {
                            m.summary.trim().to_string()
                        }
                    })
                    .unwrap_or_else(|| ap.requested_reason.clone());
                format!(
                    "Giải thích của Codex:\n• Vì sao cần mở thêm tệp [{}]: {}\n• Mức độ an toàn: Tệp nằm gọn trong thư mục dự án, không đụng dữ liệu ngoài dự án hay lịch sử Git. Phạm vi hiện tại của bước chỉ cho sửa [{}], nên hệ thống dừng lại xin phép bạn.\n• Lựa chọn của bạn: Bấm \"Cho phép & Chạy tiếp\" để lưu phạm vi và sửa ngay, hoặc bấm \"Tạm dừng\" nếu bạn chưa muốn sửa tệp này.",
                    add_files.join(", "),
                    reason,
                    task.target_paths.join(", ")
                )
            } else if let Some(pr) = pending_v31 {
                format!(
                    "Giải thích của Codex:\n• Quyền đang xin: {} ({})\n• Lý do: {}\n• Giới hạn an toàn: Chỉ áp dụng cho bước này trong dự án hiện tại, không tự push hay xóa dữ liệu.\n• Lựa chọn của bạn: Bấm \"Cho phép & Chạy tiếp\" để cấp quyền và chạy tiếp ngay, hoặc \"Tạm dừng\" để giữ nguyên hiện trạng.",
                    pr.required_op,
                    if pr.file_scope.is_empty() {
                        task.target_paths.join(", ")
                    } else {
                        pr.file_scope.join(", ")
                    },
                    pr.reason
                )
            } else if pending_write.is_some() {
                format!(
                    "Giải thích của Codex:\n• Bước \"{}\" cần quyền ghi mã nguồn vào đúng danh sách tệp của bước: [{}].\n• Mức độ an toàn: Chỉ một đặc vụ thực thi ({}) được ghi trong phạm vi này, các tệp khác trong dự án được giữ nguyên.\n• Bấm \"Cho phép & Chạy tiếp\" để bắt đầu làm ngay, hoặc \"Tạm dừng\" nếu chưa muốn chạy.",
                    strip_step_prefix_clean(&task.title),
                    task.target_paths.join(", "),
                    task.executor_slot.display_name()
                )
            } else {
                format!(
                    "Giải thích của Codex:\n• Bước \"{}\" đang dừng vì chạm giới hạn quyền/phạm vi ({}).\n• Bấm \"Cho phép & Chạy tiếp\" để cấp quyền trong phạm vi dự án và tiếp tục ngay, hoặc \"Tạm dừng\" để dừng an toàn.",
                    strip_step_prefix_clean(&task.title),
                    if task.blocker_reason.trim().is_empty() {
                        "cần xác nhận của bạn"
                    } else {
                        task.blocker_reason.trim()
                    }
                )
            };

            g.snapshot
                .streamlined
                .codex_explanations
                .insert(target_tid, msg.clone());
            msg
        };
        self.emit();
        Ok(explanation)
    }

    /// Case A Button 2: `Cho phép & Chạy tiếp` — single-click atomic approval + immediate step dispatch!
    pub fn streamlined_approve_and_continue(
        self: &Arc<Self>,
        task_id: &str,
        spawn_live_turn: bool,
    ) -> Result<String, String> {
        let (target_tid, ws_path, vi, scope_ap_ids, write_ap_ids, v31_req_ids, recorded_blocked, pending_ap_delete_paths, dyn_arc) = {
            let mut g = self.inner.lock().unwrap();
            let vi = g.snapshot.app_settings.language.trim() != "en";
            let tid = if task_id.trim().is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                task_id.trim().to_string()
            };
            let task = g
                .orchestration
                .task(&tid)
                .cloned()
                .ok_or_else(|| "Không tìm thấy bước cần cấp quyền.".to_string())?;
            let gov_aps = g.governance.snapshot().approvals;
            let s_ids: Vec<String> = gov_aps
                .iter()
                .filter(|a| {
                    a.action_kind == "modify_task_target_scope"
                        && a.task_id == tid
                        && a.status == ApprovalStatus::Pending
                })
                .map(|a| a.approval_id.clone())
                .collect();
            let w_ids: Vec<String> = gov_aps
                .iter()
                .filter(|a| {
                    a.status == ApprovalStatus::Pending
                        && a.action_kind != "modify_task_target_scope"
                        && (a.task_id.is_empty() || a.task_id == tid)
                })
                .map(|a| a.approval_id.clone())
                .collect();
            let pending_del_paths: Vec<String> = gov_aps
                .iter()
                .filter(|a| {
                    a.status == ApprovalStatus::Pending
                        && a.action_kind == "delete_workspace_file"
                        && a.task_id == tid
                })
                .flat_map(|a| a.conditions.iter().flat_map(|c| c.allowed_path_prefixes.iter().cloned()))
                .collect();
            let op_ids: Vec<String> = g
                .orchestration
                .operations
                .iter()
                .filter(|o| o.task_id == tid)
                .map(|o| o.operation_id.clone())
                .collect();
            let mut blocked_list: Vec<BlockedToolRequestRecord> = Vec::new();
            for oid in op_ids {
                if let Some(list) = g.snapshot.blocked_tool_requests.get(&oid) {
                    blocked_list.extend(list.clone());
                }
            }
            let p_ids: Vec<String> = g
                .snapshot
                .v31
                .permission_requests
                .iter()
                .filter(|p| p.workflow_id == tid && (p.status == "pending" || p.status == "needs_info"))
                .map(|p| p.request_id.clone())
                .collect();
            let d_arc = g.dynamic_grants_for_task(&tid);
            (tid, task.workspace_path, vi, s_ids, w_ids, p_ids, blocked_list, pending_del_paths, d_arc)
        };

        // Validate & pin dynamic grants (including fail-closed `.bridge/trash/` backup for single-file deletions!)
        let mut approved_delete_paths: Vec<String> = Vec::new();
        let mut approved_extra_write_paths: Vec<String> = Vec::new();
        let mut approved_cmd_grants: Vec<ApprovedCommandGrant> = Vec::new();

        for p in &pending_ap_delete_paths {
            let full = if Path::new(p).is_absolute() {
                PathBuf::from(p)
            } else {
                Path::new(&ws_path).join(p)
            };
            if !is_protected_da4_path(p)
                && !full.is_dir()
                && crate::governance::paths_within_workspace(&ws_path, std::slice::from_ref(p))
                && !approved_delete_paths.contains(p)
            {
                approved_delete_paths.push(p.clone());
            }
        }
        for req in &recorded_blocked {
            if req.hard_da4 {
                continue;
            }
            if check_hard_da4_prohibition(
                &ws_path,
                &req.extracted_paths,
                &req.command_line,
                &req.cwd,
                vi,
            )
            .is_some()
            {
                continue;
            }
            if req.action_class == "delete_workspace_file" {
                for p in &req.extracted_paths {
                    let full = if Path::new(p).is_absolute() {
                        PathBuf::from(p)
                    } else {
                        Path::new(&ws_path).join(p)
                    };
                    if !is_protected_da4_path(p)
                        && !full.is_dir()
                        && crate::governance::paths_within_workspace(&ws_path, std::slice::from_ref(p))
                        && !approved_delete_paths.contains(p)
                    {
                        approved_delete_paths.push(p.clone());
                    }
                }
                continue;
            }
            if req.action_class == "write_auxiliary_workspace_path" {
                for p in &req.extracted_paths {
                    if !is_protected_da4_path(p)
                        && crate::governance::paths_within_workspace(&ws_path, std::slice::from_ref(p))
                        && !approved_extra_write_paths.contains(p)
                    {
                        approved_extra_write_paths.push(p.clone());
                    }
                }
            }
            if !req.command_line.trim().is_empty() {
                let norm = normalize_command_fingerprint(&req.command_line);
                if !norm.is_empty()
                    && !approved_cmd_grants.iter().any(|x| x.normalized_command == norm)
                {
                    let hashes = compute_referenced_workspace_file_sha256(
                        &ws_path,
                        &req.extracted_paths,
                        &req.command_line,
                    );
                    approved_cmd_grants.push(ApprovedCommandGrant {
                        normalized_command: norm,
                        referenced_file_sha256: hashes,
                        consume_once: false,
                        granted_by: "Product Authority DA3".into(),
                    });
                }
            }
        }

        // Fail-closed safety backup into `.bridge/trash/<task_id>/` BEFORE deciding approval or unlocking deletion!
        if !approved_delete_paths.is_empty() {
            crate::adapters::agy::backup_workspace_files_to_bridge_trash(
                &ws_path,
                &target_tid,
                &approved_delete_paths,
            )?;
        }

        if !approved_delete_paths.is_empty()
            || !approved_extra_write_paths.is_empty()
            || !approved_cmd_grants.is_empty()
        {
            if let Ok(mut dg) = dyn_arc.lock() {
                for p in &approved_delete_paths {
                    if !dg.approved_delete_paths.contains(p) {
                        dg.approved_delete_paths.push(p.clone());
                    }
                }
                for p in &approved_extra_write_paths {
                    if !dg.extra_approved_write_paths.contains(p) {
                        dg.extra_approved_write_paths.push(p.clone());
                    }
                }
                for cg in &approved_cmd_grants {
                    if !dg
                        .approved_command_patterns
                        .iter()
                        .any(|x| x.normalized_command == cg.normalized_command)
                    {
                        dg.approved_command_patterns.push(cg.clone());
                    }
                }
            }
        }

        let mut last_scope_ap: Option<String> = None;
        for ap_id in &scope_ap_ids {
            let _ = self.decide_scope_expansion_approval(
                ap_id,
                ApprovalActor::ProductAuthorityUi,
                true,
                None,
                "Cho phép & Chạy tiếp (1 chạm)",
                false,
            )?;
            last_scope_ap = Some(ap_id.clone());
        }
        for ap_id in &write_ap_ids {
            let _ = self.decide_governance_approval(
                ap_id,
                ApprovalActor::ProductAuthorityUi,
                ApprovalStatus::Approved,
                None,
                "Cho phép & Chạy tiếp (1 chạm)",
            )?;
        }
        for req_id in &v31_req_ids {
            let _ = self.v31_decide_permission_request(req_id, "approve", Some(30), "DA3");
        }

        // Clear pause/reassessment latches and focus `active_task_id` on `target_tid`
        let (task_to_save, ctrl_to_save) = {
            let mut g = self.inner.lock().unwrap();
            let now = Utc::now().to_rfc3339();
            g.snapshot.streamlined.codex_explanations.remove(&target_tid);
            let op_ids_to_clear: Vec<String> = g
                .orchestration
                .operations
                .iter()
                .filter(|o| o.task_id == target_tid)
                .map(|o| o.operation_id.clone())
                .collect();
            for oid in op_ids_to_clear {
                g.snapshot.blocked_tool_requests.remove(&oid);
                g.pending_user_escalation_reasons.remove(&oid);
                g.in_turn_da3_escalated_ops.remove(&oid);
            }
            g.orchestration.control.active_task_id = target_tid.clone();
            g.orchestration.control.manual_pause_active = false;
            if g.orchestration.control.execution_mode == ExecutionMode::ManualTaskExecution
                || g.orchestration.control.execution_mode == ExecutionMode::ReviewOnly
            {
                g.orchestration.control.execution_mode = ExecutionMode::SelectedTaskExecution;
            }
            g.orchestration.control.control_state = OrchestrationControlState::Idle;
            g.orchestration.control.updated_at = now.clone();
            let t_saved = if let Some(t) = g.orchestration.task_mut(&target_tid) {
                for p in approved_delete_paths
                    .iter()
                    .chain(approved_extra_write_paths.iter())
                {
                    if crate::orchestration::plan::is_valid_workspace_target_path_token(p)
                        && !t.target_paths.iter().any(|e| e == p)
                    {
                        t.target_paths.push(p.clone());
                    }
                }
                t.reassessment_required = false;
                t.reassessment_completed = true;
                if matches!(t.state, TaskState::Blocked | TaskState::Failed) {
                    t.state = TaskState::InProgress;
                }
                t.blocker_reason.clear();
                t.updated_at = now;
                Some(t.clone())
            } else {
                None
            };
            let c_saved = g.orchestration.control.clone();
            g.sync_orchestration_snapshot();
            (t_saved, c_saved)
        };
        if let Some(ref t) = task_to_save {
            let _ = self.store.upsert_orchestrated_task(t);
        }
        let _ = self.store.save_orchestration_control(&ctrl_to_save);

        // Ensure write approval exists for executor slot if none was pending yet
        self.ensure_task_executor_write_grant(&target_tid);

        if last_scope_ap.is_some()
            || self.has_approved_unconsumed_scope_expansion(&target_tid)
        {
            let res = self.run_repair_step_after_scope_expansion(
                &target_tid,
                last_scope_ap.as_deref(),
                &ws_path,
                spawn_live_turn,
                spawn_live_turn,
                false,
            )?;
            self.emit();
            return Ok(format!(
                "Đã cấp quyền ({} tệp) và chạy tiếp bước ({})",
                res.target_paths.len(),
                res.operation_id
            ));
        }

            let has_pending_any =
                !scope_ap_ids.is_empty() || !write_ap_ids.is_empty() || !v31_req_ids.is_empty();
            let has_halted_cp = self
                .inner
                .lock()
                .unwrap()
                .snapshot
                .v31
                .checkpoints
                .get(&target_tid)
                .is_some_and(|cp| cp.halted_immediately);
            if !has_pending_any
                && approved_delete_paths.is_empty()
                && approved_extra_write_paths.is_empty()
                && approved_cmd_grants.is_empty()
                && has_halted_cp
            {
                let recheck = self.v31_recheck_blocker_condition_and_resume(
                    &target_tid,
                    None,
                    spawn_live_turn,
                )?;
                return Ok(recheck.message_vi);
            }

        // If a blocked/failed head operation exists on `target_tid`, requeue it cleanly and dispatch
        self.requeue_halted_or_enqueue_revision_for_task(&target_tid)?;
        if spawn_live_turn {
            let op_id = self.step_next_orchestration(&ws_path)?;
            self.emit();
            Ok(format!("Đã cấp quyền và chạy tiếp ({})", op_id))
        } else {
            self.emit();
            Ok("Đã cấp quyền và mở khóa bước sẵn sàng chạy tiếp.".into())
        }
    }

    /// Condition Recheck & Exact-Point Resume (`Kiểm tra lại điều kiện & Tiếp tục`):
    /// Delegates to `v31_recheck_blocker_condition_and_resume`, ensuring 0 wasted agent turns
    /// when external/workspace/grant conditions remain unchanged.
    pub fn streamlined_recheck_condition_and_continue(
        self: &Arc<Self>,
        task_id: &str,
        probe_override: Option<String>,
        spawn_live_turn: bool,
    ) -> Result<super::v31_ops::ConditionRecheckResult, String> {
        self.v31_recheck_blocker_condition_and_resume(task_id, probe_override, spawn_live_turn)
    }

    /// Shared Button 3: `Tạm dừng` — cleanly pauses at the current step without noisy retries.
    pub fn streamlined_pause_step(&self, task_id: &str) -> Result<String, String> {
        let ctrl = {
            let mut g = self.inner.lock().unwrap();
            if !task_id.trim().is_empty() && g.orchestration.task(task_id.trim()).is_some() {
                g.orchestration.control.active_task_id = task_id.trim().to_string();
            }
            g.orchestration.control.manual_pause_active = true;
            if g.orchestration.control.active_execution_op_id.is_none() {
                g.orchestration.control.control_state = OrchestrationControlState::Paused;
            } else {
                g.orchestration.control.control_state = OrchestrationControlState::PauseRequested;
            }
            g.orchestration.control.last_feedback =
                "Đã tạm dừng quy trình theo yêu cầu của bạn.".into();
            g.orchestration.control.updated_at = Utc::now().to_rfc3339();
            let c = g.orchestration.control.clone();
            g.sync_orchestration_snapshot();
            c
        };
        let _ = self.store.save_orchestration_control(&ctrl);
        self.emit();
        Ok("Đã tạm dừng quy trình an toàn.".into())
    }

    /// Case B Button 1: `Nhờ Codex đổi hướng & Chạy lại` — resets bounded retry budget with an
    /// explicit alternative-approach directive derived from Carbon's latest failure report, and dispatches!
    pub fn streamlined_change_approach_and_retry(
        self: &Arc<Self>,
        task_id: &str,
        spawn_live_turn: bool,
    ) -> Result<String, String> {
        let (target_tid, ws_path) = {
            let mut g = self.inner.lock().unwrap();
            let tid = if task_id.trim().is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                task_id.trim().to_string()
            };
            let task = g
                .orchestration
                .task(&tid)
                .cloned()
                .ok_or_else(|| "Không tìm thấy bước cần chạy lại.".to_string())?;
            let latest_issue = g
                .orchestration
                .operations
                .iter()
                .rev()
                .find(|o| o.task_id == tid && (!o.evidence_summary.is_empty() || !o.blocker_reason.is_empty()))
                .map(|o| {
                    if !o.blocker_reason.trim().is_empty() {
                        o.blocker_reason.trim().to_string()
                    } else {
                        o.evidence_summary
                            .lines()
                            .rev()
                            .take(4)
                            .collect::<Vec<_>>()
                            .into_iter()
                            .rev()
                            .collect::<Vec<_>>()
                            .join(" ")
                    }
                })
                .unwrap_or_else(|| task.blocker_reason.clone());

            let now = Utc::now().to_rfc3339();
            if let Some(t) = g.orchestration.task_mut(&tid) {
                t.reassessment_required = false;
                t.reassessment_completed = true;
                t.consecutive_revision_failures = 0;
                t.state = TaskState::InProgress;
                t.blocker_reason.clear();
                t.updated_at = now.clone();
            }
            g.orchestration.control.active_task_id = tid.clone();
            g.orchestration.control.manual_pause_active = false;
            if g.orchestration.control.execution_mode == ExecutionMode::ManualTaskExecution
                || g.orchestration.control.execution_mode == ExecutionMode::ReviewOnly
            {
                g.orchestration.control.execution_mode = ExecutionMode::SelectedTaskExecution;
            }
            g.orchestration.control.control_state = OrchestrationControlState::Idle;
            g.orchestration.control.last_feedback =
                "Codex đã chuyển hướng tiếp cận mới và giao sửa lại bước.".into();
            g.orchestration.control.updated_at = now;

            // Inject alternative-approach instruction onto any queued write op so Neon doesn't repeat the same dead-end
            for op in &mut g.orchestration.operations {
                if op.task_id == tid
                    && op.kind.is_write_capable()
                    && matches!(
                        op.state,
                        OperationState::Queued
                            | OperationState::Created
                            | OperationState::Ready
                            | OperationState::Blocked
                            | OperationState::Failed
                    )
                {
                    op.step_objective = format!(
                        "[CHỈ ĐẠO ĐỔI HƯỚNG TỪ CODEX]: Cách sửa trước chưa giải quyết dứt điểm điểm vướng ({}). Hãy đổi hướng tiếp cận gốc rễ, kiểm tra kỹ biên dữ liệu/luồng gọi thực tế trong [{}] trước khi bàn giao lại cho Carbon.",
                        latest_issue,
                        task.target_paths.join(", ")
                    );
                }
            }
            g.sync_orchestration_snapshot();
            (tid, task.workspace_path)
        };

        if let Some(t) = self.inner.lock().unwrap().orchestration.task(&target_tid).cloned() {
            let _ = self.store.upsert_orchestrated_task(&t);
        }
        let ctrl = self.inner.lock().unwrap().orchestration.control.clone();
        let _ = self.store.save_orchestration_control(&ctrl);

        self.ensure_task_executor_write_grant(&target_tid);
        self.requeue_halted_or_enqueue_revision_for_task(&target_tid)?;

        if spawn_live_turn {
            if self.has_approved_unconsumed_scope_expansion(&target_tid) {
                let res = self.run_repair_step_after_scope_expansion(
                    &target_tid,
                    None,
                    &ws_path,
                    true,
                    true,
                    false,
                )?;
                self.emit();
                return Ok(format!(
                    "Đã đổi hướng sửa và bắt đầu chạy ({})",
                    res.operation_id
                ));
            }
            let op_id = self.step_next_orchestration(&ws_path)?;
            self.emit();
            Ok(format!("Đã đổi hướng sửa và bắt đầu chạy ({})", op_id))
        } else {
            self.emit();
            Ok("Đã cập nhật hướng sửa mới từ Codex và xếp hàng chạy lại.".into())
        }
    }

    /// Case B Button 2: `Chốt đạt bước này & Qua bước tiếp` — Product Authority (`DA3`) unconditional
    /// step completion override: marks this step `Completed` + `user_accepted` (Green `Đã xong`),
    /// retires any leftover ops on this step, advances `active_task_id` to the next uncompleted step
    /// in the workflow group, and immediately runs the next step (if `spawn_live_turn == true`)!
    pub fn streamlined_force_pass_and_advance(
        self: &Arc<Self>,
        task_id: &str,
        spawn_live_turn: bool,
    ) -> Result<String, String> {
        let (target_tid, ws_path, target_paths) = {
            let g = self.inner.lock().unwrap();
            if g.snapshot.active_operations() > 0
                || g.orchestration.control.active_execution_op_id.is_some()
                || g.orchestration.operations.iter().any(|o| o.state.is_in_flight())
            {
                return Err("Đang có lượt AI đang chạy — vui lòng chờ lượt hiện tại dừng hẳn rồi bấm Chốt đạt.".into());
            }
            let tid = if task_id.trim().is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                task_id.trim().to_string()
            };
            let task = g
                .orchestration
                .task(&tid)
                .cloned()
                .ok_or_else(|| format!("Không tìm thấy bước '{}'.", tid))?;
            (tid, task.workspace_path, task.target_paths)
        };

        // Compute best-effort SHA-256 baseline for any existing target files on disk & warm UI cache immediately
        let verified_digest_json = if target_paths.is_empty() {
            "{}".to_string()
        } else {
            match compute_target_files_digest_manifest(&ws_path, &target_paths) {
                Ok(m) => {
                    crate::mobile_sync::dto::warm_disk_sha_cache_from_manifest(&ws_path, &m);
                    serde_json::to_string(&m).unwrap_or_else(|_| "{}".to_string())
                }
                Err(_) => "{}".to_string(),
            }
        };

        let (completed_task, retired_ops, deactivated_assigns, released_bres, rejected_aps, next_step_tid, ctrl_rec) = {
            let mut g = self.inner.lock().unwrap();
            let now = Utc::now().to_rfc3339();
            let note = "Đã được bạn chốt Đạt (DA3) và chuyển sang bước kế tiếp.".to_string();

            // Dismiss any pending scope-expansion approvals on `target_tid` so they don't linger
            let mut rej_aps = Vec::new();
            let pending_ap_ids: Vec<String> = g
                .governance
                .snapshot()
                .approvals
                .iter()
                .filter(|a| a.task_id == target_tid && a.status == ApprovalStatus::Pending)
                .map(|a| a.approval_id.clone())
                .collect();
            for aid in pending_ap_ids {
                if let Ok(rec) = g.governance.decide_approval(
                    &aid,
                    ApprovalActor::ProductAuthorityUi,
                    ApprovalStatus::Rejected,
                    None,
                    &note,
                ) {
                    rej_aps.push(rec);
                }
            }

            let mut retired_ops = Vec::new();
            let mut retired_op_ids = Vec::new();
            for op in &mut g.orchestration.operations {
                if op.task_id == target_tid
                    && !matches!(op.state, OperationState::Completed | OperationState::Cancelled)
                {
                    op.state = OperationState::Cancelled;
                    op.stop_confirmed = true;
                    op.waiting_reason = None;
                    op.blocker_reason.clear();
                    op.evidence_summary = note.clone();
                    op.updated_at = now.clone();
                    retired_op_ids.push(op.operation_id.clone());
                    retired_ops.push(op.clone());
                }
            }
            for oid in &retired_op_ids {
                g.snapshot.blocked_tool_requests.remove(oid);
                g.pending_user_escalation_reasons.remove(oid);
                g.in_turn_da3_escalated_ops.remove(oid);
                g.auto_da2_postblock_attempts.remove(oid);
                g.auto_da2_postblock_attempts
                    .remove(&format!("{}:zero_change", oid));
            }

            let mut deactivated_assigns = Vec::new();
            for asg in &mut g.orchestration.assignments {
                if asg.active && asg.task_id == target_tid {
                    asg.active = false;
                    asg.updated_at = now.clone();
                    deactivated_assigns.push(asg.clone());
                }
            }

            let mut released_bres = Vec::new();
            let bres_ids: Vec<String> = g
                .orchestration
                .budget_reservations
                .iter()
                .filter(|r| {
                    r.state == BudgetReservationState::Reserved
                        && retired_op_ids.contains(&r.operation_id)
                })
                .map(|r| r.reservation_id.clone())
                .collect();
            for rid in bres_ids {
                if let Ok(rel) = g.orchestration.release_budget_reservation(&rid) {
                    released_bres.push(rel);
                }
            }

            let completed_task = {
                let t = g
                    .orchestration
                    .task_mut(&target_tid)
                    .ok_or_else(|| format!("Không tìm thấy bước '{}'.", target_tid))?;
                t.reassessment_required = false;
                t.reassessment_completed = true;
                t.consecutive_revision_failures = 0;
                t.blocker_reason.clear();
                t.verified_digest_json = verified_digest_json;
                t.technical_accepted = true;
                t.user_accepted = true;
                t.state = TaskState::Completed;
                t.updated_at = now.clone();
                t.clone()
            };

            // Locate next uncompleted step in the exact workflow group!
            let proj_refs: Vec<&OrchestratedTask> = g
                .orchestration
                .tasks
                .iter()
                .filter(|t| {
                    t.project_id == completed_task.project_id
                        && !t.blocker_reason.starts_with("[SUPERSEDED_REPLAN]")
                })
                .collect();
            let next_tid = if let Some(anchor_ref) =
                proj_refs.iter().copied().find(|t| t.task_id == target_tid)
            {
                let group = crate::mobile_sync::dto::collect_viewed_plan_tasks(
                    &proj_refs,
                    anchor_ref,
                    false,
                );
                group
                    .into_iter()
                    .find(|st| {
                        st.task_id != target_tid
                            && !matches!(st.state, TaskState::Completed | TaskState::Accepted)
                            && !st.user_accepted
                    })
                    .map(|st| st.task_id.clone())
            } else {
                None
            };

            g.snapshot.streamlined.codex_explanations.remove(&target_tid);
            g.snapshot.streamlined.forward_replans.remove(&target_tid);
            g.snapshot.streamlined.dismissed_commits.remove(&target_tid);

            if let Some(ref ntid) = next_tid {
                g.orchestration.control.active_task_id = ntid.clone();
                g.orchestration.control.manual_pause_active = false;
                if g.orchestration.control.execution_mode == ExecutionMode::ManualTaskExecution
                    || g.orchestration.control.execution_mode == ExecutionMode::ReviewOnly
                {
                    g.orchestration.control.execution_mode = ExecutionMode::SelectedTaskExecution;
                }
                g.orchestration.control.control_state = OrchestrationControlState::Idle;
                g.orchestration.control.last_feedback = format!(
                    "✓ Đã chốt đạt {} và chuyển sang bước kế tiếp ({}).",
                    target_tid, ntid
                );
            } else {
                g.orchestration.control.control_state = OrchestrationControlState::Idle;
                g.orchestration.control.last_feedback = format!(
                    "✓ Đã chốt đạt {} — toàn bộ các bước trong quy trình đã hoàn tất!",
                    target_tid
                );
            }
            g.orchestration.control.updated_at = now;
            let ctrl = g.orchestration.control.clone();
            g.sync_governance_snapshot();
            g.sync_orchestration_snapshot();

            (
                completed_task,
                retired_ops,
                deactivated_assigns,
                released_bres,
                rej_aps,
                next_tid,
                ctrl,
            )
        };

        let _ = self.store.upsert_orchestrated_task(&completed_task);
        for op in &retired_ops {
            let _ = self.store.upsert_orchestration_operation(op);
        }
        for asg in &deactivated_assigns {
            let _ = self.store.upsert_orchestration_assignment(asg);
        }
        for br in &released_bres {
            let _ = self.store.upsert_orchestration_budget_reservation(br);
        }
        for ap in &rejected_aps {
            let _ = self.store.upsert_governance_approval(ap);
        }
        let _ = self.store.save_orchestration_control(&ctrl_rec);
        let _ = self.v31_record_workflow_acceptance_if_all_done(&completed_task.task_id);
        invalidate_commit_probe_cache();

        if let Some(ntid) = next_step_tid {
            self.ensure_task_executor_write_grant(&ntid);
            if spawn_live_turn {
                match self.step_next_orchestration(&ws_path) {
                    Ok(op_id) => {
                        self.emit();
                        return Ok(format!(
                            "Đã chốt đạt {} và bắt đầu chạy bước tiếp theo ({} · {}).",
                            target_tid, ntid, op_id
                        ));
                    }
                    Err(_) => {
                        self.emit();
                        return Ok(format!(
                            "Đã chốt đạt {} và chuyển sang bước tiếp theo ({}).",
                            target_tid, ntid
                        ));
                    }
                }
            } else {
                self.emit();
                return Ok(format!(
                    "Đã chốt đạt {} và chuyển sang bước tiếp theo ({}).",
                    target_tid, ntid
                ));
            }
        }

        self.emit();
        Ok(format!(
            "Đã chốt đạt {} — toàn bộ quy trình đã hoàn tất, sẵn sàng lưu code!",
            target_tid
        ))
    }

    /// Case C Button 1: `Tự kết nối lại & Chạy tiếp` — automatically reconnects (or creates a new
    /// native session if unbound) for any required disconnected slot on `task_id`, then dispatches!
    pub fn streamlined_reconnect_and_continue(
        self: &Arc<Self>,
        task_id: &str,
        spawn_live_turn: bool,
    ) -> Result<String, String> {
        let (target_tid, ws_path, slots_to_connect) = {
            let g = self.inner.lock().unwrap();
            let tid = if task_id.trim().is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                task_id.trim().to_string()
            };
            let task = g
                .orchestration
                .task(&tid)
                .cloned()
                .ok_or_else(|| "Không tìm thấy bước cần kết nối lại.".to_string())?;
            let next_op_slot = g
                .orchestration
                .operations
                .iter()
                .find(|o| {
                    o.task_id == tid
                        && !matches!(o.state, OperationState::Completed | OperationState::Cancelled)
                })
                .map(|o| o.slot_id);
            let mut candidates = Vec::new();
            if let Some(s) = next_op_slot {
                candidates.push(s);
            }
            if !candidates.contains(&task.executor_slot) {
                candidates.push(task.executor_slot);
            }
            if !candidates.contains(&task.verifier_slot) {
                candidates.push(task.verifier_slot);
            }
            let disconnected: Vec<(SlotId, bool)> = candidates
                .into_iter()
                .filter(|&s| g.snapshot.slot(s).connection_state != SlotConnectionState::Connected)
                .map(|s| (s, !g.snapshot.slot(s).selected_session_id.trim().is_empty()))
                .collect();
            (tid, task.workspace_path, disconnected)
        };

        for (slot, has_saved_session) in slots_to_connect {
            let res = if has_saved_session {
                self.reconnect_slot(slot, ws_path.clone())
                    .or_else(|_| self.create_new_session_for_slot(slot, ws_path.clone()))
            } else {
                self.create_new_session_for_slot(slot, ws_path.clone())
            };
            if let Err(err) = res {
                self.record_slot_error(slot, err.clone());
                return Err(format!(
                    "Chưa kết nối được {} ({}) — hãy kiểm tra CLI/ứng dụng nền đã bật chưa.",
                    slot.display_name(),
                    err
                ));
            }
        }

        {
            let mut g = self.inner.lock().unwrap();
            g.orchestration.control.active_task_id = target_tid.clone();
            g.orchestration.control.manual_pause_active = false;
            g.orchestration.control.control_state = OrchestrationControlState::Idle;
            g.orchestration.control.updated_at = Utc::now().to_rfc3339();
            g.sync_orchestration_snapshot();
        }
        let ctrl = self.inner.lock().unwrap().orchestration.control.clone();
        let _ = self.store.save_orchestration_control(&ctrl);

        self.ensure_task_executor_write_grant(&target_tid);
        if spawn_live_turn {
            if self.has_approved_unconsumed_scope_expansion(&target_tid) {
                let res = self.run_repair_step_after_scope_expansion(
                    &target_tid,
                    None,
                    &ws_path,
                    true,
                    true,
                    false,
                )?;
                self.emit();
                return Ok(format!(
                    "Đã kết nối lại đặc vụ và chạy tiếp ({})",
                    res.operation_id
                ));
            }
            let op_id = self.step_next_orchestration(&ws_path)?;
            self.emit();
            Ok(format!("Đã kết nối lại đặc vụ và chạy tiếp ({})", op_id))
        } else {
            self.emit();
            Ok("Đã kết nối lại phiên đặc vụ sẵn sàng chạy tiếp.".into())
        }
    }

    /// Unified 1-click pending-step starter (`Bắt đầu bước này` / top-bar `▶ Chạy Bước k`).
    /// Works identically from PC and Mobile, enforces sequential step ordering, auto-grants
    /// task-scoped write approval, auto-connects the target slot if disconnected, and dispatches.
    pub fn streamlined_start_step(
        self: &Arc<Self>,
        task_id: &str,
        spawn_live_turn: bool,
    ) -> Result<String, String> {
        let is_step_done = |t: &OrchestratedTask| -> bool {
            t.user_accepted
                || t.technical_accepted
                || matches!(t.state, TaskState::Completed | TaskState::Accepted)
        };

        let (
            target_tid,
            step_num,
            ws_path,
            updated_task_opt,
            updated_op_opt,
            ctrl_rec,
            slots_to_connect,
        ) = {
            let mut g = self.inner.lock().unwrap();
            if g.orchestration.control.execution_mode == ExecutionMode::ReviewOnly {
                return Err(
                    "Đang khóa chạy ở chế độ 'Chỉ xem xét (Không sửa mã)' — hãy chuyển chế độ sang Tự động hoặc Thủ công trước khi bắt đầu bước."
                        .into(),
                );
            }
            if g.snapshot.active_operations() > 0
                || g.orchestration.control.active_execution_op_id.is_some()
                || g.orchestration
                    .operations
                    .iter()
                    .any(|o| o.state.is_in_flight())
                || g.any_slot_turn_active().is_some()
            {
                return Err(
                    "Đang có lượt AI khác đang chạy — vui lòng chờ lượt hiện tại xong rồi bắt đầu bước mới."
                        .into(),
                );
            }

            let requested_tid = if task_id.trim().is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                task_id.trim().to_string()
            };
            let req_task = g
                .orchestration
                .task(&requested_tid)
                .cloned()
                .ok_or_else(|| format!("Không tìm thấy bước '{}'.", requested_tid))?;

            let proj_refs: Vec<&OrchestratedTask> = g
                .orchestration
                .tasks
                .iter()
                .filter(|t| {
                    t.project_id == req_task.project_id
                        && !t.blocker_reason.starts_with("[SUPERSEDED_REPLAN]")
                })
                .collect();
            let group_tasks: Vec<OrchestratedTask> = if let Some(anchor) = proj_refs
                .iter()
                .copied()
                .find(|t| t.task_id == requested_tid)
            {
                crate::mobile_sync::dto::collect_viewed_plan_tasks(&proj_refs, anchor, false)
                    .into_iter()
                    .cloned()
                    .collect()
            } else {
                vec![req_task.clone()]
            };

            let target_idx = if is_step_done(&req_task) {
                group_tasks
                    .iter()
                    .position(|t| !is_step_done(t))
                    .ok_or_else(|| "Tất cả các bước trong quy trình này đã hoàn thành.".to_string())?
            } else {
                group_tasks
                    .iter()
                    .position(|t| t.task_id == requested_tid)
                    .unwrap_or(0)
            };

            let target_task_snapshot = group_tasks[target_idx].clone();
            let step_num = target_idx + 1;
            if let Some(prev_idx) = (0..target_idx).find(|&i| !is_step_done(&group_tasks[i])) {
                return Err(format!(
                    "Cần hoàn tất Bước {} trước khi bắt đầu Bước {}.",
                    prev_idx + 1,
                    step_num
                ));
            }
            for dep_id in &target_task_snapshot.depends_on {
                if let Some(dep_task) = g.orchestration.task(dep_id) {
                    if !is_step_done(dep_task) {
                        let dep_num = group_tasks
                            .iter()
                            .position(|t| &t.task_id == dep_id)
                            .map(|i| i + 1)
                            .unwrap_or(1);
                        return Err(format!(
                            "Cần hoàn tất Bước {} trước khi bắt đầu Bước {}.",
                            dep_num, step_num
                        ));
                    }
                }
            }
            let target_tid = target_task_snapshot.task_id.clone();

            let has_any_op = g
                .orchestration
                .operations
                .iter()
                .any(|o| o.task_id == target_tid);
            if !has_any_op {
                return Err(format!(
                    "Bước {} ({}) chưa có tác vụ thực thi trong hàng đợi.",
                    step_num, target_tid
                ));
            }

            let now = Utc::now().to_rfc3339();
            let mut updated_task_opt = None;
            if let Some(t) = g.orchestration.task_mut(&target_tid) {
                if t.state == TaskState::Paused {
                    t.state = TaskState::Ready;
                    t.blocker_reason.clear();
                    t.updated_at = now.clone();
                    updated_task_opt = Some(t.clone());
                } else if t.state == TaskState::Cancelled {
                    return Err(format!(
                        "Bước {} ({}) đã bị hủy — không thể bắt đầu trực tiếp.",
                        step_num, target_tid
                    ));
                }
            }

            let mut updated_op_opt = None;
            let has_queued = g.orchestration.operations.iter().any(|o| {
                o.task_id == target_tid && o.state.is_queue_dispatchable()
            });
            if !has_queued {
                let maybe_op_id = g
                    .orchestration
                    .operations
                    .iter()
                    .filter(|o| o.task_id == target_tid)
                    .find(|o| {
                        o.stop_confirmed
                            && matches!(
                                o.state,
                                OperationState::Interrupted
                                    | OperationState::Blocked
                                    | OperationState::Failed
                                    | OperationState::Waiting
                            )
                    })
                    .map(|o| o.operation_id.clone());
                if let Some(oid) = maybe_op_id {
                    if let Some(op) = g
                        .orchestration
                        .operations
                        .iter_mut()
                        .find(|o| o.operation_id == oid)
                    {
                        op.state = OperationState::Queued;
                        op.waiting_reason = None;
                        op.blocker_reason.clear();
                        op.updated_at = now.clone();
                        updated_op_opt = Some(op.clone());
                    }
                }
            }

            let next_op_slot = g
                .orchestration
                .operations
                .iter()
                .filter(|o| {
                    o.task_id == target_tid
                        && !matches!(o.state, OperationState::Completed | OperationState::Cancelled)
                })
                .min_by_key(|o| o.sequence_order)
                .map(|o| o.slot_id);
            let mut slot_cands = Vec::new();
            if let Some(s) = next_op_slot {
                slot_cands.push(s);
            }
            let disconnected: Vec<(SlotId, bool)> = slot_cands
                .into_iter()
                .filter(|&s| g.snapshot.slot(s).connection_state != SlotConnectionState::Connected)
                .map(|s| (s, !g.snapshot.slot(s).selected_session_id.trim().is_empty()))
                .collect();

            g.orchestration.control.active_task_id = target_tid.clone();
            g.orchestration.control.manual_pause_active = false;
            if g.orchestration.control.control_state == OrchestrationControlState::Paused {
                g.orchestration.control.control_state = OrchestrationControlState::Idle;
            }
            g.orchestration.control.last_feedback = format!(
                "Đang bắt đầu Bước {} ({})...",
                step_num, target_tid
            );
            g.orchestration.control.updated_at = now;
            let ctrl = g.orchestration.control.clone();
            g.sync_orchestration_snapshot();

            (
                target_tid,
                step_num,
                target_task_snapshot.workspace_path,
                updated_task_opt,
                updated_op_opt,
                ctrl,
                disconnected,
            )
        };

        if let Some(ref t) = updated_task_opt {
            let _ = self.store.upsert_orchestrated_task(t);
        }
        if let Some(ref op) = updated_op_opt {
            let _ = self.store.upsert_orchestration_operation(op);
        }
        let _ = self.store.save_orchestration_control(&ctrl_rec);
        self.ensure_task_executor_write_grant(&target_tid);

        if spawn_live_turn {
            for (slot, has_saved_session) in slots_to_connect {
                let res = if has_saved_session {
                    self.reconnect_slot(slot, ws_path.clone())
                        .or_else(|_| self.create_new_session_for_slot(slot, ws_path.clone()))
                } else {
                    self.create_new_session_for_slot(slot, ws_path.clone())
                };
                if let Err(err) = res {
                    self.record_slot_error(slot, err.clone());
                    self.emit();
                    return Err(format!(
                        "Chưa kết nối được {} ({}) — hãy kiểm tra CLI/ứng dụng nền đã bật chưa.",
                        slot.display_name(),
                        err
                    ));
                }
            }
            if self.has_approved_unconsumed_scope_expansion(&target_tid) {
                match self.run_repair_step_after_scope_expansion(
                    &target_tid,
                    None,
                    &ws_path,
                    true,
                    true,
                    false,
                ) {
                    Ok(res) => {
                        self.emit();
                        return Ok(format!(
                            "Đã bắt đầu chạy Bước {} ({} · {}).",
                            step_num, target_tid, res.operation_id
                        ));
                    }
                    Err(e) => {
                        self.emit();
                        return Err(e);
                    }
                }
            }
            match self.step_next_orchestration(&ws_path) {
                Ok(op_id) => {
                    self.emit();
                    return Ok(format!(
                        "Đã bắt đầu chạy Bước {} ({} · {}).",
                        step_num, target_tid, op_id
                    ));
                }
                Err(e) => {
                    self.emit();
                    return Err(e);
                }
            }
        }

        self.emit();
        Ok(format!(
            "Đã bắt đầu chạy Bước {} ({}).",
            step_num, target_tid
        ))
    }

    /// Forward-Only Replan Proposal (`Sửa lộ trình các bước sau`):
    /// Strictly locks 100% of completed earlier steps (`1..k-1`) and generates a clean replacement
    /// tail from step `k` onwards (`k..M`, allowing expansion e.g. 4 steps -> 5 or 6 steps) grounded
    /// in the actual completed work of steps `1..k-1` and the blocker on step `k`.
    pub fn streamlined_propose_forward_replan(
        &self,
        task_id: &str,
    ) -> Result<ForwardReplanSuggestionDto, String> {
        let suggestion = {
            let mut g = self.inner.lock().unwrap();
            let tid = if task_id.trim().is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                task_id.trim().to_string()
            };
            let proj_refs: Vec<&OrchestratedTask> = g
                .orchestration
                .tasks
                .iter()
                .filter(|t| !t.blocker_reason.starts_with("[SUPERSEDED_REPLAN]"))
                .collect();
            let anchor = proj_refs
                .iter()
                .copied()
                .find(|t| t.task_id == tid)
                .ok_or_else(|| "Không tìm thấy bước cần sửa lộ trình.".to_string())?;
            let group: Vec<OrchestratedTask> =
                crate::mobile_sync::dto::collect_viewed_plan_tasks(&proj_refs, anchor, false)
                    .into_iter()
                    .cloned()
                    .collect();
            let old_total = group.len().max(1);

            // Partition into strictly locked completed prefix `1..k-1` vs modifiable tail `k..N`!
            let is_done = |t: &OrchestratedTask| -> bool {
                t.user_accepted
                    || t.technical_accepted
                    || matches!(t.state, TaskState::Completed | TaskState::Accepted)
            };
            let first_uncompleted_idx = group
                .iter()
                .position(|t| t.task_id == tid && !is_done(t))
                .or_else(|| group.iter().position(|t| !is_done(t)))
                .ok_or_else(|| {
                    "Tất cả các bước trong quy trình này đã hoàn thành — không cần sửa lại lộ trình."
                        .to_string()
                })?;

            // Never modify any completed step before `first_uncompleted_idx`!
            let locked_prefix = &group[..first_uncompleted_idx];
            let tail_to_replace = &group[first_uncompleted_idx..];
            let current_blocked = &tail_to_replace[0];
            let from_step_num = first_uncompleted_idx + 1;

            let locked_labels: Vec<String> = locked_prefix
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    format!(
                        "Bước {}: {} (Đã xong — giữ nguyên 100%)",
                        i + 1,
                        strip_step_prefix_clean(&t.title)
                    )
                })
                .collect();

            let completed_foundation = if locked_prefix.is_empty() {
                "trạng thái mã nguồn hiện tại của dự án".to_string()
            } else {
                locked_prefix
                    .iter()
                    .enumerate()
                    .map(|(i, t)| {
                        format!(
                            "Bước {} ({} · tệp: {})",
                            i + 1,
                            strip_step_prefix_clean(&t.title),
                            t.target_paths.join(", ")
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("; ")
            };

            // Collect any extra scope files discovered on the blocked step so the new split steps include them!
            let mut enriched_paths = current_blocked.target_paths.clone();
            for ap in g.governance.snapshot().approvals {
                if ap.action_kind == "modify_task_target_scope" && ap.task_id == current_blocked.task_id {
                    for c in ap.conditions {
                        for p in c.allowed_path_prefixes {
                            if !enriched_paths.iter().any(|e| e.eq_ignore_ascii_case(&p)) {
                                enriched_paths.push(p);
                            }
                        }
                    }
                }
            }

            let cur_clean_title = strip_step_prefix_clean(&current_blocked.title);
            let blocker_note = if !current_blocked.blocker_reason.trim().is_empty() {
                current_blocked.blocker_reason.trim().to_string()
            } else {
                "bước hiện tại ôm nhiều việc dẫn tới vướng phụ thuộc thực tế".to_string()
            };

            // Split the blocked step into 2 focused, sequential steps grounded in `completed_foundation`,
            // then carry forward & adapt all remaining downstream steps (`old_total` -> `old_total + 1`, e.g. 4 -> 5 steps!).
            let mut proposed_tail: Vec<ProposedTailStepDto> = Vec::new();
            let mut next_num = from_step_num;

            proposed_tail.push(ProposedTailStepDto {
                step_number: next_num,
                title: format!("Chuẩn bị nền & gỡ điểm vướng: {}", cur_clean_title),
                objective: format!(
                    "Kế thừa trực tiếp kết quả đã hoàn thành của [{}]. Xử lý dứt điểm phần hạ tầng/khai báo và điểm chặn ({}) trong phạm vi [{}].",
                    completed_foundation,
                    blocker_note,
                    enriched_paths.join(", ")
                ),
                target_paths: enriched_paths.clone(),
            });
            next_num += 1;

            proposed_tail.push(ProposedTailStepDto {
                step_number: next_num,
                title: format!("Hoàn thiện tích hợp & kiểm thử thật: {}", cur_clean_title),
                objective: format!(
                    "Dựa trên bước chuẩn bị vừa xong và kết quả của [{}], hoàn thiện luồng chính của '{}' và để Carbon chạy kiểm thử thực tế (npm run dev) xác nhận đầu-cuối.",
                    completed_foundation, cur_clean_title
                ),
                target_paths: enriched_paths,
            });
            next_num += 1;

            for rem in tail_to_replace.iter().skip(1) {
                let rem_title = strip_step_prefix_clean(&rem.title);
                proposed_tail.push(ProposedTailStepDto {
                    step_number: next_num,
                    title: rem_title.clone(),
                    objective: format!(
                        "Kế thừa các bước đã đạt trước đó ({}) và lộ trình mới để thực hiện: {}",
                        completed_foundation, rem.objective
                    ),
                    target_paths: rem.target_paths.clone(),
                });
                next_num += 1;
            }

            let new_total = locked_prefix.len() + proposed_tail.len();
            let reason_vi = if locked_prefix.is_empty() {
                format!(
                    "Codex đề xuất tách lại lộ trình từ Bước 1 ({} → {} bước) để gỡ rào cản kỹ thuật ({}) thành các bước nhỏ chắc chắn hơn.",
                    old_total, new_total, blocker_note
                )
            } else {
                format!(
                    "Giữ nguyên 100% {} bước đã thành công trước đó. Dựa trên kết quả thực tế đã xong, Codex đề xuất tách & cập nhật phần còn lại từ Bước {} ({} → {} bước) để vượt qua điểm chặn ({}).",
                    locked_prefix.len(),
                    from_step_num,
                    old_total,
                    new_total,
                    blocker_note
                )
            };

            let dto = ForwardReplanSuggestionDto {
                anchor_task_id: current_blocked.task_id.clone(),
                from_step_number: from_step_num,
                old_total_steps: old_total,
                new_total_steps: new_total,
                locked_completed_steps: locked_labels,
                reason_vi,
                proposed_tail_steps: proposed_tail,
            };
            g.snapshot.streamlined.dismissed_replans.remove(&dto.anchor_task_id);
            g.snapshot
                .streamlined
                .forward_replans
                .insert(dto.anchor_task_id.clone(), dto.clone());
            dto
        };
        self.emit();
        Ok(suggestion)
    }

    pub fn streamlined_dismiss_forward_replan(&self, task_id: &str) -> Result<(), String> {
        {
            let mut g = self.inner.lock().unwrap();
            let tid = if task_id.trim().is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                task_id.trim().to_string()
            };
            g.snapshot.streamlined.forward_replans.remove(&tid);
            g.snapshot.streamlined.dismissed_replans.insert(tid);
        }
        self.emit();
        Ok(())
    }

    /// Applies Forward-Only Workflow Replan (`Duyệt lộ trình mới & Chạy tiếp`):
    /// - NEVER alters code, `verified_digest_json`, `user_accepted`, `technical_accepted`, or `Completed` state
    ///   of completed prefix steps `1..k-1`!
    /// - Cleanly retires old uncompleted steps `k..N` (`[SUPERSEDED_REPLAN]`, unlinked from DAG).
    /// - Appends new steps `k..M` chained directly onto step `k-1`, sets `active_task_id` to new step `k`,
    ///   and immediately dispatches new step `k` (when `spawn_live_turn == true`)!
    pub fn streamlined_apply_forward_replan(
        self: &Arc<Self>,
        task_id: &str,
        custom_tail: Option<Vec<ProposedTailStepDto>>,
        spawn_live_turn: bool,
    ) -> Result<String, String> {
        let existing_prop = {
            let g = self.inner.lock().unwrap();
            let tid = if task_id.trim().is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                task_id.trim().to_string()
            };
            g.snapshot.streamlined.forward_replans.get(&tid).cloned()
        };
        let proposal = match existing_prop {
            Some(p) => p,
            None => self.streamlined_propose_forward_replan(task_id)?,
        };
        let tail_specs = custom_tail.unwrap_or(proposal.proposed_tail_steps.clone());
        if tail_specs.is_empty() {
            return Err("Lộ trình mới phải có ít nhất 1 bước tiếp theo.".into());
        }

        let (
            ws_path,
            updated_locked_tasks,
            retired_old_tasks,
            retired_old_ops,
            created_new_chain,
            new_head_tid,
            ctrl_rec,
        ) = {
            let mut g = self.inner.lock().unwrap();
            if g.snapshot.active_operations() > 0
                || g.orchestration.control.active_execution_op_id.is_some()
                || g.orchestration.operations.iter().any(|o| o.state.is_in_flight())
            {
                return Err("Đang có lượt AI đang chạy — vui lòng chờ dừng hẳn trước khi áp dụng lộ trình mới.".into());
            }

            let proj_refs: Vec<&OrchestratedTask> = g
                .orchestration
                .tasks
                .iter()
                .filter(|t| !t.blocker_reason.starts_with("[SUPERSEDED_REPLAN]"))
                .collect();
            let anchor = proj_refs
                .iter()
                .copied()
                .find(|t| t.task_id == proposal.anchor_task_id)
                .ok_or_else(|| "Không tìm thấy bước neo để cập nhật lộ trình.".to_string())?;
            let group: Vec<OrchestratedTask> =
                crate::mobile_sync::dto::collect_viewed_plan_tasks(&proj_refs, anchor, false)
                    .into_iter()
                    .cloned()
                    .collect();

            let is_done = |t: &OrchestratedTask| -> bool {
                t.user_accepted
                    || t.technical_accepted
                    || matches!(t.state, TaskState::Completed | TaskState::Accepted)
            };
            let split_idx = group
                .iter()
                .position(|t| t.task_id == proposal.anchor_task_id && !is_done(t))
                .or_else(|| group.iter().position(|t| !is_done(t)))
                .ok_or_else(|| "Không còn bước chưa hoàn thành để sửa lộ trình.".to_string())?;

            let locked_ids: Vec<String> = group[..split_idx]
                .iter()
                .map(|t| t.task_id.clone())
                .collect();
            let old_tail_ids: Vec<String> = group[split_idx..]
                .iter()
                .map(|t| t.task_id.clone())
                .collect();
            let template_task = group[split_idx].clone();
            let new_total = locked_ids.len() + tail_specs.len();
            let now = Utc::now().to_rfc3339();

            // 1. Keep locked completed prefix 100% intact (only update `[i/new_total]` display prefix so numbering matches!)
            let mut updated_locked = Vec::new();
            for (idx, ltid) in locked_ids.iter().enumerate() {
                if let Some(t) = g.orchestration.task_mut(ltid) {
                    let clean_t = strip_step_prefix_clean(&t.title);
                    t.title = format!("[{}/{}] {}", idx + 1, new_total, clean_t);
                    // Ensure legacy prefix-grouped tasks also have explicit `depends_on` linkage so the new chain stays 1 connected DAG!
                    if idx > 0 && !t.depends_on.contains(&locked_ids[idx - 1]) {
                        t.depends_on.push(locked_ids[idx - 1].clone());
                    }
                    updated_locked.push(t.clone());
                }
            }

            // 2. Retire & detach old uncompleted tail tasks `k..N` so they never clutter the active workflow
            let mut retired_tasks = Vec::new();
            let mut retired_ops = Vec::new();
            for otid in &old_tail_ids {
                for op in &mut g.orchestration.operations {
                    if &op.task_id == otid
                        && !matches!(op.state, OperationState::Completed | OperationState::Cancelled)
                    {
                        op.state = OperationState::Cancelled;
                        op.stop_confirmed = true;
                        op.waiting_reason = None;
                        op.blocker_reason.clear();
                        op.evidence_summary =
                            "Đã thay bằng lộ trình mới theo đề xuất của Codex.".into();
                        op.updated_at = now.clone();
                        retired_ops.push(op.clone());
                    }
                }
                if let Some(t) = g.orchestration.task_mut(otid) {
                    t.depends_on.clear();
                    t.reassessment_required = false;
                    t.state = TaskState::Cancelled;
                    t.blocker_reason = format!(
                        "[SUPERSEDED_REPLAN] Đã thay bằng lộ trình mới từ Bước {}.",
                        split_idx + 1
                    );
                    t.updated_at = now.clone();
                    retired_tasks.push(t.clone());
                }
                g.snapshot.streamlined.forward_replans.remove(otid);
                g.snapshot.streamlined.codex_explanations.remove(otid);
                g.snapshot.streamlined.rejected_permissions.remove(otid);
            }

            // Record updated in-place plan version on the locked workflow anchor
            if let Some(root_tid) = locked_ids.first().or_else(|| old_tail_ids.first()) {
                let next_ver = g
                    .snapshot
                    .v31
                    .plan_versions
                    .get(root_tid)
                    .map(|list| list.iter().map(|p| p.version).max().unwrap_or(1) + 1)
                    .unwrap_or(2);
                g.snapshot
                    .v31
                    .plan_versions
                    .entry(root_tid.clone())
                    .or_default()
                    .push(crate::orchestration::v31_hardening::PlanVersionRecord {
                        workflow_id: root_tid.clone(),
                        version: next_ver,
                        summary: format!(
                            "Điều chỉnh tại chỗ từ Bước {} ({} bước)",
                            split_idx + 1,
                            new_total
                        ),
                        created_at_ms: Utc::now().timestamp_millis(),
                    });
            }

            // 3. Create new tail tasks `k..M` chained strictly onto `locked_ids.last()`!
            let mut prev_dep: Option<String> = locked_ids.last().cloned();
            let mut sub_tasks: Vec<PlannedSubTaskProposal> = Vec::with_capacity(tail_specs.len());
            for (offset, spec) in tail_specs.iter().enumerate() {
                let sym = format!("REPLAN_{}", offset + 1);
                let deps = if offset == 0 {
                    Vec::new()
                } else {
                    vec![format!("REPLAN_{}", offset)]
                };
                let paths = if spec.target_paths.is_empty() {
                    template_task.target_paths.clone()
                } else {
                    spec.target_paths.clone()
                };
                sub_tasks.push(PlannedSubTaskProposal {
                    symbolic_id: sym,
                    title: strip_step_prefix_clean(&spec.title),
                    objective: spec.objective.clone(),
                    target_paths: paths,
                    depends_on: deps,
                    include_survey: false,
                    complexity: "CX2".into(),
                    risk_level: "RK2".into(),
                    executor_slot: template_task.executor_slot,
                    verifier_slot: template_task.verifier_slot,
                    survey_effort: String::new(),
                    executor_effort: String::new(),
                    verifier_effort: String::new(),
                    executor_model_tier: String::new(),
                    verifier_model_tier: String::new(),
                    step_mode: String::new(),
                });
            }
            let wf_prop = WorkflowPlanProposal {
                plan_uid: format!("replan-{}", Uuid::new_v4().simple()),
                title: strip_step_prefix_clean(&template_task.title),
                objective: proposal.reason_vi.clone(),
                target_paths: template_task.target_paths.clone(),
                include_survey: false,
                complexity: "CX2".into(),
                risk_level: "RK2".into(),
                executor_slot: template_task.executor_slot,
                verifier_slot: template_task.verifier_slot,
                survey_effort: String::new(),
                executor_effort: String::new(),
                verifier_effort: String::new(),
                executor_model_tier: String::new(),
                verifier_model_tier: String::new(),
                step_mode: String::new(),
                steps_summary: Vec::new(),
                tasks: sub_tasks,
                acceptance_mode: String::new(),
                acceptance_scenario_vi: String::new(),
                is_valid: true,
                validation_warning: String::new(),
            };

            let mut created_chain = g.orchestration.create_planned_task_chain(
                &wf_prop,
                template_task.project_id.clone(),
                template_task.workspace_path.clone(),
            )?;

            // Fix step numbering `[k/M]..[M/M]` and link the first new tail step directly onto `locked_ids.last()`!
            for (offset, (ref mut new_t, _)) in created_chain.iter_mut().enumerate() {
                let step_num = locked_ids.len() + offset + 1;
                let clean_t = strip_step_prefix_clean(&new_t.title);
                let fixed_title = format!("[{}/{}] {}", step_num, new_total, clean_t);
                new_t.title = fixed_title.clone();
                if offset == 0 {
                    if let Some(ref anchor_done_id) = prev_dep {
                        if !new_t.depends_on.contains(anchor_done_id) {
                            new_t.depends_on.insert(0, anchor_done_id.clone());
                        }
                    }
                }
                if let Some(store_t) = g.orchestration.task_mut(&new_t.task_id) {
                    store_t.title = fixed_title;
                    store_t.depends_on = new_t.depends_on.clone();
                }
                // V4.0 §4.1 & §7.3: Record new requirement version + active goal delegation for replanned steps!
                let _ = crate::runtime::v4_router::record_requirement_change_locked(
                    &mut g,
                    &self.store,
                    &new_t.project_id,
                    &new_t.task_id,
                    &new_t.objective,
                    &new_t.title,
                    vec![new_t.objective.clone()],
                );
                let _ = crate::runtime::v4_router::create_delegation_and_initial_context_locked(
                    &mut g,
                    &self.store,
                    &new_t.project_id,
                    &new_t.workspace_path,
                    &new_t.task_id,
                    &new_t.objective,
                    &new_t.title,
                    vec![new_t.objective.clone()],
                    true,
                    vec![],
                );
                prev_dep = Some(new_t.task_id.clone());
            }

            let head_new_tid = created_chain[0].0.task_id.clone();
            g.orchestration.control.active_task_id = head_new_tid.clone();
            g.orchestration.control.manual_pause_active = false;
            if g.orchestration.control.execution_mode == ExecutionMode::ManualTaskExecution
                || g.orchestration.control.execution_mode == ExecutionMode::ReviewOnly
            {
                g.orchestration.control.execution_mode = ExecutionMode::SelectedTaskExecution;
            }
            g.orchestration.control.control_state = OrchestrationControlState::Idle;
            g.orchestration.control.last_feedback = format!(
                "✓ Đã áp dụng lộ trình mới từ Bước {} ({} bước, bảo toàn 100% các bước đã xong).",
                locked_ids.len() + 1,
                new_total
            );
            g.orchestration.control.updated_at = now;
            let ctrl = g.orchestration.control.clone();
            g.sync_orchestration_snapshot();

            (
                template_task.workspace_path,
                updated_locked,
                retired_tasks,
                retired_ops,
                created_chain,
                head_new_tid,
                ctrl,
            )
        };

        for t in &updated_locked_tasks {
            let _ = self.store.upsert_orchestrated_task(t);
        }
        for t in &retired_old_tasks {
            let _ = self.store.upsert_orchestrated_task(t);
        }
        for op in &retired_old_ops {
            let _ = self.store.upsert_orchestration_operation(op);
        }
        for (t, ops) in &created_new_chain {
            let _ = self.store.upsert_orchestrated_task(t);
            for op in ops {
                let _ = self.store.upsert_orchestration_operation(op);
            }
        }
        let _ = self.store.save_orchestration_control(&ctrl_rec);
        {
            let steps_note = created_new_chain
                .iter()
                .map(|(t, _)| format!("- {}", t.title))
                .collect::<Vec<_>>()
                .join("\n");
            let summary = format!(
                "Đã điều chỉnh lộ trình quy trình tại chỗ từ bước {} (giữ nguyên {} bước đã đạt).\nLý do: {}\nCác bước tiếp theo mới:\n{}",
                updated_locked_tasks.len() + 1,
                updated_locked_tasks.len(),
                proposal.reason_vi,
                steps_note
            );
            self.v31_record_project_context_event(
                &ws_path,
                "plan_adjustment",
                "bridge",
                "",
                "Điều chỉnh kế hoạch quy trình",
                &proposal.reason_vi,
                &summary,
                "",
                &new_head_tid,
            );
        }
        self.refresh_cached_workspace_fs_info();
        self.ensure_task_executor_write_grant(&new_head_tid);

        if spawn_live_turn {
            match self.step_next_orchestration(&ws_path) {
                Ok(op_id) => {
                    self.emit();
                    Ok(format!(
                        "Đã duyệt lộ trình mới và bắt đầu chạy từ {} ({}).",
                        new_head_tid, op_id
                    ))
                }
                Err(_) => {
                    self.emit();
                    Ok(format!(
                        "Đã duyệt lộ trình mới — sẵn sàng chạy từ {}.",
                        new_head_tid
                    ))
                }
            }
        } else {
            self.emit();
            Ok(format!(
                "Đã duyệt lộ trình mới — giữ nguyên các bước đã xong và chuyển sang {}.",
                new_head_tid
            ))
        }
    }

    /// Context-grounded in-place Plan Adjustment (`Điều chỉnh kế hoạch` directly inside Workflows):
    /// - Strictly locks all completed/accepted prefix steps `1..k-1`.
    /// - Packs factual summaries, target paths, attempt/turn logs, blocker reasons, and any
    ///   user-rejected permissions into the Codex prompt.
    /// - Calls `query_codex_da2_readonly` when `spawn_live_codex` is true and Codex is available;
    ///   falls back cleanly to `streamlined_propose_forward_replan` otherwise.
    /// - NEVER creates a separate disconnected workflow!
    pub fn streamlined_request_plan_adjustment(
        self: &Arc<Self>,
        task_id: &str,
        user_request: String,
        spawn_live_codex: bool,
    ) -> Result<(), String> {
        let user_req_clean = user_request.trim().to_string();
        let (anchor_tid, from_step_num, old_total, locked_labels, codex_prompt, can_call_codex) = {
            let mut g = self.inner.lock().unwrap();
            let tid = if task_id.trim().is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                task_id.trim().to_string()
            };
            let proj_refs: Vec<&OrchestratedTask> = g
                .orchestration
                .tasks
                .iter()
                .filter(|t| !t.blocker_reason.starts_with("[SUPERSEDED_REPLAN]"))
                .collect();
            let anchor = proj_refs
                .iter()
                .copied()
                .find(|t| t.task_id == tid)
                .ok_or_else(|| "Không tìm thấy quy trình hoặc bước cần điều chỉnh kế hoạch.".to_string())?;
            let group: Vec<OrchestratedTask> =
                crate::mobile_sync::dto::collect_viewed_plan_tasks(&proj_refs, anchor, false)
                    .into_iter()
                    .cloned()
                    .collect();
            let is_done = |t: &OrchestratedTask| -> bool {
                t.user_accepted
                    || t.technical_accepted
                    || matches!(t.state, TaskState::Completed | TaskState::Accepted)
            };
            let split_idx = group
                .iter()
                .position(|t| t.task_id == tid && !is_done(t))
                .or_else(|| group.iter().position(|t| !is_done(t)))
                .ok_or_else(|| {
                    "Tất cả các bước trong quy trình này đã hoàn thành — không còn bước chờ để điều chỉnh."
                        .to_string()
                })?;

            let locked = &group[..split_idx];
            let tail = &group[split_idx..];
            let anchor_task = &tail[0];
            let from_num = split_idx + 1;
            let locked_labels: Vec<String> = locked
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    format!(
                        "Bước {}: {} (Đã đạt — giữ nguyên 100%)",
                        i + 1,
                        strip_step_prefix_clean(&t.title)
                    )
                })
                .collect();

            let mut locked_ctx = String::new();
            for (i, t) in locked.iter().enumerate() {
                let last_ev = g
                    .orchestration
                    .operations
                    .iter()
                    .rev()
                    .find(|o| o.task_id == t.task_id && !o.evidence_summary.trim().is_empty())
                    .map(|o| truncate_utf8_safe(o.evidence_summary.trim(), 600))
                    .unwrap_or_default();
                let commit_sha = g
                    .snapshot
                    .streamlined
                    .committed_hashes
                    .get(&t.task_id)
                    .cloned()
                    .unwrap_or_default();
                locked_ctx.push_str(&format!(
                    "- Bước {} ({}): {}\n  Mục tiêu: {}\n  Tệp đã làm: {}\n  Commit: {}\n  Kết quả: {}\n",
                    i + 1,
                    t.task_id,
                    strip_step_prefix_clean(&t.title),
                    t.objective,
                    t.target_paths.join(", "),
                    if commit_sha.is_empty() { "Chưa commit" } else { &commit_sha },
                    if last_ev.is_empty() { "Đã đạt nghiệm thu" } else { &last_ev }
                ));
            }
            if locked_ctx.is_empty() {
                locked_ctx.push_str("(Chưa có bước nào hoàn thành trước đó.)\n");
            }

            let mut tail_ctx = String::new();
            for (offset, t) in tail.iter().enumerate() {
                let rej_note = g
                    .snapshot
                    .streamlined
                    .rejected_permissions
                    .get(&t.task_id)
                    .map(|r| format!("  ⚠ Quyền ĐÃ BỊ NGƯỜI DÙNG TỪ CHỐI (cấm dùng lại): {}\n", r.rejected_items_summary))
                    .unwrap_or_default();
                let ops_summary: Vec<String> = g
                    .orchestration
                    .operations
                    .iter()
                    .filter(|o| o.task_id == t.task_id)
                    .rev()
                    .take(3)
                    .map(|o| {
                        format!(
                            "  • [{} · {} · {:?}] {}",
                            o.slot_id.display_name(),
                            o.kind.short_label(),
                            o.state,
                            truncate_utf8_safe(
                                if !o.blocker_reason.trim().is_empty() {
                                    o.blocker_reason.trim()
                                } else {
                                    o.evidence_summary.trim()
                                },
                                320
                            )
                        )
                    })
                    .collect();
                tail_ctx.push_str(&format!(
                    "- Bước {} ({}): {}\n  Mục tiêu: {}\n  Tệp hiện tại: {}\n  Điểm chặn: {}\n{}{}\n",
                    from_num + offset,
                    t.task_id,
                    strip_step_prefix_clean(&t.title),
                    t.objective,
                    t.target_paths.join(", "),
                    if t.blocker_reason.trim().is_empty() { "Không" } else { t.blocker_reason.trim() },
                    rej_note,
                    ops_summary.join("\n")
                ));
            }

            #[cfg(not(test))]
            let has_mock = false;
            #[cfg(test)]
            let has_mock = self.test_codex_da2_fn.lock().unwrap().is_some();
            let coord_slot = g.snapshot.active_coordinator_slot();
            let coord_name = coord_slot.display_name();
            let c_slot = g.snapshot.slot(coord_slot);
            let can_call = has_mock
                || (c_slot.connection_state == SlotConnectionState::Connected
                    && c_slot.operation_state == SlotOperationState::Idle);

            let recent_ctx = crate::runtime::v31_ops::build_recent_context_for_plan_adjustment(
                &g.snapshot,
                &anchor_task.workspace_path,
            );
            let prompt = format!(
                "[Bridge V2 · ĐIỀU CHỈNH KẾ HOẠCH TRỰC TIẾP TRONG QUY TRÌNH — CHỈ ĐỌC]\n\
Bạn là {} (Kiến trúc sư điều phối). KHÔNG sửa file, KHÔNG gọi tool ghi.\n\
Hãy điều chỉnh kế hoạch **từ Bước {} trở về sau** dựa CHẶT trên các bước đã làm và đạt bên dưới.\n\
KHÔNG sửa đổi hay lặp lại phần đã xong của Bước 1..{}. KHÔNG dùng lại các quyền/tệp mà người dùng đã TỪ CHỐI.\n\n\
### Yêu cầu điều chỉnh từ người dùng:\n{}\n\n\
### Ngữ cảnh Trao đổi & Khảo sát gần nhất của dự án:\n{}\n\n\
### Các bước ĐÃ ĐẠT (khóa cứng 100%):\n{}\n\
### Các bước CÒN LẠI cần điều chỉnh/thay thế/bổ sung:\n{}\n\
Trả về DUY NHẤT 1 khối JSON chuẩn:\n\
```json\n{{\n  \"bridge_plan_adjustment_v1\": true,\n  \"reason_vi\": \"<1-2 câu tiếng Việt ngắn gọn giải thích kế hoạch điều chỉnh dựa trên các bước đã đạt>\",\n  \"proposed_tail_steps\": [\n    {{\n      \"title\": \"<tên bước tiếng Việt rõ ràng>\",\n      \"objective\": \"<mục tiêu cụ thể kế thừa bước trước>\",\n      \"target_paths\": [\"path/to/file\"]\n    }}\n  ]\n}}\n```",
                coord_name,
                from_num,
                split_idx,
                if user_req_clean.is_empty() {
                    "Tự phân tích điểm chặn hiện tại và đề xuất lộ trình tốt nhất từ bước này trở đi.".to_string()
                } else {
                    user_req_clean.clone()
                },
                recent_ctx,
                locked_ctx,
                tail_ctx
            );

            g.snapshot
                .streamlined
                .plan_adjustment_status
                .insert(anchor_task.task_id.clone(), "loading".to_string());
            g.snapshot
                .streamlined
                .dismissed_replans
                .remove(&anchor_task.task_id);
            (
                anchor_task.task_id.clone(),
                from_num,
                group.len().max(1),
                locked_labels,
                prompt,
                can_call && spawn_live_codex,
            )
        };
        self.emit();

        if !can_call_codex {
            let mut dto = self.streamlined_propose_forward_replan(&anchor_tid)?;
            if !user_req_clean.is_empty() {
                dto.reason_vi = format!("Theo yêu cầu của bạn (\"{}\"): {}", user_req_clean, dto.reason_vi);
            }
            {
                let mut g = self.inner.lock().unwrap();
                g.snapshot
                    .streamlined
                    .forward_replans
                    .insert(anchor_tid.clone(), dto);
                g.snapshot
                    .streamlined
                    .plan_adjustment_status
                    .insert(anchor_tid, "ready".to_string());
            }
            self.emit();
            return Ok(());
        }

        let rt = Arc::clone(self);
        self.tokio_rt.spawn(async move {
            let res = rt.orch_ctx().query_codex_da2_readonly(&codex_prompt).await;
            let parsed_dto = res.ok().and_then(|raw: String| {
                let v = extract_json_object_from_markdown(&raw)?;
                if v.get("bridge_plan_adjustment_v1").and_then(Value::as_bool) != Some(true) {
                    return None;
                }
                let reason_vi = v
                    .get("reason_vi")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or("Đặc vụ điều phối đã điều chỉnh kế hoạch dựa trên các bước đã hoàn thành.")
                    .to_string();
                let arr = v.get("proposed_tail_steps")?.as_array()?;
                let mut tail_steps = Vec::new();
                for (i, item) in arr.iter().enumerate() {
                    let title = item
                        .get("title")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())?
                        .to_string();
                    let objective = item
                        .get("objective")
                        .and_then(Value::as_str)
                        .map(str::trim)
                        .unwrap_or("")
                        .to_string();
                    let target_paths: Vec<String> = item
                        .get("target_paths")
                        .and_then(Value::as_array)
                        .map(|xs| {
                            xs.iter()
                                .filter_map(Value::as_str)
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                                .map(ToString::to_string)
                                .collect()
                        })
                        .unwrap_or_default();
                    tail_steps.push(ProposedTailStepDto {
                        step_number: from_step_num + i,
                        title,
                        objective,
                        target_paths,
                    });
                }
                if tail_steps.is_empty() {
                    return None;
                }
                let new_total = locked_labels.len() + tail_steps.len();
                Some(ForwardReplanSuggestionDto {
                    anchor_task_id: anchor_tid.clone(),
                    from_step_number: from_step_num,
                    old_total_steps: old_total,
                    new_total_steps: new_total,
                    locked_completed_steps: locked_labels.clone(),
                    reason_vi,
                    proposed_tail_steps: tail_steps,
                })
            });

            if let Some(dto) = parsed_dto {
                let mut g = rt.inner.lock().unwrap();
                g.snapshot
                    .streamlined
                    .forward_replans
                    .insert(anchor_tid.clone(), dto);
                g.snapshot
                    .streamlined
                    .plan_adjustment_status
                    .insert(anchor_tid, "ready".to_string());
                drop(g);
                rt.emit();
            } else {
                // Deterministic fallback if Codex JSON parsing failed or disconnected mid-turn
                if let Ok(mut dto) = rt.streamlined_propose_forward_replan(&anchor_tid) {
                    if !user_req_clean.is_empty() {
                        dto.reason_vi = format!(
                            "Theo yêu cầu \"{}\" (Codex chưa trả JSON chuẩn nên tạo bản nháp an toàn): {}",
                            user_req_clean, dto.reason_vi
                        );
                    }
                    let mut g = rt.inner.lock().unwrap();
                    g.snapshot
                        .streamlined
                        .forward_replans
                        .insert(anchor_tid.clone(), dto);
                    g.snapshot
                        .streamlined
                        .plan_adjustment_status
                        .insert(anchor_tid, "ready".to_string());
                } else {
                    let mut g = rt.inner.lock().unwrap();
                    g.snapshot
                        .streamlined
                        .plan_adjustment_status
                        .insert(anchor_tid, "error".to_string());
                }
                rt.emit();
            }
        });
        Ok(())
    }

    /// Lightweight Read-Only Step Analyzer (`Phân tích bước`) — strictly calls `Helium` / `Hydrogen`
    /// via `SidecarTranslator::analyze_readonly_light`, passing full accurate workflow + step + disk snippet context.
    pub fn streamlined_analyze_step(self: &Arc<Self>, task_id: &str) -> Result<(), String> {
        let (target_tid, ws_path, target_paths, survey_pref, workflow_ctx, step_meta_ctx, turns_ctx, perm_ctx) = {
            let mut g = self.inner.lock().unwrap();
            let tid = if task_id.trim().is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                task_id.trim().to_string()
            };
            let proj_refs: Vec<&OrchestratedTask> = g
                .orchestration
                .tasks
                .iter()
                .filter(|t| !t.blocker_reason.starts_with("[SUPERSEDED_REPLAN]"))
                .collect();
            let task = proj_refs
                .iter()
                .copied()
                .find(|t| t.task_id == tid)
                .cloned()
                .ok_or_else(|| "Không tìm thấy bước cần phân tích.".to_string())?;
            let group = crate::mobile_sync::dto::collect_viewed_plan_tasks(&proj_refs, &task, false);
            let step_idx = group
                .iter()
                .position(|t| t.task_id == tid)
                .unwrap_or(0);
            let wf_title = group
                .first()
                .map(|t| strip_step_prefix_clean(&t.title))
                .unwrap_or_else(|| strip_step_prefix_clean(&task.title));
            let prev_summary: Vec<String> = group
                .iter()
                .take(step_idx)
                .enumerate()
                .map(|(i, t)| format!("  - Bước {}: {} ({:?})", i + 1, strip_step_prefix_clean(&t.title), t.state))
                .collect();
            let next_summary: Vec<String> = group
                .iter()
                .skip(step_idx + 1)
                .enumerate()
                .map(|(i, t)| format!("  - Bước {}: {} ({:?})", step_idx + i + 2, strip_step_prefix_clean(&t.title), t.state))
                .collect();
            let wf_ctx = format!(
                "Quy trình: {}\nVị trí: Bước {}/{}\nCác bước trước:\n{}\nCác bước sau:\n{}",
                wf_title,
                step_idx + 1,
                group.len().max(1),
                if prev_summary.is_empty() { "  (Không có)".into() } else { prev_summary.join("\n") },
                if next_summary.is_empty() { "  (Không có)".into() } else { next_summary.join("\n") }
            );
            let step_meta = format!(
                "Tiêu đề bước: {}\nMục tiêu: {}\nTrạng thái: {:?}\nĐặc vụ thực thi: {} · Kiểm chứng: {}\nĐiểm chặn hiện tại: {}\nPhạm vi tệp: {}",
                strip_step_prefix_clean(&task.title),
                task.objective,
                task.state,
                task.executor_slot.display_name(),
                task.verifier_slot.display_name(),
                if task.blocker_reason.trim().is_empty() { "Không" } else { task.blocker_reason.trim() },
                if task.target_paths.is_empty() { "(Chưa khai báo)".into() } else { task.target_paths.join(", ") }
            );
            let mut turns_buf = String::new();
            for op in g.orchestration.operations.iter().filter(|o| o.task_id == tid).rev().take(5) {
                turns_buf.push_str(&format!(
                    "- [{} · {} · {:?}] {}\n",
                    op.slot_id.display_name(),
                    op.kind.short_label(),
                    op.state,
                    truncate_utf8_safe(
                        if !op.evidence_summary.trim().is_empty() {
                            op.evidence_summary.trim()
                        } else {
                            op.blocker_reason.trim()
                        },
                        500
                    )
                ));
            }
            if turns_buf.is_empty() {
                turns_buf.push_str("(Bước này chưa chạy lượt nào.)\n");
            }
            let pending_aps: Vec<String> = g
                .governance
                .snapshot()
                .approvals
                .into_iter()
                .filter(|a| a.task_id == tid && a.status == ApprovalStatus::Pending)
                .map(|a| format!("- {}: {}", a.action_kind, a.requested_reason))
                .collect();
            let perm_buf = if pending_aps.is_empty() {
                "(Không có yêu cầu quyền đang treo.)".to_string()
            } else {
                pending_aps.join("\n")
            };
            let key = format!("step:{}", tid);
            let agent_label = if g.snapshot.v31.survey_target == "hydrogen" {
                "Hydrogen".to_string()
            } else {
                "Helium".to_string()
            };
            g.snapshot.streamlined.light_analyses.insert(
                key.clone(),
                LightAnalysisDto {
                    key,
                    target_kind: "step".to_string(),
                    agent_label,
                    status: "loading".to_string(),
                    analysis_vi: String::new(),
                    updated_at_label: chrono::Local::now().format("%H:%M").to_string(),
                },
            );
            (
                tid,
                task.workspace_path,
                task.target_paths,
                g.snapshot.v31.survey_target.clone(),
                wf_ctx,
                step_meta,
                turns_buf,
                perm_buf,
            )
        };
        self.emit();

        let rt = Arc::clone(self);
        self.tokio_rt.spawn(async move {
            // Safely inspect target file headers outside any mutex lock (capped at 6 KB total)
            let mut disk_ctx = String::new();
            let ws_root = Path::new(&ws_path);
            let mut total_snippet = 0usize;
            for rel in target_paths.iter().take(8) {
                if total_snippet >= 6_000 {
                    break;
                }
                let p = ws_root.join(rel);
                if let Ok(meta) = std::fs::metadata(&p) {
                    if meta.is_file() {
                        disk_ctx.push_str(&format!("• {} ({} bytes)\n", rel, meta.len()));
                        if meta.len() <= 256 * 1024 {
                            if let Ok(txt) = std::fs::read_to_string(&p) {
                                let head: String = txt.lines().take(24).collect::<Vec<_>>().join("\n");
                                let cut = truncate_utf8_safe(&head, (6_000 - total_snippet).min(1_200));
                                total_snippet += cut.len();
                                if !cut.is_empty() {
                                    disk_ctx.push_str(&format!("  ```\n{}\n  ```\n", cut));
                                }
                            }
                        }
                    } else {
                        disk_ctx.push_str(&format!("• {} (thư mục)\n", rel));
                    }
                } else {
                    disk_ctx.push_str(&format!("• {} (chưa tồn tại trên đĩa)\n", rel));
                }
            }
            if disk_ctx.is_empty() {
                disk_ctx.push_str("(Không có tệp để đọc trước.)\n");
            }

            let prompt = format!(
                "Bạn là đặc vụ phân tích nhẹ (chỉ đọc, TUYỆT ĐỐI không gọi tool hay sửa mã). \
Dựa ĐÚNG vào ngữ cảnh thật của Bridge V2 dưới đây, giải thích ngắn gọn bằng tiếng Việt dễ hiểu cho người không biết lập trình theo đúng 4 mục:\n\
1. **Bước này sẽ làm gì**\n\
2. **Khu vực & tệp tác động**\n\
3. **Tình trạng hiện tại**\n\
4. **Gợi ý bước tiếp theo**\n\n\
### Ngữ cảnh quy trình\n{}\n\n\
### Thông tin bước\n{}\n\n\
### Trích đoạn tệp thực tế trên đĩa\n{}\n\n\
### Lịch sử lượt chạy gần nhất\n{}\n\n\
### Yêu cầu quyền đang chờ\n{}",
                workflow_ctx, step_meta_ctx, disk_ctx, turns_ctx, perm_ctx
            );

            let key = format!("step:{}", target_tid);
            let now_lbl = chrono::Local::now().format("%H:%M").to_string();
            let outcome = rt.translator.analyze_readonly_light(&survey_pref, &prompt).await;
            let mut record_step_ctx: Option<(String, String)> = None;
            {
                let mut g = rt.inner.lock().unwrap();
                match outcome {
                    Ok((badge, text)) => {
                        record_step_ctx = Some((badge.clone(), text.clone()));
                        g.snapshot.streamlined.light_analyses.insert(
                            key.clone(),
                            LightAnalysisDto {
                                key,
                                target_kind: "step".to_string(),
                                agent_label: badge,
                                status: "ready".to_string(),
                                analysis_vi: text,
                                updated_at_label: now_lbl,
                            },
                        );
                    }
                    Err(err) => {
                        g.snapshot.streamlined.light_analyses.insert(
                            key.clone(),
                            LightAnalysisDto {
                                key,
                                target_kind: "step".to_string(),
                                agent_label: "Helium / Hydrogen".to_string(),
                                status: "error".to_string(),
                                analysis_vi: format!("Chưa phân tích được bước này: {}", err),
                                updated_at_label: now_lbl,
                            },
                        );
                    }
                }
            }
            if let Some((badge, text)) = record_step_ctx {
                rt.v31_record_project_context_event(
                    &ws_path,
                    "workflow_analysis",
                    "bridge",
                    "",
                    &format!("Phân tích bước {} ({})", target_tid, badge),
                    &format!("Phân tích bước {}", target_tid),
                    &crate::runtime::v31_ops::smart_preserve_head_and_conclusion(&text, 4_000),
                    "",
                    &target_tid,
                );
            }
            rt.emit();
        });
        Ok(())
    }

    /// Lightweight Read-Only Turn Analyzer (`Phân tích lượt này`) — strictly calls `Helium` / `Hydrogen`
    /// with the FULL untruncated prompt, FULL report/evidence, and blocked tool requests for that turn.
    pub fn streamlined_analyze_turn(
        self: &Arc<Self>,
        task_id: &str,
        turn_id: &str,
    ) -> Result<(), String> {
        let (target_tid, clean_turn_id, survey_pref, prompt) = {
            let mut g = self.inner.lock().unwrap();
            let tid = task_id.trim().to_string();
            let turn_key = turn_id.trim().to_string();
            let task = g
                .orchestration
                .task(&tid)
                .cloned()
                .ok_or_else(|| "Không tìm thấy bước của lượt này.".to_string())?;
            let att_opt = g
                .orchestration
                .attempts
                .iter()
                .find(|a| a.attempt_id == turn_key || a.operation_id == turn_key)
                .cloned();
            let op_id_lookup = att_opt
                .as_ref()
                .map(|a| a.operation_id.clone())
                .unwrap_or_else(|| turn_key.clone());
            let op = g
                .orchestration
                .operations
                .iter()
                .find(|o| o.operation_id == op_id_lookup || o.task_id == tid)
                .cloned()
                .ok_or_else(|| "Không tìm thấy dữ liệu lượt chạy.".to_string())?;
            let full_report = att_opt
                .as_ref()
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
            let blocked_reqs = g
                .snapshot
                .blocked_tool_requests
                .get(&op.operation_id)
                .cloned()
                .unwrap_or_default();
            let blocked_txt = if blocked_reqs.is_empty() {
                "(Không có lệnh/tệp bị chặn.)".to_string()
            } else {
                blocked_reqs
                    .iter()
                    .map(|r| format!("- [{}] {} ({})", r.action_class, r.tool_label, r.extracted_paths.join(", ")))
                    .collect::<Vec<_>>()
                    .join("\n")
            };

            let key = format!("turn:{}:{}", tid, turn_key);
            let agent_label = if g.snapshot.v31.survey_target == "hydrogen" {
                "Hydrogen".to_string()
            } else {
                "Helium".to_string()
            };
            g.snapshot.streamlined.light_analyses.insert(
                key.clone(),
                LightAnalysisDto {
                    key,
                    target_kind: "turn".to_string(),
                    agent_label,
                    status: "loading".to_string(),
                    analysis_vi: String::new(),
                    updated_at_label: chrono::Local::now().format("%H:%M").to_string(),
                },
            );

            let prompt = format!(
                "Bạn là đặc vụ phân tích nhẹ (chỉ đọc, TUYỆT ĐỐI không gọi tool hay sửa mã). \
Hãy đọc TOÀN BỘ dữ liệu lượt chạy dưới đây và giải thích ngắn gọn bằng tiếng Việt dễ hiểu cho người không biết lập trình theo đúng 4 mục:\n\
1. **Nhiệm vụ của lượt này**\n\
2. **Đặc vụ đã thực hiện gì**\n\
3. **Kết quả & điểm vướng (nếu có)**\n\
4. **Hướng xử lý tiếp theo**\n\n\
### Bước: {} ({})\nMục tiêu bước: {}\n\n\
### Thông tin lượt chạy\n- Mã lượt: {}\n- Đặc vụ: {}\n- Loại thao tác: {}\n- Trạng thái: {:?}\n- Điểm chặn: {}\n\n\
### Yêu cầu đã giao cho đặc vụ (đầy đủ)\n{}\n\n\
### Báo cáo / Bằng chứng của lượt này (đầy đủ)\n{}\n\n\
### Công cụ / Tệp bị chặn trong lượt này\n{}",
                strip_step_prefix_clean(&task.title),
                tid,
                task.objective,
                turn_key,
                op.slot_id.display_name(),
                op.kind.short_label(),
                op.state,
                if op.blocker_reason.trim().is_empty() { "Không" } else { op.blocker_reason.trim() },
                truncate_utf8_safe(&op.dispatched_prompt, 8_000),
                truncate_utf8_safe(&full_report, 14_000),
                blocked_txt
            );
            (tid, turn_key, g.snapshot.v31.survey_target.clone(), prompt)
        };
        self.emit();

        let rt = Arc::clone(self);
        self.tokio_rt.spawn(async move {
            let key = format!("turn:{}:{}", target_tid, clean_turn_id);
            let now_lbl = chrono::Local::now().format("%H:%M").to_string();
            let outcome = rt.translator.analyze_readonly_light(&survey_pref, &prompt).await;
            let mut record_turn_ctx: Option<(String, String, String)> = None;
            {
                let mut g = rt.inner.lock().unwrap();
                let ws_for_turn = g
                    .orchestration
                    .task(&target_tid)
                    .map(|t| t.workspace_path.clone())
                    .unwrap_or_default();
                match outcome {
                    Ok((badge, text)) => {
                        record_turn_ctx = Some((ws_for_turn, badge.clone(), text.clone()));
                        g.snapshot.streamlined.light_analyses.insert(
                            key.clone(),
                            LightAnalysisDto {
                                key,
                                target_kind: "turn".to_string(),
                                agent_label: badge,
                                status: "ready".to_string(),
                                analysis_vi: text,
                                updated_at_label: now_lbl,
                            },
                        );
                    }
                    Err(err) => {
                        g.snapshot.streamlined.light_analyses.insert(
                            key.clone(),
                            LightAnalysisDto {
                                key,
                                target_kind: "turn".to_string(),
                                agent_label: "Helium / Hydrogen".to_string(),
                                status: "error".to_string(),
                                analysis_vi: format!("Chưa phân tích được lượt này: {}", err),
                                updated_at_label: now_lbl,
                            },
                        );
                    }
                }
            }
            if let Some((ws_for_turn, badge, text)) = record_turn_ctx {
                if !ws_for_turn.trim().is_empty() {
                    rt.v31_record_project_context_event(
                        &ws_for_turn,
                        "workflow_analysis",
                        "bridge",
                        "",
                        &format!("Phân tích lượt {} ({})", clean_turn_id, badge),
                        &format!("Phân tích lượt {} của {}", clean_turn_id, target_tid),
                        &crate::runtime::v31_ops::smart_preserve_head_and_conclusion(&text, 4_000),
                        "",
                        &target_tid,
                    );
                }
            }
            rt.emit();
        });
        Ok(())
    }

    /// Unified selective permission decision from Flowcard Checklist:
    /// - `approve == true`: approves ONLY the selected items (`selected_titles` = file paths/commands).
    /// - `approve == false`: rejects pending approvals, records `RejectedPermissionState`, pauses auto-dispatch,
    ///   and NEVER auto-runs the next turn — UI immediately presents 3 explicit recovery choices.
    pub fn streamlined_decide_permission_items(
        self: &Arc<Self>,
        task_id: &str,
        approve: bool,
        selected_paths: Vec<String>,
        selected_commands: Vec<String>,
        spawn_live_turn: bool,
    ) -> Result<String, String> {
        let (target_tid, ws_path, rejected_aps) = {
            let mut g = self.inner.lock().unwrap();
            let tid = if task_id.trim().is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                task_id.trim().to_string()
            };
            let task = g
                .orchestration
                .task(&tid)
                .cloned()
                .ok_or_else(|| "Không tìm thấy bước cần xử lý quyền.".to_string())?;
            if approve {
                (tid, task.workspace_path, Vec::new())
            } else {
                let mut rej_recs = Vec::new();
                let mut rej_summary_parts = Vec::new();
                let mut rej_paths = selected_paths.clone();
                let pending_ids: Vec<(String, Vec<String>, String)> = g
                    .governance
                    .snapshot()
                    .approvals
                    .into_iter()
                    .filter(|a| {
                        a.status == ApprovalStatus::Pending
                            && (a.task_id == tid
                                || (a.task_id.is_empty() && a.action_kind == "write_workspace_source"))
                    })
                    .map(|a| {
                        let ps: Vec<String> = a
                            .conditions
                            .iter()
                            .flat_map(|c| c.allowed_path_prefixes.iter().cloned())
                            .collect();
                        (a.approval_id, ps, a.action_kind)
                    })
                    .collect();
                for (aid, ps, kind) in pending_ids {
                    if let Ok(rec) = g.governance.decide_approval(
                        &aid,
                        ApprovalActor::ProductAuthorityUi,
                        ApprovalStatus::Rejected,
                        None,
                        "Người dùng từ chối quyền trên Flowcard.",
                    ) {
                        rej_recs.push(rec);
                    }
                    if !ps.is_empty() {
                        for p in ps {
                            if !rej_paths.contains(&p) {
                                rej_paths.push(p.clone());
                            }
                            rej_summary_parts.push(p);
                        }
                    } else {
                        rej_summary_parts.push(kind);
                    }
                }
                for req in g.snapshot.v31.permission_requests.iter_mut() {
                    if req.workflow_id == tid && (req.status == "pending" || req.status == "needs_info") {
                        req.status = "denied".to_string();
                        if !req.file_scope.is_empty() {
                            rej_summary_parts.extend(req.file_scope.clone());
                        } else {
                            rej_summary_parts.push(req.required_op.clone());
                        }
                    }
                }
                // Clear blocked tool records for rejected op so we cleanly transition into `permission_rejected` choice card
                let op_ids: Vec<String> = g
                    .orchestration
                    .operations
                    .iter()
                    .filter(|o| o.task_id == tid)
                    .map(|o| o.operation_id.clone())
                    .collect();
                for oid in op_ids {
                    if let Some(reqs) = g.snapshot.blocked_tool_requests.remove(&oid) {
                        for r in reqs {
                            rej_summary_parts.push(r.tool_label);
                            for p in r.extracted_paths {
                                if !rej_paths.contains(&p) {
                                    rej_paths.push(p);
                                }
                            }
                        }
                    }
                }
                rej_paths.sort();
                rej_paths.dedup();
                let summary_str = if rej_summary_parts.is_empty() {
                    if !selected_commands.is_empty() {
                        selected_commands.join(", ")
                    } else {
                        "Quyền bổ sung được yêu cầu".to_string()
                    }
                } else {
                    rej_summary_parts.join(", ")
                };
                g.snapshot.streamlined.rejected_permissions.insert(
                    tid.clone(),
                    RejectedPermissionState {
                        rejected_items_summary: summary_str,
                        rejected_paths: rej_paths,
                        rejected_at_ms: Utc::now().timestamp_millis(),
                    },
                );
                // IMPORTANT: Do NOT auto-run after rejection — pause cleanly and let user choose!
                g.orchestration.control.manual_pause_active = true;
                g.orchestration.control.control_state = OrchestrationControlState::Idle;
                g.orchestration.control.last_feedback =
                    "Đã từ chối yêu cầu quyền — chọn bỏ qua bước, điều chỉnh kế hoạch hoặc chạy lại trong phạm vi cũ."
                        .into();
                g.sync_orchestration_snapshot();
                (tid, task.workspace_path, rej_recs)
            }
        };

        if !approve {
            for r in &rejected_aps {
                let _ = self.store.upsert_governance_approval(r);
            }
            let ctrl = self.inner.lock().unwrap().orchestration.control.clone();
            let _ = self.store.save_orchestration_control(&ctrl);
            self.emit();
            return Ok(
                "Đã từ chối yêu cầu quyền. Quy trình đã dừng an toàn để bạn chọn hướng tiếp theo."
                    .into(),
            );
        }

        // Selective Approval: grant ONLY the checked valid workspace-relative paths, delete paths, and commands!
        let clean_sel_paths: Vec<String> = selected_paths
            .into_iter()
            .map(|p| p.trim().replace('\\', "/").trim_start_matches("./").to_string())
            .filter(|p| {
                !p.is_empty()
                    && crate::orchestration::plan::is_valid_workspace_target_path_token(p)
                    && !is_protected_da4_path(p)
            })
            .collect();
        if !clean_sel_paths.is_empty()
            && !crate::governance::paths_within_workspace(&ws_path, &clean_sel_paths)
        {
            return Err(
                "Có đường dẫn nằm ngoài thư mục dự án — đã từ chối cấp quyền (DA4).".into(),
            );
        }

        let (del_to_backup, updated_task, approved_aps, ctrl_rec) = {
            let mut g = self.inner.lock().unwrap();
            let mut del_paths: Vec<String> = Vec::new();
            let mut app_recs: Vec<ApprovalRecord> = Vec::new();
            let pending_aps: Vec<ApprovalRecord> = g
                .governance
                .snapshot()
                .approvals
                .into_iter()
                .filter(|a| {
                    a.status == ApprovalStatus::Pending
                        && (a.task_id == target_tid
                            || (a.task_id.is_empty() && a.action_kind == "write_workspace_source"))
                })
                .collect();
            for ap in pending_aps {
                if ap.action_kind == "delete_workspace_file" {
                    let ap_paths: Vec<String> = ap
                        .conditions
                        .iter()
                        .flat_map(|c| c.allowed_path_prefixes.iter().cloned())
                        .collect();
                    let matched: Vec<String> = ap_paths
                        .into_iter()
                        .filter(|p| clean_sel_paths.iter().any(|sel| sel.eq_ignore_ascii_case(p)))
                        .collect();
                    if !matched.is_empty() {
                        del_paths.extend(matched);
                        if let Ok(rec) = g.governance.decide_approval(
                            &ap.approval_id,
                            ApprovalActor::ProductAuthorityUi,
                            ApprovalStatus::Approved,
                            None,
                            "Người dùng đã chọn duyệt xóa tệp lẻ trên Flowcard.",
                        ) {
                            app_recs.push(rec);
                        }
                    } else if let Ok(rec) = g.governance.decide_approval(
                        &ap.approval_id,
                        ApprovalActor::ProductAuthorityUi,
                        ApprovalStatus::Rejected,
                        None,
                        "Người dùng không chọn mục xóa tệp này.",
                    ) {
                        app_recs.push(rec);
                    }
                } else if ap.action_kind == "modify_task_target_scope" {
                    if let Ok(rec) = g.governance.decide_approval(
                        &ap.approval_id,
                        ApprovalActor::ProductAuthorityUi,
                        if clean_sel_paths.is_empty() {
                            ApprovalStatus::Rejected
                        } else {
                            ApprovalStatus::Approved
                        },
                        None,
                        &format!(
                            "Người dùng duyệt chọn {} tệp bổ sung trên Flowcard.",
                            clean_sel_paths.len()
                        ),
                    ) {
                        app_recs.push(rec);
                    }
                } else if let Ok(rec) = g.governance.decide_approval(
                    &ap.approval_id,
                    ApprovalActor::ProductAuthorityUi,
                    ApprovalStatus::Approved,
                    None,
                    "Người dùng đã phê duyệt quyền trên Flowcard.",
                ) {
                    app_recs.push(rec);
                }
            }

            let op_ids: Vec<String> = g
                .orchestration
                .operations
                .iter()
                .filter(|o| o.task_id == target_tid)
                .map(|o| o.operation_id.clone())
                .collect();
            for oid in op_ids {
                if let Some(list) = g.snapshot.blocked_tool_requests.remove(&oid) {
                    for r in list {
                        if r.action_class == "delete_workspace_file" && !r.hard_da4 {
                            for p in r.extracted_paths {
                                if clean_sel_paths.iter().any(|sel| sel.eq_ignore_ascii_case(&p))
                                    && !del_paths.contains(&p)
                                {
                                    del_paths.push(p);
                                }
                            }
                        }
                    }
                }
            }

            for req in g.snapshot.v31.permission_requests.iter_mut() {
                if req.workflow_id == target_tid
                    && (req.status == "pending" || req.status == "needs_info")
                {
                    let keep = req.file_scope.is_empty()
                        || req
                            .file_scope
                            .iter()
                            .any(|p| clean_sel_paths.iter().any(|sel| sel.eq_ignore_ascii_case(p)));
                    req.status = if keep { "approved" } else { "denied" }.to_string();
                }
            }

            let updated_t = g.orchestration.task_mut(&target_tid).map(|t| {
                for p in &clean_sel_paths {
                    if crate::orchestration::plan::is_valid_workspace_target_path_token(p)
                        && !del_paths.iter().any(|d| d.eq_ignore_ascii_case(p))
                        && !t.target_paths.iter().any(|e| e.eq_ignore_ascii_case(p))
                    {
                        t.target_paths.push(p.clone());
                    }
                }
                t.reassessment_required = false;
                t.reassessment_completed = true;
                t.consecutive_revision_failures = 0;
                t.state = TaskState::InProgress;
                t.blocker_reason.clear();
                t.updated_at = Utc::now().to_rfc3339();
                t.clone()
            });

            g.snapshot
                .streamlined
                .rejected_permissions
                .remove(&target_tid);
            let dyn_arc = g.dynamic_grants_for_task(&target_tid);
            if let Ok(mut dg) = dyn_arc.lock() {
                for p in &del_paths {
                    if !dg.approved_delete_paths.contains(p) {
                        dg.approved_delete_paths.push(p.clone());
                    }
                }
                for cmd in &selected_commands {
                    let c = cmd.trim();
                    let norm = normalize_command_fingerprint(c);
                    if !norm.is_empty()
                        && !dg
                            .approved_command_patterns
                            .iter()
                            .any(|x| x.normalized_command == norm)
                    {
                        dg.approved_command_patterns.push(ApprovedCommandGrant {
                            normalized_command: norm,
                            referenced_file_sha256: BTreeMap::new(),
                            consume_once: false,
                            granted_by: "Product Authority DA3".into(),
                        });
                    }
                }
            }

            g.orchestration.control.active_task_id = target_tid.clone();
            g.orchestration.control.manual_pause_active = false;
            if g.orchestration.control.execution_mode == ExecutionMode::ManualTaskExecution
                || g.orchestration.control.execution_mode == ExecutionMode::ReviewOnly
            {
                g.orchestration.control.execution_mode = ExecutionMode::SelectedTaskExecution;
            }
            g.orchestration.control.control_state = OrchestrationControlState::Idle;
            g.orchestration.control.last_feedback = format!(
                "Đã phê duyệt {} mục đã chọn — tiếp tục thực thi bước.",
                clean_sel_paths.len() + selected_commands.len()
            );
            g.orchestration.control.updated_at = Utc::now().to_rfc3339();
            let ctrl = g.orchestration.control.clone();
            g.sync_orchestration_snapshot();
            (del_paths, updated_t, app_recs, ctrl)
        };

        if !del_to_backup.is_empty() {
            crate::adapters::agy::backup_workspace_files_to_bridge_trash(
                &ws_path,
                &target_tid,
                &del_to_backup,
            )?;
        }
        if let Some(t) = updated_task {
            let _ = self.store.upsert_orchestrated_task(&t);
        }
        for r in &approved_aps {
            let _ = self.store.upsert_governance_approval(r);
        }
        let _ = self.store.save_orchestration_control(&ctrl_rec);
        self.ensure_task_executor_write_grant(&target_tid);
        if self.has_approved_unconsumed_scope_expansion(&target_tid) {
            if spawn_live_turn {
                let res = self.run_repair_step_after_scope_expansion(
                    &target_tid,
                    None,
                    &ws_path,
                    true,
                    true,
                    false,
                )?;
                self.emit();
                return Ok(format!(
                    "Đã cấp quyền ({} tệp) và chạy tiếp bước ({}).",
                    res.target_paths.len(),
                    res.operation_id
                ));
            }
            self.emit();
            return Ok("Đã lưu phạm vi mở rộng và sẵn sàng chạy tiếp bước.".into());
        }
        self.requeue_halted_or_enqueue_revision_for_task(&target_tid)?;
        if spawn_live_turn {
            let op_id = self.step_next_orchestration(&ws_path)?;
            self.emit();
            Ok(format!("Đã cấp quyền mục đã chọn và chạy tiếp ({}).", op_id))
        } else {
            self.emit();
            Ok("Đã lưu các quyền được chọn và xếp hàng chạy tiếp.".into())
        }
    }

    /// Post-Rejection Option 3: retries the current step strictly inside its original target scope,
    /// explicitly reminding the agent that the rejected items are off-limits.
    pub fn streamlined_retry_without_rejected_permissions(
        self: &Arc<Self>,
        task_id: &str,
        spawn_live_turn: bool,
    ) -> Result<String, String> {
        let (target_tid, ws_path) = {
            let mut g = self.inner.lock().unwrap();
            let tid = if task_id.trim().is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                task_id.trim().to_string()
            };
            let rej_note = g
                .snapshot
                .streamlined
                .rejected_permissions
                .remove(&tid)
                .map(|r| r.rejected_items_summary)
                .unwrap_or_default();
            let task = g
                .orchestration
                .task(&tid)
                .cloned()
                .ok_or_else(|| "Không tìm thấy bước cần chạy lại.".to_string())?;
            let now = Utc::now().to_rfc3339();
            if let Some(t) = g.orchestration.task_mut(&tid) {
                t.state = TaskState::InProgress;
                t.blocker_reason.clear();
                t.updated_at = now.clone();
            }
            for op in &mut g.orchestration.operations {
                if op.task_id == tid
                    && op.kind.is_write_capable()
                    && matches!(
                        op.state,
                        OperationState::Queued
                            | OperationState::Created
                            | OperationState::Ready
                            | OperationState::Blocked
                            | OperationState::Failed
                    )
                {
                    if !rej_note.is_empty() {
                        op.step_objective = format!(
                            "[LƯU Ý PHẠM VI]: Người dùng ĐÃ TỪ CHỐI cấp quyền cho [{}]. Hãy chỉ làm việc trong phạm vi tệp hiện có [{}] và không yêu cầu/đụng tới mục đã từ chối.",
                            rej_note,
                            task.target_paths.join(", ")
                        );
                    }
                }
            }
            g.orchestration.control.active_task_id = tid.clone();
            g.orchestration.control.manual_pause_active = false;
            g.orchestration.control.control_state = OrchestrationControlState::Idle;
            g.orchestration.control.updated_at = now;
            g.sync_orchestration_snapshot();
            (tid, task.workspace_path)
        };
        let ctrl = self.inner.lock().unwrap().orchestration.control.clone();
        let _ = self.store.save_orchestration_control(&ctrl);
        self.requeue_halted_or_enqueue_revision_for_task(&target_tid)?;
        if spawn_live_turn {
            let op_id = self.step_next_orchestration(&ws_path)?;
            self.emit();
            Ok(format!("Đã chạy lại bước trong phạm vi cũ ({}).", op_id))
        } else {
            self.emit();
            Ok("Đã xếp hàng chạy lại bước trong phạm vi cũ.".into())
        }
    }

    pub fn streamlined_select_acceptance_video(
        &self,
        task_id: &str,
        video_id: &str,
    ) -> Result<(), String> {
        let (vid_id, _, _) = resolve_acceptance_video_info(video_id);
        let mut g = self.inner.lock().unwrap();
        let tid = if task_id.trim().is_empty() {
            g.orchestration.control.active_task_id.clone()
        } else {
            task_id.trim().to_string()
        };
        let proj_refs: Vec<&OrchestratedTask> = g
            .orchestration
            .tasks
            .iter()
            .filter(|t| !t.blocker_reason.starts_with("[SUPERSEDED_REPLAN]"))
            .collect();
        let anchor = proj_refs
            .iter()
            .copied()
            .find(|t| t.task_id == tid)
            .ok_or_else(|| "Không tìm thấy quy trình để chọn video kiểm thử.".to_string())?;
        let group = crate::mobile_sync::dto::collect_viewed_plan_tasks(&proj_refs, anchor, false);
        let root_tid = group
            .first()
            .map(|t| t.task_id.clone())
            .unwrap_or_else(|| tid.clone());
        let default_state = build_default_acceptance_state("", "", &group);
        let entry = g
            .snapshot
            .streamlined
            .workflow_acceptances
            .entry(root_tid)
            .or_insert(default_state);
        entry.selected_video_id = vid_id.to_string();
        drop(g);
        self.emit();
        Ok(())
    }

    pub fn streamlined_run_carbon_acceptance_test(
        self: &Arc<Self>,
        task_id: &str,
        video_id_override: Option<&str>,
        force_dev_video: bool,
    ) -> Result<String, String> {
        #[cfg(test)]
        let test_turn_fn = self.test_live_turn_fn.lock().unwrap().clone();
        #[cfg(test)]
        let has_mock_turn = test_turn_fn.is_some();
        #[cfg(not(test))]
        let has_mock_turn = false;

        let (
            root_tid,
            last_step_tid,
            ws_path,
            wf_title,
            target_slot,
            effective_mode,
            scenario_vi,
            video_label,
            video_path,
            steps_summary,
            all_targets,
            lang_vi,
            asst_msg_id,
        ) = {
            let mut g = self.inner.lock().unwrap();
            let tid = if task_id.trim().is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                task_id.trim().to_string()
            };
            let proj_refs: Vec<&OrchestratedTask> = g
                .orchestration
                .tasks
                .iter()
                .filter(|t| !t.blocker_reason.starts_with("[SUPERSEDED_REPLAN]"))
                .collect();
            let anchor = proj_refs
                .iter()
                .copied()
                .find(|t| t.task_id == tid)
                .ok_or_else(|| "Không tìm thấy quy trình cần kiểm thử nghiệm thu.".to_string())?;
            let group = crate::mobile_sync::dto::collect_viewed_plan_tasks(&proj_refs, anchor, false);
            if group.is_empty() {
                return Err("Quy trình chưa có bước nào để kiểm thử nghiệm thu.".into());
            }
            let root_tid = group[0].task_id.clone();
            let last_step_tid = group[group.len() - 1].task_id.clone();
            let ws_path = group[0].workspace_path.clone();
            let wf_title = strip_step_prefix_clean(&group[0].title);
            let mut all_targets: Vec<String> = Vec::new();
            let mut steps_summary: Vec<String> = Vec::new();
            for (i, t) in group.iter().enumerate() {
                steps_summary.push(format!(
                    "- Bước {}: {} ({:?}) — tệp: {}",
                    i + 1,
                    strip_step_prefix_clean(&t.title),
                    t.state,
                    if t.target_paths.is_empty() {
                        "(không giới hạn)".to_string()
                    } else {
                        t.target_paths.join(", ")
                    }
                ));
                for p in &t.target_paths {
                    if !all_targets.contains(p) {
                        all_targets.push(p.clone());
                    }
                }
            }

            let target_slot = {
                let candidates = [SlotId::CarbonOrchestrator, SlotId::Carbon];
                candidates
                    .into_iter()
                    .find(|&sid| {
                        let s = g.snapshot.slot(sid);
                        s.connection_state == SlotConnectionState::Connected
                            && s.operation_state == SlotOperationState::Idle
                    })
                    .or_else(|| {
                        if has_mock_turn {
                            Some(SlotId::Carbon)
                        } else {
                            None
                        }
                    })
                    .ok_or_else(|| {
                        if candidates
                            .iter()
                            .any(|&sid| g.snapshot.slot(sid).operation_state == SlotOperationState::Sending)
                        {
                            "Carbon đang thực hiện một lượt khác. Vui lòng chờ lượt hiện tại kết thúc rồi bấm kiểm thử nghiệm thu.".to_string()
                        } else {
                            "Carbon / Carbon Orchestrator chưa kết nối. Vui lòng mở trang Đặc vụ để kết nối Carbon trước khi chạy kiểm thử nghiệm thu.".to_string()
                        }
                    })?
            };

            let default_state = build_default_acceptance_state("", "", &group);
            let acc = g
                .snapshot
                .streamlined
                .workflow_acceptances
                .entry(root_tid.clone())
                .or_insert(default_state);
            if acc.status == "running" {
                return Err("Carbon đang chạy kiểm thử nghiệm thu cho quy trình này.".into());
            }
            if let Some(ov) = video_id_override {
                if !ov.trim().is_empty() {
                    acc.selected_video_id = resolve_acceptance_video_info(ov).0.to_string();
                }
            }
            let effective_mode = if force_dev_video {
                "dev_video".to_string()
            } else if acc.acceptance_mode.trim().is_empty() {
                "no_dev".to_string()
            } else {
                acc.acceptance_mode.clone()
            };
            let (_, v_label, v_path) = resolve_acceptance_video_info(&acc.selected_video_id);
            let now_lbl = chrono::Local::now().format("%H:%M").to_string();
            acc.status = "running".to_string();
            acc.active_slot_id = target_slot.id_str().to_string();
            acc.progress_line = format!("{} đang khởi chạy kiểm thử nghiệm thu thực tế...", target_slot.display_name());
            acc.verdict_summary_vi.clear();
            acc.tested_video_label = if effective_mode == "dev_video" {
                v_label.to_string()
            } else {
                String::new()
            };
            acc.updated_at_label = now_lbl;
            let scenario_vi = acc.scenario_vi.clone();

            let lang_vi = !g.snapshot.app_settings.language.trim().eq_ignore_ascii_case("en");
            let next_id = g.next_msg_id;
            g.next_msg_id += 2;
            let sv = g.snapshot.slot_mut(target_slot);
            sv.operation_state = SlotOperationState::Sending;
            sv.current_assignment = format!("Kiểm thử nghiệm thu · {}", root_tid);
            let now_ms = Utc::now().timestamp_millis();
            sv.messages.push(LiveMessage {
                id: next_id,
                message_uid: format!("accept-prompt:{}:{}", root_tid, now_ms),
                native_turn_id: String::new(),
                native_item_id: String::new(),
                slot_id: target_slot.id_str().to_string(),
                sender_kind: "bridge".to_string(),
                author: "Bridge V2 · Nghiệm thu".to_string(),
                model_badge: String::new(),
                meta: format!("WF={}", root_tid),
                body: format!(
                    "Bắt đầu kiểm thử nghiệm thu thực tế cho quy trình '{}' ({}, chế độ: {}).",
                    wf_title, root_tid, effective_mode
                ),
                provenance: "live".to_string(),
                status: "completed".to_string(),
                status_text: String::new(),
                streaming: false,
                seq_order: now_ms,
                created_at_ms: now_ms,
            });
            sv.messages.push(LiveMessage {
                id: next_id + 1,
                message_uid: format!("accept-reply:{}:{}", root_tid, now_ms),
                native_turn_id: String::new(),
                native_item_id: String::new(),
                slot_id: target_slot.id_str().to_string(),
                sender_kind: "agent".to_string(),
                author: target_slot.display_name().to_string(),
                model_badge: String::new(),
                meta: format!("WF={}", root_tid),
                body: String::new(),
                provenance: "live".to_string(),
                status: "streaming".to_string(),
                status_text: "Đang kiểm thử thực tế...".to_string(),
                streaming: true,
                seq_order: now_ms + 1,
                created_at_ms: now_ms + 1,
            });

            (
                root_tid,
                last_step_tid,
                ws_path,
                wf_title,
                target_slot,
                effective_mode,
                scenario_vi,
                v_label.to_string(),
                v_path.to_string(),
                steps_summary.join("\n"),
                all_targets,
                lang_vi,
                next_id + 1,
            )
        };

        let ev_rel_dir = format!(".bridge/evidence/{}", last_step_tid);
        let ev_abs_dir = Path::new(&ws_path).join(&ev_rel_dir);
        let _ = std::fs::create_dir_all(&ev_abs_dir);
        let video_exists_note = if effective_mode == "dev_video" {
            let vp = Path::new(&video_path);
            if vp.is_file() {
                let sz = std::fs::metadata(vp).map(|m| m.len()).unwrap_or(0);
                format!(
                    "- Video mẫu ĐƯỢC CẤP QUYỀN ĐỌC: `{}` ({} bytes, {}).\n- KHÔNG sửa, KHÔNG di chuyển và KHÔNG xóa tệp video gốc này.",
                    video_path, sz, video_label
                )
            } else {
                format!(
                    "- CẢNH BÁO: Tệp video mẫu `{}` hiện không tìm thấy trên đĩa. Phải báo cáo trung thực `VERDICT: BLOCKED` nếu không thể kiểm thử video thật.",
                    video_path
                )
            }
        } else if effective_mode == "dev_only" {
            "- Chế độ `dev_only`: kiểm chứng trực tiếp trên môi trường dev thật của ứng dụng (không bắt buộc nạp video).".to_string()
        } else {
            "- Chế độ `no_dev`: quy trình này không yêu cầu chạy `npm run dev`; hãy kiểm chứng thực tế bằng test/script/lệnh kỹ thuật phù hợp và ghi rõ lý do.".to_string()
        };

        let extra_ro_files = if effective_mode == "dev_video" {
            vec![video_path.clone()]
        } else {
            Vec::new()
        };

        let prompt = format!(
            "[Bridge V2 · NGHIỆM THU & KIỂM THỬ THỰC TẾ — {}]\n\
Bạn là {} thực hiện kiểm thử nghiệm thu ĐỘC LẬP cho quy trình '{}' ({}).\n\
TUYỆT ĐỐI KHÔNG báo cáo qua loa, KHÔNG suy đoán, KHÔNG sửa mã nguồn sản phẩm.\n\
Chỉ được phép ghi tệp bằng chứng thực tế vào thư mục: `{}`.\n\n\
### Các bước đã hoàn thành\n{}\n\n\
### Tệp đã thay đổi trong quy trình\n{}\n\n\
### Kịch bản nghiệm thu do Codex lập\n{}\n\n\
### Chế độ & Dữ liệu đầu vào\n- Chế độ: `{}`\n{}\n\n\
### Quy tắc chạy lệnh an toàn\n\
- Nếu chạy `npm run dev` hoặc ứng dụng Electron: phải đặt timeout rõ ràng và đóng đúng tiến trình con bằng handle (ví dụ `$proc.Kill()`). TUYỆT ĐỐI không chạy `taskkill` hoặc `Stop-Process` toàn cục.\n\
- Lưu mọi ảnh chụp màn hình (`.png`), file âm thanh/phụ đề/video đầu ra (`.wav`, `.srt`, `.mp4`), hoặc log chạy lệnh (`.txt`) vào `{}`.\n\n\
### Định dạng báo cáo BẮT BUỘC (tiếng Việt trung thực, đủ 5 mục)\n\
### 1. Môi trường & Lệnh thực tế đã chạy\n\
### 2. Video / Dữ liệu đầu vào kiểm thử\n\
### 3. Kết quả kiểm thử chi tiết theo kịch bản\n\
### 4. Tệp bằng chứng thực tế đã tạo\n\
### 5. Kết luận nghiệm thu\n\
Kết thúc báo cáo bằng ĐÚNG 1 dòng ở cuối: `VERDICT: PASS` hoặc `VERDICT: FAIL` hoặc `VERDICT: BLOCKED`.",
            root_tid,
            target_slot.display_name(),
            wf_title,
            root_tid,
            ev_rel_dir,
            steps_summary,
            all_targets.join(", "),
            scenario_vi,
            effective_mode,
            video_exists_note,
            ev_rel_dir
        );

        let rt = Arc::clone(self);
        let handle_slot = Arc::clone(
            self.handles
                .get(&target_slot)
                .expect("carbon slot handle exists"),
        );
        self.emit();

        self.tokio_rt.spawn(async move {
            let (ev_tx, mut ev_rx) = mpsc::channel::<TurnEvent>(64);
            let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
            {
                let mut g = rt.inner.lock().unwrap();
                g.cancels.insert(target_slot, cancel_tx);
            }
            let rt_ev = Arc::clone(&rt);
            let root_ev = root_tid.clone();
            let pump = tokio::spawn(async move {
                while let Some(ev) = ev_rx.recv().await {
                    let mut g = rt_ev.inner.lock().unwrap();
                    let mut progress_txt: Option<String> = None;
                    {
                        let s = g.snapshot.slot_mut(target_slot);
                        if let Some(m) = s.messages.iter_mut().find(|m| m.id == asst_msg_id) {
                            match ev {
                                TurnEvent::TextDelta { text } => {
                                    m.body.push_str(&text);
                                    m.status_text.clear();
                                }
                                TurnEvent::ToolActivity { summary } => {
                                    m.status_text = summary.clone();
                                    progress_txt = Some(summary);
                                }
                                TurnEvent::ApprovalDeclinedSafely { detail, .. } => {
                                    m.status_text = detail.clone();
                                    progress_txt = Some(detail);
                                }
                                _ => {}
                            }
                        }
                    }
                    if let Some(pt) = progress_txt {
                        if let Some(acc) = g.snapshot.streamlined.workflow_acceptances.get_mut(&root_ev) {
                            acc.progress_line = pt;
                        }
                    }
                }
            });

            let policy = NativeTurnPermissionPolicy::carbon_acceptance_verification(
                &ws_path,
                &last_step_tid,
                &ev_rel_dir,
                extra_ro_files,
                lang_vi,
            );

            let outcome = {
                #[cfg(test)]
                if let Some(tf) = test_turn_fn {
                    tf(target_slot, &prompt, &ws_path, ev_tx)
                } else {
                    let mut guard = handle_slot.lock().await;
                    match guard.as_mut() {
                        Some(SlotHandle::Agy(conn)) => {
                            conn.send_message(&prompt, None, &policy, None, ev_tx, cancel_rx)
                                .await
                        }
                        _ => {
                            drop(ev_tx);
                            TurnOutcome {
                                turn_id: String::new(),
                                end_kind: TurnEndKind::Failed,
                                final_text: String::new(),
                                model_observed: None,
                                effort_observed: None,
                                quota_snapshot: None,
                                error_detail: Some(format!(
                                    "{} không còn giữ kết nối runtime Antigravity.",
                                    target_slot.display_name()
                                )),
                                uncertain_dispatch: false,
                                process_exited: true,
                                reused_connection: false,
                            }
                        }
                    }
                }
                #[cfg(not(test))]
                {
                    let mut guard = handle_slot.lock().await;
                    match guard.as_mut() {
                        Some(SlotHandle::Agy(conn)) => {
                            conn.send_message(&prompt, None, &policy, None, ev_tx, cancel_rx)
                                .await
                        }
                        _ => {
                            drop(ev_tx);
                            TurnOutcome {
                                turn_id: String::new(),
                                end_kind: TurnEndKind::Failed,
                                final_text: String::new(),
                                model_observed: None,
                                effort_observed: None,
                                quota_snapshot: None,
                                error_detail: Some(format!(
                                    "{} không còn giữ kết nối runtime Antigravity.",
                                    target_slot.display_name()
                                )),
                                uncertain_dispatch: false,
                                process_exited: true,
                                reused_connection: false,
                            }
                        }
                    }
                }
            };
            let _ = pump.await;

            let ev_count = count_files_in_dir(&ev_abs_dir);
            invalidate_step_attachment_cache();
            ATTACHMENT_PROBE_COMPLETED_EPOCH.fetch_add(1, Ordering::Relaxed);

            let report_body = if !outcome.final_text.trim().is_empty() {
                outcome.final_text.trim().to_string()
            } else {
                outcome
                    .error_detail
                    .clone()
                    .unwrap_or_else(|| "Carbon kết thúc lượt mà không trả về báo cáo chi tiết.".into())
            };
            let parsed_verdict = parse_carbon_acceptance_verdict(&report_body);
            let substantive = is_substantive_acceptance_report(&report_body);
            let (final_status, verdict_summary) = if outcome.end_kind != TurnEndKind::Completed {
                (
                    "failed".to_string(),
                    outcome
                        .error_detail
                        .clone()
                        .unwrap_or_else(|| "Lượt kiểm thử nghiệm thu chưa hoàn tất hoặc bị lỗi.".into()),
                )
            } else if parsed_verdict == Some("blocked") {
                (
                    "blocked".to_string(),
                    "Carbon báo bị chặn môi trường/quyền khi kiểm thử thực tế — xem báo cáo chi tiết bên dưới.".to_string(),
                )
            } else if parsed_verdict == Some("unverified") {
                (
                    "needs_review".to_string(),
                    "Carbon chưa thể xác minh đủ điều kiện thực tế (UNVERIFIED) — xem báo cáo và bằng chứng còn thiếu bên dưới.".to_string(),
                )
            } else if parsed_verdict == Some("failed") {
                (
                    "failed".to_string(),
                    "Carbon báo lỗi trong quá trình kiểm thử thực tế — xem báo cáo chi tiết bên dưới.".to_string(),
                )
            } else if parsed_verdict == Some("passed") && substantive {
                (
                    "passed".to_string(),
                    if ev_count > 0 {
                        format!(
                            "Đạt kiểm thử thực tế ({} tệp bằng chứng đã được đính kèm bên dưới).",
                            ev_count
                        )
                    } else {
                        "Đạt kiểm thử thực tế theo kịch bản (xem chi tiết lệnh & kết quả bên dưới).".to_string()
                    },
                )
            } else {
                (
                    "needs_review".to_string(),
                    "Báo cáo của Carbon chưa đủ chi tiết lệnh/bằng chứng hoặc thiếu dòng VERDICT chuẩn — vui lòng rà kỹ hoặc chạy lại trước khi xác nhận nghiệm thu.".to_string(),
                )
            };

            let now_lbl = chrono::Local::now().format("%H:%M").to_string();
            {
                let mut g = rt.inner.lock().unwrap();
                g.cancels.remove(&target_slot);
                {
                    let sv = g.snapshot.slot_mut(target_slot);
                    sv.operation_state = SlotOperationState::Idle;
                    sv.current_assignment.clear();
                    if let Some(m) = sv.messages.iter_mut().find(|m| m.id == asst_msg_id) {
                        m.body = report_body.clone();
                        m.streaming = false;
                        m.status = if outcome.end_kind == TurnEndKind::Completed {
                            "completed".to_string()
                        } else {
                            "error".to_string()
                        };
                        m.status_text.clear();
                    }
                }
                if let Some(acc) = g.snapshot.streamlined.workflow_acceptances.get_mut(&root_tid) {
                    acc.status = final_status.clone();
                    acc.progress_line.clear();
                    acc.report_markdown = report_body.clone();
                    acc.verdict_summary_vi = verdict_summary.clone();
                    acc.evidence_files_count = ev_count;
                    acc.updated_at_label = now_lbl;
                }
            }
            if !report_body.trim().is_empty() {
                let acc_summary = format!(
                    "Trạng thái kiểm thử nghiệm thu {}: {} ({} tệp bằng chứng).\n{}",
                    root_tid,
                    final_status,
                    ev_count,
                    crate::runtime::v31_ops::smart_preserve_head_and_conclusion(&report_body, 4_000)
                );
                rt.v31_record_project_context_event(
                    &ws_path,
                    "workflow_acceptance",
                    "bridge",
                    "",
                    &format!("Nghiệm thu thực tế ({})", target_slot.display_name()),
                    &format!("Kiểm thử nghiệm thu quy trình {}", root_tid),
                    &acc_summary,
                    "",
                    &root_tid,
                );
            }
            rt.emit();
        });

        Ok(format!(
            "Đã giao {} chạy kiểm thử nghiệm thu thực tế (chế độ: {}).",
            target_slot.display_name(),
            effective_mode
        ))
    }

    pub fn streamlined_confirm_workflow_acceptance(&self, task_id: &str) -> Result<String, String> {
        let (updated_tasks, root_tid, acc_rec, root_ws) = {
            let mut g = self.inner.lock().unwrap();
            let tid = if task_id.trim().is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                task_id.trim().to_string()
            };
            let proj_refs: Vec<&OrchestratedTask> = g
                .orchestration
                .tasks
                .iter()
                .filter(|t| !t.blocker_reason.starts_with("[SUPERSEDED_REPLAN]"))
                .collect();
            let anchor = proj_refs
                .iter()
                .copied()
                .find(|t| t.task_id == tid)
                .ok_or_else(|| "Không tìm thấy quy trình cần xác nhận nghiệm thu.".to_string())?;
            let group_ids: Vec<String> =
                crate::mobile_sync::dto::collect_viewed_plan_tasks(&proj_refs, anchor, false)
                    .into_iter()
                    .map(|t| t.task_id.clone())
                    .collect();
            if group_ids.is_empty() {
                return Err("Quy trình chưa có bước nào.".into());
            }
            let incomplete = g.orchestration.tasks.iter().any(|t| {
                group_ids.contains(&t.task_id)
                    && !(t.technical_accepted
                        || t.user_accepted
                        || matches!(t.state, TaskState::Completed | TaskState::Accepted))
            });
            if incomplete {
                return Err("Chưa thể nghiệm thu toàn bộ quy trình khi vẫn còn bước chưa hoàn thành.".into());
            }
            for gid in &group_ids {
                if let Err(reason) = crate::runtime::v4_router::can_grant_technical_acceptance_locked(&g, gid) {
                    return Err(format!("Chưa thể nghiệm thu quy trình ({}): {}", gid, reason));
                }
            }

            let root_tid = group_ids[0].clone();
            let now_rfc = Utc::now().to_rfc3339();
            let mut updated_tasks = Vec::new();
            for t in &mut g.orchestration.tasks {
                if group_ids.contains(&t.task_id) {
                    t.technical_accepted = true;
                    t.user_accepted = true;
                    t.state = TaskState::Completed;
                    t.blocker_reason.clear();
                    t.updated_at = now_rfc.clone();
                    updated_tasks.push(t.clone());
                }
            }
            let plan_ver = g.snapshot.v31.current_plan_version(&root_tid);
            let acc_rec = crate::orchestration::v31_hardening::AcceptanceHistoryRecord {
                acceptance_id: format!(
                    "ACC-{}",
                    &Uuid::new_v4().simple().to_string()[..8].to_uppercase()
                ),
                workflow_id: root_tid.clone(),
                plan_version: plan_ver,
                accepted_at_ms: Utc::now().timestamp_millis(),
                accepted_by: "Product Authority".into(),
                note: "Nghiệm thu cuối quy trình".into(),
            };
            g.snapshot
                .v31
                .acceptance_history
                .entry(root_tid.clone())
                .or_default()
                .push(acc_rec.clone());
            g.snapshot
                .v31
                .business_status
                .insert(
                    root_tid.clone(),
                    crate::orchestration::v31_hardening::BusinessStatus::Accepted,
                );
            if let Some(acc) = g.snapshot.streamlined.workflow_acceptances.get_mut(&root_tid) {
                if acc.status == "idle" {
                    acc.status = "passed".to_string();
                }
                acc.updated_at_label = chrono::Local::now().format("%H:%M").to_string();
            }
            g.orchestration.control.last_feedback =
                format!("Đã nghiệm thu hoàn tất quy trình {}.", root_tid);
            g.sync_orchestration_snapshot();
            let root_ws = updated_tasks
                .first()
                .map(|t| t.workspace_path.clone())
                .unwrap_or_default();
            (updated_tasks, root_tid, acc_rec, root_ws)
        };
        for t in &updated_tasks {
            let _ = self.store.upsert_orchestrated_task(t);
        }
        let _ = self.store.v31_insert_acceptance_history(&acc_rec);
        if !root_ws.trim().is_empty() {
            self.v31_settle_project_context_for_workflow(&root_ws, &root_tid);
            self.v31_record_project_context_event(
                &root_ws,
                "workflow_milestone",
                "bridge",
                "",
                "Nghiệm thu quy trình",
                "",
                &format!("Quy trình {} đã được người dùng xác nhận nghiệm thu hoàn tất.", root_tid),
                "",
                &root_tid,
            );
        }
        self.emit();
        Ok(format!("Đã xác nhận nghiệm thu quy trình {}.", root_tid))
    }

    fn record_streamlined_commit_error(&self, tid: &str, err: String) -> String {
        if !tid.trim().is_empty() {
            let mut g = self.inner.lock().unwrap();
            g.snapshot
                .streamlined
                .commit_errors
                .insert(tid.trim().to_string(), err.clone());
        }
        self.emit();
        err
    }

    /// 1-Click Luna Selective Designated-File Commit (`Lưu code (Luna Commit)`):
    /// Commits ONLY the designated target files of the completed step (or completed workflow),
    /// skips `git add` for files already cleanly in `staged`, protects unrelated user-staged files
    /// without throwing `USER_STAGED_INDEX_PRESENT`, and NEVER runs `git push` or `git pull`.
    ///
    /// P0-02 Lock-Safe 3-Phase Discipline:
    /// - Phase 1 (Brief read lock < 50 µs): read task & target scope, DROP `self.inner` immediately.
    /// - Phase 2 (Per-workspace commit mutex, NO `self.inner` lock): fresh uncached live Git probe,
    ///   brief re-verification lock, and live selective Git commit.
    /// - Phase 3 (Brief apply lock + unlocked SQLite + `emit()`): record commit hash & journal safely.
    #[cfg(test)]
    pub(crate) fn seed_luna_available_for_test(&self) {
        let mut g = self.inner.lock().unwrap();
        let avail = g
            .snapshot
            .codex_env
            .availability
            .get_or_insert_with(|| crate::adapters::RuntimeAvailability {
                provider: crate::adapters::ProviderKind::Codex,
                available: true,
                executable: "codex".to_string(),
                version: Some("test".to_string()),
                auth_summary: None,
                capabilities_summary: None,
                available_models: Vec::new(),
                daemon_running: false,
                desktop_processes_detected: false,
                warning: None,
                error: None,
            });
        avail.available = true;
        let luna_id = crate::orchestration::v4_department::LUNA_COMMIT_MODEL_ID;
        if !avail
            .available_models
            .iter()
            .any(|m| m.id.eq_ignore_ascii_case(luna_id))
        {
            avail.available_models.push(crate::adapters::ModelOption {
                id: luna_id.to_string(),
                display_name: "GPT-6 Luna".to_string(),
                supported_efforts: vec!["low".to_string()],
                default_effort: Some("low".to_string()),
            });
        }
    }

    pub fn streamlined_execute_designated_commit(
        &self,
        task_id: &str,
        custom_message: Option<String>,
    ) -> Result<String, String> {
        let resolved_tid = {
            let g = self.inner.lock().unwrap();
            if task_id.trim().is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                task_id.trim().to_string()
            }
        };

        let is_done = |t: &OrchestratedTask| -> bool {
            t.user_accepted
                || t.technical_accepted
                || matches!(t.state, TaskState::Completed | TaskState::Accepted)
        };

        // Phase 0 (V4.0 §11): Fail closed if Codex runtime is unprobed OR lacks exact `gpt-6-luna` (`low`).
        // Transition to non-blocking `WaitingCommit` ("Chờ lưu phiên bản") instead of failing other workflows!
        {
            let mut g = self.inner.lock().unwrap();
            let has_luna = g
                .snapshot
                .codex_env
                .availability
                .as_ref()
                .is_some_and(|avail| {
                    avail.available
                        && avail.available_models.iter().any(|m| {
                            let id_l = m.id.trim().to_ascii_lowercase();
                            let is_luna = id_l == crate::orchestration::v4_department::LUNA_COMMIT_MODEL_ID;
                            let low_ok = m.supported_efforts.is_empty()
                                || m.supported_efforts
                                    .iter()
                                    .any(|e| e.eq_ignore_ascii_case(crate::orchestration::v4_department::LUNA_COMMIT_EFFORT));
                            is_luna && low_ok
                        })
                });
            if !has_luna {
                g.snapshot.v31.code_preservation.insert(
                    resolved_tid.clone(),
                    crate::orchestration::v31_hardening::CodePreservationStatus::WaitingCommit,
                );
                g.sync_orchestration_snapshot();
                drop(g);
                let msg = "Chờ lưu phiên bản: runtime hiện chưa xác minh có model bắt buộc 'gpt-6-luna' (effort: low). Không tự chuyển sang model khác.";
                return Err(self.record_streamlined_commit_error(&resolved_tid, msg.to_string()));
            }
        }

        // Phase 1: Brief state read under `self.inner`, then DROP lock before ANY error recording or Git I/O!
        let phase1: Result<(String, String, Vec<String>, String, Vec<String>), String> = {
            let g = self.inner.lock().unwrap();
            let tid = resolved_tid.clone();
            match g.orchestration.task(&tid).cloned() {
                None => Err("Không tìm thấy bước/quy trình cần lưu code.".to_string()),
                Some(task) if !is_done(&task) => Err("Chỉ có thể lưu code (commit) sau khi bước này đã hoàn thành/đạt kiểm chứng.".to_string()),
                Some(task) => {
                    if let Err(reason) = crate::runtime::v4_router::can_grant_technical_acceptance_locked(&g, &task.task_id) {
                        return Err(format!(
                            "Không thể lưu code (commit) khi chưa đủ điều kiện nghiệm thu kỹ thuật: {}",
                            reason
                        ));
                    }
                let proj_refs: Vec<&OrchestratedTask> = g
                    .orchestration
                    .tasks
                    .iter()
                    .filter(|t| {
                        t.project_id == task.project_id
                            && !t.blocker_reason.starts_with("[SUPERSEDED_REPLAN]")
                    })
                    .collect();
                let group: Vec<&OrchestratedTask> = if let Some(anc) =
                    proj_refs.iter().copied().find(|t| t.task_id == tid)
                {
                    crate::mobile_sync::dto::collect_viewed_plan_tasks(&proj_refs, anc, false)
                } else {
                    Vec::new()
                };
                let all_group_done = !group.is_empty() && group.iter().all(|t| is_done(t));
                let group_step_ids: Vec<String> = if all_group_done {
                    let mut ids: Vec<String> = group.iter().map(|t| t.task_id.clone()).collect();
                    if !ids.iter().any(|id| id == &tid) {
                        ids.push(tid.clone());
                    }
                    ids
                } else {
                    vec![tid.clone()]
                };
                let step_num = group
                    .iter()
                    .position(|t| t.task_id == tid)
                    .map(|i| i + 1)
                    .unwrap_or(1);
                let total_steps = group.len().max(1);
                let group_targets: Vec<String> = group
                    .iter()
                    .flat_map(|t| t.target_paths.iter().cloned())
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .collect();
                let scope_targets = if all_group_done && !group_targets.is_empty() {
                    group_targets
                } else {
                    task.target_paths.clone()
                };
                let clean_title = strip_step_prefix_clean(&task.title);
                let default_msg = if all_group_done && total_steps > 1 {
                    format!("feat({}): hoàn tất {}", tid, clean_title)
                } else {
                    format!(
                        "feat({} · bước {}/{}): {}",
                        tid, step_num, total_steps, clean_title
                    )
                };
                let final_msg = custom_message
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or(default_msg);
                Ok((tid, task.workspace_path, scope_targets, final_msg, group_step_ids))
                }
            }
        };

        let (target_tid, ws_path, scope_targets, commit_msg, group_step_ids) = match phase1 {
            Ok(v) => v,
            Err(err) => return Err(self.record_streamlined_commit_error(&resolved_tid, err)),
        };

        // Phase 2: Serialize concurrent PC/Mobile commits per workspace WITHOUT holding `self.inner`!
        let ws_mutex = workspace_commit_mutex(&ws_path);
        let _ws_guard = ws_mutex.lock().unwrap_or_else(|e| e.into_inner());

        // Authoritative live Git verification (NEVER trusts stale UI probe cache for actual commits!)
        let (designated_files, _, _, _) =
            probe_designated_git_changes_live_for_commit(&ws_path, &scope_targets);
        if designated_files.is_empty() {
            drop(_ws_guard);
            return Err(self.record_streamlined_commit_error(
                &target_tid,
                "Không còn thay đổi mã nguồn mới nào trong các tệp chỉ định cần commit (tệp đã khớp HEAD hoặc đã nằm trong .gitignore)."
                    .into(),
            ));
        }

        // Deterministic pre-commit fingerprint check against `v31_commit_journal` (idempotent retries!).
        let pre_head = crate::runtime::v4_router::probe_live_git_repo_state(&ws_path).0;
        let cand_fp = format!(
            "designated-{}-{}-{}",
            target_tid,
            &pre_head[..pre_head.len().min(12)],
            crate::orchestration::workspace::sha256_bytes(
                format!("{}\n{}", designated_files.join("\n"), commit_msg).as_bytes()
            )
            .chars()
            .take(12)
            .collect::<String>()
        );
        if let Ok(Some(existing_sha)) = self.store.v31_find_commit_journal(&cand_fp, &cand_fp) {
            drop(_ws_guard);
            return Ok(existing_sha);
        }

        // Re-verify task authority & absence of active write lock right before invoking `git commit`
        let reverify_err = {
            let g = self.inner.lock().unwrap();
            let ws_norm = crate::governance::normalize_workspace_path(&ws_path);
            let active_writer = g.governance.snapshot().ownerships.iter().any(|o| {
                crate::governance::normalize_workspace_path(&o.workspace_path) == ws_norm
                    && o.mode == crate::governance::OwnershipMode::ExclusiveWriter
                    && o.state == crate::governance::OwnershipState::Active
            });
            match g.orchestration.task(&target_tid) {
                None => Some("Bước/quy trình đã bị xóa trong lúc chuẩn bị commit.".to_string()),
                Some(t) if !is_done(t) => Some("Trạng thái bước đã thay đổi trước khi commit.".to_string()),
                Some(_) if active_writer => Some("Workspace đang có tác vụ ghi độc quyền (Single-Writer) đang chạy — chờ bước đó xong rồi commit.".to_string()),
                Some(_) => None,
            }
        };
        if let Some(err) = reverify_err {
            drop(_ws_guard);
            return Err(self.record_streamlined_commit_error(&target_tid, err));
        }

        // V4.0 §5 P1: Snapshot candidate file SHA-256 digests BEFORE asking Luna Low so any
        // post-verification modification blocks the commit fail-closed (never commits stale approval!).
        let pre_luna_digests =
            crate::runtime::compute_target_files_digest_manifest(&ws_path, &designated_files)
                .map_err(|e| self.record_streamlined_commit_error(&target_tid, format!("Không tính được SHA-256 ứng viên commit: {}", e)))?;

        // Build inline diff/digest evidence so Luna Low (running read-only without shell commands)
        // can actually inspect and approve/reject the exact commit scope.
        let luna_evidence = build_luna_commit_verification_evidence(
            Path::new(ws_path.trim()),
            &designated_files,
            &pre_luna_digests,
        );

        // V4.0 §2 P0 & §5 P1: Verify an isolated ephemeral `gpt-6-luna` (`low`) commit session
        // strictly separate from coordinator `gpt-6.2-sol` (zero fallback; fail-closed to WaitingCommit).
        #[cfg(not(test))]
        let luna_verified: Option<(String, String, String)> = {
            let ws_c = ws_path.clone();
            let files_c = designated_files.clone();
            let msg_c = commit_msg.clone();
            let evidence_c = luna_evidence.clone();
            let (tx, rx) = std::sync::mpsc::channel();
            self.tokio_rt.handle().spawn(async move {
                let res = crate::adapters::codex::CodexConnection::verify_isolated_luna_commit_session(
                    &ws_c,
                    &files_c,
                    &msg_c,
                    &evidence_c,
                )
                .await;
                let _ = tx.send(res);
            });
            match rx.recv_timeout(std::time::Duration::from_secs(75)) {
                Ok(Ok(info)) => Some(info),
                Ok(Err(err)) => {
                    {
                        let mut g = self.inner.lock().unwrap();
                        g.snapshot.v31.code_preservation.insert(
                            target_tid.clone(),
                            crate::orchestration::v31_hardening::CodePreservationStatus::WaitingCommit,
                        );
                        g.sync_orchestration_snapshot();
                    }
                    drop(_ws_guard);
                    return Err(self.record_streamlined_commit_error(
                        &target_tid,
                        format!("Chờ lưu phiên bản — {}", err),
                    ));
                }
                Err(_) => {
                    {
                        let mut g = self.inner.lock().unwrap();
                        g.snapshot.v31.code_preservation.insert(
                            target_tid.clone(),
                            crate::orchestration::v31_hardening::CodePreservationStatus::WaitingCommit,
                        );
                        g.sync_orchestration_snapshot();
                    }
                    drop(_ws_guard);
                    return Err(self.record_streamlined_commit_error(
                        &target_tid,
                        "Chờ lưu phiên bản — quá thời gian xác minh phiên cô lập gpt-6-luna (low).".into(),
                    ));
                }
            }
        };
        #[cfg(test)]
        let luna_verified: Option<(String, String, String)> = {
            let _ = &luna_evidence;
            None
        };

        // Re-verify candidate file SHA-256 digests immediately before executing `git commit`!
        let post_luna_digests =
            crate::runtime::compute_target_files_digest_manifest(&ws_path, &designated_files)
                .map_err(|e| self.record_streamlined_commit_error(&target_tid, format!("Không xác minh lại SHA-256 ứng viên commit: {}", e)))?;
        if post_luna_digests != pre_luna_digests {
            {
                let mut g = self.inner.lock().unwrap();
                g.snapshot.v31.code_preservation.insert(
                    target_tid.clone(),
                    crate::orchestration::v31_hardening::CodePreservationStatus::WaitingCommit,
                );
                g.sync_orchestration_snapshot();
            }
            drop(_ws_guard);
            return Err(self.record_streamlined_commit_error(
                &target_tid,
                "Chờ lưu phiên bản — nội dung tệp ứng viên đã thay đổi sau khi Luna xác minh (digest mismatch)."
                    .into(),
            ));
        }

        let commit_sha = match execute_selective_designated_git_commit(
            Path::new(ws_path.trim()),
            &designated_files,
            &commit_msg,
        ) {
            Ok(sha) => sha,
            Err(err) => {
                drop(_ws_guard);
                refresh_workspace_git_snapshot_now(&ws_path);
                return Err(self.record_streamlined_commit_error(&target_tid, err));
            }
        };
        let short_sha: String = commit_sha.chars().take(8).collect();
        drop(_ws_guard);

        // Phase 3: Immediately refresh Git snapshot in cache, update in-memory state briefly, write SQLite outside lock, emit()
        refresh_workspace_git_snapshot_now(&ws_path);
        {
            let mut g = self.inner.lock().unwrap();
            if let Some((ref ltid, ref lmodel, ref leffort)) = luna_verified {
                g.push_event(
                    "LUNA-COMMIT-VERIFIED",
                    "Luna Commit",
                    format!(
                        "Commit {} đã qua phiên cô lập {} (model={}, effort={}) cho {}.",
                        short_sha, ltid, lmodel, leffort, target_tid
                    ),
                    "Verified",
                );
            }
            for gid in &group_step_ids {
                g.snapshot.streamlined.commit_errors.remove(gid);
                g.snapshot
                    .streamlined
                    .committed_hashes
                    .insert(gid.clone(), commit_sha.clone());
                g.snapshot
                    .v31
                    .code_preservation
                    .insert(
                        gid.clone(),
                        crate::orchestration::v31_hardening::CodePreservationStatus::Committed,
                    );
            }
            g.orchestration.control.last_feedback = format!(
                "✓ Luna đã commit cục bộ {} tệp chỉ định (mã commit: {}, không push).",
                designated_files.len(),
                short_sha
            );
            let pk = crate::runtime::v31_ops::resolve_context_project_key(&g.snapshot, &ws_path);
            g.snapshot
                .v31
                .latest_git_head_by_project
                .insert(pk, short_sha.clone());
            g.sync_orchestration_snapshot();
        }
        let commit_actor = match &luna_verified {
            Some((_, m, e)) => format!("{}:{}", m, e),
            None => "gpt-6-luna:low".to_string(),
        };
        let _ = self.store.v31_insert_commit_journal(
            &commit_sha,
            &target_tid,
            &cand_fp,
            &commit_sha,
            &cand_fp,
            &commit_actor,
            Utc::now().timestamp_millis(),
        );
        let luna_audit_tag = match &luna_verified {
            Some((ltid, lmodel, leffort)) => {
                format!(" [luna_session={}, model={}, effort={}]", ltid, lmodel, leffort)
            }
            None => String::new(),
        };
        let luna_actor_session = luna_verified
            .as_ref()
            .map(|(ltid, _, _)| ltid.as_str())
            .unwrap_or("");
        self.v31_record_project_context_event(
            &ws_path,
            "workflow_milestone",
            "bridge",
            luna_actor_session,
            "Luna Commit",
            "",
            &format!(
                "Luna đã commit cục bộ {} tệp (commit {}){} cho {}: {}",
                designated_files.len(),
                short_sha,
                luna_audit_tag,
                target_tid,
                commit_msg
            ),
            &short_sha,
            &target_tid,
        );
        self.emit();
        Ok(commit_sha)
    }

    /// 1-click `.gitignore` hygiene + ghost `MM` index cleanup directly from the Flowcard Commit Card!
    pub fn streamlined_apply_gitignore_suggestions(&self, task_id: &str) -> Result<String, String> {
        let (tid, ws_path, scope_targets) = {
            let g = self.inner.lock().unwrap();
            let tid = if task_id.trim().is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                task_id.trim().to_string()
            };
            let task = g
                .orchestration
                .task(&tid)
                .cloned()
                .ok_or_else(|| "Không tìm thấy bước hiện tại để cập nhật .gitignore.".to_string())?;
            let all_targets: Vec<String> = g
                .orchestration
                .tasks
                .iter()
                .filter(|t| t.project_id == task.project_id)
                .flat_map(|t| t.target_paths.iter().cloned())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect();
            let targets = if all_targets.is_empty() {
                task.target_paths
            } else {
                all_targets
            };
            (tid, task.workspace_path, targets)
        };

        let repo = Path::new(ws_path.trim());
        if !repo.is_dir() {
            return Err("Thư mục dự án không tồn tại.".into());
        }
        let ws_mutex = workspace_commit_mutex(&ws_path);
        let _ws_guard = ws_mutex.lock().unwrap_or_else(|e| e.into_inner());
        let (_, _, _, rules) =
            probe_designated_git_changes_live_for_commit(&ws_path, &scope_targets);
        let gitignore_path = repo.join(".gitignore");
        let existing = std::fs::read_to_string(&gitignore_path).unwrap_or_default();
        let existing_lines: HashSet<String> = existing
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .collect();

        let mut to_add: Vec<String> = Vec::new();
        for r in rules {
            if !existing_lines.contains(r.trim()) {
                to_add.push(r);
            }
        }
        if !to_add.is_empty() {
            let mut next_content = existing;
            if !next_content.is_empty() && !next_content.ends_with('\n') {
                next_content.push('\n');
            }
            next_content.push_str("\n# Auto-ignored build/cache artifacts (Bridge V2)\n");
            for r in &to_add {
                next_content.push_str(r);
                next_content.push('\n');
            }
            std::fs::write(&gitignore_path, next_content)
                .map_err(|e| format!("Không ghi được tệp .gitignore: {}", e))?;
        }
        let healed = heal_ghost_index_entries_matching_head(repo);
        invalidate_commit_probe_cache();
        refresh_workspace_git_snapshot_now(&ws_path);
        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.streamlined.commit_errors.remove(&tid);
        }
        self.emit();
        Ok(format!(
            "Đã thêm {} quy tắc vào .gitignore ({}) và đồng bộ {} mục index cũ.",
            to_add.len(),
            if to_add.is_empty() {
                "đã đầy đủ".to_string()
            } else {
                to_add.join(", ")
            },
            healed
        ))
    }

    pub fn streamlined_dismiss_commit_suggestion(&self, task_id: &str) {
        let changed = {
            let mut g = self.inner.lock().unwrap();
            let tid = if task_id.trim().is_empty() {
                g.orchestration.control.active_task_id.clone()
            } else {
                task_id.trim().to_string()
            };
            if tid.is_empty() {
                false
            } else {
                g.snapshot.streamlined.commit_errors.remove(&tid);
                g.snapshot.streamlined.dismissed_commits.insert(tid);
                true
            }
        };
        if changed {
            self.emit();
        }
    }

    /// Performs a full, non-destructive refresh of cached disk SHA-256 digests, Git designated-file /
    /// `.gitignore` junk probes, ghost `MM` index entries, workspace filesystem metadata (`cached_fs`),
    /// in-memory orchestration/governance snapshots, and (when idle) native runtime/session detection.
    pub fn refresh_pc_state_sync(&self, workspace: &str) {
        MANUAL_REFRESH_EPOCH.fetch_add(1, Ordering::Relaxed);
        invalidate_commit_probe_cache();
        invalidate_step_attachment_cache();
        crate::mobile_sync::dto::invalidate_disk_sha_cache();

        let ws_trim = workspace.trim();
        if !ws_trim.is_empty() {
            let repo = Path::new(ws_trim);
            if repo.join(".git").exists() {
                let _ = heal_ghost_index_entries_matching_head(repo);
            }
        }

        self.refresh_cached_workspace_fs_info();

        let is_idle = {
            let mut g = self.inner.lock().unwrap();
            g.sync_governance_snapshot();
            g.sync_orchestration_snapshot();
            g.any_slot_turn_active().is_none() && !g.snapshot.has_any_orchestration_busy()
        };

        if is_idle {
            self.detect_runtimes(ws_trim.to_string());
        }

        self.emit();
    }

    pub(crate) fn ensure_task_executor_write_grant(&self, task_id: &str) {
        let maybe_ap = {
            let mut g = self.inner.lock().unwrap();
            let Some(task) = g.orchestration.task(task_id).cloned() else {
                return;
            };
            let norm_ws = crate::governance::normalize_workspace_path(&task.workspace_path);
            let sess_gen = g.snapshot.slot(task.executor_slot).session_generation;
            let has_grant = g.governance.snapshot().approvals.iter().any(|ap| {
                if !ap.is_active_grant()
                    || ap.action_kind != "write_workspace_source"
                    || ap.target_slot_id != task.executor_slot.id_str()
                    || (!ap.task_id.is_empty() && ap.task_id != task.task_id)
                {
                    return false;
                }
                if task.executor_slot == SlotId::Flexible && ap.session_generation != sess_gen {
                    return false;
                }
                for c in &ap.conditions {
                    if !c.allowed_path_prefixes.is_empty()
                        && !crate::governance::paths_match_prefixes(
                            &task.workspace_path,
                            &norm_ws,
                            &task.target_paths,
                            &c.allowed_path_prefixes,
                        )
                    {
                        return false;
                    }
                }
                true
            });
            if has_grant {
                None
            } else {
                let cond = ApprovalCondition {
                    condition_id: "cond-streamlined-write".into(),
                    description: format!(
                        "Write access restricted to target paths: {}",
                        task.target_paths.join(", ")
                    ),
                    allowed_path_prefixes: task.target_paths.clone(),
                    requires_independent_verification: true,
                    satisfied: true,
                };
                let created = g.governance.create_approval_request(
                    "write_workspace_source",
                    task.executor_slot,
                    &task.project_id,
                    &task.workspace_path,
                    &task.task_id,
                    sess_gen,
                    ApprovalScope::Task,
                    "Cho phép ghi trong phạm vi tệp của bước đã duyệt",
                    vec![cond.clone()],
                );
                let approved = g
                    .governance
                    .decide_approval(
                        &created.approval_id,
                        ApprovalActor::ProductAuthorityUi,
                        ApprovalStatus::Approved,
                        Some(vec![cond]),
                        "Cấp quyền ghi cho bước được người dùng kích hoạt",
                    )
                    .ok();
                g.sync_governance_snapshot();
                approved
            }
        };
        if let Some(ref ap) = maybe_ap {
            let _ = self.store.upsert_governance_approval(ap);
        }
    }

    fn has_approved_unconsumed_scope_expansion(&self, task_id: &str) -> bool {
        let g = self.inner.lock().unwrap();
        OrchestrationEngine::has_approved_unconsumed_scope_expansion(&g.governance, task_id)
    }

    fn requeue_halted_or_enqueue_revision_for_task(&self, task_id: &str) -> Result<(), String> {
        let (changed_ops, new_ops) = {
            let mut g = self.inner.lock().unwrap();
            let now = Utc::now().to_rfc3339();
            let mut changed = Vec::new();
            let mut has_dispatchable = false;

            for op in &mut g.orchestration.operations {
                if op.task_id != task_id {
                    continue;
                }
                if op.state.is_queue_dispatchable() {
                    has_dispatchable = true;
                } else if matches!(
                    op.state,
                    OperationState::Blocked
                        | OperationState::Failed
                        | OperationState::Interrupted
                        | OperationState::Waiting
                ) {
                    op.state = OperationState::Queued;
                    op.waiting_reason = None;
                    op.blocker_reason.clear();
                    op.stop_confirmed = true;
                    op.transport_retries_used = 0;
                    op.updated_at = now.clone();
                    changed.push(op.clone());
                    has_dispatchable = true;
                }
            }

            let mut enqueued = Vec::new();
            if !has_dispatchable {
                let last_op_id = g
                    .orchestration
                    .operations
                    .iter()
                    .filter(|o| o.task_id == task_id && o.state == OperationState::Completed)
                    .max_by_key(|o| o.sequence_order)
                    .map(|o| o.operation_id.clone())
                    .unwrap_or_default();
                if let Ok(ops) = g
                    .orchestration
                    .enqueue_bounded_revision_cycle(task_id, &last_op_id)
                {
                    enqueued = ops;
                }
            }
            g.sync_orchestration_snapshot();
            (changed, enqueued)
        };

        for op in &changed_ops {
            let _ = self.store.upsert_orchestration_operation(op);
        }
        for op in &new_ops {
            let _ = self.store.upsert_orchestration_operation(op);
        }
        Ok(())
    }

    /// Marks workflow accepted in V3.1 ledger once all steps in its group are completed so any
    /// downstream consumers stay 100% consistent.
    pub(crate) fn v31_record_workflow_acceptance_if_all_done(&self, task_id: &str) -> bool {
        let mut g = self.inner.lock().unwrap();
        let Some(task) = g.orchestration.task(task_id).cloned() else {
            return false;
        };
        let proj_refs: Vec<&OrchestratedTask> = g
            .orchestration
            .tasks
            .iter()
            .filter(|t| {
                t.project_id == task.project_id
                    && !t.blocker_reason.starts_with("[SUPERSEDED_REPLAN]")
            })
            .collect();
        let all_done = if let Some(anc) = proj_refs.iter().copied().find(|t| t.task_id == task_id) {
            let grp = crate::mobile_sync::dto::collect_viewed_plan_tasks(&proj_refs, anc, false);
            !grp.is_empty()
                && grp.iter().all(|t| {
                    t.user_accepted
                        || t.technical_accepted
                        || matches!(t.state, TaskState::Completed | TaskState::Accepted)
                })
        } else {
            false
        };
        if all_done {
            let ver = g.snapshot.v31.current_plan_version(task_id);
            let acc = crate::orchestration::v31_hardening::AcceptanceHistoryRecord {
                acceptance_id: format!("ACC-{}", Uuid::new_v4().simple()),
                workflow_id: task_id.to_string(),
                plan_version: ver,
                accepted_at_ms: Utc::now().timestamp_millis(),
                accepted_by: "User".into(),
                note: "Tất cả các bước trong quy trình đã hoàn thành.".into(),
            };
            g.snapshot
                .v31
                .acceptance_history
                .entry(task_id.to_string())
                .or_default()
                .push(acc);
        }
        all_done
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::governance::{AgentRole, ApprovalActor};
    use crate::markdown::MarkdownRenderCache;
    use crate::mobile_sync::dto::{project_mobile_sync_state, MobileSyncStateDto};
    use crate::orchestration::workspace::sha256_bytes;
    use crate::storage::StateStore;
    use std::collections::BTreeMap;
    use std::sync::Mutex;

    fn git_run_test(repo: &Path, args: &[&str]) -> String {
        let mut cmd = git_cmd_quiet(repo);
        cmd.args(args);
        let out = cmd.output().expect("git command");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn project_dto(rt: &RuntimeManager) -> MobileSyncStateDto {
        let cache = Mutex::new(MarkdownRenderCache::default());
        project_mobile_sync_state("boot-test", 1, "TestPC", "", "", &[], &rt.snapshot(), &cache)
    }

    fn setup_streamlined_test(tag: &str) -> (PathBuf, Arc<RuntimeManager>, String) {
        let dir = std::env::temp_dir().join(format!(
            "bridge_streamlined_test_{}_{}",
            tag,
            Uuid::new_v4().simple()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let db_path = dir.join("state.sqlite");
        let store = StateStore::open_at(db_path).expect("open store");
        let rt = Arc::new(RuntimeManager::new(store, Arc::new(|_| {})).expect("rt"));
        let proj = rt
            .register_project("StreamlinedProj", &dir.to_string_lossy(), true)
            .expect("register project");
        (dir, rt, proj.project_id)
    }

    #[allow(clippy::too_many_arguments)]
    fn make_test_task(
        pid: &str,
        ws: &Path,
        id: &str,
        step_idx: usize,
        total: usize,
        title: &str,
        state: TaskState,
        accepted: bool,
        targets: Vec<&str>,
        deps: Vec<&str>,
        verified_digest_json: String,
    ) -> OrchestratedTask {
        let now = "2026-12-20T14:00:00Z".to_string();
        OrchestratedTask {
            task_id: id.to_string(),
            title: format!("[{}/{}] {}", step_idx, total, title),
            objective: format!("Objective {}", step_idx),
            project_id: pid.to_string(),
            workspace_path: ws.to_string_lossy().to_string(),
            target_paths: targets.into_iter().map(|s| s.to_string()).collect(),
            depends_on: deps.into_iter().map(|s| s.to_string()).collect(),
            supervisor_slot: SlotId::Codex,
            executor_slot: SlotId::Neon,
            verifier_slot: SlotId::Carbon,
            state,
            technical_accepted: accepted,
            user_accepted: accepted,
            consecutive_revision_failures: 0,
            reassessment_required: false,
            reassessment_completed: false,
            blocker_reason: String::new(),
            verified_digest_json,
            created_at: now.clone(),
            updated_at: now,
        }
    }

    fn make_test_op(
        op_id: &str,
        task_id: &str,
        slot_id: SlotId,
        kind: OperationKind,
        state: OperationState,
        blocker_reason: &str,
        evidence_summary: &str,
    ) -> RuntimeOperation {
        let now = "2026-12-20T14:05:00Z".to_string();
        RuntimeOperation {
            operation_id: op_id.to_string(),
            task_id: task_id.to_string(),
            assignment_id: format!("ASG-{}", op_id),
            kind,
            slot_id,
            role: if kind.is_write_capable() {
                AgentRole::SeniorExecutor
            } else {
                AgentRole::IndependentReviewer
            },
            state,
            waiting_reason: None,
            depends_on_ops: Vec::new(),
            sequence_order: 1,
            transport_retries_used: 0,
            transport_retry_limit: 2,
            quota_reset_at: String::new(),
            blocker_reason: blocker_reason.to_string(),
            evidence_summary: evidence_summary.to_string(),
            pre_snapshot_json: String::new(),
            post_snapshot_json: "{\"modified\":true}".to_string(),
            stop_confirmed: true,
            complexity_level: "medium".to_string(),
            target_model: String::new(),
            target_effort: String::new(),
            routing_rationale: String::new(),
            assembly_mode: String::new(),
            dispatched_prompt: String::new(),
            candidate_fingerprint_json: String::new(),
            step_objective: String::new(),
            created_at: now.clone(),
            updated_at: now,
        }
    }

    #[test]
    fn test_ring1_safe_companion_vs_ring2_sensitive_scope() {
        let dir = std::env::temp_dir().join(format!("ring1_test_{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(dir.join("src/renderer/components/tts")).unwrap();
        let ws = dir.to_string_lossy().to_string();
        let existing = vec!["src/renderer/components/tts/TtsPanel.tsx".to_string()];

        // Companion test, sibling .d.ts, and sibling component in same feature subfolder -> Ring 1 auto-safe
        assert!(is_safe_companion_scope_addition(
            &ws,
            &existing,
            &[
                "src/renderer/components/tts/TtsPanel.test.tsx".to_string(),
                "src/renderer/components/tts/ttsTypes.d.ts".to_string(),
            ]
        ));

        // Root manifest / sensitive config / unrelated top-level file -> Ring 2 requires user 3-button choice
        assert!(!is_safe_companion_scope_addition(
            &ws,
            &existing,
            &["package.json".to_string()]
        ));
        assert!(!is_safe_companion_scope_addition(
            &ws,
            &existing,
            &[".env.production".to_string()]
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_shared_file_keeps_step1_green_and_force_pass_advances_step2_to_step3() {
        let (dir, rt, pid) = setup_streamlined_test("shared_force_pass");
        std::fs::create_dir_all(dir.join("shared")).unwrap();
        std::fs::write(dir.join(".gitignore"), "state.sqlite*\n").unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let shared_file = dir.join("shared/tts.ts");
        let step2_file = dir.join("src/sidecar.rs");
        std::fs::write(&shared_file, b"export const v = 1;\n").unwrap();
        std::fs::write(&step2_file, b"pub fn run() {}\n").unwrap();
        let step1_digest = sha256_bytes(b"export const v = 1;\n");

        // Now Step 2 legitimately modifies `shared/tts.ts` on disk!
        std::fs::write(&shared_file, b"export const v = 2;\n").unwrap();

        let mut d1 = BTreeMap::new();
        d1.insert("shared/tts.ts".to_string(), step1_digest);
        let d1_json = serde_json::to_string(&d1).unwrap();

        let t1 = make_test_task(
            &pid,
            &dir,
            "TASK-S1",
            1,
            4,
            "Xác minh danh mục giọng",
            TaskState::Completed,
            true,
            vec!["shared/tts.ts"],
            vec![],
            d1_json,
        );
        let mut t2 = make_test_task(
            &pid,
            &dir,
            "TASK-S2",
            2,
            4,
            "Nối Rust sidecar OmniVoice",
            TaskState::Paused,
            false,
            vec!["shared/tts.ts"],
            vec!["TASK-S1"],
            String::new(),
        );
        t2.blocker_reason = "Kiểm chứng báo REVISE ở lượt cũ".into();
        let t3 = make_test_task(
            &pid,
            &dir,
            "TASK-S3",
            3,
            4,
            "Thay dropdown TTS",
            TaskState::Ready,
            false,
            vec!["src/Dropdown.tsx"],
            vec!["TASK-S2"],
            String::new(),
        );
        let t4 = make_test_task(
            &pid,
            &dir,
            "TASK-S4",
            4,
            4,
            "Gỡ CapCut TTS",
            TaskState::Ready,
            false,
            vec!["src/Cleanup.ts"],
            vec!["TASK-S3"],
            String::new(),
        );

        {
            let mut g = rt.inner.lock().unwrap();
            g.orchestration.tasks = vec![t1, t2, t3, t4];
            g.orchestration.control.active_task_id = "TASK-S2".into();
            g.orchestration.operations.push(make_test_op(
                "OP-S2-IMPL",
                "TASK-S2",
                SlotId::Neon,
                OperationKind::ReviseImplementation,
                OperationState::Completed,
                "",
                "Đã sửa shared/tts.ts cho Bước 2",
            ));
            g.orchestration.operations.push(make_test_op(
                "OP-S2-VER",
                "TASK-S2",
                SlotId::Carbon,
                OperationKind::IndependentVerification,
                OperationState::Failed,
                "REVISE: còn thiếu 1 test nhỏ",
                "VERDICT: REVISE",
            ));
            g.sync_orchestration_snapshot();
        }
        for t in rt.inner.lock().unwrap().orchestration.tasks.clone() {
            rt.store.upsert_orchestrated_task(&t).unwrap();
        }

        // Also create and approve a real DA3 scope expansion on TASK-S2 (exact TASK-EE55AA trap!)
        let ap = rt
            .create_scope_expansion_request(
                "TASK-S2",
                ApprovalActor::ProductAuthorityUi,
                vec!["src/sidecar.rs".to_string()],
                "Thêm sidecar".to_string(),
                "manual_selection",
                Some("Bạn (DA3)"),
                None,
                None,
                None,
                None,
                None,
            )
            .expect("create scope request");
        rt.decide_scope_expansion_approval(
            &ap.approval_id,
            ApprovalActor::ProductAuthorityUi,
            true,
            None,
            "Đã duyệt thêm sidecar",
            false,
        )
        .expect("approve scope request");

        // Before force-pass: Step 1 MUST still be Green (1/4 passed), NOT demoted by Step 2 editing `shared/tts.ts`!
        let dto_before = project_dto(&rt);
        assert_eq!(dto_before.workflows.original_steps.len(), 4);
        assert!(
            dto_before.workflows.original_steps[0].counts_as_passed,
            "Step 1 must stay Green even when downstream Step 2 edits shared/tts.ts!"
        );
        assert!(!dto_before.workflows.original_steps[0].needs_reverify);
        assert_eq!(dto_before.workflows.passed_steps_count, 1);

        // User clicks `Chốt đạt bước này & Qua bước tiếp` (`streamlined_force_pass_and_advance`)
        rt.streamlined_force_pass_and_advance("TASK-S2", false)
            .expect("force pass step 2");

        let dto_after = project_dto(&rt);
        assert!(
            dto_after.workflows.original_steps[1].counts_as_passed,
            "Step 2 must lock Green immediately after Chốt đạt despite historical REVISE & Approved scope_expansion!"
        );
        assert!(!dto_after.workflows.original_steps[1].needs_attention);
        assert_eq!(dto_after.workflows.passed_steps_count, 2);
        assert_eq!(
            dto_after.workflows.active_task_id, "TASK-S3",
            "active_task_id must advance to Step 3!"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_forward_only_replan_locks_completed_prefix_and_expands_tail_4_to_5_steps() {
        let (dir, rt, pid) = setup_streamlined_test("forward_replan");
        std::fs::write(dir.join(".gitignore"), "state.sqlite*\n").unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/step1.ts"), "export const step1 = true;\n").unwrap();
        let r1_manifest = compute_target_files_digest_manifest(
            &dir.to_string_lossy(),
            &["src/step1.ts".to_string()],
        )
        .unwrap();
        let r1_digest = serde_json::to_string(&r1_manifest).unwrap();
        {
            let mut g = rt.inner.lock().unwrap();
            let mut r2 = make_test_task(
                &pid,
                &dir,
                "TASK-R2",
                2,
                4,
                "Tích hợp module lõi",
                TaskState::Paused,
                false,
                vec!["src/step2.ts"],
                vec!["TASK-R1"],
                String::new(),
            );
            r2.blocker_reason = "Vấn đề bất khả kháng cần tách bước khởi tạo và bước nối UI".into();
            g.orchestration.tasks = vec![
                make_test_task(
                    &pid,
                    &dir,
                    "TASK-R1",
                    1,
                    4,
                    "Chuẩn hóa giao thức dữ liệu",
                    TaskState::Completed,
                    true,
                    vec!["src/step1.ts"],
                    vec![],
                    r1_digest,
                ),
                r2,
                make_test_task(
                    &pid,
                    &dir,
                    "TASK-R3",
                    3,
                    4,
                    "Nối giao diện người dùng",
                    TaskState::Ready,
                    false,
                    vec!["src/step3.ts"],
                    vec!["TASK-R2"],
                    String::new(),
                ),
                make_test_task(
                    &pid,
                    &dir,
                    "TASK-R4",
                    4,
                    4,
                    "Dọn dẹp mã cũ",
                    TaskState::Ready,
                    false,
                    vec!["src/step4.ts"],
                    vec!["TASK-R3"],
                    String::new(),
                ),
            ];
            g.orchestration.control.active_task_id = "TASK-R2".into();
            g.sync_orchestration_snapshot();
        }

        // Propose forward-only replan from Step 2 (Step 1 already succeeded -> must stay locked!)
        let proposal = rt
            .streamlined_propose_forward_replan("TASK-R2")
            .expect("propose forward replan");
        assert_eq!(proposal.from_step_number, 2);
        assert_eq!(proposal.old_total_steps, 4);
        assert_eq!(proposal.new_total_steps, 5);
        assert_eq!(proposal.locked_completed_steps.len(), 1);
        assert_eq!(proposal.proposed_tail_steps[0].step_number, 2);
        assert_eq!(proposal.proposed_tail_steps.len(), 4);

        // Apply forward replan
        rt.streamlined_apply_forward_replan("TASK-R2", None, false)
            .expect("apply forward replan");

        let dto = project_dto(&rt);
        assert_eq!(
            dto.workflows.original_steps.len(),
            5,
            "Workflow must now show 5 clean steps (1 locked + 4 new tail steps), with retired old tail hidden!"
        );
        assert_eq!(dto.workflows.original_steps[0].task_id, "TASK-R1");
        assert!(
            dto.workflows.original_steps[0].counts_as_passed,
            "Step 1 MUST remain 100% locked Green after forward replan!"
        );
        assert_eq!(dto.workflows.passed_steps_count, 1);
        let new_step2_id = dto.workflows.original_steps[1].task_id.clone();
        assert_ne!(new_step2_id, "TASK-R2");
        assert_eq!(dto.workflows.active_task_id, new_step2_id);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_carbon_real_evidence_attachments_and_permission_explain() {
        let (dir, rt, pid) = setup_streamlined_test("evidence_explain");
        let ev_dir = dir.join(".bridge/evidence/TASK-EV1");
        std::fs::create_dir_all(&ev_dir).unwrap();
        std::fs::write(ev_dir.join("dev_ui_check.png"), b"\x89PNG\r\n\x1a\nmockpng").unwrap();
        std::fs::write(ev_dir.join("omnivoice_out.wav"), b"RIFFmockWAVEfmt ").unwrap();

        {
            let mut g = rt.inner.lock().unwrap();
            let mut t = make_test_task(
                &pid,
                &dir,
                "TASK-EV1",
                1,
                1,
                "Kiểm thử giao diện & âm thanh",
                TaskState::Paused,
                false,
                vec!["src/App.tsx"],
                vec![],
                String::new(),
            );
            t.blocker_reason = "Chờ cấp quyền thêm tệp cấu hình package.json".into();
            g.orchestration.tasks.push(t);
            g.orchestration.control.active_task_id = "TASK-EV1".into();
            g.sync_orchestration_snapshot();
        }

        // Case A Button 1: `Nhờ Codex giải thích`
        let explanation = rt
            .streamlined_explain_permission("TASK-EV1")
            .expect("explain permission");
        assert!(!explanation.is_empty());

        let dto = project_dto(&rt);
        assert_eq!(dto.workflows.original_steps.len(), 1);
        let step = &dto.workflows.original_steps[0];
        assert_eq!(step.codex_explanation_vi, explanation);
        assert_eq!(step.attachments.len(), 2);
        assert!(step
            .attachments
            .iter()
            .any(|a| a.file_name == "dev_ui_check.png" && a.media_kind == "image"));
        assert!(step
            .attachments
            .iter()
            .any(|a| a.file_name == "omnivoice_out.wav" && a.media_kind == "audio"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_luna_selective_designated_commit_preserves_already_staged_and_unrelated_user_staged_without_push() {
        let (dir, rt, pid) = setup_streamlined_test("luna_selective_commit");
        git_run_test(&dir, &["init"]);
        git_run_test(&dir, &["config", "user.email", "bridge-test@local"]);
        git_run_test(&dir, &["config", "user.name", "Bridge Luna Test"]);

        std::fs::write(dir.join(".gitignore"), "state.sqlite*\n").unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("notes")).unwrap();
        std::fs::write(dir.join("src/already_staged.ts"), "export const a = 1;\n").unwrap();
        std::fs::write(dir.join("src/unstaged_target.ts"), "export const b = 1;\n").unwrap();
        std::fs::write(dir.join("notes/user_personal.md"), "draft v1\n").unwrap();
        std::fs::write(dir.join("src/unrelated_dirty.ts"), "export const u = 1;\n").unwrap();
        git_run_test(&dir, &["add", "."]);
        git_run_test(&dir, &["commit", "-m", "initial commit"]);

        // 1. Designated file A is ALREADY staged by user/earlier step (no unstaged diff)
        std::fs::write(dir.join("src/already_staged.ts"), "export const a = 2;\n").unwrap();
        git_run_test(&dir, &["add", "src/already_staged.ts"]);

        // 2. Designated file B is modified unstaged
        std::fs::write(dir.join("src/unstaged_target.ts"), "export const b = 2;\n").unwrap();

        // 3. Unrelated user file C is ALSO in `git staged`!
        std::fs::write(dir.join("notes/user_personal.md"), "my private staged notes\n").unwrap();
        git_run_test(&dir, &["add", "notes/user_personal.md"]);

        // 4. Unrelated file D is modified unstaged
        std::fs::write(dir.join("src/unrelated_dirty.ts"), "export const u = 999;\n").unwrap();

        let cmt_targets = vec![
            "src/already_staged.ts".to_string(),
            "src/unstaged_target.ts".to_string(),
        ];
        let cmt_manifest = compute_target_files_digest_manifest(&dir.to_string_lossy(), &cmt_targets)
            .expect("digest manifest");
        let cmt_digest_json = serde_json::to_string(&cmt_manifest).unwrap();

        {
            let mut g = rt.inner.lock().unwrap();
            let t = make_test_task(
                &pid,
                &dir,
                "TASK-CMT1",
                1,
                1,
                "Cập nhật bộ xử lý giọng đọc",
                TaskState::Completed,
                true,
                vec!["src/already_staged.ts", "src/unstaged_target.ts"],
                vec![],
                cmt_digest_json,
            );
            g.orchestration.tasks.push(t);
            g.orchestration.control.active_task_id = "TASK-CMT1".into();
            g.sync_orchestration_snapshot();
        }

        // Verify Codex Commit Suggestion detects both designated files and notes `already_staged.ts` is already staged!
        let dto_pre = project_dto(&rt);
        let sugg = dto_pre.workflows.original_steps[0]
            .commit_suggestion
            .as_ref()
            .expect("Codex commit suggestion must appear on completed step with dirty target files");
        assert_eq!(sugg.designated_files.len(), 2);
        assert_eq!(
            sugg.already_staged_files,
            vec!["src/already_staged.ts".to_string()]
        );

        // User clicks 1 button: `Lưu code (Luna Commit)`
        rt.seed_luna_available_for_test();
        let commit_sha = rt
            .streamlined_execute_designated_commit("TASK-CMT1", Some(sugg.commit_message.clone()))
            .expect("Luna selective commit must succeed cleanly without USER_STAGED_INDEX_PRESENT");
        assert!(
            commit_sha.len() >= 7 && commit_sha.chars().all(|c| c.is_ascii_hexdigit()),
            "expected valid commit sha, got: {}",
            commit_sha
        );
        assert_eq!(commit_sha, git_run_test(&dir, &["rev-parse", "HEAD"]));

        // Verify ONLY the 2 designated files were committed!
        let committed_files = git_run_test(&dir, &["show", "--pretty=", "--name-only", "HEAD"]);
        let mut lines: Vec<&str> = committed_files
            .lines()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        lines.sort();
        assert_eq!(lines, vec!["src/already_staged.ts", "src/unstaged_target.ts"]);

        // Verify unrelated user staged file `notes/user_personal.md` is STILL staged in `.git/index`!
        let remaining_staged = git_run_test(&dir, &["diff", "--cached", "--name-only"]);
        assert_eq!(remaining_staged.trim(), "notes/user_personal.md");

        // Verify unrelated unstaged file `src/unrelated_dirty.ts` is STILL untouched in working tree!
        let remaining_unstaged = git_run_test(&dir, &["diff", "--name-only"]);
        assert_eq!(remaining_unstaged.trim(), "src/unrelated_dirty.ts");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_commit_excludes_rust_target_junk_heals_ghost_mm_ignores_gitignored_targets_and_persists_precommit_stdout_error() {
        let (dir, rt, pid) = setup_streamlined_test("commit_traps_vidisub");
        git_run_test(&dir, &["init"]);
        git_run_test(&dir, &["config", "user.email", "bridge-test@local"]);
        git_run_test(&dir, &["config", "user.name", "Bridge Luna Test"]);

        std::fs::write(dir.join(".gitignore"), "state.sqlite*\n/.future/\n").unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/ghost_mm.ts"), "export const v = 2;\n").unwrap();
        git_run_test(&dir, &["add", "."]);
        git_run_test(&dir, &["commit", "-m", "initial commit"]);

        // 1. Create a ghost `MM` entry on `src/ghost_mm.ts`: stage v1 into `.git/index`, then restore v2 (= HEAD) on disk!
        std::fs::write(dir.join("src/ghost_mm.ts"), "export const v = 1;\n").unwrap();
        git_run_test(&dir, &["add", "src/ghost_mm.ts"]);
        std::fs::write(dir.join("src/ghost_mm.ts"), "export const v = 2;\n").unwrap();

        // 2. Create `.future/proto.rs` (listed in `target_paths`, even though `/.future/` is in `.gitignore`!)
        std::fs::create_dir_all(dir.join(".future")).unwrap();
        std::fs::write(dir.join(".future/proto.rs"), "pub struct Ignored;\n").unwrap();

        // 3. Create Rust sidecar with 25 compiled `target/debug/*` build files + Python `__pycache__/*.pyc`
        std::fs::create_dir_all(dir.join("src/sidecar/src")).unwrap();
        std::fs::create_dir_all(dir.join("src/sidecar/target/debug/deps")).unwrap();
        std::fs::create_dir_all(dir.join("src/ocr/__pycache__")).unwrap();
        std::fs::write(dir.join("src/sidecar/Cargo.toml"), "[package]\nname = \"sidecar\"\nversion = \"0.1.0\"\n").unwrap();
        std::fs::write(dir.join("src/sidecar/Cargo.lock"), "# lock\n").unwrap();
        std::fs::write(dir.join("src/sidecar/src/main.rs"), "fn main() {}\n").unwrap();
        for i in 0..25 {
            std::fs::write(
                dir.join(format!("src/sidecar/target/debug/deps/lib_{}.rlib", i)),
                b"compiled_junk",
            )
            .unwrap();
        }
        std::fs::write(
            dir.join("src/ocr/__pycache__/worker.cpython-312.pyc"),
            b"pyc_junk",
        )
        .unwrap();

        let targets = vec![
            ".future/proto.rs".to_string(),
            "src/ghost_mm.ts".to_string(),
            "src/sidecar/Cargo.toml".to_string(),
            "src/sidecar/src/main.rs".to_string(),
        ];
        // Build baseline digest ONLY for non-junk source targets
        let manifest = compute_target_files_digest_manifest(
            &dir.to_string_lossy(),
            &[
                "src/ghost_mm.ts".to_string(),
                "src/sidecar/Cargo.toml".to_string(),
                "src/sidecar/src/main.rs".to_string(),
            ],
        )
        .unwrap();
        let digest_json = serde_json::to_string(&manifest).unwrap();

        {
            let mut g = rt.inner.lock().unwrap();
            let t = make_test_task(
                &pid,
                &dir,
                "TASK-TRAP1",
                1,
                1,
                "Nối Rust sidecar OmniVoice",
                TaskState::Completed,
                true,
                targets.iter().map(|s| s.as_str()).collect(),
                vec![],
                digest_json,
            );
            g.orchestration.tasks.push(t);
            g.orchestration.control.active_task_id = "TASK-TRAP1".into();
            g.sync_orchestration_snapshot();
        }

        // Probe must:
        // - exclude `src/ghost_mm.ts` (matches HEAD!),
        // - exclude `.future/proto.rs` (gitignored!),
        // - exclude all 25 `target/` & `__pycache__` files,
        // - include `Cargo.toml`, sibling `Cargo.lock`, and `src/main.rs`,
        // - surface `**/target/` & `__pycache__/` in `suggested_ignore_rules`!
        invalidate_commit_probe_cache();
        let dto1 = project_dto(&rt);
        let cs1 = dto1.workflows.original_steps[0]
            .commit_suggestion
            .as_ref()
            .expect("commit suggestion must exist");
        assert_eq!(
            cs1.designated_files,
            vec![
                "src/sidecar/Cargo.lock".to_string(),
                "src/sidecar/Cargo.toml".to_string(),
                "src/sidecar/src/main.rs".to_string(),
            ]
        );
        assert!(cs1.suggested_ignore_rules.contains(&"**/target/".to_string()));
        assert!(cs1.suggested_ignore_rules.contains(&"__pycache__/".to_string()));

        // 1-click `.gitignore` hygiene updates `.gitignore` AND heals ghost `MM` on `src/ghost_mm.ts`!
        let ig_msg = rt
            .streamlined_apply_gitignore_suggestions("TASK-TRAP1")
            .expect("apply gitignore suggestions");
        assert!(ig_msg.contains(".gitignore"));
        let gi_after = std::fs::read_to_string(dir.join(".gitignore")).unwrap();
        assert!(gi_after.contains("**/target/"));
        assert!(gi_after.contains("__pycache__/"));
        let dto_after_ig = project_dto(&rt);
        let cs_after_ig = dto_after_ig.workflows.original_steps[0]
            .commit_suggestion
            .as_ref()
            .expect("commit card remains for 3 real sidecar files");
        assert!(
            cs_after_ig.suggested_ignore_rules.is_empty(),
            "After applying .gitignore, junk suggestion must clear immediately! got: {:?}",
            cs_after_ig.suggested_ignore_rules
        );

        // Install a failing `pre-commit` hook that prints TypeScript error to STDOUT with ANSI colors!
        let hook_path = dir.join(".git/hooks/pre-commit");
        std::fs::write(
            &hook_path,
            "#!/bin/sh\nprintf '\\033[31msrc/sidecar/TtsPanel.tsx:42:9 - error TS2322: Type string is not assignable to number.\\033[0m\\n'\necho 'husky - pre-commit script failed (code 1)' >&2\nexit 1\n",
        )
        .unwrap();

        rt.seed_luna_available_for_test();
        let err = rt
            .streamlined_execute_designated_commit("TASK-TRAP1", None)
            .expect_err("failing pre-commit hook must fail commit cleanly");
        assert!(
            err.contains("error TS2322"),
            "stdout TypeScript error from pre-commit hook must be captured! got: {}",
            err
        );
        assert!(!err.contains("\x1b["), "ANSI escape codes must be stripped!");

        // Persistent `commit_error` MUST be visible on `commit_suggestion` DTO!
        let dto_err = project_dto(&rt);
        let cs_err = dto_err.workflows.original_steps[0]
            .commit_suggestion
            .as_ref()
            .expect("commit card must remain visible with persistent error");
        assert!(cs_err.commit_error.contains("error TS2322"));

        // Remove failing hook -> retry commit -> succeeds, clears `commit_error`, commits ONLY the 3 real sidecar files!
        std::fs::remove_file(&hook_path).unwrap();
        let sha = rt
            .streamlined_execute_designated_commit("TASK-TRAP1", None)
            .expect("retry after fixing pre-commit must succeed");
        assert!(sha.len() >= 7);

        let committed = git_run_test(&dir, &["show", "--pretty=", "--name-only", "HEAD"]);
        let mut c_lines: Vec<&str> = committed
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        c_lines.sort();
        assert_eq!(
            c_lines,
            vec![
                "src/sidecar/Cargo.lock",
                "src/sidecar/Cargo.toml",
                "src/sidecar/src/main.rs",
            ]
        );

        let dto_ok = project_dto(&rt);
        let cs_ok = dto_ok.workflows.original_steps[0]
            .commit_suggestion
            .as_ref()
            .expect("committed state shown");
        assert!(cs_ok.commit_error.is_empty());
        assert_eq!(cs_ok.committed_hash, sha);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_refresh_pc_state_sync_invalidates_caches_and_picks_up_external_disk_and_git_changes() {
        let (dir, rt, pid) = setup_streamlined_test("pc_refresh");
        git_run_test(&dir, &["init"]);
        git_run_test(&dir, &["config", "user.email", "bridge-test@local"]);
        git_run_test(&dir, &["config", "user.name", "Bridge Refresh Test"]);

        std::fs::write(dir.join(".gitignore"), "state.sqlite*\n").unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        let app_file = dir.join("src/app.ts");
        let ghost_file = dir.join("src/ghost.ts");
        std::fs::write(&app_file, "export const count = 1;\n").unwrap();
        std::fs::write(&ghost_file, "export const ghost = 1;\n").unwrap();
        git_run_test(&dir, &["add", "."]);
        git_run_test(&dir, &["commit", "-m", "initial commit"]);

        // Create a ghost `MM` entry on `src/ghost.ts` before refresh (`index != HEAD`, working tree == `HEAD`)
        std::fs::write(&ghost_file, "export const ghost = 999;\n").unwrap();
        git_run_test(&dir, &["add", "src/ghost.ts"]);
        std::fs::write(&ghost_file, "export const ghost = 1;\n").unwrap();

        let targets = vec!["src/app.ts".to_string()];
        let manifest = compute_target_files_digest_manifest(&dir.to_string_lossy(), &targets)
            .expect("digest manifest");
        let digest_json = serde_json::to_string(&manifest).unwrap();

        {
            let mut g = rt.inner.lock().unwrap();
            let t = make_test_task(
                &pid,
                &dir,
                "TASK-REF1",
                1,
                1,
                "Kiểm tra nút làm mới PC",
                TaskState::Completed,
                true,
                vec!["src/app.ts"],
                vec![],
                digest_json,
            );
            g.orchestration.tasks.push(t);
            g.orchestration.control.active_task_id = "TASK-REF1".into();
            g.sync_orchestration_snapshot();
        }

        let ws_str = dir.to_string_lossy().to_string();
        let epoch_before = crate::mobile_sync::dto::disk_sha_completed_epoch();
        let task_updated = rt.inner.lock().unwrap().orchestration.tasks[0].updated_at.clone();
        let old_marker = format!("{}|{}", task_updated, epoch_before);

        // First projection populates memoized disk-SHA & commit probe caches with clean state
        let dto_initial = project_dto(&rt);
        assert!(dto_initial.workflows.original_steps[0].counts_as_passed);
        assert!(!dto_initial.workflows.original_steps[0].needs_reverify);
        assert!(
            dto_initial.workflows.original_steps[0]
                .commit_suggestion
                .is_none(),
            "Initially src/app.ts matches HEAD so no commit suggestion should appear"
        );
        // Also ensure commit_probe_cache has an explicit entry for `old_marker`
        let (cached_before, _) =
            probe_designated_git_changes_cached(&ws_str, "TASK-REF1", &old_marker, &targets);
        assert!(cached_before.is_empty());

        // Externally modify `src/app.ts` WITHOUT touching `task.updated_at`
        std::fs::write(&app_file, "export const count = 2;\n").unwrap();

        // Commit probe cache still serves stale empty result before manual refresh
        let (cached_still_stale, _) =
            probe_designated_git_changes_cached(&ws_str, "TASK-REF1", &old_marker, &targets);
        assert!(
            cached_still_stale.is_empty(),
            "Memoized commit probe cache should remain warm until refresh_pc_state_sync runs"
        );

        // Trigger PC Refresh
        rt.refresh_pc_state_sync(&ws_str);

        let epoch_after = crate::mobile_sync::dto::disk_sha_completed_epoch();
        assert!(
            epoch_after > epoch_before,
            "refresh_pc_state_sync must bump disk_sha_completed_epoch"
        );

        let norm_ws = crate::governance::normalize_workspace_path(&ws_str);
        assert!(
            rt.snapshot().cached_fs.git_workspaces.contains(&norm_ws),
            "cached_fs.git_workspaces must contain normalized workspace path after refresh"
        );

        // 1. Commit probe cache was invalidated even with the exact old marker key
        let (probe_after_refresh, _) =
            probe_designated_git_changes_cached(&ws_str, "TASK-REF1", &old_marker, &targets);
        assert_eq!(probe_after_refresh, vec!["src/app.ts".to_string()]);

        // 2. Disk SHA cache was invalidated so the step honestly detects the external modification (`needs_reverify`)
        let dto_refreshed = project_dto(&rt);
        assert!(
            dto_refreshed.workflows.original_steps[0].needs_reverify,
            "After refresh_pc_state_sync, external edit on verified target must flip needs_reverify = true"
        );

        // 3. Ghost `MM` index entry on `src/ghost.ts` was healed (not falsely staged)
        let staged = git_run_test(&dir, &["diff", "--cached", "--name-only"]);
        assert!(
            staged.trim().is_empty(),
            "Ghost MM staged entry must be healed on refresh, got: {}",
            staged
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_partial_2_of_4_workflow_header_status_and_pending_step_start() {
        let (dir, rt, pid) = setup_streamlined_test("partial_2_of_4_start");
        let f1 = dir.join("s1.ts");
        let f2 = dir.join("s2.ts");
        std::fs::write(&f1, "export const s1 = 1;\n").unwrap();
        std::fs::write(&f2, "export const s2 = 2;\n").unwrap();
        let d1 = serde_json::to_string(
            &compute_target_files_digest_manifest(&dir.to_string_lossy(), &["s1.ts".into()])
                .unwrap(),
        )
        .unwrap();
        let d2 = serde_json::to_string(
            &compute_target_files_digest_manifest(&dir.to_string_lossy(), &["s2.ts".into()])
                .unwrap(),
        )
        .unwrap();

        {
            let mut g = rt.inner.lock().unwrap();
            let mut t1 = make_test_task(
                &pid,
                &dir,
                "TASK-8AD5DC",
                1,
                4,
                "Xác minh danh mục App Voice",
                TaskState::Accepted,
                false,
                vec!["s1.ts"],
                vec![],
                d1,
            );
            t1.technical_accepted = true;
            let mut t2 = make_test_task(
                &pid,
                &dir,
                "TASK-EE55AA",
                2,
                4,
                "Nối Rust sidecar OmniVoice",
                TaskState::Completed,
                true,
                vec!["s2.ts"],
                vec!["TASK-8AD5DC"],
                d2,
            );
            t2.technical_accepted = true;
            let t3 = make_test_task(
                &pid,
                &dir,
                "TASK-4E2301",
                3,
                4,
                "Thay dropdown chọn giọng trong panel TTS",
                TaskState::Ready,
                false,
                vec!["s3.ts"],
                vec!["TASK-EE55AA"],
                String::new(),
            );
            let t4 = make_test_task(
                &pid,
                &dir,
                "TASK-B77C2B",
                4,
                4,
                "Gỡ CapCut TTS và xác minh bản đóng gói",
                TaskState::Ready,
                false,
                vec!["s4.ts"],
                vec!["TASK-4E2301"],
                String::new(),
            );
            g.orchestration.tasks = vec![t1, t2, t3, t4];
            g.orchestration.operations = vec![
                make_test_op(
                    "OP-4E2301-01",
                    "TASK-4E2301",
                    SlotId::Neon,
                    OperationKind::ImplementChange,
                    OperationState::Queued,
                    "",
                    "",
                ),
                make_test_op(
                    "OP-B77C2B-01",
                    "TASK-B77C2B",
                    SlotId::Neon,
                    OperationKind::ImplementChange,
                    OperationState::Queued,
                    "",
                    "",
                ),
            ];
            g.orchestration.control.active_task_id = "TASK-EE55AA".into();
            g.orchestration.control.execution_mode = ExecutionMode::ManualTaskExecution;
            g.sync_orchestration_snapshot();
        }

        let dto = project_dto(&rt);
        let wf = &dto.workflows;
        assert_ne!(
            wf.active_task_state_label, "Đã nghiệm thu",
            "Partial 2/4 workflow must NOT display 'Đã nghiệm thu' on header!"
        );
        assert_eq!(wf.active_task_state_label, "Chờ chạy Bước 3");
        assert_eq!(wf.active_task_state_tone, "blue");
        assert!(!wf.user_accepted);
        assert!(wf.can_run_primary, "Top-bar Run button must be enabled to start Step 3!");
        assert_eq!(wf.run_button_label, "▶ Chạy Bước 3");
        assert_eq!(wf.original_steps.len(), 4);
        assert!(wf.original_steps[2].can_start_step, "Step 3 must be startable!");
        assert!(!wf.original_steps[3].can_start_step, "Step 4 must stay blocked on Step 3!");

        // Starting Step 4 before Step 3 fails closed with clear Vietnamese message
        let err4 = rt
            .streamlined_start_step("TASK-B77C2B", false)
            .expect_err("Step 4 must not start before Step 3");
        assert_eq!(err4, "Cần hoàn tất Bước 3 trước khi bắt đầu Bước 4.");

        // Starting Step 3 succeeds, moves active_task_id -> TASK-4E2301, and grants write scope!
        let ok3 = rt
            .streamlined_start_step("TASK-4E2301", false)
            .expect("Step 3 must start cleanly");
        assert!(ok3.contains("Bước 3"));
        let snap_after = rt.snapshot();
        assert_eq!(snap_after.orchestration.control.active_task_id, "TASK-4E2301");
        assert!(snap_after.governance.approvals.iter().any(|ap| {
            ap.is_active_grant()
                && ap.action_kind == "write_workspace_source"
                && ap.task_id == "TASK-4E2301"
        }));

        // Mobile hub task card must also NOT report `user_accepted == true` or "Đã nghiệm thu"
        let dto_after = project_dto(&rt);
        assert!(
            dto_after
                .workflows
                .tasks
                .iter()
                .all(|t| t.state_label != "Đã nghiệm thu" && !t.user_accepted),
            "No pending multi-step workflow hub card should show 'Đã nghiệm thu'"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_gitignore_already_covers_target_never_shows_false_junk_card() {
        let (dir, rt, pid) = setup_streamlined_test("gitignore_already_covered");
        git_run_test(&dir, &["init"]);
        git_run_test(&dir, &["config", "user.email", "bridge-test@local"]);
        git_run_test(&dir, &["config", "user.name", "Bridge Ignore Test"]);

        std::fs::write(dir.join(".gitignore"), "state.sqlite*\n**/target/\n__pycache__/\n").unwrap();
        std::fs::create_dir_all(dir.join("src/main/tts/omnivoice-sidecar/src")).unwrap();
        std::fs::create_dir_all(dir.join("src/main/tts/omnivoice-sidecar/target/debug/deps")).unwrap();
        std::fs::write(
            dir.join("src/main/tts/omnivoice-sidecar/Cargo.toml"),
            "[package]\nname = \"omni\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("src/main/tts/omnivoice-sidecar/src/main.rs"),
            "fn main() {}\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("src/main/tts/omnivoice-sidecar/target/debug/deps/libomni.rlib"),
            b"junk",
        )
        .unwrap();
        git_run_test(&dir, &["add", ".gitignore", "src/main/tts/omnivoice-sidecar/Cargo.toml", "src/main/tts/omnivoice-sidecar/src/main.rs"]);
        git_run_test(&dir, &["commit", "-m", "init"]);

        let manifest = compute_target_files_digest_manifest(
            &dir.to_string_lossy(),
            &["src/main/tts/omnivoice-sidecar/src/main.rs".into()],
        )
        .unwrap();
        let digest_json = serde_json::to_string(&manifest).unwrap();
        {
            let mut g = rt.inner.lock().unwrap();
            let t = make_test_task(
                &pid,
                &dir,
                "TASK-IGN-OK",
                1,
                1,
                "Sidecar sạch",
                TaskState::Completed,
                true,
                vec!["src/main/tts/omnivoice-sidecar/src/main.rs"],
                vec![],
                digest_json,
            );
            g.orchestration.tasks.push(t);
            g.orchestration.control.active_task_id = "TASK-IGN-OK".into();
            g.sync_orchestration_snapshot();
        }

        refresh_workspace_git_snapshot_now(&dir.to_string_lossy());
        let dto = project_dto(&rt);
        assert!(
            dto.workflows.original_steps[0].commit_suggestion.is_none(),
            "When **/target/ is already in .gitignore and target files match HEAD, NO orange gitignore card should appear! got: {:?}",
            dto.workflows.original_steps[0].commit_suggestion
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_mobile_sync_streamlined_gitignore_then_commit_monotonic_revisions_and_error_state() {
        let (dir, rt, pid) = setup_streamlined_test("mobile_sync_sl_revs");
        git_run_test(&dir, &["init"]);
        git_run_test(&dir, &["config", "user.email", "bridge-test@local"]);
        git_run_test(&dir, &["config", "user.name", "Bridge Mobile Test"]);

        std::fs::write(dir.join(".gitignore"), "state.sqlite*\n").unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.ts"), "export const a = 1;\n").unwrap();
        git_run_test(&dir, &["add", "."]);
        git_run_test(&dir, &["commit", "-m", "init"]);

        // Add untracked junk dir and modify target file
        std::fs::create_dir_all(dir.join("src/__pycache__")).unwrap();
        std::fs::write(dir.join("src/__pycache__/x.pyc"), b"pyc").unwrap();
        std::fs::write(dir.join("src/a.ts"), "export const a = 2;\n").unwrap();

        let d1 = serde_json::to_string(
            &compute_target_files_digest_manifest(&dir.to_string_lossy(), &["src/a.ts".into()])
                .unwrap(),
        )
        .unwrap();
        {
            let mut g = rt.inner.lock().unwrap();
            let t1 = make_test_task(
                &pid,
                &dir,
                "TASK-MS1",
                1,
                2,
                "Hoàn tất bước 1",
                TaskState::Completed,
                true,
                vec!["src/a.ts"],
                vec![],
                d1,
            );
            let t2 = make_test_task(
                &pid,
                &dir,
                "TASK-MS2",
                2,
                2,
                "Bước 2 đang chờ",
                TaskState::Ready,
                false,
                vec!["src/b.ts"],
                vec!["TASK-MS1"],
                String::new(),
            );
            g.orchestration.tasks = vec![t1, t2];
            g.orchestration.operations = vec![make_test_op(
                "OP-MS2-01",
                "TASK-MS2",
                SlotId::Neon,
                OperationKind::ImplementChange,
                OperationState::Queued,
                "",
                "",
            )];
            g.orchestration.control.active_task_id = "TASK-MS1".into();
            g.sync_orchestration_snapshot();
        }

        let db_path = dir.join("state.sqlite").to_string_lossy().to_string();
        let ctrl = crate::mobile_sync::MobileSyncController::new(
            Arc::clone(&rt),
            rt.store.clone(),
            db_path,
        );

        rt.seed_luna_available_for_test();
        let rev0 = rt.store.v31_get_domain_revision("workflow").unwrap_or(1);
        let r1 = ctrl.execute_mobile_command(
            "dev-test",
            "cmd-ig-1",
            "streamlined_apply_gitignore",
            &serde_json::json!({
                "task_id": "TASK-MS1",
                "expected_revision": rev0
            }),
        );
        assert!(r1.ok, "apply_gitignore failed: {:?}", r1.error);
        let st1 = r1.state.as_ref().expect("inline state returned");
        let rev1 = *st1.domain_revisions.get("workflow").unwrap_or(&0);
        assert!(rev1 > rev0, "workflow revision must advance monotonically");
        assert!(st1.workflows.original_steps[0]
            .commit_suggestion
            .as_ref()
            .is_some_and(|cs| cs.suggested_ignore_rules.is_empty()));

        // Immediately invoke streamlined_luna_commit using rev1 -> NO spurious REVISION_CONFLICT!
        let r2 = ctrl.execute_mobile_command(
            "dev-test",
            "cmd-cmt-1",
            "streamlined_luna_commit",
            &serde_json::json!({
                "task_id": "TASK-MS1",
                "expected_revision": rev1
            }),
        );
        assert!(r2.ok, "luna_commit failed: {:?}", r2.error);
        let st2 = r2.state.as_ref().expect("inline state returned");
        let rev2 = *st2.domain_revisions.get("workflow").unwrap_or(&0);
        assert!(rev2 > rev1);
        assert!(r2.seq_id > r1.seq_id, "seq_id must advance monotonically");

        // Error case: committing a non-existent task returns inline state with commit_error
        let r_err = ctrl.execute_mobile_command(
            "dev-test",
            "cmd-cmt-err",
            "streamlined_luna_commit",
            &serde_json::json!({
                "task_id": "TASK-MS2",
                "expected_revision": rev2
            }),
        );
        assert!(!r_err.ok);
        assert!(
            r_err.state.is_some(),
            "Failed streamlined command must still include inline state carrying persistent commit_error"
        );
        let st_err = r_err.state.as_ref().unwrap();
        assert!(
            st_err.workflows.original_steps[1].commit_suggestion.is_none(),
            "Uncompleted step should still not leak commit card"
        );

        // Start pending Step 2 via mobile command using latest revision
        let rev_after_err = *st_err.domain_revisions.get("workflow").unwrap_or(&rev2);
        let r3 = ctrl.execute_mobile_command(
            "dev-test",
            "cmd-start-2",
            "streamlined_start_step",
            &serde_json::json!({
                "task_id": "TASK-MS2",
                "spawn_live_turn": false,
                "expected_revision": rev_after_err
            }),
        );
        assert!(r3.ok, "mobile streamlined_start_step failed: {:?}", r3.error);
        let st3 = r3.state.as_ref().unwrap();
        assert_eq!(st3.workflows.active_task_id, "TASK-MS2");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_hardening_auto_advance_grants_before_hg07_and_review_only_blocks_start() {
        let (dir, rt, pid) = setup_streamlined_test("hardening_adv_ro");
        let ws = dir.to_string_lossy().to_string();
        let d1 = serde_json::to_string(
            &compute_target_files_digest_manifest(&ws, &["src/a.ts".into()]).unwrap_or_default(),
        )
        .unwrap();
        {
            let mut g = rt.inner.lock().unwrap();
            let t1 = make_test_task(
                &pid,
                &dir,
                "TASK-RO1",
                1,
                2,
                "Bước 1 đã xong",
                TaskState::Accepted,
                false,
                vec!["src/a.ts"],
                vec![],
                d1,
            );
            let t2 = make_test_task(
                &pid,
                &dir,
                "TASK-RO2",
                2,
                2,
                "Bước 2 chưa có quyền ghi",
                TaskState::Ready,
                false,
                vec!["src/b.ts"],
                vec!["TASK-RO1"],
                String::new(),
            );
            g.orchestration.tasks = vec![t1, t2];
            g.orchestration.operations = vec![make_test_op(
                "OP-RO2-01",
                "TASK-RO2",
                SlotId::Neon,
                OperationKind::ImplementChange,
                OperationState::Queued,
                "",
                "",
            )];
            g.orchestration.control.active_task_id = "TASK-RO1".into();
            g.orchestration.control.execution_mode = ExecutionMode::ReviewOnly;
            g.sync_orchestration_snapshot();

            // ReviewOnly must gate can_start_step to false
            let snap = g.snapshot.clone();
            let proj_refs: Vec<&OrchestratedTask> = g.orchestration.tasks.iter().collect();
            let wf_proj = crate::mobile_sync::dto::project_shared_workflow_group(
                &snap,
                &proj_refs,
                g.orchestration.task("TASK-RO2"),
                false,
                true,
            );
            assert_eq!(wf_proj.steps.len(), 2);
            assert!(!wf_proj.steps[1].can_start_step, "ReviewOnly must disable can_start_step");

            // Ensure write grant helper creates task-scoped grant BEFORE HG-07 check
            let granted = super::RuntimeManager::ensure_task_write_grant_locked(&mut g, "TASK-RO2");
            assert!(granted.is_some(), "Missing write grant on TASK-RO2 must be created");
            let has_active_grant = g.governance.snapshot().approvals.iter().any(|ap| {
                ap.is_active_grant()
                    && ap.action_kind == "write_workspace_source"
                    && ap.task_id == "TASK-RO2"
            });
            assert!(has_active_grant);
            // Calling again is idempotent
            assert!(super::RuntimeManager::ensure_task_write_grant_locked(&mut g, "TASK-RO2").is_none());
        }

        // streamlined_start_step must reject ReviewOnly explicitly
        let err = rt
            .streamlined_start_step("TASK-RO2", false)
            .expect_err("ReviewOnly must reject streamlined_start_step");
        assert!(err.contains("Chỉ xem xét"), "unexpected err: {}", err);

        // Switch to SelectedTaskExecution and verify auto-advance picks TASK-RO2 with grant present
        {
            let mut g = rt.inner.lock().unwrap();
            g.orchestration.control.execution_mode = ExecutionMode::SelectedTaskExecution;
            g.orchestration.control.manual_pause_active = false;
            g.orchestration.control.control_state = OrchestrationControlState::Idle;
            g.snapshot.slot_mut(SlotId::Neon).connection_state = SlotConnectionState::Connected;
            g.snapshot.slot_mut(SlotId::Neon).operation_state = SlotOperationState::Idle;
            g.sync_governance_snapshot();
            g.sync_orchestration_snapshot();
        }
        {
            let g = rt.inner.lock().unwrap();
            let slot_states = g.slot_gate_states();
            let picked = g.orchestration.select_next_eligible_operation(
                &g.governance,
                &slot_states,
                &g.snapshot.budgets,
                Some("TASK-RO2"),
                true,
            );
            assert!(
                picked.is_ok(),
                "HG-07 must succeed after ensure_task_write_grant_locked: {:?}",
                picked.err()
            );
            assert_eq!(picked.unwrap(), "OP-RO2-01");
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_hardening_group_commit_records_all_steps_and_dismiss_empty_task_fallback() {
        let (dir, rt, pid) = setup_streamlined_test("hardening_grp_cmt");
        git_run_test(&dir, &["init"]);
        git_run_test(&dir, &["config", "user.email", "bridge-test@local"]);
        git_run_test(&dir, &["config", "user.name", "Bridge Hardening"]);

        std::fs::write(dir.join(".gitignore"), "state.sqlite*\n").unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/a.ts"), "export const a = 1;\n").unwrap();
        std::fs::write(dir.join("src/b.ts"), "export const b = 1;\n").unwrap();
        git_run_test(&dir, &["add", "."]);
        git_run_test(&dir, &["commit", "-m", "init"]);

        std::fs::write(dir.join("src/a.ts"), "export const a = 2; // changed\n").unwrap();
        std::fs::write(dir.join("src/b.ts"), "export const b = 2; // changed\n").unwrap();

        let d1 = serde_json::to_string(
            &compute_target_files_digest_manifest(&dir.to_string_lossy(), &["src/a.ts".into()])
                .unwrap(),
        )
        .unwrap();
        let d2 = serde_json::to_string(
            &compute_target_files_digest_manifest(&dir.to_string_lossy(), &["src/b.ts".into()])
                .unwrap(),
        )
        .unwrap();
        {
            let mut g = rt.inner.lock().unwrap();
            let t1 = make_test_task(
                &pid,
                &dir,
                "TASK-GC1",
                1,
                2,
                "Hoàn tất phần A",
                TaskState::Completed,
                true,
                vec!["src/a.ts"],
                vec![],
                d1,
            );
            let t2 = make_test_task(
                &pid,
                &dir,
                "TASK-GC2",
                2,
                2,
                "Hoàn tất phần B",
                TaskState::Completed,
                true,
                vec!["src/b.ts"],
                vec!["TASK-GC1"],
                d2,
            );
            g.orchestration.tasks = vec![t1, t2];
            g.orchestration.control.active_task_id = "TASK-GC2".into();
            g.sync_orchestration_snapshot();
        }

        rt.seed_luna_available_for_test();
        let sha = rt
            .streamlined_execute_designated_commit("TASK-GC1", None)
            .expect("group commit should succeed");
        {
            let g = rt.inner.lock().unwrap();
            assert_eq!(
                g.snapshot.streamlined.committed_hashes.get("TASK-GC1"),
                Some(&sha),
                "step 1 must record group commit sha"
            );
            assert_eq!(
                g.snapshot.streamlined.committed_hashes.get("TASK-GC2"),
                Some(&sha),
                "step 2 must also record group commit sha when all_group_done"
            );
            assert_eq!(
                g.snapshot.v31.code_preservation.get("TASK-GC1"),
                Some(&crate::orchestration::v31_hardening::CodePreservationStatus::Committed)
            );
            assert_eq!(
                g.snapshot.v31.code_preservation.get("TASK-GC2"),
                Some(&crate::orchestration::v31_hardening::CodePreservationStatus::Committed)
            );
        }

        // Empty task_id in dismiss must fall back to active_task_id, NEVER inserting ""
        rt.streamlined_dismiss_commit_suggestion("");
        {
            let g = rt.inner.lock().unwrap();
            assert!(!g.snapshot.streamlined.dismissed_commits.contains(""));
            assert!(g.snapshot.streamlined.dismissed_commits.contains("TASK-GC2"));
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_hardening_mobile_409_no_seq_bump_and_returns_current_revision() {
        let (dir, rt, pid) = setup_streamlined_test("hardening_409_seq");
        {
            let mut g = rt.inner.lock().unwrap();
            let t1 = make_test_task(
                &pid,
                &dir,
                "TASK-409A",
                1,
                1,
                "Task kiểm tra 409",
                TaskState::Ready,
                false,
                vec!["src/a.ts"],
                vec![],
                String::new(),
            );
            g.orchestration.tasks = vec![t1];
            g.orchestration.control.active_task_id = "TASK-409A".into();
            g.sync_orchestration_snapshot();
        }

        let db_path = dir.join("state.sqlite").to_string_lossy().to_string();
        let ctrl = crate::mobile_sync::MobileSyncController::new(
            Arc::clone(&rt),
            rt.store.clone(),
            db_path,
        );

        rt.seed_luna_available_for_test();
        let rev0 = rt.store.v31_get_domain_revision("workflow").unwrap_or(1);
        // Perform one valid command to establish baseline seq_id and rev1
        let r_ok = ctrl.execute_mobile_command(
            "dev-test",
            "cmd-409-base",
            "streamlined_dismiss_commit",
            &serde_json::json!({
                "task_id": "TASK-409A",
                "expected_revision": rev0
            }),
        );
        assert!(r_ok.ok, "baseline command failed: {:?}", r_ok.error);
        let seq_before = r_ok.seq_id;
        let rev1 = *r_ok
            .state
            .as_ref()
            .unwrap()
            .domain_revisions
            .get("workflow")
            .unwrap_or(&0);
        assert!(rev1 > rev0);

        // Stale expected_revision must return REVISION_CONFLICT WITHOUT bumping seq_id
        let r_409 = ctrl.execute_mobile_command(
            "dev-test",
            "cmd-409-stale",
            "streamlined_dismiss_commit",
            &serde_json::json!({
                "task_id": "TASK-409A",
                "expected_revision": rev0
            }),
        );
        assert!(!r_409.ok);
        assert_eq!(
            r_409.seq_id, seq_before,
            "409 REVISION_CONFLICT must NOT bump seq_id"
        );
        let data = r_409.data.as_ref().expect("409 conflict data");
        assert_eq!(data.get("code").and_then(|v| v.as_str()), Some("REVISION_CONFLICT"));
        assert_eq!(
            data.get("current_revision").and_then(|v| v.as_u64()),
            Some(rev1)
        );
        let st_409 = r_409.state.as_ref().expect("409 must include inline state");
        assert_eq!(st_409.domain_revisions.get("workflow"), Some(&rev1));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_commit_tracked_file_inside_gitignored_dir_succeeds_without_staging_untracked_siblings() {
        let (dir, rt, pid) = setup_streamlined_test("tracked_in_gitignored_dir");
        git_run_test(&dir, &["init"]);
        git_run_test(&dir, &["config", "user.email", "bridge-test@local"]);
        git_run_test(&dir, &["config", "user.name", "Bridge Luna Test"]);

        std::fs::create_dir_all(dir.join("scripts")).unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("notes")).unwrap();
        std::fs::write(
            dir.join("scripts/check-windows-package-resources.mjs"),
            "export const ok = true;\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("scripts/check-windows-package-resources.test.mjs"),
            "export const testV = 1;\n",
        )
        .unwrap();
        std::fs::write(dir.join("src/feature.ts"), "export const f = 1;\n").unwrap();
        std::fs::write(dir.join("notes/personal.md"), "draft v1\n").unwrap();
        git_run_test(&dir, &["add", "."]);
        git_run_test(&dir, &["commit", "-m", "initial commit"]);

        // Mirror auto-vidisub `.gitignore` rule `/scripts/`
        std::fs::write(dir.join(".gitignore"), "state.sqlite*\n/scripts/\n").unwrap();
        git_run_test(&dir, &["add", ".gitignore"]);
        git_run_test(&dir, &["commit", "-m", "ignore scripts dir"]);

        // Modify tracked file inside `/scripts/`, create untracked ignored sibling, and edit `src/feature.ts`
        std::fs::write(
            dir.join("scripts/check-windows-package-resources.test.mjs"),
            "export const testV = 2;\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("scripts/untracked-gpu-pack.mjs"),
            "export const shouldStayIgnored = true;\n",
        )
        .unwrap();
        std::fs::write(dir.join("src/feature.ts"), "export const f = 2;\n").unwrap();

        let targets = vec![
            "scripts/check-windows-package-resources.test.mjs".to_string(),
            "scripts/untracked-gpu-pack.mjs".to_string(),
            "src/feature.ts".to_string(),
        ];
        let manifest = compute_target_files_digest_manifest(
            &dir.to_string_lossy(),
            &[
                "scripts/check-windows-package-resources.test.mjs".to_string(),
                "src/feature.ts".to_string(),
            ],
        )
        .unwrap();
        let digest_json = serde_json::to_string(&manifest).unwrap();

        {
            let mut g = rt.inner.lock().unwrap();
            let t = make_test_task(
                &pid,
                &dir,
                "TASK-IGN1",
                1,
                1,
                "Cập nhật kiểm thử scripts",
                TaskState::Completed,
                true,
                targets.iter().map(|s| s.as_str()).collect(),
                vec![],
                digest_json,
            );
            g.orchestration.tasks.push(t);
            g.orchestration.control.active_task_id = "TASK-IGN1".into();
            g.sync_orchestration_snapshot();
        }

        // Case 1: `!has_unrelated_staged` fast path
        rt.seed_luna_available_for_test();
        let sha1 = rt
            .streamlined_execute_designated_commit("TASK-IGN1", Some("fix: tracked script test".into()))
            .expect("tracked file inside /scripts/ must commit cleanly via git add -u");
        assert_eq!(sha1, git_run_test(&dir, &["rev-parse", "HEAD"]));
        let committed1 = git_run_test(&dir, &["show", "--pretty=", "--name-only", "HEAD"]);
        let mut c1_lines: Vec<&str> = committed1
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        c1_lines.sort();
        assert_eq!(
            c1_lines,
            vec![
                "scripts/check-windows-package-resources.test.mjs",
                "src/feature.ts",
            ]
        );
        assert!(dir.join("scripts/untracked-gpu-pack.mjs").exists());

        // Case 2: `has_unrelated_staged` isolated `tmp_index` path
        std::fs::write(dir.join("notes/personal.md"), "my staged personal note\n").unwrap();
        git_run_test(&dir, &["add", "notes/personal.md"]);
        std::fs::write(
            dir.join("scripts/check-windows-package-resources.test.mjs"),
            "export const testV = 3;\n",
        )
        .unwrap();

        let sha2 = execute_selective_designated_git_commit(
            &dir,
            &[
                "scripts/check-windows-package-resources.test.mjs".to_string(),
                "scripts/untracked-gpu-pack.mjs".to_string(),
            ],
            "fix: update tracked test in ignored scripts dir",
        )
        .expect("isolated tmp_index path must commit tracked file inside /scripts/ via git add -u");
        assert_eq!(sha2, git_run_test(&dir, &["rev-parse", "HEAD"]));
        let committed2 = git_run_test(&dir, &["show", "--pretty=", "--name-only", "HEAD"]);
        assert_eq!(
            committed2.trim(),
            "scripts/check-windows-package-resources.test.mjs"
        );
        // Unrelated user-staged file remains staged!
        let remaining_staged = git_run_test(&dir, &["diff", "--cached", "--name-only"]);
        assert_eq!(remaining_staged.trim(), "notes/personal.md");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_commit_failure_rolls_back_git_index_atomically_preserving_working_tree_and_user_staged() {
        let (dir, _rt, _pid) = setup_streamlined_test("atomic_index_rollback");
        git_run_test(&dir, &["init"]);
        git_run_test(&dir, &["config", "user.email", "bridge-test@local"]);
        git_run_test(&dir, &["config", "user.name", "Bridge Luna Test"]);

        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join("notes")).unwrap();
        std::fs::write(dir.join("src/a.ts"), "export const a = 1;\n").unwrap();
        std::fs::write(dir.join("src/b.ts"), "export const b = 1;\n").unwrap();
        std::fs::write(dir.join("notes/user_staged.md"), "note v1\n").unwrap();
        git_run_test(&dir, &["add", "."]);
        git_run_test(&dir, &["commit", "-m", "initial commit"]);

        // Make unstaged edit + new untracked file (do NOT touch working tree on rollback!)
        std::fs::write(dir.join("src/a.ts"), "export const a = 2; // changed\n").unwrap();
        std::fs::write(dir.join("src/b.ts"), "export const b = 2; // changed\n").unwrap();
        std::fs::write(dir.join("src/new_c.ts"), "export const c = 1;\n").unwrap();

        let head_before = git_run_test(&dir, &["rev-parse", "HEAD"]);
        let index_path = dir.join(".git/index");

        // Subcase A: `!has_unrelated_staged` fast path where pre-commit hook mutates index and exits 1
        let clean_index_bytes = std::fs::read(&index_path).unwrap();
        let hook_path = dir.join(".git/hooks/pre-commit");
        std::fs::write(
            &hook_path,
            "#!/bin/sh\ngit add src/b.ts\necho 'pre-commit failed intentionally' >&2\nexit 1\n",
        )
        .unwrap();

        let err_a = execute_selective_designated_git_commit(
            &dir,
            &["src/a.ts".to_string(), "src/new_c.ts".to_string()],
            "feat: should rollback cleanly",
        )
        .expect_err("failing pre-commit hook must return Err");
        assert!(err_a.contains("pre-commit failed intentionally"));
        assert_eq!(
            git_run_test(&dir, &["diff", "--cached", "--name-only"]).trim(),
            "",
            "no designated or hook-touched file may remain staged after rollback"
        );
        assert_eq!(
            std::fs::read(&index_path).unwrap(),
            clean_index_bytes,
            ".git/index must be restored byte-for-byte after fast-path commit failure"
        );
        assert_eq!(git_run_test(&dir, &["rev-parse", "HEAD"]), head_before);
        // Working tree edits remain 100% intact!
        assert_eq!(
            std::fs::read_to_string(dir.join("src/a.ts")).unwrap(),
            "export const a = 2; // changed\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("src/new_c.ts")).unwrap(),
            "export const c = 1;\n"
        );

        // Subcase B: `has_unrelated_staged` isolated `tmp_index` path with failing pre-commit hook
        std::fs::write(dir.join("notes/user_staged.md"), "user staged v2\n").unwrap();
        git_run_test(&dir, &["add", "notes/user_staged.md"]);
        let user_staged_index_bytes = std::fs::read(&index_path).unwrap();

        let err_b = execute_selective_designated_git_commit(
            &dir,
            &["src/a.ts".to_string(), "src/new_c.ts".to_string()],
            "feat: should rollback preserving user staged",
        )
        .expect_err("failing pre-commit hook must return Err on isolated index path");
        assert!(err_b.contains("pre-commit failed intentionally"));
        assert_eq!(
            std::fs::read(&index_path).unwrap(),
            user_staged_index_bytes,
            ".git/index must be restored byte-for-byte preserving user staged entries"
        );
        assert_eq!(
            git_run_test(&dir, &["diff", "--cached", "--name-only"]).trim(),
            "notes/user_staged.md"
        );

        // Remove failing hook -> retry succeeds and commits ONLY `src/a.ts` + `src/new_c.ts`
        std::fs::remove_file(&hook_path).unwrap();
        let sha_ok = execute_selective_designated_git_commit(
            &dir,
            &["src/a.ts".to_string(), "src/new_c.ts".to_string()],
            "feat: commit after fixing hook",
        )
        .expect("retry after removing failing hook must succeed");
        assert_eq!(sha_ok, git_run_test(&dir, &["rev-parse", "HEAD"]));
        let committed = git_run_test(&dir, &["show", "--pretty=", "--name-only", "HEAD"]);
        let mut c_lines: Vec<&str> = committed
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        c_lines.sort();
        assert_eq!(c_lines, vec!["src/a.ts", "src/new_c.ts"]);
        assert_eq!(
            git_run_test(&dir, &["diff", "--cached", "--name-only"]).trim(),
            "notes/user_staged.md"
        );
        assert_eq!(
            std::fs::read_to_string(dir.join("src/b.ts")).unwrap(),
            "export const b = 2; // changed\n"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_safe_single_file_delete_flowcard_approval_trash_backup_and_luna_commit() {
        use crate::adapters::agy::{
            evaluate_agy_permission_request_tiered, AcpTier1PermissionDecision,
            NativeTurnPermissionPolicy,
        };
        use serde_json::json;

        let (dir, rt, pid) = setup_streamlined_test("safe_single_file_delete");
        git_run_test(&dir, &["init"]);
        git_run_test(&dir, &["config", "user.email", "bridge-test@local"]);
        git_run_test(&dir, &["config", "user.name", "Bridge Luna Test"]);

        std::fs::create_dir_all(dir.join("src/legacy_dir")).unwrap();
        let legacy_file = dir.join("src/legacy_capcut.ts");
        let original_content = "export const legacyCapcut = true;\n";
        std::fs::write(&legacy_file, original_content).unwrap();
        std::fs::write(dir.join("src/legacy_dir/nested.ts"), "export const n = 1;\n").unwrap();
        std::fs::write(dir.join("src/keep.ts"), "export const keep = 1;\n").unwrap();
        git_run_test(&dir, &["add", "."]);
        git_run_test(&dir, &["commit", "-m", "initial commit"]);
        std::fs::write(dir.join(".env"), "SECRET=123\n").unwrap();

        let ws_str = dir.to_string_lossy().to_string();
        let dyn_grants = Arc::new(Mutex::new(DynamicTurnGrants::default()));
        let policy = NativeTurnPermissionPolicy::authorized_scoped_write(
            &ws_str,
            vec!["src/keep.ts".to_string()],
            "Neon delete test",
            true,
        )
        .with_orchestrated_escalation("TASK-DEL1", "OP-DEL1", true, Arc::clone(&dyn_grants));
        let opts = json!([
            { "optionId": "allow", "kind": "allow_once", "name": "Allow once" },
            { "optionId": "reject", "kind": "reject_once", "name": "Reject once" }
        ]);

        // 1. DA4 hard-blocks recursive delete, directory delete, and `.env` delete!
        let rec_dec = evaluate_agy_permission_request_tiered(
            "session/request_permission",
            &json!({
                "options": opts,
                "toolCall": {
                    "kind": "execute",
                    "title": "run_command",
                    "rawInput": { "CommandLine": "Remove-Item -Recurse src/legacy_dir" }
                }
            }),
            &policy,
        );
        assert!(matches!(rec_dec, AcpTier1PermissionDecision::Decline { hard_da4: true, .. }));

        let dir_dec = evaluate_agy_permission_request_tiered(
            "session/request_permission",
            &json!({
                "options": opts,
                "toolCall": {
                    "kind": "other",
                    "title": "delete_file",
                    "rawInput": { "TargetFile": "src/legacy_dir" }
                }
            }),
            &policy,
        );
        assert!(matches!(dir_dec, AcpTier1PermissionDecision::Decline { hard_da4: true, .. }));

        let env_dec = evaluate_agy_permission_request_tiered(
            "session/request_permission",
            &json!({
                "options": opts,
                "toolCall": {
                    "kind": "execute",
                    "title": "run_command",
                    "rawInput": { "CommandLine": "Remove-Item .env" }
                }
            }),
            &policy,
        );
        assert!(matches!(env_dec, AcpTier1PermissionDecision::Decline { hard_da4: true, .. }));

        // 2. Unapproved single-file delete (`delete_file` & `Remove-Item`) escalates to User DA3!
        let tool_esc = evaluate_agy_permission_request_tiered(
            "session/request_permission",
            &json!({
                "options": opts,
                "toolCall": {
                    "kind": "other",
                    "title": "delete_file",
                    "rawInput": { "TargetFile": "src/legacy_capcut.ts" }
                }
            }),
            &policy,
        );
        let cand = match tool_esc {
            AcpTier1PermissionDecision::EscalateToCodexDa2 { candidate, .. } => candidate,
            other => panic!("Expected EscalateToCodexDa2 for single-file delete, got {:?}", other),
        };
        assert_eq!(cand.action_class, "delete_workspace_file");
        assert_eq!(cand.extracted_paths, vec!["src/legacy_capcut.ts".to_string()]);

        let cmd_esc = evaluate_agy_permission_request_tiered(
            "session/request_permission",
            &json!({
                "options": opts,
                "toolCall": {
                    "kind": "execute",
                    "title": "run_command",
                    "rawInput": { "CommandLine": "Remove-Item src/legacy_capcut.ts" }
                }
            }),
            &policy,
        );
        assert!(matches!(
            cmd_esc,
            AcpTier1PermissionDecision::EscalateToCodexDa2 { ref candidate, .. }
                if candidate.action_class == "delete_workspace_file"
                    && candidate.extracted_paths == vec!["src/legacy_capcut.ts".to_string()]
        ));

        // 3. Seed blocked task & pending `delete_workspace_file` approval on Flowcard
        {
            let mut g = rt.inner.lock().unwrap();
            let mut t = make_test_task(
                &pid,
                &dir,
                "TASK-DEL1",
                1,
                1,
                "Gỡ tệp CapCut TTS cũ",
                TaskState::Blocked,
                false,
                vec!["src/keep.ts"],
                vec![],
                String::new(),
            );
            t.blocker_reason = "Xin phép xóa src/legacy_capcut.ts".into();
            g.orchestration.tasks.push(t);
            let now = Utc::now().to_rfc3339();
            g.orchestration.operations.push(RuntimeOperation {
                operation_id: "OP-DEL1".into(),
                task_id: "TASK-DEL1".into(),
                assignment_id: "ASG-DEL1".into(),
                kind: OperationKind::ImplementChange,
                slot_id: SlotId::Neon,
                role: AgentRole::SeniorExecutor,
                state: OperationState::Blocked,
                waiting_reason: Some(WaitingReason::WaitingApproval),
                depends_on_ops: vec![],
                sequence_order: 1,
                transport_retries_used: 0,
                transport_retry_limit: 2,
                quota_reset_at: String::new(),
                blocker_reason: "Xin phép xóa src/legacy_capcut.ts".into(),
                evidence_summary: String::new(),
                pre_snapshot_json: String::new(),
                post_snapshot_json: String::new(),
                stop_confirmed: true,
                complexity_level: "CX-1".into(),
                target_model: String::new(),
                target_effort: String::new(),
                routing_rationale: String::new(),
                assembly_mode: "full".into(),
                dispatched_prompt: String::new(),
                candidate_fingerprint_json: String::new(),
                step_objective: "Gỡ tệp CapCut TTS cũ".into(),
                created_at: now.clone(),
                updated_at: now,
            });
            g.orchestration.control.active_task_id = "TASK-DEL1".into();
            g.record_blocked_tool_request(
                "OP-DEL1",
                BlockedToolRequestRecord {
                    request_id: cand.request_id.clone(),
                    tool_label: "delete_file".into(),
                    action_class: "delete_workspace_file".into(),
                    command_line: String::new(),
                    cwd: String::new(),
                    extracted_paths: vec!["src/legacy_capcut.ts".into()],
                    reason: "Xin phép xóa tệp lẻ src/legacy_capcut.ts".into(),
                    hard_da4: false,
                },
            );
            let gen = g.snapshot.slot(SlotId::Neon).session_generation;
            g.snapshot.slot_mut(SlotId::Neon).connection_state = SlotConnectionState::Connected;
            g.governance.create_approval_request(
                "delete_workspace_file",
                SlotId::Neon,
                &pid,
                &ws_str,
                "TASK-DEL1",
                gen,
                ApprovalScope::Task,
                "Xin phép xóa tệp lẻ src/legacy_capcut.ts",
                vec![ApprovalCondition {
                    condition_id: "cond-del-1".into(),
                    description: String::new(),
                    allowed_path_prefixes: vec!["src/legacy_capcut.ts".into()],
                    requires_independent_verification: true,
                    satisfied: false,
                }],
            );
            g.sync_governance_snapshot();
            g.sync_orchestration_snapshot();
        }

        // Verify Flowcard DTO shows permission case & `.bridge/trash/` copy before approval
        let dto_pre = project_dto(&rt);
        let step_pre = &dto_pre.workflows.original_steps[0];
        assert_eq!(step_pre.blocker_case, "permission");
        assert!(step_pre.issue_headline.contains("xóa"));
        assert!(step_pre.issue_detail.contains(".bridge/trash/TASK-DEL1/"));
        assert!(legacy_file.exists(), "file must remain untouched before user approves");

        // Verify Codex explanation mentions `.bridge/trash/` and exact file path
        let explain = rt.streamlined_explain_permission("TASK-DEL1").unwrap();
        assert!(explain.contains("src/legacy_capcut.ts"));
        assert!(explain.contains(".bridge/trash/TASK-DEL1/"));

        // 4. User clicks `Cho phép & Chạy tiếp` -> backs up to `.bridge/trash/` and registers grant + target_paths
        let _ = rt
            .streamlined_approve_and_continue("TASK-DEL1", false)
            .expect("safe single-file delete approval must succeed");
        let backup_file = dir.join(".bridge/trash/TASK-DEL1/src/legacy_capcut.ts");
        assert!(backup_file.is_file(), "backup must exist in .bridge/trash/");
        assert_eq!(
            std::fs::read_to_string(&backup_file).unwrap(),
            original_content
        );
        let exclude_text = std::fs::read_to_string(dir.join(".git/info/exclude")).unwrap_or_default();
        assert!(exclude_text.contains(".bridge/"));

        // Subsequent ACP delete tool & single-file Remove-Item now return `AllowOnce`!
        let runtime_grants = rt
            .inner
            .lock()
            .unwrap()
            .dynamic_grants_for_task("TASK-DEL1");
        let unlocked_policy = policy.with_orchestrated_escalation(
            "TASK-DEL1",
            "OP-DEL1",
            true,
            runtime_grants,
        );
        assert!(matches!(
            evaluate_agy_permission_request_tiered(
                "session/request_permission",
                &json!({
                    "options": opts,
                    "toolCall": {
                        "kind": "other",
                        "title": "delete_file",
                        "rawInput": { "TargetFile": "src/legacy_capcut.ts" }
                    }
                }),
                &unlocked_policy,
            ),
            AcpTier1PermissionDecision::AllowOnce { .. }
        ));
        assert!(matches!(
            evaluate_agy_permission_request_tiered(
                "session/request_permission",
                &json!({
                    "options": opts,
                    "toolCall": {
                        "kind": "execute",
                        "title": "run_command",
                        "rawInput": { "CommandLine": "Remove-Item src/legacy_capcut.ts" }
                    }
                }),
                &unlocked_policy,
            ),
            AcpTier1PermissionDecision::AllowOnce { .. }
        ));

        // 5. Simulate deletion on disk, complete step, verify `deleted_files` & Luna Commit
        std::fs::remove_file(&legacy_file).unwrap();
        let manifest = compute_target_files_digest_manifest(
            &ws_str,
            &["src/keep.ts".to_string(), "src/legacy_capcut.ts".to_string()],
        )
        .unwrap();
        assert_eq!(
            manifest.get("src/legacy_capcut.ts").map(String::as_str),
            Some("__ABSENT__")
        );
        {
            let mut g = rt.inner.lock().unwrap();
            if let Some(op) = g.orchestration.operations.iter_mut().find(|o| o.operation_id == "OP-DEL1") {
                op.state = OperationState::Completed;
                op.waiting_reason = None;
            }
            let t = g.orchestration.task_mut("TASK-DEL1").unwrap();
            t.state = TaskState::Completed;
            t.technical_accepted = true;
            t.user_accepted = true;
            t.verified_digest_json = serde_json::to_string(&manifest).unwrap();
            g.sync_orchestration_snapshot();
        }
        refresh_workspace_git_snapshot_now(&ws_str);

        let dto_done = project_dto(&rt);
        let cs = dto_done.workflows.original_steps[0]
            .commit_suggestion
            .as_ref()
            .expect("commit suggestion must show deleted target file");
        assert_eq!(cs.designated_files, vec!["src/legacy_capcut.ts".to_string()]);
        assert_eq!(cs.deleted_files, vec!["src/legacy_capcut.ts".to_string()]);
        assert!(!cs.designated_files.iter().any(|p| p.contains(".bridge")));

        rt.seed_luna_available_for_test();
        let sha = rt
            .streamlined_execute_designated_commit("TASK-DEL1", Some("chore: remove legacy capcut".into()))
            .expect("Luna Commit must commit the approved single-file deletion cleanly");
        assert_eq!(sha, git_run_test(&dir, &["rev-parse", "HEAD"]));
        let name_status = git_run_test(&dir, &["show", "--pretty=", "--name-status", "HEAD"]);
        assert_eq!(name_status.trim(), "D\tsrc/legacy_capcut.ts");
        assert!(backup_file.is_file(), "backup must remain intact after commit");

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_root_config_scope_checklist_selective_approve_and_non_auto_reject() {
        let (dir, rt, pid) = setup_streamlined_test("perm_checklist_reject");
        std::fs::write(dir.join("tsconfig.node.json"), "{}").unwrap();
        std::fs::write(dir.join("tsconfig.web.json"), "{}").unwrap();
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/index.ts"), "export {};\n").unwrap();

        // 1. Root-level config files & Vietnamese "mở rộng target scope" phrases are detected
        let sample = "Cần mở rộng target scope để bổ sung tsconfig.node.json và tsconfig.web.json trước khi build.";
        let parsed = crate::orchestration::plan::extract_legacy_scope_expansion_proposal(
            sample,
            &["src/index.ts".to_string()],
        )
        .expect("must detect legacy scope expansion proposal")
        .candidate_paths;
        assert!(
            parsed.iter().any(|p| p == "tsconfig.node.json"),
            "must detect root-level tsconfig.node.json, got {:?}",
            parsed
        );
        assert!(
            parsed.iter().any(|p| p == "tsconfig.web.json"),
            "must detect root-level tsconfig.web.json, got {:?}",
            parsed
        );

        {
            let mut g = rt.inner.lock().unwrap();
            let mut t = make_test_task(
                &pid,
                &dir,
                "TASK-PERM1",
                1,
                1,
                "Sửa cấu hình TypeScript",
                TaskState::Paused,
                false,
                vec!["src/index.ts"],
                vec![],
                String::new(),
            );
            t.blocker_reason = "Chờ cấp quyền bổ sung tệp cấu hình".into();
            g.orchestration.tasks.push(t);
            let op = make_test_op(
                "OP-PERM1",
                "TASK-PERM1",
                SlotId::Neon,
                OperationKind::ImplementChange,
                OperationState::Blocked,
                "Cần cấp thêm phạm vi tệp",
                sample,
            );
            g.orchestration.operations.push(op);
            g.snapshot.blocked_tool_requests.insert(
                "OP-PERM1".into(),
                vec![crate::adapters::agy::BlockedToolRequestRecord {
                    request_id: "REQ-1".into(),
                    tool_label: "run_command".into(),
                    action_class: "execute_command".into(),
                    command_line: "npm run typecheck".into(),
                    cwd: dir.to_string_lossy().to_string(),
                    extracted_paths: vec![],
                    reason: "Chạy kiểm tra kiểu TypeScript".into(),
                    hard_da4: false,
                }],
            );
            g.orchestration.control.active_task_id = "TASK-PERM1".into();
            g.sync_orchestration_snapshot();
        }

        let dto = project_dto(&rt);
        let step = &dto.workflows.original_steps[0];
        assert_eq!(step.blocker_case, "permission");
        assert!(step
            .pending_permission_items
            .iter()
            .any(|p| p.title == "tsconfig.node.json"));
        assert!(step
            .pending_permission_items
            .iter()
            .any(|p| p.title == "tsconfig.web.json"));
        assert!(step
            .pending_permission_items
            .iter()
            .any(|p| p.kind == "command" && p.title == "npm run typecheck"));

        // 2. Reject MUST NOT auto-run: parks cleanly in `permission_rejected`
        let msg = rt
            .streamlined_decide_permission_items("TASK-PERM1", false, vec![], vec![], false)
            .expect("reject permissions");
        assert!(msg.contains("dừng an toàn"));
        {
            let g = rt.inner.lock().unwrap();
            assert!(g.orchestration.control.manual_pause_active);
            assert!(g
                .snapshot
                .streamlined
                .rejected_permissions
                .contains_key("TASK-PERM1"));
        }
        let dto_rej = project_dto(&rt);
        assert_eq!(dto_rej.workflows.original_steps[0].blocker_case, "permission_rejected");

        // 3. Selective approval grants ONLY the checked file, never the unchecked one
        rt.streamlined_decide_permission_items(
            "TASK-PERM1",
            true,
            vec!["tsconfig.node.json".into()],
            vec!["npm run typecheck".into()],
            false,
        )
        .expect("selective approve");
        {
            let g = rt.inner.lock().unwrap();
            let t = g.orchestration.task("TASK-PERM1").unwrap();
            assert!(t.target_paths.iter().any(|p| p == "tsconfig.node.json"));
            assert!(!t.target_paths.iter().any(|p| p == "tsconfig.web.json"));
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_selective_approve_scope_expansion_consumes_hg06_and_expands_hg07_write_grant() {
        let (dir, rt, pid) = setup_streamlined_test("perm_hg06_hg07");
        std::fs::create_dir_all(dir.join("scripts")).unwrap();
        std::fs::write(dir.join("scripts/old.mjs"), "export const a = 1;\n").unwrap();
        std::fs::write(
            dir.join("scripts/check-windows-package-resources.test.mjs"),
            "export const b = 2;\n",
        )
        .unwrap();

        {
            let mut g = rt.inner.lock().unwrap();
            let t = make_test_task(
                &pid,
                &dir,
                "TASK-HG06",
                1,
                1,
                "Package Windows",
                TaskState::Blocked,
                false,
                vec!["scripts/old.mjs"],
                vec![],
                String::new(),
            );
            g.orchestration.tasks.push(t.clone());
            g.orchestration.control.active_task_id = "TASK-HG06".into();
            g.orchestration.control.execution_mode = ExecutionMode::SelectedTaskExecution;

            // Existing write grant covers ONLY the initial 1 file (`scripts/old.mjs`)
            let old_cond = ApprovalCondition {
                condition_id: "cond-old".into(),
                description: "Initial 1-file write scope".into(),
                allowed_path_prefixes: vec!["scripts/old.mjs".into()],
                requires_independent_verification: true,
                satisfied: true,
            };
            let w_ap = g.governance.create_approval_request(
                "write_workspace_source",
                SlotId::Neon,
                &pid,
                &t.workspace_path,
                "TASK-HG06",
                0,
                ApprovalScope::Task,
                "Write initial file",
                vec![old_cond.clone()],
            );
            let w_dec = g
                .governance
                .decide_approval(
                    &w_ap.approval_id,
                    ApprovalActor::ProductAuthorityUi,
                    ApprovalStatus::Approved,
                    Some(vec![old_cond]),
                    "Initial grant",
                )
                .unwrap();

            // Pending scope expansion asks for 2nd file (`scripts/check-windows-package-resources.test.mjs`)
            let mut meta = ScopeExpansionMetadata::default();
            meta.source = "structured_block".into();
            meta.candidate_paths =
                vec!["scripts/check-windows-package-resources.test.mjs".into()];
            meta.summary = "Need second file".into();
            let se_cond = ApprovalCondition {
                condition_id: "scope-expansion".into(),
                description: meta.encode_description(),
                allowed_path_prefixes: vec![
                    "scripts/check-windows-package-resources.test.mjs".into()
                ],
                requires_independent_verification: true,
                satisfied: false,
            };
            let se_ap = g.governance.create_approval_request(
                "modify_task_target_scope",
                SlotId::Carbon,
                &pid,
                &t.workspace_path,
                "TASK-HG06",
                0,
                ApprovalScope::Task,
                "Need second file",
                vec![se_cond],
            );
            let ctrl = g.orchestration.control.clone();
            g.sync_governance_snapshot();
            g.sync_orchestration_snapshot();
            drop(g);
            rt.store.upsert_orchestrated_task(&t).unwrap();
            rt.store.upsert_governance_approval(&w_dec).unwrap();
            rt.store.upsert_governance_approval(&se_ap).unwrap();
            rt.store.save_orchestration_control(&ctrl).unwrap();
        }

        // Approving the 2nd file MUST:
        // 1. Expand target_paths to BOTH files
        // 2. Refresh write_workspace_source grant to cover BOTH files (so HG-07 passes)
        // 3. Recognize the unconsumed scope expansion (matching HG-06)
        let msg = rt
            .streamlined_decide_permission_items(
                "TASK-HG06",
                true,
                vec!["scripts/check-windows-package-resources.test.mjs".into()],
                vec![],
                false,
            )
            .expect("selective approve with scope expansion must succeed");
        assert!(msg.contains("phạm vi mở rộng") || msg.contains("đã lưu") || msg.contains("Đã lưu"));

        assert!(rt.has_approved_unconsumed_scope_expansion("TASK-HG06"));
        let ws_str = dir.to_string_lossy().to_string();
        let norm_ws = crate::governance::normalize_workspace_path(&ws_str);
        let target_paths = {
            let g = rt.inner.lock().unwrap();
            g.orchestration.task("TASK-HG06").unwrap().target_paths.clone()
        };
        assert_eq!(target_paths.len(), 2);

        // Verify HG-07 coverage: at least one active write_workspace_source grant covers BOTH files
        let has_full_write_grant = {
            let g = rt.inner.lock().unwrap();
            g.governance.snapshot().approvals.iter().any(|ap| {
                ap.is_active_grant()
                    && ap.action_kind == "write_workspace_source"
                    && ap.task_id == "TASK-HG06"
                    && ap.conditions.iter().all(|c| {
                        c.allowed_path_prefixes.is_empty()
                            || crate::governance::paths_match_prefixes(
                                &ws_str,
                                &norm_ws,
                                &target_paths,
                                &c.allowed_path_prefixes,
                            )
                    })
            })
        };
        assert!(
            has_full_write_grant,
            "ensure_task_executor_write_grant must cover the newly expanded 2nd file for HG-07!"
        );

        // Consuming via run_repair_step_after_scope_expansion clears HG-06 cleanly!
        let dispatch = rt
            .run_repair_step_after_scope_expansion("TASK-HG06", None, &ws_str, false, false, false)
            .expect("HG-06 and HG-07 must both pass on repair dispatch");
        assert_eq!(dispatch.target_paths.len(), 2);
        assert!(!rt.has_approved_unconsumed_scope_expansion("TASK-HG06"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_light_analysis_step_and_turn_route_strictly_to_helium_hydrogen() {
        let (dir, rt, pid) = setup_streamlined_test("light_analysis");
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::write(dir.join("src/voice.ts"), "export const voiceId = 'omni_01';\n").unwrap();

        let captured_prompts = Arc::new(StdMutex::new(Vec::<(String, String)>::new()));
        let cap_clone = Arc::clone(&captured_prompts);
        rt.translator.set_test_analyze_fn(Arc::new(move |target, prompt| {
            cap_clone
                .lock()
                .unwrap()
                .push((target.to_string(), prompt.to_string()));
            Ok(("Hydrogen".to_string(), "Phân tích giả lập chỉ đọc: kiểm tra src/voice.ts.".to_string()))
        }));

        {
            let mut g = rt.inner.lock().unwrap();
            g.snapshot.v31.survey_target = "hydrogen".into();
            let t = make_test_task(
                &pid,
                &dir,
                "TASK-AN1",
                1,
                1,
                "Kiểm tra cấu hình giọng",
                TaskState::Ready,
                false,
                vec!["src/voice.ts"],
                vec![],
                String::new(),
            );
            g.orchestration.tasks.push(t);
            let op = make_test_op(
                "OP-AN1",
                "TASK-AN1",
                SlotId::Neon,
                OperationKind::ImplementChange,
                OperationState::Completed,
                "",
                "BÁO CÁO ĐẦY ĐỦ: Đã rà soát voiceId omni_01 trong src/voice.ts",
            );
            g.orchestration.operations.push(op);
            g.orchestration.control.active_task_id = "TASK-AN1".into();
            g.sync_orchestration_snapshot();
        }

        rt.streamlined_analyze_step("TASK-AN1")
            .expect("analyze step");
        rt.streamlined_analyze_turn("TASK-AN1", "OP-AN1")
            .expect("analyze turn");

        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let done = {
                let g = rt.inner.lock().unwrap();
                let s_ok = g
                    .snapshot
                    .streamlined
                    .light_analyses
                    .get("step:TASK-AN1")
                    .is_some_and(|a| a.status == "ready");
                let t_ok = g
                    .snapshot
                    .streamlined
                    .light_analyses
                    .get("turn:TASK-AN1:OP-AN1")
                    .is_some_and(|a| a.status == "ready");
                s_ok && t_ok
            };
            if done || std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }

        let calls = captured_prompts.lock().unwrap();
        assert_eq!(calls.len(), 2, "expected step + turn routed to SidecarTranslator");
        assert!(calls.iter().all(|(target, _)| target == "hydrogen"));
        assert!(calls[0].1.contains("src/voice.ts"));
        assert!(calls[1].1.contains("omni_01"));

        let dto = project_dto(&rt);
        let sa = dto.workflows.original_steps[0]
            .step_analysis
            .as_ref()
            .expect("step_analysis populated");
        assert_eq!(sa.agent_label, "Hydrogen");
        assert_eq!(sa.status, "ready");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_task_datetime_naming_da2_audit_filter_and_plan_adjustment_in_place() {
        // 1. Datetime label helpers & DA2 audit log filtering
        let short_lbl = crate::mobile_sync::dto::format_task_created_short_label("2026-12-21T10:30:00Z");
        let full_lbl = crate::mobile_sync::dto::format_task_created_full_label("2026-12-21T10:30:00Z");
        assert!(!short_lbl.is_empty() && short_lbl.contains(':'));
        assert!(full_lbl.contains("2026"));
        assert!(crate::mobile_sync::dto::is_internal_da2_audit_message(
            "da2-audit:1",
            "",
            "hello"
        ));
        assert!(crate::mobile_sync::dto::is_internal_da2_audit_message(
            "m-1",
            "",
            "**[DA2 Permission Review — APPROVED]**"
        ));
        assert!(!crate::mobile_sync::dto::is_internal_da2_audit_message(
            "m-2",
            "",
            "Xin chào Codex, hãy khảo sát giúp tôi."
        ));

        // 2. In-place plan adjustment locks completed Step 1 and rewrites tail inside same workflow
        let (dir, rt, pid) = setup_streamlined_test("plan_adjust_inplace");
        {
            let mut g = rt.inner.lock().unwrap();
            let t1 = make_test_task(
                &pid,
                &dir,
                "TASK-ADJ-1",
                1,
                2,
                "Bước 1 đã đạt",
                TaskState::Accepted,
                true,
                vec!["src/a.ts"],
                vec![],
                String::new(),
            );
            let mut t2 = make_test_task(
                &pid,
                &dir,
                "TASK-ADJ-2",
                2,
                2,
                "Bước 2 cần điều chỉnh",
                TaskState::Paused,
                false,
                vec!["src/b.ts"],
                vec!["TASK-ADJ-1"],
                "TASK-ADJ-1".into(),
            );
            t2.blocker_reason = "Thiết kế cũ không còn phù hợp".into();
            g.orchestration.tasks.push(t1);
            g.orchestration.tasks.push(t2);
            g.orchestration.control.active_task_id = "TASK-ADJ-2".into();
            g.sync_orchestration_snapshot();
        }

        rt.streamlined_request_plan_adjustment(
            "TASK-ADJ-2",
            "Bổ sung bước kiểm chứng cuối cùng bằng dev server".into(),
            false,
        )
        .expect("plan adjustment fallback proposal");

        let dto = project_dto(&rt);
        let rp = dto.workflows.original_steps[1]
            .forward_replan
            .as_ref()
            .expect("proposal attached to step 2");
        assert!(rp.reason_vi.contains("Bổ sung bước kiểm chứng cuối cùng"));
        assert_eq!(rp.locked_completed_steps.len(), 1);
        assert!(rp.locked_completed_steps[0].contains("Bước 1"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_plan_target_paths_fallback_inherits_top_level_and_objective_while_blocking_escape() {
        let dir = std::env::temp_dir().join(format!("plan_tp_fallback_{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(dir.join("src/renderer")).unwrap();
        std::fs::write(dir.join("src/renderer/App.tsx"), "export {};\n").unwrap();
        let ws = dir.to_string_lossy().to_string();

        // 1. Multi-task plan where sub-task T02 omitted `target_paths` (`[]`) inherits top-level bounded paths!
        let md = r#"```bridge-plan
{
  "title": "Cập nhật giao diện phụ đề",
  "objective": "Sửa src/renderer/App.tsx",
  "target_paths": ["src/renderer/App.tsx"],
  "acceptance_mode": "dev_video",
  "acceptance_scenario_vi": "Mở app dev, nạp 0000.mp4 và kiểm tra phụ đề hiển thị.",
  "tasks": [
    {"id": "T01", "title": "Cập nhật App.tsx", "target_paths": ["src/renderer/App.tsx"]},
    {"id": "T02", "title": "Rà soát hiển thị", "target_paths": [], "depends_on": ["T01"]}
  ]
}
```"#;
        let (_, prop_opt) = crate::orchestration::plan::extract_plan_from_markdown(md, &ws);
        let prop = prop_opt.expect("parsed plan");
        assert!(prop.is_valid, "expected valid plan after bounded fallback, warn={}", prop.validation_warning);
        assert_eq!(prop.tasks[1].target_paths, vec!["src/renderer/App.tsx".to_string()]);
        assert_eq!(prop.acceptance_mode, "dev_video");
        assert!(prop.acceptance_scenario_vi.contains("0000.mp4"));

        // 2. Single-task plan with empty `target_paths` extracts existing real workspace file mentioned in objective
        let md2 = r#"```bridge-plan
{
  "title": "Sửa nhẹ App",
  "objective": "Điều chỉnh hiển thị trong `src/renderer/App.tsx`",
  "target_paths": []
}
```"#;
        let (_, p2_opt) = crate::orchestration::plan::extract_plan_from_markdown(md2, &ws);
        let p2 = p2_opt.expect("parsed fallback plan");
        assert!(p2.is_valid, "warn={}", p2.validation_warning);
        assert_eq!(p2.target_paths, vec!["src/renderer/App.tsx".to_string()]);

        // 3. Broad root "." and escape "../outside.rs" MUST still be rejected!
        let md_dot = "```bridge-plan\n{\"title\":\"Bad Dot\",\"target_paths\":[\".\"]}\n```";
        assert!(!crate::orchestration::plan::extract_plan_from_markdown(md_dot, &ws).1.unwrap().is_valid);
        let md_esc = "```bridge-plan\n{\"title\":\"Bad Escape\",\"target_paths\":[\"../outside.rs\"]}\n```";
        assert!(!crate::orchestration::plan::extract_plan_from_markdown(md_esc, &ws).1.unwrap().is_valid);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_carbon_acceptance_policy_allows_readonly_external_video_and_evidence_write_while_blocking_source_and_da4() {
        use crate::adapters::agy::{
            evaluate_agy_permission_request_tiered, AcpTier1PermissionDecision,
        };
        use serde_json::json;
        let dir = std::env::temp_dir().join(format!("carbon_acc_pol_{}", Uuid::new_v4().simple()));
        std::fs::create_dir_all(dir.join("src")).unwrap();
        std::fs::create_dir_all(dir.join(".bridge/evidence/TASK-ACC1")).unwrap();
        std::fs::write(dir.join("src/App.tsx"), "export {};\n").unwrap();
        let ws = dir.to_string_lossy().to_string();
        let video_path = ACCEPTANCE_VIDEO_0_PATH.to_string();
        let policy = NativeTurnPermissionPolicy::carbon_acceptance_verification(
            &ws,
            "TASK-ACC1",
            ".bridge/evidence/TASK-ACC1",
            vec![video_path.clone()],
            true,
        );
        let opts = json!([
            {"optionId": "allow-once", "kind": "allow_once"},
            {"optionId": "reject-once", "kind": "reject_once"}
        ]);

        // Allows reading approved external sample video
        assert!(matches!(
            evaluate_agy_permission_request_tiered(
                "session/request_permission",
                &json!({
                    "options": opts,
                    "toolCall": { "kind": "read", "title": "read_file", "rawInput": { "Path": video_path } }
                }),
                &policy,
            ),
            AcpTier1PermissionDecision::AllowOnce { .. }
        ));
        // Allows writing evidence inside `.bridge/evidence/TASK-ACC1`
        assert!(matches!(
            evaluate_agy_permission_request_tiered(
                "session/request_permission",
                &json!({
                    "options": opts,
                    "toolCall": { "kind": "edit", "title": "write_file", "rawInput": { "Path": ".bridge/evidence/TASK-ACC1/screen.png" } }
                }),
                &policy,
            ),
            AcpTier1PermissionDecision::AllowOnce { .. }
        ));
        // Blocks modifying product source `src/App.tsx`
        assert!(matches!(
            evaluate_agy_permission_request_tiered(
                "session/request_permission",
                &json!({
                    "options": opts,
                    "toolCall": { "kind": "edit", "title": "write_file", "rawInput": { "Path": "src/App.tsx" } }
                }),
                &policy,
            ),
            AcpTier1PermissionDecision::Decline { .. }
        ));
        // Blocks modifying the external sample video file itself!
        assert!(matches!(
            evaluate_agy_permission_request_tiered(
                "session/request_permission",
                &json!({
                    "options": opts,
                    "toolCall": { "kind": "edit", "title": "write_file", "rawInput": { "Path": ACCEPTANCE_VIDEO_0_PATH } }
                }),
                &policy,
            ),
            AcpTier1PermissionDecision::Decline { .. }
        ));
        // Allows bounded verification command referencing approved sample video
        assert!(matches!(
            evaluate_agy_permission_request_tiered(
                "session/request_permission",
                &json!({
                    "options": opts,
                    "toolCall": {
                        "kind": "execute",
                        "title": "run_command",
                        "rawInput": { "CommandLine": format!("node scripts/smoke.mjs \"{}\"", ACCEPTANCE_VIDEO_0_PATH) }
                    }
                }),
                &policy,
            ),
            AcpTier1PermissionDecision::AllowOnce { .. }
        ));
        // Hard-blocks dangerous DA4 commands (`git push`, `rm -rf`, `taskkill`)
        for bad_cmd in ["git push origin main", "rm -rf src", "taskkill /IM electron.exe"] {
            assert!(matches!(
                evaluate_agy_permission_request_tiered(
                    "session/request_permission",
                    &json!({
                        "options": opts,
                        "toolCall": { "kind": "execute", "title": "run_command", "rawInput": { "CommandLine": bad_cmd } }
                    }),
                    &policy,
                ),
                AcpTier1PermissionDecision::Decline { hard_da4: true, .. }
            ));
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_workflow_carbon_acceptance_e2e_rejects_superficial_report_and_passes_factual_report_with_evidence() {
        let (dir, rt, pid) = setup_streamlined_test("carbon_acc_e2e");
        std::fs::create_dir_all(dir.join("src/renderer")).unwrap();
        std::fs::write(dir.join("src/renderer/TtsPanel.tsx"), "export {};\n").unwrap();
        let d1 = serde_json::to_string(
            &compute_target_files_digest_manifest(
                &dir.to_string_lossy(),
                &["src/renderer/TtsPanel.tsx".into()],
            )
            .unwrap(),
        )
        .unwrap();

        {
            let mut g = rt.inner.lock().unwrap();
            let mut t = make_test_task(
                &pid,
                &dir,
                "TASK-CACC1",
                1,
                1,
                "Hoàn thiện luồng tạo giọng TTS trên video",
                TaskState::Accepted,
                false,
                vec!["src/renderer/TtsPanel.tsx"],
                vec![],
                d1,
            );
            t.technical_accepted = true;
            t.user_accepted = false;
            g.orchestration.tasks.push(t);
            g.orchestration.control.active_task_id = "TASK-CACC1".into();
            g.snapshot.slot_mut(SlotId::Carbon).connection_state = SlotConnectionState::Connected;
            g.snapshot.slot_mut(SlotId::Carbon).operation_state = SlotOperationState::Idle;
            g.sync_orchestration_snapshot();
        }

        // 1. Superficial short report MUST NOT be marked `passed` -> `needs_review`!
        rt.set_test_live_turn_fn(Arc::new(|_, _, _, _| TurnOutcome {
            turn_id: "t-shallow".into(),
            end_kind: TurnEndKind::Completed,
            final_text: "Đã test xong ổn hết.".into(),
            model_observed: Some("gemini-4-carbon".into()),
            effort_observed: Some("medium".into()),
            quota_snapshot: None,
            error_detail: None,
            uncertain_dispatch: false,
            process_exited: false,
            reused_connection: true,
        }));
        rt.streamlined_run_carbon_acceptance_test("TASK-CACC1", Some(ACCEPTANCE_VIDEO_0_ID), true)
            .expect("launch shallow test");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let st = rt.inner.lock().unwrap().snapshot.streamlined.workflow_acceptances.get("TASK-CACC1").map(|a| a.status.clone()).unwrap_or_default();
            if (st != "running" && st != "idle") || std::time::Instant::now() >= deadline {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        assert_eq!(
            rt.inner.lock().unwrap().snapshot.streamlined.workflow_acceptances["TASK-CACC1"].status,
            "needs_review"
        );

        // 2. Detailed 5-section factual report + real evidence file + `VERDICT: PASS` -> `passed`!
        let ev_dir = dir.join(".bridge/evidence/TASK-CACC1");
        std::fs::create_dir_all(&ev_dir).unwrap();
        std::fs::write(ev_dir.join("dev_tts_check.png"), b"\x89PNG\r\n\x1a\nmock").unwrap();
        let detailed_report = "### 1. Môi trường & Lệnh thực tế đã chạy\nChạy npm run dev và kiểm chứng Electron với timeout 45s (exit 0).\n\n### 2. Video / Dữ liệu đầu vào kiểm thử\nĐã nạp 0000.mp4 (2.7 MB) thành công.\n\n### 3. Kết quả kiểm thử chi tiết theo kịch bản\n- Mở panel TTS hiển thị đúng danh sách giọng.\n- Tạo âm thanh WAV nghe rõ và chèn vào timeline chính xác.\n\n### 4. Tệp bằng chứng thực tế đã tạo\n- .bridge/evidence/TASK-CACC1/dev_tts_check.png\n\n### 5. Kết luận nghiệm thu\nToàn bộ tiêu chí đều đạt thực tế.\nVERDICT: PASS";
        rt.set_test_live_turn_fn(Arc::new(move |_, _, _, _| TurnOutcome {
            turn_id: "t-real".into(),
            end_kind: TurnEndKind::Completed,
            final_text: detailed_report.to_string(),
            model_observed: Some("gemini-4-carbon".into()),
            effort_observed: Some("medium".into()),
            quota_snapshot: None,
            error_detail: None,
            uncertain_dispatch: false,
            process_exited: false,
            reused_connection: true,
        }));
        rt.streamlined_run_carbon_acceptance_test("TASK-CACC1", Some(ACCEPTANCE_VIDEO_0_ID), true)
            .expect("launch factual test");
        let deadline2 = std::time::Instant::now() + std::time::Duration::from_secs(5);
        loop {
            let st = rt.inner.lock().unwrap().snapshot.streamlined.workflow_acceptances.get("TASK-CACC1").map(|a| a.status.clone()).unwrap_or_default();
            if st != "running" || std::time::Instant::now() >= deadline2 {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        let dto = project_dto(&rt);
        let acc = dto.workflows.workflow_acceptance.expect("acceptance DTO present");
        assert!(acc.visible);
        assert_eq!(acc.status, "passed");
        assert_eq!(acc.evidence_files_count, 1);

        // 3. Final confirmation marks workflow `user_accepted = true` and `TaskState::Completed`
        rt.streamlined_confirm_workflow_acceptance("TASK-CACC1")
            .expect("confirm acceptance");
        {
            let g = rt.inner.lock().unwrap();
            let t_after = g.orchestration.task("TASK-CACC1").unwrap();
            assert!(t_after.user_accepted);
            assert_eq!(t_after.state, TaskState::Completed);
        }

        let _ = std::fs::remove_dir_all(&dir);
    }
}
