use chrono::Utc;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::process::Command;

#[cfg(windows)]
use std::os::windows::process::CommandExt;

#[cfg(windows)]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

/// Pure-Rust FIPS 180-4 SHA-256 digest (zero external crate dependencies; KISS/YAGNI).
pub fn sha256_bytes(data: &[u8]) -> String {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];

    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = Vec::with_capacity(((data.len() + 9 + 63) / 64) * 64);
    padded.extend_from_slice(data);
    padded.push(0x80);
    while (padded.len() % 64) != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    for chunk in padded.chunks_exact(64) {
        let mut w = [0u32; 64];
        for (i, word) in w.iter_mut().take(16).enumerate() {
            let j = i * 4;
            *word = u32::from_be_bytes([chunk[j], chunk[j + 1], chunk[j + 2], chunk[j + 3]]);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }

        let mut a = h[0];
        let mut b = h[1];
        let mut c = h[2];
        let mut d = h[3];
        let mut e = h[4];
        let mut f = h[5];
        let mut g = h[6];
        let mut hh = h[7];

        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let temp1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let temp2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(temp1);
            d = c;
            c = b;
            b = a;
            a = temp1.wrapping_add(temp2);
        }

        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
        h[5] = h[5].wrapping_add(f);
        h[6] = h[6].wrapping_add(g);
        h[7] = h[7].wrapping_add(hh);
    }

    let mut hex = String::with_capacity(64);
    for word in h {
        hex.push_str(&format!("{:08x}", word));
    }
    hex
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetFileDigest {
    pub path: String,
    pub exists: bool,
    pub bytes: u64,
    pub sha256: String,
}

/// Lightweight read-only machine-observed workspace snapshot (`KL-P4-06`, `REV-R141-152`).
/// Strictly read-only: NEVER executes mutating Git commands (`git add`/`commit`/`reset`/`clean`).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceObservationSnapshot {
    pub captured_at: String,
    pub workspace_path: String,
    pub workspace_exists: bool,
    pub is_git_repo: bool,
    pub git_head: String,
    pub dirty_files: Vec<String>,
    pub target_digests: Vec<TargetFileDigest>,
    pub observation_note: String,
}

impl WorkspaceObservationSnapshot {
    pub fn summary_line(&self) -> String {
        if !self.workspace_exists {
            return format!(
                "Workspace '{}' not present on disk (captured {})",
                self.workspace_path,
                &self.captured_at[..self.captured_at.len().min(19)]
            );
        }
        let head_short = if self.git_head.len() > 10 {
            &self.git_head[..10]
        } else if self.git_head.is_empty() {
            "non-git"
        } else {
            self.git_head.as_str()
        };
        let hashed_count = self.target_digests.iter().filter(|d| d.exists).count();
        format!(
            "HEAD={} | dirty={} | hashed_targets={}/{}",
            head_short,
            self.dirty_files.len(),
            hashed_count,
            self.target_digests.len()
        )
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkspaceDiffSummary {
    pub head_changed: bool,
    pub changed_targets: Vec<String>,
    pub added_dirty_files: Vec<String>,
    pub summary: String,
}

fn run_readonly_git(workspace: &Path, args: &[&str]) -> Option<String> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(workspace).args(args);
    #[cfg(windows)]
    cmd.creation_flags(CREATE_NO_WINDOW);
    let output = cmd.output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).to_string())
}

fn resolve_target_path(workspace: &Path, target: &str) -> PathBuf {
    let p = Path::new(target.trim());
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        workspace.join(p)
    }
}

/// Captures a deterministic, read-only machine-observed workspace snapshot:
/// - `git rev-parse HEAD` (if inside a Git repository)
/// - `git status --porcelain=v1 -uall` (read-only dirty file list)
/// - SHA-256 content digests of declared `target_paths` inside the workspace.
pub fn capture_workspace_snapshot(
    workspace_path: &str,
    target_paths: &[String],
) -> WorkspaceObservationSnapshot {
    let now = Utc::now().to_rfc3339();
    let trimmed_ws = workspace_path.trim();
    if trimmed_ws.is_empty() {
        return WorkspaceObservationSnapshot {
            captured_at: now,
            workspace_path: String::new(),
            workspace_exists: false,
            is_git_repo: false,
            git_head: String::new(),
            dirty_files: vec![],
            target_digests: vec![],
            observation_note: "Workspace path unspecified.".into(),
        };
    }

    let ws_path = Path::new(trimmed_ws);
    if !ws_path.exists() {
        return WorkspaceObservationSnapshot {
            captured_at: now,
            workspace_path: trimmed_ws.to_string(),
            workspace_exists: false,
            is_git_repo: false,
            git_head: String::new(),
            dirty_files: vec![],
            target_digests: vec![],
            observation_note: "Workspace directory does not exist on disk.".into(),
        };
    }

    let git_toplevel = run_readonly_git(ws_path, &["rev-parse", "--show-toplevel"])
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let is_temp_under_unrelated_git = {
        let ws_low = trimmed_ws.replace('/', "\\").to_ascii_lowercase();
        let top_low = git_toplevel.replace('/', "\\").to_ascii_lowercase();
        ws_low.contains("\\appdata\\local\\temp\\") && !top_low.contains("\\appdata\\local\\temp\\")
    };
    let is_git_repo = !git_toplevel.is_empty() && !is_temp_under_unrelated_git;

    let git_head = if is_git_repo {
        run_readonly_git(ws_path, &["rev-parse", "HEAD"])
            .map(|s| s.trim().to_string())
            .unwrap_or_default()
    } else {
        String::new()
    };

    let dirty_files = if is_git_repo {
        run_readonly_git(ws_path, &["status", "--porcelain=v1", "-uall", "--", "."])
            .map(|out| {
                out.lines()
                    .map(|l| l.trim_end().to_string())
                    .filter(|l| !l.is_empty())
                    .take(200)
                    .collect()
            })
            .unwrap_or_default()
    } else {
        vec![]
    };

    let mut target_digests = Vec::with_capacity(target_paths.len());
    for raw in target_paths {
        let t = raw.trim();
        if t.is_empty() {
            continue;
        }
        let full = resolve_target_path(ws_path, t);
        if full.is_file() {
            match std::fs::read(&full) {
                Ok(bytes) => {
                    let len = bytes.len() as u64;
                    let hash = sha256_bytes(&bytes);
                    target_digests.push(TargetFileDigest {
                        path: t.to_string(),
                        exists: true,
                        bytes: len,
                        sha256: hash,
                    });
                }
                Err(_) => {
                    target_digests.push(TargetFileDigest {
                        path: t.to_string(),
                        exists: true,
                        bytes: 0,
                        sha256: "unreadable".into(),
                    });
                }
            }
        } else {
            target_digests.push(TargetFileDigest {
                path: t.to_string(),
                exists: full.exists(),
                bytes: 0,
                sha256: String::new(),
            });
        }
    }

    let note = if is_git_repo {
        format!(
            "Observed Git repo (HEAD={}, {} dirty entries, {} target path(s))",
            if git_head.is_empty() {
                "unborn"
            } else {
                &git_head[..git_head.len().min(10)]
            },
            dirty_files.len(),
            target_digests.len()
        )
    } else {
        format!(
            "Observed non-Git workspace ({} target path(s) hashed)",
            target_digests.len()
        )
    };

    WorkspaceObservationSnapshot {
        captured_at: now,
        workspace_path: trimmed_ws.to_string(),
        workspace_exists: true,
        is_git_repo,
        git_head,
        dirty_files,
        target_digests,
        observation_note: note,
    }
}

/// Compares pre-dispatch and post-operation workspace snapshots deterministically.
pub fn compare_workspace_snapshots(
    pre: &WorkspaceObservationSnapshot,
    post: &WorkspaceObservationSnapshot,
) -> WorkspaceDiffSummary {
    let head_changed = pre.git_head != post.git_head;
    let mut changed_targets = Vec::new();
    for after in &post.target_digests {
        let before = pre.target_digests.iter().find(|d| d.path == after.path);
        let changed = match before {
            None => after.exists,
            Some(b) => b.exists != after.exists || b.sha256 != after.sha256,
        };
        if changed {
            changed_targets.push(after.path.clone());
        }
    }
    let added_dirty_files: Vec<String> = post
        .dirty_files
        .iter()
        .filter(|entry| !pre.dirty_files.contains(entry))
        .cloned()
        .collect();

    let summary = format!(
        "head_changed={} | changed_targets={} | new_dirty_entries={}",
        head_changed,
        changed_targets.len(),
        added_dirty_files.len()
    );
    WorkspaceDiffSummary {
        head_changed,
        changed_targets,
        added_dirty_files,
        summary,
    }
}

fn normalize_manifest_rel_path(workspace: &Path, full: &Path) -> String {
    if let Ok(rel) = full.strip_prefix(workspace) {
        let s = rel.to_string_lossy().replace('\\', "/");
        s.trim_matches('/').to_string()
    } else {
        full.to_string_lossy().replace('\\', "/")
    }
}

fn collect_target_files_recursive(
    workspace: &Path,
    dir: &Path,
    out: &mut std::collections::BTreeMap<String, String>,
) -> Result<(), String> {
    let entries = std::fs::read_dir(dir)
        .map_err(|e| format!("Failed reading directory '{}': {}", dir.display(), e))?;
    let mut paths: Vec<PathBuf> = entries
        .filter_map(|e| e.ok().map(|de| de.path()))
        .collect();
    paths.sort();
    for p in paths {
        if let Some(name) = p.file_name().and_then(|n| n.to_str()) {
            if name.eq_ignore_ascii_case(".git") || name.eq_ignore_ascii_case("target") {
                continue;
            }
        }
        if p.is_dir() {
            collect_target_files_recursive(workspace, &p, out)?;
        } else if p.is_file() {
            let bytes = std::fs::read(&p)
                .map_err(|e| format!("Failed hashing target file '{}': {}", p.display(), e))?;
            let key = normalize_manifest_rel_path(workspace, &p);
            out.insert(key, sha256_bytes(&bytes));
        }
    }
    Ok(())
}

/// Computes a deterministic sorted map `normalized_relative_path -> sha256_hex`
/// across all declared `target_paths` inside `workspace_path` (`VI.9`, `VCP Addendum`, `EIC12`).
/// - Files record their exact 64-char SHA-256 hex digest.
/// - Directories expand recursively in deterministic order (skipping `.git` and `target`).
/// - Missing paths record `"__ABSENT__"` so post-review file creation or deletion is also detected!
pub fn compute_target_files_digest_manifest(
    workspace_path: &str,
    target_paths: &[String],
) -> Result<std::collections::BTreeMap<String, String>, String> {
    let trimmed_ws = workspace_path.trim();
    if trimmed_ws.is_empty() {
        return Err("Workspace path is empty.".into());
    }
    let ws = Path::new(trimmed_ws);
    if !ws.exists() || !ws.is_dir() {
        return Err(format!("Workspace directory '{}' does not exist.", trimmed_ws));
    }

    let mut manifest = std::collections::BTreeMap::new();
    for raw in target_paths {
        let t = raw.trim();
        if t.is_empty() {
            continue;
        }
        let full = resolve_target_path(ws, t);
        if full.is_file() {
            let bytes = std::fs::read(&full)
                .map_err(|e| format!("Failed reading target file '{}': {}", full.display(), e))?;
            let key = normalize_manifest_rel_path(ws, &full);
            manifest.insert(key, sha256_bytes(&bytes));
        } else if full.is_dir() {
            let before_len = manifest.len();
            collect_target_files_recursive(ws, &full, &mut manifest)?;
            if manifest.len() == before_len {
                let key = normalize_manifest_rel_path(ws, &full);
                manifest.insert(format!("{}/__EMPTY_DIR__", key), "__EMPTY_DIR__".into());
            }
        } else {
            let clean_rel = t.replace('\\', "/").trim_matches('/').to_string();
            manifest.insert(clean_rel, "__ABSENT__".into());
        }
    }
    Ok(manifest)
}

/// Formats a compact, deterministic human- and machine-readable fingerprint block for prompts & artifacts.
pub fn format_digest_manifest_summary(
    manifest: &std::collections::BTreeMap<String, String>,
) -> String {
    if manifest.is_empty() {
        return "None (no target files captured)".into();
    }
    let mut lines = Vec::with_capacity(manifest.len().min(25) + 1);
    for (idx, (path, hash)) in manifest.iter().enumerate() {
        if idx >= 24 {
            lines.push(format!("... (+{} additional hashed files)", manifest.len() - 24));
            break;
        }
        let short_hash = if hash.len() > 16 && !hash.starts_with("__") {
            format!("{}..{}", &hash[..12], &hash[hash.len() - 4..])
        } else {
            hash.clone()
        };
        lines.push(format!("- `{}` => sha256:`{}`", path, short_hash));
    }
    lines.join("\n")
}
