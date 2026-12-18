use crate::orchestration::{OperationKind, OperationState, OrchestratedTask, RuntimeOperation};
use crate::storage::{sanitize_bridge_docs_folder, AppSettingsRecord};
use chrono::Utc;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GitignoreBridgeStatus {
    #[default]
    MissingWorkspace,
    NotGitRepo,
    Ignored,
    NotIgnored,
}

/// Resolves the sanitized `.bridge` root directory inside `workspace_path`.
pub fn resolve_bridge_docs_root(workspace_path: &str, folder_setting: &str) -> PathBuf {
    let clean_rel = sanitize_bridge_docs_folder(folder_setting);
    let mut root = PathBuf::from(workspace_path.trim());
    for seg in clean_rel.split('/') {
        if !seg.is_empty() {
            root.push(seg);
        }
    }
    root
}

/// Checks whether `<workspace_path>\.gitignore` already contains an entry ignoring `folder_setting`.
pub fn inspect_gitignore_bridge_status(
    workspace_path: &str,
    folder_setting: &str,
) -> GitignoreBridgeStatus {
    let ws = Path::new(workspace_path.trim());
    if workspace_path.trim().is_empty() || !ws.exists() || !ws.is_dir() {
        return GitignoreBridgeStatus::MissingWorkspace;
    }
    if !ws.join(".git").exists() {
        return GitignoreBridgeStatus::NotGitRepo;
    }
    let clean_rel = sanitize_bridge_docs_folder(folder_setting);
    let gitignore_path = ws.join(".gitignore");
    let Ok(existing) = std::fs::read_to_string(&gitignore_path) else {
        return GitignoreBridgeStatus::NotIgnored;
    };
    if gitignore_contains_bridge_folder(&existing, &clean_rel) {
        GitignoreBridgeStatus::Ignored
    } else {
        GitignoreBridgeStatus::NotIgnored
    }
}

fn gitignore_contains_bridge_folder(content: &str, clean_rel: &str) -> bool {
    let target_low = clean_rel.trim_matches('/').to_ascii_lowercase();
    if target_low.is_empty() {
        return false;
    }
    let c1 = target_low.clone();
    let c2 = format!("{}/", target_low);
    let c3 = format!("/{}", target_low);
    let c4 = format!("/{}/", target_low);
    let c5 = format!("{}/**", target_low);
    let c6 = format!("/{}/**", target_low);

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with('!') {
            continue;
        }
        let norm = line.replace('\\', "/").to_ascii_lowercase();
        if norm == c1 || norm == c2 || norm == c3 || norm == c4 || norm == c5 || norm == c6 {
            return true;
        }
    }
    false
}

/// Idempotently appends `<folder>/` to `<workspace_path>\.gitignore` when `<workspace_path>\.git` exists.
/// Returns `Ok(true)` if newly added, `Ok(false)` if already ignored or workspace is not a Git repository.
pub fn ensure_bridge_folder_in_gitignore(
    workspace_path: &str,
    folder_setting: &str,
) -> Result<bool, String> {
    let ws = Path::new(workspace_path.trim());
    if workspace_path.trim().is_empty() || !ws.exists() || !ws.is_dir() {
        return Err(format!(
            "Workspace directory does not exist: '{}'",
            workspace_path
        ));
    }
    if !ws.join(".git").exists() {
        return Ok(false);
    }
    let clean_rel = sanitize_bridge_docs_folder(folder_setting);
    let gitignore_path = ws.join(".gitignore");
    let existing = std::fs::read_to_string(&gitignore_path).unwrap_or_default();
    if gitignore_contains_bridge_folder(&existing, &clean_rel) {
        return Ok(false);
    }

    let mut updated = existing;
    if !updated.is_empty() && !updated.ends_with('\n') {
        updated.push('\n');
    }
    if !updated.is_empty() && !updated.ends_with("\n\n") && !updated.ends_with("\r\n\r\n") {
        updated.push('\n');
    }
    updated.push_str("# Bridge V2 local multi-plan & agent working notes\n");
    updated.push_str(&format!("{}/\n", clean_rel));

    std::fs::write(&gitignore_path, updated).map_err(|e| {
        format!(
            "Failed updating .gitignore at '{}': {}",
            gitignore_path.display(),
            e
        )
    })?;
    Ok(true)
}

/// Counts exported plan subdirectories inside `<workspace_path>\<bridge_docs_folder>\plans\`.
pub fn count_exported_plan_folders(workspace_path: &str, folder_setting: &str) -> usize {
    let ws = Path::new(workspace_path.trim());
    if workspace_path.trim().is_empty() || !ws.exists() || !ws.is_dir() {
        return 0;
    }
    let plans_dir = resolve_bridge_docs_root(workspace_path, folder_setting).join("plans");
    let Ok(entries) = std::fs::read_dir(plans_dir) else {
        return 0;
    };
    entries
        .filter_map(Result::ok)
        .filter(|e| e.path().is_dir())
        .count()
}

fn slugify_plan_title(title: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = false;
    for ch in title.trim().chars() {
        let mapped = match ch {
            'à' | 'á' | 'ạ' | 'ả' | 'ã' | 'â' | 'ầ' | 'ấ' | 'ậ' | 'ẩ' | 'ẫ' | 'ă' | 'ằ' | 'ắ'
            | 'ặ' | 'ẳ' | 'ẵ' | 'À' | 'Á' | 'Ạ' | 'Ả' | 'Ã' | 'Â' | 'Ầ' | 'Ấ' | 'Ậ' | 'Ẩ' | 'Ẫ'
            | 'Ă' | 'Ằ' | 'Ắ' | 'Ặ' | 'Ẳ' | 'Ẵ' => Some('a'),
            'è' | 'é' | 'ẹ' | 'ẻ' | 'ẽ' | 'ê' | 'ề' | 'ế' | 'ệ' | 'ể' | 'ễ' | 'È' | 'É' | 'Ẹ'
            | 'Ẻ' | 'Ẽ' | 'Ê' | 'Ề' | 'Ế' | 'Ệ' | 'Ể' | 'Ễ' => Some('e'),
            'ì' | 'í' | 'ị' | 'ỉ' | 'ĩ' | 'Ì' | 'Í' | 'Ị' | 'Ỉ' | 'Ĩ' => Some('i'),
            'ò' | 'ó' | 'ọ' | 'ỏ' | 'õ' | 'ô' | 'ồ' | 'ố' | 'ộ' | 'ổ' | 'ỗ' | 'ơ' | 'ờ' | 'ớ'
            | 'ợ' | 'ở' | 'ỡ' | 'Ò' | 'Ó' | 'Ọ' | 'Ỏ' | 'Õ' | 'Ô' | 'Ồ' | 'Ố' | 'Ộ' | 'Ổ' | 'Ỗ'
            | 'Ơ' | 'Ờ' | 'Ớ' | 'Ợ' | 'Ở' | 'Ỡ' => Some('o'),
            'ù' | 'ú' | 'ụ' | 'ủ' | 'ũ' | 'ư' | 'ừ' | 'ứ' | 'ự' | 'ử' | 'ữ' | 'Ù' | 'Ú' | 'Ụ'
            | 'Ủ' | 'Ũ' | 'Ư' | 'Ừ' | 'Ứ' | 'Ự' | 'Ử' | 'Ữ' => Some('u'),
            'ỳ' | 'ý' | 'ỵ' | 'ỷ' | 'ỹ' | 'Ỳ' | 'Ý' | 'Ỵ' | 'Ỷ' | 'Ỹ' => Some('y'),
            'đ' | 'Đ' => Some('d'),
            c if c.is_ascii_alphanumeric() => Some(c.to_ascii_lowercase()),
            _ => None,
        };
        if let Some(ascii) = mapped {
            out.push(ascii);
            prev_dash = false;
            if out.len() >= 36 {
                break;
            }
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
    }
    while out.ends_with('-') {
        out.pop();
    }
    if out.is_empty() {
        "workflow".to_string()
    } else {
        out
    }
}

/// Deterministic plan subdirectory name (`<YYYY-MM-DD>_<TASK-ID>_<slug>`) derived from `task.created_at`
/// so re-syncing the same task across midnight never creates duplicate folders.
pub fn task_plan_folder_name(task: &OrchestratedTask) -> String {
    let date_prefix = if task.created_at.len() >= 10
        && task.created_at.as_bytes().get(4) == Some(&b'-')
        && task.created_at.as_bytes().get(7) == Some(&b'-')
    {
        &task.created_at[..10]
    } else {
        "2026-01-01"
    };
    let clean_tid: String = task
        .task_id
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let slug = slugify_plan_title(&task.title);
    format!("{}_{}_{}", date_prefix, clean_tid, slug)
}

#[derive(Debug, Clone)]
pub struct SyncedTaskDocPaths {
    pub plan_md: PathBuf,
    pub impl_md: Option<PathBuf>,
    pub verify_md: Option<PathBuf>,
    pub review_vcp_md: Option<PathBuf>,
}

/// Synchronizes all structured Markdown files (`01-ke-hoach.md`, `02-thuc-thi.md`,
/// `03-kiem-chung-doc-lap.md`, `04-nghiem-thu-vcp.md`) for `task` inside
/// `<task.workspace_path>\<bridge_docs_folder>\plans\<YYYY-MM-DD>_<TASK-ID>_<slug>\`,
/// ensures `<bridge_docs_folder>\notes\` exists, optionally updates `.gitignore`, and refreshes `INDEX.md`.
#[allow(dead_code)]
pub fn sync_task_bridge_documents(
    settings: &AppSettingsRecord,
    task: &OrchestratedTask,
    all_workspace_tasks: &[OrchestratedTask],
    all_operations: &[RuntimeOperation],
    vcp_summary_by_task: &std::collections::HashMap<String, String>,
) -> Result<Option<SyncedTaskDocPaths>, String> {
    sync_task_bridge_documents_with_options(
        settings,
        task,
        all_workspace_tasks,
        all_operations,
        vcp_summary_by_task,
        true,
    )
}

/// Synchronizes structured Markdown files for `task` and rebuilds `INDEX.md` only when `rebuild_index == true`
/// so multi-task sync loops run in $O(N)$ instead of $O(N^2)$ (`Stage 4B AUD-07`).
pub fn sync_task_bridge_documents_with_options(
    settings: &AppSettingsRecord,
    task: &OrchestratedTask,
    all_workspace_tasks: &[OrchestratedTask],
    all_operations: &[RuntimeOperation],
    vcp_summary_by_task: &std::collections::HashMap<String, String>,
    rebuild_index: bool,
) -> Result<Option<SyncedTaskDocPaths>, String> {
    if !settings.bridge_docs_enabled {
        return Ok(None);
    }
    let ws = Path::new(task.workspace_path.trim());
    if task.workspace_path.trim().is_empty() || !ws.exists() || !ws.is_dir() {
        return Ok(None);
    }

    if settings.bridge_docs_auto_gitignore && ws.join(".git").exists() {
        let _ = ensure_bridge_folder_in_gitignore(&task.workspace_path, &settings.bridge_docs_folder);
    }

    let bridge_root = resolve_bridge_docs_root(&task.workspace_path, &settings.bridge_docs_folder);
    let plans_root = bridge_root.join("plans");
    let notes_root = bridge_root.join("notes");
    let folder_name = task_plan_folder_name(task);
    let plan_dir = plans_root.join(&folder_name);

    std::fs::create_dir_all(&plan_dir)
        .map_err(|e| format!("Failed creating plan folder '{}': {}", plan_dir.display(), e))?;
    std::fs::create_dir_all(&notes_root)
        .map_err(|e| format!("Failed creating notes folder '{}': {}", notes_root.display(), e))?;

    let mut task_ops: Vec<&RuntimeOperation> = all_operations
        .iter()
        .filter(|o| o.task_id == task.task_id)
        .collect();
    task_ops.sort_by_key(|o| o.sequence_order);

    // 1. Always write `01-ke-hoach.md`
    let plan_md_path = plan_dir.join("01-ke-hoach.md");
    let mut plan_md = String::new();
    plan_md.push_str(&format!("# Kế hoạch Quy trình — {} (`{}`)\n\n", task.title, task.task_id));
    plan_md.push_str(&format!("- **Dự án:** `{}`\n", task.project_id));
    plan_md.push_str(&format!("- **Thư mục gốc:** `{}`\n", task.workspace_path));
    plan_md.push_str(&format!("- **Trạng thái hiện tại:** `{}`\n", task.state.label()));
    plan_md.push_str(&format!(
        "- **Đội hình điều phối:** Giám sát `{}` · Thực thi `{}` · Kiểm chứng Độc lập `{}`\n",
        task.supervisor_slot.display_name(),
        task.executor_slot.display_name(),
        task.verifier_slot.display_name()
    ));
    plan_md.push_str(&format!(
        "- **Phạm vi tệp mục tiêu (`target_paths`):** {}\n",
        if task.target_paths.is_empty() {
            "—".to_string()
        } else {
            task.target_paths
                .iter()
                .map(|p| format!("`{}`", p))
                .collect::<Vec<_>>()
                .join(", ")
        }
    ));
    if !task.depends_on.is_empty() {
        plan_md.push_str(&format!(
            "- **Phụ thuộc tác vụ trước (`depends_on`):** {}\n",
            task.depends_on.join(", ")
        ));
    }
    plan_md.push_str(&format!("- **Tạo lúc:** `{}`\n", task.created_at));
    plan_md.push_str(&format!("- **Cập nhật lúc:** `{}`\n\n", task.updated_at));
    plan_md.push_str("## Mục tiêu Kỹ thuật\n\n");
    plan_md.push_str(if task.objective.trim().is_empty() {
        "Thực thi có phạm vi và kiểm chứng độc lập.\n"
    } else {
        &task.objective
    });
    if !plan_md.ends_with('\n') {
        plan_md.push('\n');
    }

    let survey_ops: Vec<&&RuntimeOperation> = task_ops
        .iter()
        .filter(|o| {
            matches!(
                o.kind,
                OperationKind::FrameTaskPrompt | OperationKind::SurveyOrResearch
            ) && (o.state == OperationState::Completed || !o.evidence_summary.is_empty())
        })
        .collect();
    if !survey_ops.is_empty() {
        plan_md.push_str("\n## Kết quả Khảo sát & Định khung\n\n");
        for sop in survey_ops {
            plan_md.push_str(&format!(
                "### `{}` — {} (`{}`)\n\n{}\n\n",
                sop.operation_id,
                sop.kind.label(),
                sop.slot_id.display_name(),
                if sop.evidence_summary.trim().is_empty() {
                    "(Hoàn tất)"
                } else {
                    sop.evidence_summary.trim()
                }
            ));
        }
    }

    plan_md.push_str("\n## Các bước Điều phối Tuần tự (DAG)\n\n");
    for (idx, op) in task_ops.iter().enumerate() {
        plan_md.push_str(&format!(
            "{}. **`{}` — {}** · Slot `{}` (`{}`) · Độ phức tạp `{}` · Trạng thái `{}`\n",
            idx + 1,
            op.operation_id,
            op.kind.label(),
            op.slot_id.display_name(),
            op.role.label(),
            op.complexity_level,
            op.state.label()
        ));
        if !op.step_objective.trim().is_empty() {
            plan_md.push_str(&format!("   - Nhiệm vụ: {}\n", op.step_objective.trim()));
        }
    }
    std::fs::write(&plan_md_path, plan_md)
        .map_err(|e| format!("Failed writing '{}': {}", plan_md_path.display(), e))?;

    // 2. Write `02-thuc-thi.md` when implementation/revision steps have executed
    let impl_ops: Vec<&&RuntimeOperation> = task_ops
        .iter()
        .filter(|o| {
            matches!(
                o.kind,
                OperationKind::ImplementChange | OperationKind::ReviseImplementation
            ) && (o.state == OperationState::Completed
                || !o.evidence_summary.is_empty()
                || !o.post_snapshot_json.is_empty()
                || !o.blocker_reason.is_empty())
        })
        .collect();
    let impl_md_path = if !impl_ops.is_empty() {
        let p = plan_dir.join("02-thuc-thi.md");
        let mut md = format!(
            "# Báo cáo Thực thi & Sửa đổi — {} (`{}`)\n\n",
            task.title, task.task_id
        );
        for op in impl_ops {
            md.push_str(&format!(
                "## `{}` — {} (`{}` · `{}`)\n\n- **Trạng thái:** `{}`\n- **Định tuyến:** `{}` · Model `{}` · Effort `{}` · Chế độ ngữ cảnh `{}`\n\n",
                op.operation_id,
                op.kind.label(),
                op.slot_id.display_name(),
                op.role.label(),
                op.state.label(),
                op.complexity_level,
                if op.target_model.is_empty() { "native" } else { &op.target_model },
                if op.target_effort.is_empty() { "native" } else { &op.target_effort },
                if op.assembly_mode.is_empty() { "full" } else { &op.assembly_mode },
            ));
            if !op.evidence_summary.trim().is_empty() {
                md.push_str("### Tóm tắt Kết quả\n\n");
                md.push_str(op.evidence_summary.trim());
                md.push_str("\n\n");
            }
            if !op.blocker_reason.trim().is_empty() {
                md.push_str(&format!("### Ghi chú / Chặn\n\n{}\n\n", op.blocker_reason.trim()));
            }
            if !op.candidate_fingerprint_json.trim().is_empty() {
                md.push_str(&format!(
                    "### Dấu vân tay SHA-256 Tệp Ứng viên\n\n```json\n{}\n```\n\n",
                    op.candidate_fingerprint_json.trim()
                ));
            }
        }
        std::fs::write(&p, md)
            .map_err(|e| format!("Failed writing '{}': {}", p.display(), e))?;
        Some(p)
    } else {
        None
    };

    // 3. Write `03-kiem-chung-doc-lap.md` when IndependentVerification has executed
    let verify_ops: Vec<&&RuntimeOperation> = task_ops
        .iter()
        .filter(|o| {
            o.kind == OperationKind::IndependentVerification
                && (o.state == OperationState::Completed
                    || !o.evidence_summary.is_empty()
                    || !o.blocker_reason.is_empty())
        })
        .collect();
    let verify_md_path = if !verify_ops.is_empty() {
        let p = plan_dir.join("03-kiem-chung-doc-lap.md");
        let mut md = format!(
            "# Báo cáo Kiểm chứng Độc lập (Blind-First) — {} (`{}`)\n\n",
            task.title, task.task_id
        );
        for op in verify_ops {
            md.push_str(&format!(
                "## `{}` — Kiểm chứng Độc lập bởi `{}` (`{}`)\n\n- **Trạng thái:** `{}`\n- **Chế độ kiểm chứng:** `Blind-First` (Không đọc lời tự nhận của Executor — đối chiếu trực tiếp mã nguồn & SHA-256)\n\n",
                op.operation_id,
                op.slot_id.display_name(),
                op.role.label(),
                op.state.label(),
            ));
            if !op.evidence_summary.trim().is_empty() {
                md.push_str("### Kết luận Kiểm chứng\n\n");
                md.push_str(op.evidence_summary.trim());
                md.push_str("\n\n");
            }
            if !op.candidate_fingerprint_json.trim().is_empty() {
                md.push_str(&format!(
                    "### Manifest SHA-256 Đã Kiểm chứng\n\n```json\n{}\n```\n\n",
                    op.candidate_fingerprint_json.trim()
                ));
            }
        }
        std::fs::write(&p, md)
            .map_err(|e| format!("Failed writing '{}': {}", p.display(), e))?;
        Some(p)
    } else {
        None
    };

    // 4. Write `04-nghiem-thu-vcp.md` when TechnicalReview, acceptance, or VCP commit exists
    let review_ops: Vec<&&RuntimeOperation> = task_ops
        .iter()
        .filter(|o| {
            o.kind == OperationKind::TechnicalReview
                && (o.state == OperationState::Completed
                    || !o.evidence_summary.is_empty()
                    || !o.blocker_reason.is_empty())
        })
        .collect();
    let vcp_summary = vcp_summary_by_task.get(&task.task_id);
    let review_vcp_md_path = if !review_ops.is_empty()
        || task.technical_accepted
        || task.user_accepted
        || vcp_summary.is_some()
    {
        let p = plan_dir.join("04-nghiem-thu-vcp.md");
        let mut md = format!(
            "# Nghiệm thu Kỹ thuật & Bảo toàn Mã VCP — {} (`{}`)\n\n",
            task.title, task.task_id
        );
        md.push_str(&format!(
            "- **Phê duyệt Kỹ thuật (Codex):** `{}`\n- **Nghiệm thu Người dùng (Product Authority):** `{}`\n- **Trạng thái Tác vụ:** `{}`\n\n",
            if task.technical_accepted { "Đã duyệt" } else { "Chưa duyệt" },
            if task.user_accepted { "Đã nghiệm thu" } else { "Chưa nghiệm thu" },
            task.state.label()
        ));
        for op in review_ops {
            md.push_str(&format!(
                "## `{}` — Đánh giá Kỹ thuật Cuối bởi `{}`\n\n{}\n\n",
                op.operation_id,
                op.slot_id.display_name(),
                if op.evidence_summary.trim().is_empty() {
                    "(Hoàn tất)"
                } else {
                    op.evidence_summary.trim()
                }
            ));
        }
        if !task.verified_digest_json.trim().is_empty() {
            md.push_str(&format!(
                "## Bản ghi Ràng buộc SHA-256 Đã Duyệt (`verified_digest_json`)\n\n```json\n{}\n```\n\n",
                task.verified_digest_json.trim()
            ));
        }
        if let Some(vcp) = vcp_summary {
            md.push_str(&format!("## Hồ sơ Commit Cục bộ VCP\n\n{}\n", vcp.trim()));
        }
        std::fs::write(&p, md)
            .map_err(|e| format!("Failed writing '{}': {}", p.display(), e))?;
        Some(p)
    } else {
        None
    };

    // 5. Refresh master `INDEX.md` across ALL tasks belonging to this workspace when `rebuild_index` is true
    if rebuild_index {
        write_workspace_bridge_index(
            &task.workspace_path,
            &settings.bridge_docs_folder,
            all_workspace_tasks,
            vcp_summary_by_task,
        )?;
    }

    Ok(Some(SyncedTaskDocPaths {
        plan_md: plan_md_path,
        impl_md: impl_md_path,
        verify_md: verify_md_path,
        review_vcp_md: review_vcp_md_path,
    }))
}

/// Rebuilds `<workspace_path>\<bridge_docs_folder>\INDEX.md` listing every workflow/plan in the project
/// in newest-first order without overwriting or deleting any existing plan folder!
pub fn write_workspace_bridge_index(
    workspace_path: &str,
    folder_setting: &str,
    all_workspace_tasks: &[OrchestratedTask],
    vcp_summary_by_task: &std::collections::HashMap<String, String>,
) -> Result<PathBuf, String> {
    let ws = Path::new(workspace_path.trim());
    if workspace_path.trim().is_empty() || !ws.exists() || !ws.is_dir() {
        return Err(format!(
            "Workspace directory does not exist: '{}'",
            workspace_path
        ));
    }
    let clean_rel = sanitize_bridge_docs_folder(folder_setting);
    let bridge_root = resolve_bridge_docs_root(workspace_path, &clean_rel);
    let plans_root = bridge_root.join("plans");
    let notes_root = bridge_root.join("notes");
    std::fs::create_dir_all(&plans_root)
        .map_err(|e| format!("Failed creating '{}': {}", plans_root.display(), e))?;
    std::fs::create_dir_all(&notes_root)
        .map_err(|e| format!("Failed creating '{}': {}", notes_root.display(), e))?;

    let ws_norm = crate::governance::normalize_workspace_path_canonical(workspace_path);
    let mut matching: Vec<&OrchestratedTask> = all_workspace_tasks
        .iter()
        .filter(|t| {
            crate::governance::normalize_workspace_path_canonical(&t.workspace_path) == ws_norm
        })
        .collect();
    // Sort newest first (`created_at` DESC, then `updated_at` DESC)
    matching.sort_by(|a, b| {
        b.created_at
            .cmp(&a.created_at)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| b.task_id.cmp(&a.task_id))
    });

    let mut md = String::new();
    md.push_str("# Danh mục Đa Kế hoạch & Hồ sơ Điều phối Bridge V2 (`INDEX.md`)\n\n");
    md.push_str(&format!("- **Thư mục dự án:** `{}`\n", workspace_path));
    md.push_str(&format!("- **Thư mục lưu hồ sơ Bridge:** `{}/`\n", clean_rel));
    md.push_str(&format!(
        "- **Số lượng kế hoạch đang theo dõi:** `{}`\n",
        matching.len()
    ));
    md.push_str(&format!(
        "- **Đồng bộ lần cuối (UTC):** `{}`\n\n",
        Utc::now().to_rfc3339()
    ));
    md.push_str("> Mỗi kế hoạch/quy trình có thư mục con riêng biệt tại `plans/<YYYY-MM-DD>_<TASK-ID>_<slug>/` để lưu giữ toàn bộ lịch sử kế hoạch, thực thi, kiểm chứng độc lập và nghiệm thu VCP mà không bao giờ ghi đè lên nhau hay làm bẩn thư mục `docs/` chính thức của dự án.\n\n");

    if matching.is_empty() {
        md.push_str("_Chưa có kế hoạch/quy trình điều phối nào được xuất cho dự án này._\n");
    } else {
        md.push_str("| Ngày tạo | Mã Tác vụ | Tiêu đề | Trạng thái | Đội hình (`Exec -> Verify`) | Tệp mục tiêu | Thư mục hồ sơ |\n");
        md.push_str("| :--- | :--- | :--- | :--- | :--- | :--- | :--- |\n");
        for t in &matching {
            let folder = task_plan_folder_name(t);
            let date_col = if t.created_at.len() >= 10 {
                &t.created_at[..10]
            } else {
                t.created_at.as_str()
            };
            let targets_col = if t.target_paths.is_empty() {
                "—".to_string()
            } else {
                t.target_paths.join(", ")
            };
            let state_col = if vcp_summary_by_task.contains_key(&t.task_id) {
                format!("{} (VCP)", t.state.label())
            } else {
                t.state.label().to_string()
            };
            let clean_title = t.title.replace('|', "/");
            let clean_targets = targets_col.replace('|', "/");
            md.push_str(&format!(
                "| `{}` | `{}` | {} | `{}` | `{} -> {}` | `{}` | [`plans/{}/`](plans/{}/01-ke-hoach.md) |\n",
                date_col,
                t.task_id,
                clean_title,
                state_col,
                t.executor_slot.display_name(),
                t.verifier_slot.display_name(),
                clean_targets,
                folder,
                folder
            ));
        }
    }

    let index_path = bridge_root.join("INDEX.md");
    std::fs::write(&index_path, md)
        .map_err(|e| format!("Failed writing '{}': {}", index_path.display(), e))?;
    Ok(index_path)
}
