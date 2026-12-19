//! Bridge V2 — V3.1 Deterministic 12-Step Remote Commit Engine (`Codex Luna – Low`).
//!
//! Product decisions enforced unconditionally:
//! - Decision 2.3: ONLY `gpt-6-luna` / `low` — zero fallback to any other model.
//!   When unavailable, returns `LUNA_UNAVAILABLE` (`waiting_commit`) without blocking other workflows.
//! - P0-07:
//!   - Immutable `CommitCandidate` with `sha256` `candidate_fingerprint` and `candidate_digest`.
//!   - Hunk provenance validation against `step_write_journal` (`INVALID_HUNKS`).
//!   - Overlapping hunk rejection (`OVERLAPPING_HUNK`).
//!   - Pre-staged user Git index guard (`USER_STAGED_INDEX_PRESENT`).
//!   - Deduplication in `v31_commit_journal` by `request_id || candidate_fingerprint`
//!     **BEFORE** HEAD drift check so retries after `lost_ack` with a different `request_id`
//!     return the existing commit hash instead of falsely reporting `CANDIDATE_STALE`.
//!   - Temporary `GIT_INDEX_FILE` selective `git apply --cached --check` -> `git apply --cached` -> `git commit`.
//!   - NEVER runs `git add .`, `git push`, `git pull`, `git commit --amend`, or `git reset`.

use crate::orchestration::v31_hardening::{
    CodePreservationStatus, WorkspaceLockRecord, WorkspaceLockStatus, WorkspaceLockTable,
    LUNA_EFFORT, LUNA_MODEL_ID,
};
use crate::orchestration::workspace::sha256_bytes;
use crate::storage::StateStore;
use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use uuid::Uuid;

#[cfg(windows)]
use std::os::windows::process::CommandExt;
#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DiffHunk {
    pub hunk_id: String,
    pub path: String,
    pub header: String,
    pub patch_body: String,
    pub owner_workflow_id: String,
    pub overlapping: bool,
    pub selected: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitCandidate {
    pub candidate_id: String,
    pub workflow_id: String,
    pub plan_version: u32,
    pub accepted_plan_version: u32,
    pub acceptance_id: String,
    pub base_head_sha: String,
    pub selected_hunks: Vec<DiffHunk>,
    pub patch_digest: String,
    pub commit_message: String,
    pub model_id: String,
    pub effort: String,
    pub candidate_fingerprint: String,
    pub candidate_digest: String,
    pub origin: String,
    pub created_at_ms: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitApproval {
    pub candidate_id: String,
    pub candidate_digest: String,
    pub approved_at_ms: i64,
    pub approved_by: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CommitExecutionResult {
    pub ok: bool,
    pub status: CodePreservationStatus,
    pub deduplicated: bool,
    pub commit_hash: String,
    pub error_code: Option<String>,
    pub message: String,
}

/// Parses `git diff -U3` output deterministically into patchable hunks (`H1..Hk`).
pub fn parse_git_diff_hunks(raw_diff: &str) -> Vec<DiffHunk> {
    let mut out = Vec::new();
    let mut file_header = String::new();
    let mut current_path = String::new();
    let mut cur_hunk_lines: Vec<&str> = Vec::new();
    let mut idx: usize = 0;

    let flush_hunk = |out: &mut Vec<DiffHunk>,
                      idx: &mut usize,
                      path: &str,
                      header: &str,
                      lines: &mut Vec<&str>| {
        if lines.is_empty() || path.is_empty() {
            lines.clear();
            return;
        }
        *idx += 1;
        let body = lines.join("");
        out.push(DiffHunk {
            hunk_id: format!("H{}", *idx),
            path: path.to_string(),
            header: header.to_string(),
            patch_body: body,
            owner_workflow_id: String::new(),
            overlapping: false,
            selected: false,
        });
        lines.clear();
    };

    for line in raw_diff.split_inclusive('\n') {
        if line.starts_with("diff --git ") {
            flush_hunk(
                &mut out,
                &mut idx,
                &current_path,
                &file_header,
                &mut cur_hunk_lines,
            );
            file_header.clear();
            file_header.push_str(line);
            current_path = line
                .split_whitespace()
                .nth(3)
                .map(|s| s.trim_start_matches("b/").to_string())
                .unwrap_or_default();
        } else if line.starts_with("@@") {
            flush_hunk(
                &mut out,
                &mut idx,
                &current_path,
                &file_header,
                &mut cur_hunk_lines,
            );
            cur_hunk_lines.push(line);
        } else if !cur_hunk_lines.is_empty() {
            cur_hunk_lines.push(line);
        } else if !file_header.is_empty() {
            file_header.push_str(line);
        }
    }
    flush_hunk(
        &mut out,
        &mut idx,
        &current_path,
        &file_header,
        &mut cur_hunk_lines,
    );
    out
}

fn git_cmd(repo: &Path) -> Command {
    let mut cmd = Command::new("git");
    cmd.current_dir(repo);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    cmd
}

pub fn git_head_sha(repo: &Path) -> Result<String, String> {
    let out = git_cmd(repo)
        .args(["rev-parse", "HEAD"])
        .output()
        .map_err(|e| format!("Failed invoking git rev-parse HEAD: {}", e))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout).trim().to_string())
}

pub fn git_staged_paths(repo: &Path) -> Result<Vec<String>, String> {
    let out = git_cmd(repo)
        .args(["diff", "--cached", "--name-only"])
        .output()
        .map_err(|e| format!("Failed invoking git diff --cached: {}", e))?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .lines()
        .map(|s| s.trim().replace('\\', "/"))
        .filter(|s| !s.is_empty())
        .collect())
}

pub fn compute_commit_patch_digest(hunks: &[DiffHunk]) -> String {
    let joined = hunks
        .iter()
        .map(|h| {
            format!(
                "{}|{}|{}|{}|{}",
                h.path, h.hunk_id, h.owner_workflow_id, h.header, h.patch_body
            )
        })
        .collect::<Vec<_>>()
        .join("\n---\n");
    sha256_bytes(joined.as_bytes())
}

pub fn recompute_candidate_hashes(
    workflow_id: &str,
    plan_version: u32,
    base_head_sha: &str,
    patch_digest: &str,
    commit_message: &str,
    model_id: &str,
    effort: &str,
    acceptance_id: &str,
) -> (String, String) {
    let fp_raw = format!(
        "{}|{}|{}|{}|{}|{}|{}",
        workflow_id, plan_version, base_head_sha, patch_digest, commit_message, model_id, effort
    );
    let candidate_fingerprint = sha256_bytes(fp_raw.as_bytes());
    let dig_raw = format!("{}|{}", candidate_fingerprint, acceptance_id);
    let candidate_digest = sha256_bytes(dig_raw.as_bytes());
    (candidate_fingerprint, candidate_digest)
}

pub struct CreateCandidateInput<'a> {
    pub repo: &'a Path,
    pub workflow_id: &'a str,
    pub plan_version: u32,
    pub accepted_plan_version: u32,
    pub acceptance_id: &'a str,
    pub evidence_all_valid: bool,
    pub luna_available: bool,
    pub hunks: &'a [DiffHunk],
    pub owned_hunk_keys: &'a BTreeSet<String>, // "<path>#<hunk_id>"
    pub commit_message: &'a str,
    pub origin: &'a str,
    pub allow_when_user_index_present: bool,
}

/// Phase 1/3: Validates all safety gates and freezes an immutable `CommitCandidate`.
pub fn create_commit_candidate(
    input: CreateCandidateInput<'_>,
) -> Result<CommitCandidate, CommitExecutionResult> {
    if !input.luna_available {
        return Err(CommitExecutionResult {
            ok: false,
            status: CodePreservationStatus::WaitingCommit,
            deduplicated: false,
            commit_hash: String::new(),
            error_code: Some("LUNA_UNAVAILABLE".into()),
            message: format!(
                "Codex Luna – Low ({} · {}) tạm thời không khả dụng. Giữ waiting_commit; KHÔNG fallback sang model khác và không chặn workflow khác.",
                LUNA_MODEL_ID, LUNA_EFFORT
            ),
        });
    }
    if input.accepted_plan_version == 0 || input.accepted_plan_version != input.plan_version {
        return Err(CommitExecutionResult {
            ok: false,
            status: CodePreservationStatus::NotReady,
            deduplicated: false,
            commit_hash: String::new(),
            error_code: Some("PLAN_VERSION_NOT_ACCEPTED".into()),
            message: format!(
                "Phiên bản kế hoạch v{} chưa được nghiệm thu (bản đã nghiệm thu: v{}).",
                input.plan_version, input.accepted_plan_version
            ),
        });
    }
    if !input.evidence_all_valid {
        return Err(CommitExecutionResult {
            ok: false,
            status: CodePreservationStatus::BlockedDrift,
            deduplicated: false,
            commit_hash: String::new(),
            error_code: Some("EVIDENCE_OUTDATED".into()),
            message: "Còn bằng chứng lỗi thời hoặc vô hiệu — không được tạo commit candidate."
                .into(),
        });
    }

    let selected: Vec<DiffHunk> = input.hunks.iter().filter(|h| h.selected).cloned().collect();
    if selected.is_empty() {
        return Err(CommitExecutionResult {
            ok: false,
            status: CodePreservationStatus::NotReady,
            deduplicated: false,
            commit_hash: String::new(),
            error_code: Some("EMPTY_HUNKS".into()),
            message: "Chưa chọn hunk nào để commit.".into(),
        });
    }
    for h in &selected {
        if h.overlapping {
            return Err(CommitExecutionResult {
                ok: false,
                status: CodePreservationStatus::BlockedLock,
                deduplicated: false,
                commit_hash: String::new(),
                error_code: Some("OVERLAPPING_HUNK".into()),
                message: format!(
                    "Hunk {}#{} bị chồng lấn giữa nhiều task — cần tách thủ công.",
                    h.path, h.hunk_id
                ),
            });
        }
        let key = format!("{}#{}", h.path, h.hunk_id);
        if h.owner_workflow_id != input.workflow_id || !input.owned_hunk_keys.contains(&key) {
            return Err(CommitExecutionResult {
                ok: false,
                status: CodePreservationStatus::NotReady,
                deduplicated: false,
                commit_hash: String::new(),
                error_code: Some("INVALID_HUNKS".into()),
                message: format!("Hunk {} không thuộc workflow {}.", key, input.workflow_id),
            });
        }
    }

    if !input.allow_when_user_index_present {
        let staged = git_staged_paths(input.repo).map_err(|e| CommitExecutionResult {
            ok: false,
            status: CodePreservationStatus::BlockedIndex,
            deduplicated: false,
            commit_hash: String::new(),
            error_code: Some("GIT_INDEX_ERROR".into()),
            message: format!("Không kiểm tra được Git index người dùng (fail-closed): {}", e),
        })?;
        if !staged.is_empty() {
            return Err(CommitExecutionResult {
                ok: false,
                status: CodePreservationStatus::BlockedIndex,
                deduplicated: false,
                commit_hash: String::new(),
                error_code: Some("USER_STAGED_INDEX_PRESENT".into()),
                message: format!(
                    "Git index đang có tệp staged của người dùng ({}). Giữ nguyên an toàn, không cuốn vào commit.",
                    staged.join(", ")
                ),
            });
        }
    }

    let base_head = git_head_sha(input.repo).map_err(|e| CommitExecutionResult {
        ok: false,
        status: CodePreservationStatus::Failed,
        deduplicated: false,
        commit_hash: String::new(),
        error_code: Some("GIT_HEAD_ERROR".into()),
        message: e,
    })?;

    let patch_digest = compute_commit_patch_digest(&selected);
    let (candidate_fingerprint, candidate_digest) = recompute_candidate_hashes(
        input.workflow_id,
        input.plan_version,
        &base_head,
        &patch_digest,
        input.commit_message,
        LUNA_MODEL_ID,
        LUNA_EFFORT,
        input.acceptance_id,
    );

    Ok(CommitCandidate {
        candidate_id: format!("CAND-{}", &Uuid::new_v4().simple().to_string()[..8].to_uppercase()),
        workflow_id: input.workflow_id.to_string(),
        plan_version: input.plan_version,
        accepted_plan_version: input.accepted_plan_version,
        acceptance_id: input.acceptance_id.to_string(),
        base_head_sha: base_head,
        selected_hunks: selected,
        patch_digest,
        commit_message: input.commit_message.to_string(),
        model_id: LUNA_MODEL_ID.to_string(),
        effort: LUNA_EFFORT.to_string(),
        candidate_fingerprint,
        candidate_digest,
        origin: input.origin.to_string(),
        created_at_ms: Utc::now().timestamp_millis(),
    })
}

/// Phase 2/3: Approves a frozen candidate by exact `(candidate_id, candidate_digest)`.
pub fn approve_commit_candidate(
    cand: &CommitCandidate,
    caller_candidate_id: &str,
    caller_digest: &str,
    approved_by: &str,
) -> Result<CommitApproval, &'static str> {
    if cand.candidate_id != caller_candidate_id || cand.candidate_digest != caller_digest {
        return Err("CANDIDATE_STALE");
    }
    Ok(CommitApproval {
        candidate_id: cand.candidate_id.clone(),
        candidate_digest: cand.candidate_digest.clone(),
        approved_at_ms: Utc::now().timestamp_millis(),
        approved_by: approved_by.to_string(),
    })
}

/// Phase 3/3: Executes local selective hunk commit via temporary `GIT_INDEX_FILE`.
/// Deduplicates against `v31_commit_journal` **BEFORE** HEAD drift check!
pub fn execute_local_commit(
    repo: &Path,
    store: &StateStore,
    locks: &mut WorkspaceLockTable,
    cand: &CommitCandidate,
    approval: Option<&CommitApproval>,
    current_commit_message: &str,
    current_plan_version: u32,
    request_id: &str,
    luna_available: bool,
    simulate_lost_ack: bool,
) -> CommitExecutionResult {
    if !luna_available {
        return CommitExecutionResult {
            ok: false,
            status: CodePreservationStatus::WaitingCommit,
            deduplicated: false,
            commit_hash: String::new(),
            error_code: Some("LUNA_UNAVAILABLE".into()),
            message: "Luna – Low tạm thời không khả dụng — giữ waiting_commit.".into(),
        };
    }

    // P1-1: Enforce Decision 2.3 strictly — ONLY gpt-6-luna / low, zero fallback or tampered model_id!
    if cand.model_id != LUNA_MODEL_ID || cand.effort != LUNA_EFFORT {
        return CommitExecutionResult {
            ok: false,
            status: CodePreservationStatus::WaitingCommit,
            deduplicated: false,
            commit_hash: String::new(),
            error_code: Some("INVALID_LUNA_MODEL".into()),
            message: format!(
                "Chỉ chấp nhận {} / {} — từ chối model '{}/{}'.",
                LUNA_MODEL_ID, LUNA_EFFORT, cand.model_id, cand.effort
            ),
        };
    }

    // P0-1: Recompute patch_digest, candidate_fingerprint, and candidate_digest from immutable fields!
    let expected_patch_digest = compute_commit_patch_digest(&cand.selected_hunks);
    let (expected_fp, expected_digest) = recompute_candidate_hashes(
        &cand.workflow_id,
        cand.plan_version,
        &cand.base_head_sha,
        &expected_patch_digest,
        &cand.commit_message,
        &cand.model_id,
        &cand.effort,
        &cand.acceptance_id,
    );
    if cand.patch_digest != expected_patch_digest
        || cand.candidate_fingerprint != expected_fp
        || cand.candidate_digest != expected_digest
    {
        return CommitExecutionResult {
            ok: false,
            status: CodePreservationStatus::CandidateStale,
            deduplicated: false,
            commit_hash: String::new(),
            error_code: Some("CANDIDATE_TAMPERED".into()),
            message: "Nội dung candidate không khớp mã băm SHA-256 đã đóng băng — phải tạo & duyệt lại."
                .into(),
        };
    }

    let Some(app) = approval else {
        return CommitExecutionResult {
            ok: false,
            status: CodePreservationStatus::ReviewReady,
            deduplicated: false,
            commit_hash: String::new(),
            error_code: Some("CANDIDATE_NOT_APPROVED".into()),
            message: "Candidate chưa được phê duyệt.".into(),
        };
    };
    if app.candidate_id != cand.candidate_id || app.candidate_digest != cand.candidate_digest {
        return CommitExecutionResult {
            ok: false,
            status: CodePreservationStatus::CandidateStale,
            deduplicated: false,
            commit_hash: String::new(),
            error_code: Some("CANDIDATE_NOT_APPROVED".into()),
            message: "Phê duyệt không khớp digest của candidate.".into(),
        };
    }

    // CRITICAL ORDERING: Deduplicate by `request_id || candidate_fingerprint` BEFORE HEAD drift check!
    if let Ok(Some(existing_hash)) =
        store.v31_find_commit_journal(request_id, &cand.candidate_fingerprint)
    {
        return CommitExecutionResult {
            ok: true,
            status: CodePreservationStatus::Committed,
            deduplicated: true,
            commit_hash: existing_hash.clone(),
            error_code: None,
            message: format!("Đã tồn tại commit #{} cho cùng candidate.", existing_hash),
        };
    }

    let cur_head = match git_head_sha(repo) {
        Ok(h) => h,
        Err(e) => {
            return CommitExecutionResult {
                ok: false,
                status: CodePreservationStatus::Failed,
                deduplicated: false,
                commit_hash: String::new(),
                error_code: Some("GIT_HEAD_ERROR".into()),
                message: e,
            };
        }
    };
    if cur_head != cand.base_head_sha
        || current_commit_message != cand.commit_message
        || current_plan_version != cand.plan_version
    {
        return CommitExecutionResult {
            ok: false,
            status: CodePreservationStatus::CandidateStale,
            deduplicated: false,
            commit_hash: String::new(),
            error_code: Some("CANDIDATE_STALE".into()),
            message: "Candidate đã lỗi thời so với HEAD / thông điệp / phiên bản kế hoạch hiện tại."
                .into(),
        };
    }

    let ws_key = repo.to_string_lossy().to_string();
    let op_id = format!("CMT-{}", &Uuid::new_v4().simple().to_string()[..8]);
    if let Err(code) = locks.acquire(WorkspaceLockRecord {
        workspace_root: ws_key.clone(),
        workflow_id: cand.workflow_id.clone(),
        step_id: String::new(),
        agent: "Codex Luna – Low".into(),
        operation_id: op_id.clone(),
        lock_kind: "commit_tx".into(),
        paths: cand.selected_hunks.iter().map(|h| h.path.clone()).collect(),
        acquired_at_ms: Utc::now().timestamp_millis(),
        status: WorkspaceLockStatus::Active,
    }) {
        return CommitExecutionResult {
            ok: false,
            status: CodePreservationStatus::BlockedLock,
            deduplicated: false,
            commit_hash: String::new(),
            error_code: Some(code.into()),
            message: "Không thể lấy khóa ghi commit_tx trên workspace.".into(),
        };
    }

    // Build combined unified patch from immutable selected hunks using temporary GIT_INDEX_FILE.
    let tmp_dir = std::env::temp_dir().join(format!("bridge_v31_cmt_{}", Uuid::new_v4().simple()));
    let _ = std::fs::create_dir_all(&tmp_dir);
    let tmp_index: PathBuf = tmp_dir.join("tmp.index");
    let patch_path: PathBuf = tmp_dir.join("selected.patch");

    let mut patch_text = String::new();
    for h in &cand.selected_hunks {
        patch_text.push_str(&h.header);
        patch_text.push_str(&h.patch_body);
        if !patch_text.ends_with('\n') {
            patch_text.push('\n');
        }
    }

    let cleanup = |locks: &mut WorkspaceLockTable| {
        let _ = locks.release(&ws_key, &op_id);
        let _ = std::fs::remove_dir_all(&tmp_dir);
    };

    if let Err(e) = std::fs::write(&patch_path, &patch_text) {
        cleanup(locks);
        return CommitExecutionResult {
            ok: false,
            status: CodePreservationStatus::Failed,
            deduplicated: false,
            commit_hash: String::new(),
            error_code: Some("COMMIT_FAILED_WIP_PRESERVED".into()),
            message: format!("Không ghi được patch tạm: {}", e),
        };
    }

    let read_tree = git_cmd(repo)
        .env("GIT_INDEX_FILE", &tmp_index)
        .args(["read-tree", "HEAD"])
        .output();
    if !matches!(read_tree, Ok(ref o) if o.status.success()) {
        cleanup(locks);
        return CommitExecutionResult {
            ok: false,
            status: CodePreservationStatus::Failed,
            deduplicated: false,
            commit_hash: String::new(),
            error_code: Some("COMMIT_FAILED_WIP_PRESERVED".into()),
            message: "git read-tree HEAD trên index tạm thất bại; WIP giữ nguyên.".into(),
        };
    }

    let apply_chk = git_cmd(repo)
        .env("GIT_INDEX_FILE", &tmp_index)
        .args(["apply", "--cached", "--check", &patch_path.to_string_lossy()])
        .output();
    if !matches!(apply_chk, Ok(ref o) if o.status.success()) {
        cleanup(locks);
        return CommitExecutionResult {
            ok: false,
            status: CodePreservationStatus::Failed,
            deduplicated: false,
            commit_hash: String::new(),
            error_code: Some("COMMIT_FAILED_WIP_PRESERVED".into()),
            message: "git apply --cached --check thất bại; đã giữ nguyên working tree và index người dùng."
                .into(),
        };
    }

    let apply = git_cmd(repo)
        .env("GIT_INDEX_FILE", &tmp_index)
        .args(["apply", "--cached", &patch_path.to_string_lossy()])
        .output();
    if !matches!(apply, Ok(ref o) if o.status.success()) {
        cleanup(locks);
        return CommitExecutionResult {
            ok: false,
            status: CodePreservationStatus::Failed,
            deduplicated: false,
            commit_hash: String::new(),
            error_code: Some("COMMIT_FAILED_WIP_PRESERVED".into()),
            message: "git apply --cached thất bại; đã giữ nguyên WIP.".into(),
        };
    }

    let cmt = git_cmd(repo)
        .env("GIT_INDEX_FILE", &tmp_index)
        .args(["commit", "-m", &cand.commit_message])
        .output();
    if !matches!(cmt, Ok(ref o) if o.status.success()) {
        let stderr = cmt
            .map(|o| String::from_utf8_lossy(&o.stderr).trim().to_string())
            .unwrap_or_default();
        cleanup(locks);
        return CommitExecutionResult {
            ok: false,
            status: CodePreservationStatus::Failed,
            deduplicated: false,
            commit_hash: String::new(),
            error_code: Some("COMMIT_FAILED_WIP_PRESERVED".into()),
            message: format!("git commit thất bại (WIP giữ nguyên): {}", stderr),
        };
    }

    let new_hash = match git_head_sha(repo) {
        Ok(h) if !h.is_empty() => h,
        Ok(_) => {
            cleanup(locks);
            return CommitExecutionResult {
                ok: false,
                status: CodePreservationStatus::Failed,
                deduplicated: false,
                commit_hash: String::new(),
                error_code: Some("COMMIT_JOURNAL_ERROR".into()),
                message: "Git đã commit nhưng không đọc được commit hash mới.".into(),
            };
        }
        Err(e) => {
            cleanup(locks);
            return CommitExecutionResult {
                ok: false,
                status: CodePreservationStatus::Failed,
                deduplicated: false,
                commit_hash: String::new(),
                error_code: Some("COMMIT_JOURNAL_ERROR".into()),
                message: format!("Git đã commit nhưng lỗi đọc HEAD mới: {}", e),
            };
        }
    };
    if let Err(e) = store.v31_insert_commit_journal(
        &new_hash,
        &cand.workflow_id,
        &cand.candidate_id,
        &cand.candidate_fingerprint,
        request_id,
        &cand.origin,
        Utc::now().timestamp_millis(),
    ) {
        cleanup(locks);
        return CommitExecutionResult {
            ok: false,
            status: CodePreservationStatus::LostAck,
            deduplicated: false,
            commit_hash: new_hash,
            error_code: Some("COMMIT_JOURNAL_WRITE_FAILED".into()),
            message: format!("Git đã commit cục bộ nhưng lỗi ghi commitJournal: {}", e),
        };
    }
    cleanup(locks);

    if simulate_lost_ack {
        return CommitExecutionResult {
            ok: false,
            status: CodePreservationStatus::LostAck,
            deduplicated: false,
            commit_hash: String::new(),
            error_code: Some("ACK_LOST_AFTER_COMMIT".into()),
            message: "Mất ACK sau khi Git đã commit cục bộ — hãy đối soát commitJournal (không gửi lại commit).".into(),
        };
    }

    CommitExecutionResult {
        ok: true,
        status: CodePreservationStatus::Committed,
        deduplicated: false,
        commit_hash: new_hash.clone(),
        error_code: None,
        message: format!("Đã commit cục bộ #{} (không push/pull/amend).", new_hash),
    }
}

/// Reconciles `lost_ack` by checking durable `v31_commit_journal` — never re-runs `git commit`.
pub fn reconcile_commit_after_disconnect(
    store: &StateStore,
    request_id: &str,
    candidate_fingerprint: &str,
) -> Option<String> {
    store
        .v31_find_commit_journal(request_id, candidate_fingerprint)
        .ok()
        .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn init_temp_git_repo(tag: &str) -> (PathBuf, StateStore) {
        let dir = std::env::temp_dir().join(format!("bridge_v31_git_{}_{}", tag, Uuid::new_v4().simple()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = dir.join("state.sqlite");
        let store = StateStore::open_at(db).unwrap();

        let run = |args: &[&str]| {
            let out = git_cmd(&dir).args(args).output().unwrap();
            assert!(
                out.status.success(),
                "git {:?} failed: {}",
                args,
                String::from_utf8_lossy(&out.stderr)
            );
        };
        run(&["init", "-b", "main"]);
        run(&["config", "user.name", "Bridge Test"]);
        run(&["config", "user.email", "test@bridge.local"]);

        let mut content = String::from("fn a() -> i32 { 1 }\n");
        for i in 0..18 {
            content.push_str(&format!("const S{}: i32 = {};\n", i, i));
        }
        content.push_str("fn b() -> i32 { 2 }\n");
        std::fs::write(dir.join("app.rs"), content).unwrap();
        std::fs::write(dir.join("user_wip.txt"), "base\n").unwrap();
        run(&["add", "."]);
        run(&["commit", "-m", "init"]);
        (dir, store)
    }

    #[test]
    fn v31_commit_luna_selective_hunk_dedupe_before_drift_and_wip_protection() {
        let (repo, store) = init_temp_git_repo("selective");
        let app_txt = std::fs::read_to_string(repo.join("app.rs")).unwrap();
        let edited = app_txt
            .replace("fn a() -> i32 { 1 }", "fn a() -> i32 { 100 }")
            .replace("fn b() -> i32 { 2 }", "fn b() -> i32 { 200 }");
        std::fs::write(repo.join("app.rs"), edited).unwrap();

        // User stages private WIP
        std::fs::write(repo.join("user_wip.txt"), "private staged\n").unwrap();
        git_cmd(&repo).args(["add", "user_wip.txt"]).output().unwrap();

        let raw_diff = String::from_utf8(
            git_cmd(&repo)
                .args(["diff", "-U2", "--", "app.rs"])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        let mut hunks = parse_git_diff_hunks(&raw_diff);
        assert_eq!(hunks.len(), 2);
        hunks[0].owner_workflow_id = "WF-209".into();
        hunks[0].selected = true;
        hunks[1].owner_workflow_id = "WF-215".into();
        hunks[1].selected = false;

        let mut owned = BTreeSet::new();
        owned.insert("app.rs#H1".to_string());

        // 1. Blocked when user index guard enabled
        let idx_blk = create_commit_candidate(CreateCandidateInput {
            repo: &repo,
            workflow_id: "WF-209",
            plan_version: 1,
            accepted_plan_version: 1,
            acceptance_id: "ACC-1",
            evidence_all_valid: true,
            luna_available: true,
            hunks: &hunks,
            owned_hunk_keys: &owned,
            commit_message: "fix(wf-209): update a()",
            origin: "PC",
            allow_when_user_index_present: false,
        })
        .unwrap_err();
        assert_eq!(idx_blk.error_code.as_deref(), Some("USER_STAGED_INDEX_PRESENT"));

        // 2. Luna unavailable -> waiting_commit (no fallback)
        let luna_blk = create_commit_candidate(CreateCandidateInput {
            repo: &repo,
            workflow_id: "WF-209",
            plan_version: 1,
            accepted_plan_version: 1,
            acceptance_id: "ACC-1",
            evidence_all_valid: true,
            luna_available: false,
            hunks: &hunks,
            owned_hunk_keys: &owned,
            commit_message: "fix(wf-209): update a()",
            origin: "PC",
            allow_when_user_index_present: true,
        })
        .unwrap_err();
        assert_eq!(luna_blk.status, CodePreservationStatus::WaitingCommit);
        assert_eq!(luna_blk.error_code.as_deref(), Some("LUNA_UNAVAILABLE"));

        // 3. Overlapping hunk blocked
        let mut ov_hunks = hunks.clone();
        ov_hunks[0].overlapping = true;
        let ov_err = create_commit_candidate(CreateCandidateInput {
            repo: &repo,
            workflow_id: "WF-209",
            plan_version: 1,
            accepted_plan_version: 1,
            acceptance_id: "ACC-1",
            evidence_all_valid: true,
            luna_available: true,
            hunks: &ov_hunks,
            owned_hunk_keys: &owned,
            commit_message: "fix(wf-209): update a()",
            origin: "PC",
            allow_when_user_index_present: true,
        })
        .unwrap_err();
        assert_eq!(ov_err.error_code.as_deref(), Some("OVERLAPPING_HUNK"));

        // 4. Create valid immutable candidate using temp index isolation
        let cand = create_commit_candidate(CreateCandidateInput {
            repo: &repo,
            workflow_id: "WF-209",
            plan_version: 1,
            accepted_plan_version: 1,
            acceptance_id: "ACC-1",
            evidence_all_valid: true,
            luna_available: true,
            hunks: &hunks,
            owned_hunk_keys: &owned,
            commit_message: "fix(wf-209): update a()",
            origin: "Mobile",
            allow_when_user_index_present: true,
        })
        .unwrap();

        let mut locks = WorkspaceLockTable::default();
        // Unapproved blocked
        let no_app = execute_local_commit(
            &repo,
            &store,
            &mut locks,
            &cand,
            None,
            &cand.commit_message,
            1,
            "REQ-1",
            true,
            false,
        );
        assert_eq!(no_app.error_code.as_deref(), Some("CANDIDATE_NOT_APPROVED"));

        let approval =
            approve_commit_candidate(&cand, &cand.candidate_id, &cand.candidate_digest, "User")
                .unwrap();

        // Stale message mutation blocked
        let stale = execute_local_commit(
            &repo,
            &store,
            &mut locks,
            &cand,
            Some(&approval),
            "tampered message",
            1,
            "REQ-2",
            true,
            false,
        );
        assert_eq!(stale.error_code.as_deref(), Some("CANDIDATE_STALE"));

        // Tampered model_id blocked (Decision 2.3: NO fallback / NO model swap!)
        let mut bad_model = cand.clone();
        bad_model.model_id = "other-model".into();
        let bad_model_res = execute_local_commit(
            &repo,
            &store,
            &mut locks,
            &bad_model,
            Some(&approval),
            &cand.commit_message,
            1,
            "REQ-MOD",
            true,
            false,
        );
        assert_eq!(bad_model_res.error_code.as_deref(), Some("INVALID_LUNA_MODEL"));

        // Tampered candidate payload digest blocked (P0-1 recompute!)
        let mut tampered_cand = cand.clone();
        tampered_cand.commit_message = "evil message".into();
        let tampered_res = execute_local_commit(
            &repo,
            &store,
            &mut locks,
            &tampered_cand,
            Some(&approval),
            "evil message",
            1,
            "REQ-TMP",
            true,
            false,
        );
        assert_eq!(tampered_res.error_code.as_deref(), Some("CANDIDATE_TAMPERED"));

        // Execute with simulated lost ACK -> commit succeeds on PC, client reconciles & retries with DIFFERENT requestId!
        let lost = execute_local_commit(
            &repo,
            &store,
            &mut locks,
            &cand,
            Some(&approval),
            &cand.commit_message,
            1,
            "REQ-A",
            true,
            true,
        );
        assert_eq!(lost.status, CodePreservationStatus::LostAck);
        let reconciled = reconcile_commit_after_disconnect(&store, "REQ-A", &cand.candidate_fingerprint)
            .expect("commit hash must exist in journal");

        // Retry with DIFFERENT request_id MUST return deduplicated existing hash (NOT CANDIDATE_STALE!)
        let retry = execute_local_commit(
            &repo,
            &store,
            &mut locks,
            &cand,
            Some(&approval),
            &cand.commit_message,
            1,
            "REQ-B-DIFFERENT",
            true,
            false,
        );
        assert!(retry.ok);
        assert!(retry.deduplicated);
        assert_eq!(retry.commit_hash, reconciled);

        // Verify selective hunk + user WIP staged preserved
        let show = String::from_utf8(
            git_cmd(&repo)
                .args(["show", &reconciled])
                .output()
                .unwrap()
                .stdout,
        )
        .unwrap();
        assert!(show.contains("fn a() -> i32 { 100 }"));
        assert!(!show.contains("fn b() -> i32 { 200 }"));
        assert!(git_staged_paths(&repo).unwrap().contains(&"user_wip.txt".to_string()));
        assert!(locks.locks.is_empty());

        let _ = std::fs::remove_dir_all(&repo);
    }
}
