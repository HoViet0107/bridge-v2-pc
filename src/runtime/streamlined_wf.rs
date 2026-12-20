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
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex as StdMutex, OnceLock};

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
    let mut cmd = Command::new("git");
    cmd.current_dir(repo);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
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

/// Collects real output/evidence files (images, WAV/MP3 audio, video, reports) produced during
/// Carbon's `npm run dev` verification or Neon's execution for `task_id`.
/// Strictly validates containment inside `workspace_path` and real non-empty file existence on disk.
pub fn collect_step_attachments<'a>(
    workspace_path: &str,
    task_id: &str,
    turn_reports: impl IntoIterator<Item = &'a str>,
    extra_paths: &[String],
) -> Vec<StepAttachmentDto> {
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
        let display_local = cand.to_string_lossy().replace('\\', "/");
        let idx = out.len();
        out.push(StepAttachmentDto {
            attachment_id: format!("{}-att-{}", task_id.trim(), idx),
            task_id: task_id.trim().to_string(),
            file_name,
            media_kind: media_kind.to_string(),
            mime_type: mime_type.to_string(),
            size_bytes: meta.len(),
            size_label: format_human_bytes(meta.len()),
            local_path: display_local,
            download_url: format!("/api/v1/step-file?task_id={}&idx={}", task_id.trim(), idx),
        });
        if out.len() >= 12 {
            break;
        }
    }
    out
}

#[derive(Clone)]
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

pub fn invalidate_commit_probe_cache() {
    if let Ok(mut g) = commit_probe_cache().lock() {
        g.clear();
    }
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
                    excluded_junk_count += 1;
                    ignore_rules.insert(rule.to_string());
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
                    if rule != ".bridge/" {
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
                                if rule != ".bridge/" {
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
    let marker = format!(
        "{}|{}",
        task.updated_at,
        crate::mobile_sync::dto::disk_sha_completed_epoch()
    );
    let (designated, already_staged, excluded_junk_count, suggested_ignore_rules) =
        probe_designated_git_changes_full_cached(
            &task.workspace_path,
            task_id,
            &marker,
            scope_targets,
        );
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

/// Executes local Git commit strictly for `designated_files` ONLY:
/// - Never runs `git add .`, `git push`, `git pull`, or `git reset --hard`.
/// - Automatically excludes generated build/cache junk (`target/`, `__pycache__/`, `node_modules/`, etc.)
///   and untracked `.gitignore`-matched paths (so `.future/...` in `target_paths` never triggers exit code 1).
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
    let is_git_ignored = |rel: &str| -> bool {
        git_cmd_quiet(repo)
            .args(["check-ignore", "-q", "--", rel])
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    };

    // Filter out untracked `.gitignore`-matched paths and tracked files that already equal `HEAD`
    let mut clean_files: Vec<String> = Vec::new();
    for rel in raw_candidates {
        let tracked = is_tracked(&rel);
        if !tracked {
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
        clean_files.push(rel);
    }
    if clean_files.is_empty() {
        return Err(
            "Các tệp chỉ định của bước này đều đã khớp với HEAD hoặc nằm trong .gitignore — không còn thay đổi mới cần commit."
                .into(),
        );
    }

    let all_staged = crate::runtime::commit_luna::git_staged_paths(repo)?;
    let designated_set: HashSet<&str> = clean_files.iter().map(|s| s.as_str()).collect();
    let has_unrelated_staged = all_staged
        .iter()
        .any(|s| !designated_set.contains(s.as_str()));

    let has_unstaged_diff = |rel: &str| -> bool {
        let full = repo.join(rel);
        if !is_tracked(rel) {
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
        for rel in &clean_files {
            let is_in_staged = all_staged.iter().any(|s| s == rel);
            if is_in_staged && !has_unstaged_diff(rel) {
                // Already in staged and matches working tree -> DO NOT re-add!
                continue;
            }
            let add_out = git_cmd_quiet(repo)
                .args(["add", "--", rel])
                .output()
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
    } else {
        // Isolated temporary index path: preserves 100% of unrelated user-staged files in `.git/index`!
        let tmp_index = repo
            .join(".git")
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

        for rel in &clean_files {
            let is_in_staged = all_staged.iter().any(|s| s == rel);
            if is_in_staged && !has_unstaged_diff(rel) {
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
                let add_out = git_cmd_quiet(repo)
                    .env("GIT_INDEX_FILE", &tmp_index)
                    .args(["add", "--", rel])
                    .output()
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
        for rel in &clean_files {
            sync_cmd.arg(rel);
        }
        let _ = sync_cmd.output();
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

            let msg = if let Some(ap) = pending_scope {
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
        let (target_tid, ws_path, scope_ap_ids, write_ap_ids, v31_req_ids) = {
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
            let p_ids: Vec<String> = g
                .snapshot
                .v31
                .permission_requests
                .iter()
                .filter(|p| p.workflow_id == tid && (p.status == "pending" || p.status == "needs_info"))
                .map(|p| p.request_id.clone())
                .collect();
            (tid, task.workspace_path, s_ids, w_ids, p_ids)
        };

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
            let op_id = self.step_next_orchestration(&ws_path)?;
            self.emit();
            Ok(format!("Đã kết nối lại đặc vụ và chạy tiếp ({})", op_id))
        } else {
            self.emit();
            Ok("Đã kết nối lại phiên đặc vụ sẵn sàng chạy tiếp.".into())
        }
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
                steps_summary: Vec::new(),
                tasks: sub_tasks,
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

    /// 1-Click Luna Selective Designated-File Commit (`Lưu code (Luna Commit)`):
    /// Commits ONLY the designated target files of the completed step (or completed workflow),
    /// skips `git add` for files already cleanly in `staged`, protects unrelated user-staged files
    /// without throwing `USER_STAGED_INDEX_PRESENT`, and NEVER runs `git push` or `git pull`.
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

        let record_err = |err: String| -> String {
            if !resolved_tid.is_empty() {
                let mut g = self.inner.lock().unwrap();
                g.snapshot
                    .streamlined
                    .commit_errors
                    .insert(resolved_tid.clone(), err.clone());
            }
            self.emit();
            err
        };

        let (target_tid, ws_path, designated_files, commit_msg) = {
            let g = self.inner.lock().unwrap();
            let tid = resolved_tid.clone();
            let task = match g.orchestration.task(&tid).cloned() {
                Some(t) => t,
                None => return Err(record_err("Không tìm thấy bước/quy trình cần lưu code.".into())),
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
            let group: Vec<&OrchestratedTask> = if let Some(anc) =
                proj_refs.iter().copied().find(|t| t.task_id == tid)
            {
                crate::mobile_sync::dto::collect_viewed_plan_tasks(&proj_refs, anc, false)
            } else {
                Vec::new()
            };
            let is_done = |t: &OrchestratedTask| -> bool {
                t.user_accepted
                    || t.technical_accepted
                    || matches!(t.state, TaskState::Completed | TaskState::Accepted)
            };
            if !is_done(&task) {
                return Err(record_err(
                    "Chỉ có thể lưu code (commit) sau khi bước này đã hoàn thành/đạt kiểm chứng.".into(),
                ));
            }

            let all_group_done = !group.is_empty() && group.iter().all(|t| is_done(t));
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
            invalidate_commit_probe_cache();
            let (designated, _) = probe_designated_git_changes_cached(
                &task.workspace_path,
                &tid,
                &Utc::now().to_rfc3339(),
                &scope_targets,
            );
            if designated.is_empty() {
                drop(g);
                return Err(record_err(
                    "Không còn thay đổi mã nguồn mới nào trong các tệp chỉ định cần commit (tệp đã khớp HEAD hoặc đã nằm trong .gitignore)."
                        .into(),
                ));
            }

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

            (tid, task.workspace_path, designated, final_msg)
        };

        let commit_sha = match execute_selective_designated_git_commit(
            Path::new(ws_path.trim()),
            &designated_files,
            &commit_msg,
        ) {
            Ok(sha) => sha,
            Err(err) => return Err(record_err(err)),
        };
        let short_sha: String = commit_sha.chars().take(8).collect();

        {
            let mut g = self.inner.lock().unwrap();
            g.snapshot.streamlined.commit_errors.remove(&target_tid);
            g.snapshot
                .streamlined
                .committed_hashes
                .insert(target_tid.clone(), commit_sha.clone());
            g.snapshot
                .v31
                .code_preservation
                .insert(
                    target_tid.clone(),
                    crate::orchestration::v31_hardening::CodePreservationStatus::Committed,
                );
            g.orchestration.control.last_feedback = format!(
                "✓ Luna đã commit cục bộ {} tệp chỉ định (mã commit: {}, không push).",
                designated_files.len(),
                short_sha
            );
            g.sync_orchestration_snapshot();
        }
        let _ = self.store.v31_insert_commit_journal(
            &commit_sha,
            &target_tid,
            &format!("designated-{}-{}", target_tid, short_sha),
            &commit_sha,
            &format!("designated-{}", Uuid::new_v4().simple()),
            "pc",
            Utc::now().timestamp_millis(),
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
        invalidate_commit_probe_cache();
        let (_, _, _, rules) = probe_designated_git_changes_full_cached(
            &ws_path,
            &tid,
            &Utc::now().to_rfc3339(),
            &scope_targets,
        );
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
        {
            let mut g = self.inner.lock().unwrap();
            let tid = task_id.trim().to_string();
            g.snapshot.streamlined.commit_errors.remove(&tid);
            g.snapshot.streamlined.dismissed_commits.insert(tid);
        }
        self.emit();
    }

    pub(crate) fn ensure_task_executor_write_grant(&self, task_id: &str) {
        let maybe_ap = {
            let mut g = self.inner.lock().unwrap();
            let Some(task) = g.orchestration.task(task_id).cloned() else {
                return;
            };
            let has_grant = g.governance.snapshot().approvals.iter().any(|ap| {
                ap.is_active_grant()
                    && ap.action_kind == "write_workspace_source"
                    && ap.target_slot_id == task.executor_slot.id_str()
                    && (ap.task_id.is_empty() || ap.task_id == task.task_id)
            });
            if has_grant {
                None
            } else {
                let sess_gen = g.snapshot.slot(task.executor_slot).session_generation;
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
        g.governance.snapshot().approvals.iter().any(|a| {
            a.action_kind == "modify_task_target_scope"
                && a.task_id == task_id
                && a.status == ApprovalStatus::Approved
                && a.conditions
                    .first()
                    .and_then(|c| ScopeExpansionMetadata::decode_from_description(&c.description))
                    .is_some_and(|m| m.repair_dispatched_op_id.is_none())
        })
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

        // Install a failing `pre-commit` hook that prints TypeScript error to STDOUT with ANSI colors!
        let hook_path = dir.join(".git/hooks/pre-commit");
        std::fs::write(
            &hook_path,
            "#!/bin/sh\nprintf '\\033[31msrc/sidecar/TtsPanel.tsx:42:9 - error TS2322: Type string is not assignable to number.\\033[0m\\n'\necho 'husky - pre-commit script failed (code 1)' >&2\nexit 1\n",
        )
        .unwrap();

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
}
