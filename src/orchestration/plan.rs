use crate::adapters::ModelOption;
use crate::governance::{paths_within_workspace, AgentRole};
use crate::orchestration::OperationKind;
use crate::orchestration::workspace::sha256_bytes;
use crate::runtime::SlotId;
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Bounded sub-task in a decomposed sequential multi-task plan (`Module III.5`, `III.7`, `X.9`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlannedSubTaskProposal {
    pub symbolic_id: String,
    pub title: String,
    pub objective: String,
    pub target_paths: Vec<String>,
    #[serde(default)]
    pub depends_on: Vec<String>,
    #[serde(default)]
    pub include_survey: bool,
    pub executor_slot: SlotId,
    pub verifier_slot: SlotId,
    #[serde(default = "default_complexity")]
    pub complexity: String,
    #[serde(default = "default_risk_level")]
    pub risk_level: String,
    #[serde(default)]
    pub survey_effort: String,
    #[serde(default)]
    pub executor_effort: String,
    #[serde(default)]
    pub verifier_effort: String,
    #[serde(default)]
    pub executor_model_tier: String,
    #[serde(default)]
    pub verifier_model_tier: String,
    #[serde(default)]
    pub step_mode: String,
}

/// Deterministic workflow plan proposal parsed from a Codex assistant message (`Module III`, `X.8`, `X.9`, `X.11`, `II.6–12`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowPlanProposal {
    pub plan_uid: String,
    pub title: String,
    pub objective: String,
    pub target_paths: Vec<String>,
    pub include_survey: bool,
    pub executor_slot: SlotId,
    pub verifier_slot: SlotId,
    pub steps_summary: Vec<String>,
    #[serde(default = "default_complexity")]
    pub complexity: String,
    #[serde(default = "default_risk_level")]
    pub risk_level: String,
    #[serde(default)]
    pub survey_effort: String,
    #[serde(default)]
    pub executor_effort: String,
    #[serde(default)]
    pub verifier_effort: String,
    #[serde(default)]
    pub executor_model_tier: String,
    #[serde(default)]
    pub verifier_model_tier: String,
    #[serde(default)]
    pub step_mode: String,
    #[serde(default)]
    pub tasks: Vec<PlannedSubTaskProposal>,
    #[serde(default)]
    pub acceptance_mode: String,
    #[serde(default)]
    pub acceptance_scenario_vi: String,
    pub is_valid: bool,
    pub validation_warning: String,
}

/// Returns `true` when `raw` looks like a genuine workspace-relative file/directory path token,
/// rejecting internal gate names, RPC/tool labels, diagnostic prefixes, and invalid path chars.
pub fn is_valid_workspace_target_path_token(raw: &str) -> bool {
    let mut p = raw.trim().replace('\\', "/");
    while let Some(rest) = p.strip_prefix("./") {
        p = rest.trim().to_string();
    }
    let p = p.trim();
    if p.is_empty() || p == "." || p == ".." {
        return false;
    }
    if p.chars()
        .any(|c| matches!(c, '\n' | '\r' | '\0' | '*' | '?' | '|' | '<' | '>' | '"'))
    {
        return false;
    }
    let low = p.to_ascii_lowercase();
    if matches!(
        low.as_str(),
        "zero_change_gate"
            | "session/request_permission"
            | "request_permission"
            | "run_command"
            | "execute_command"
            | "bash"
            | "powershell"
            | "cmd"
            | "write_file"
            | "edit_file"
            | "delete_file"
            | "read_file"
            | "gui_control"
            | "gui_or_tool"
            | "mcp_tool"
    ) {
        return false;
    }
    if low.starts_with("changed_targets=")
        || low.starts_with("[bridge")
        || low.starts_with("tool_label=")
        || low.starts_with("action_class=")
        || low.starts_with("http://")
        || low.starts_with("https://")
    {
        return false;
    }
    true
}

/// Filters, normalizes slashes, strips leading `./`, and case-insensitively deduplicates target path tokens.
pub fn sanitize_workspace_target_paths(raw_list: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for raw in raw_list {
        if !is_valid_workspace_target_path_token(raw) {
            continue;
        }
        let mut p = raw.trim().replace('\\', "/");
        while let Some(rest) = p.strip_prefix("./") {
            p = rest.trim().to_string();
        }
        if !p.is_empty() && !out.iter().any(|existing: &String| existing.eq_ignore_ascii_case(&p)) {
            out.push(p);
        }
    }
    out
}

/// Resolves effective completion mode for a workflow step: `"diagnostic"`, `"package"`, or `"implement"`.
pub fn resolve_effective_step_mode(explicit_mode: &str, title: &str, objective: &str) -> &'static str {
    match explicit_mode.trim().to_ascii_lowercase().as_str() {
        "diagnostic" | "survey" | "readonly" | "read_only" | "verify_only" | "reproduce" => {
            return "diagnostic";
        }
        "package" | "artifact" | "build" | "installer" => {
            return "package";
        }
        "implement" | "edit" | "code" => {
            return "implement";
        }
        _ => {}
    }

    let combined = format!("{} {}", title, objective).to_lowercase();
    let has_edit_verb = [
        "sửa ",
        "sửa lỗi",
        "cập nhật",
        "thêm ",
        "nâng cấp",
        "khôi phục",
        "triển khai",
        "viết ",
        "tích hợp",
        "loại bỏ",
        "gỡ ",
        "đổi ",
        "fix ",
        "implement",
        "update ",
        "refactor",
        "add ",
        "remove ",
    ]
    .iter()
    .any(|kw| combined.contains(kw));

    let is_pure_package = [
        "dist:win",
        "đóng gói bộ cài",
        "đóng gói windows",
        "tạo bộ cài",
        "với sha-256",
        "installer package",
    ]
    .iter()
    .any(|kw| combined.contains(kw));
    if is_pure_package && !has_edit_verb {
        return "package";
    }

    let is_pure_diagnostic = [
        "chỉ đọc",
        "read-only",
        "tái hiện lỗi",
        "xác minh live",
        "báo cáo chẩn đoán",
    ]
    .iter()
    .any(|kw| combined.contains(kw));
    if is_pure_diagnostic && !has_edit_verb && !is_pure_package {
        return "diagnostic";
    }

    "implement"
}

pub fn normalize_acceptance_mode(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "dev_video" | "video" | "dev_video_e2e" => "dev_video",
        "dev_only" | "dev" | "npm_run_dev" => "dev_only",
        "no_dev" | "cli" | "unit" | "none" => "no_dev",
        _ => "",
    }
}

fn default_complexity() -> String {
    "CX2".to_string()
}

fn default_risk_level() -> String {
    "RK2".to_string()
}

#[derive(Debug, Deserialize)]
struct RawSubTaskJson {
    #[serde(default)]
    id: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    objective: String,
    #[serde(default)]
    target_paths: Vec<String>,
    #[serde(default)]
    depends_on: Vec<String>,
    #[serde(default)]
    include_survey: bool,
    #[serde(default)]
    executor_slot: String,
    #[serde(default)]
    verifier_slot: String,
    #[serde(default)]
    complexity: String,
    #[serde(default)]
    risk_level: String,
    #[serde(default)]
    survey_effort: String,
    #[serde(default)]
    executor_effort: String,
    #[serde(default)]
    verifier_effort: String,
    #[serde(default)]
    executor_model_tier: String,
    #[serde(default)]
    verifier_model_tier: String,
    #[serde(default)]
    step_mode: String,
}

#[derive(Debug, Deserialize)]
struct RawPlanJson {
    #[serde(default)]
    title: String,
    #[serde(default)]
    objective: String,
    #[serde(default)]
    target_paths: Vec<String>,
    #[serde(default)]
    include_survey: bool,
    #[serde(default)]
    executor_slot: String,
    #[serde(default)]
    verifier_slot: String,
    #[serde(default)]
    steps_summary: Vec<String>,
    #[serde(default)]
    complexity: String,
    #[serde(default)]
    risk_level: String,
    #[serde(default)]
    survey_effort: String,
    #[serde(default)]
    executor_effort: String,
    #[serde(default)]
    verifier_effort: String,
    #[serde(default)]
    executor_model_tier: String,
    #[serde(default)]
    verifier_model_tier: String,
    #[serde(default)]
    step_mode: String,
    #[serde(default)]
    tasks: Vec<RawSubTaskJson>,
    #[serde(default)]
    acceptance_mode: String,
    #[serde(default)]
    acceptance_scenario_vi: String,
}

/// Normalizes complexity tier (`CX1`..`CX4`, defaulting safely to `CX2`, `II.6`).
pub fn normalize_complexity(raw: &str) -> &'static str {
    match raw.trim().to_ascii_uppercase().as_str() {
        "CX1" | "TRIVIAL" | "SIMPLE" | "LOW" => "CX1",
        "CX2" | "MODERATE" | "STANDARD" | "MEDIUM" | "" => "CX2",
        "CX3" | "COMPLEX" | "HIGH" => "CX3",
        "CX4" | "CRITICAL" | "ARCHITECTURAL" | "VERY_HIGH" | "XHIGH" => "CX4",
        _ => "CX2",
    }
}

/// Normalizes risk level (`RK1`..`RK4`, defaulting safely to `RK2`).
pub fn normalize_risk_level(raw: &str) -> &'static str {
    match raw.trim().to_ascii_uppercase().as_str() {
        "RK1" | "LOW" => "RK1",
        "RK2" | "MEDIUM" | "STANDARD" | "" => "RK2",
        "RK3" | "HIGH" => "RK3",
        "RK4" | "CRITICAL" => "RK4",
        _ => "RK2",
    }
}

/// Normalizes an effort keyword (`"low"`, `"medium"`, `"high"`), returning `None` if unrecognized/empty.
pub fn normalize_effort_hint(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "low" | "minimal" => Some("low"),
        "medium" | "med" | "normal" | "standard" => Some("medium"),
        "high" | "xhigh" | "max" | "deep" => Some("high"),
        _ => None,
    }
}

/// Minimum Sufficient Effort (`II.7`, `AAH-C04`):
/// Starts at the lowest reasoning effort sufficient for task complexity and operation kind,
/// never defaulting blindly to max effort.
pub fn minimum_sufficient_effort(complexity: &str, kind: OperationKind) -> &'static str {
    let cx = normalize_complexity(complexity);
    match kind {
        OperationKind::FrameTaskPrompt | OperationKind::TechnicalReview => "",
        OperationKind::SurveyOrResearch => match cx {
            "CX3" | "CX4" => "medium",
            _ => "low",
        },
        OperationKind::ImplementChange | OperationKind::ReviseImplementation => match cx {
            "CX1" => "low",
            "CX2" => "medium",
            "CX3" | "CX4" => "high",
            _ => "medium",
        },
        OperationKind::IndependentVerification => match cx {
            "CX1" => "low",
            "CX4" => "high",
            _ => "medium",
        },
    }
}

/// Resolves target effort for an operation respecting Minimum Sufficient Effort (`II.7`):
/// Codex (`Slot 1`) always returns `""` (never auto-switched `AAH-R10`).
/// If plan explicitly requested a valid effort, clamps it so `CX1` never wastes `"high"` unless `RK3/RK4`,
/// and `CX3/CX4` implementation never drops below `"high"` (`RT-R34` — never downgrade below task requirement).
pub fn resolve_target_effort_for_operation(
    slot_id: SlotId,
    kind: OperationKind,
    complexity: &str,
    risk_level: &str,
    explicit_hint: &str,
) -> String {
    if slot_id == SlotId::Codex {
        return String::new();
    }
    let cx = normalize_complexity(complexity);
    let rk = normalize_risk_level(risk_level);
    let min_req = minimum_sufficient_effort(cx, kind);
    let Some(hint) = normalize_effort_hint(explicit_hint) else {
        // High/critical risk elevates CX2 verification/implementation by 1 bounded step when needed
        if matches!(rk, "RK3" | "RK4") && min_req == "low" {
            return "medium".to_string();
        }
        return min_req.to_string();
    };
    let rank = |e: &str| -> u8 {
        match e {
            "low" => 1,
            "medium" => 2,
            "high" => 3,
            _ => 2,
        }
    };
    // RT-R34: Never downgrade below minimum sufficient effort for the task complexity!
    if rank(hint) < rank(min_req) {
        min_req.to_string()
    } else if cx == "CX1" && !matches!(rk, "RK3" | "RK4") && hint == "high" {
        // Minimum Sufficient Effort: keep trivial low-risk CX1 bounded to at most medium
        "medium".to_string()
    } else {
        hint.to_string()
    }
}

/// Cause-driven progressive effort escalation (`II.7`, `II.11`):
/// Escalates reasoning effort by +1 bounded step (`low -> medium -> high`).
pub fn escalate_effort_step(current: &str) -> &'static str {
    match current.trim().to_ascii_lowercase().as_str() {
        "low" | "" => "medium",
        "medium" => "high",
        _ => "high",
    }
}

/// Complexity- & Risk-Driven Executor Role Resolution (`I §§4–5`, `II.5 RT-R18`, `V.8 §3 CAP-R03`):
/// - `CX1` or `CX2` with low/standard risk (`RK1` or `RK2`) when `consecutive_failures < 2` -> `AgentRole::JuniorExecutor`.
/// - `CX3` or `CX4`, OR high/critical risk (`RK3` or `RK4`), OR escalated after repeated failures (`consecutive_failures >= 2`) -> `AgentRole::SeniorExecutor`.
pub fn resolve_executor_role(
    complexity: &str,
    risk_level: &str,
    consecutive_failures: i32,
) -> AgentRole {
    if consecutive_failures >= 2 {
        return AgentRole::SeniorExecutor;
    }
    let cx = normalize_complexity(complexity);
    let rk = normalize_risk_level(risk_level);
    if matches!(cx, "CX3" | "CX4") || matches!(rk, "RK3" | "RK4") {
        AgentRole::SeniorExecutor
    } else {
        AgentRole::JuniorExecutor
    }
}

/// Default lightweight AGY effort for Direct Free Chat outside orchestrated workflows (`Stage 1 §3.2`):
/// Never mutates Codex (`""`), and uses Minimum Sufficient Effort defaults on AGY slots (`Slots 2..5`).
pub fn default_direct_chat_agy_effort(slot_id: SlotId) -> &'static str {
    match slot_id {
        SlotId::Codex => "",
        SlotId::Hydrogen | SlotId::Flexible => "low",
        SlotId::Neon | SlotId::Carbon | SlotId::Agent6 => "medium",
        SlotId::NeonOrchestrator | SlotId::CarbonOrchestrator => "",
    }
}

/// Default adaptive model tier hint for an AGY operation when plan omits explicit tier (`AAH-C04`).
pub fn default_target_model_tier(
    slot_id: SlotId,
    kind: OperationKind,
    complexity: &str,
    explicit_tier: &str,
) -> String {
    if slot_id == SlotId::Codex {
        return String::new();
    }
    if let Some(fixed_model) = slot_id.expected_fixed_model() {
        return fixed_model.to_string();
    }
    let clean = explicit_tier.trim();
    if !clean.is_empty() && !crate::adapters::is_prohibited_agy_orchestrator_model(clean) {
        return clean.to_string();
    }
    let cx = normalize_complexity(complexity);
    match kind {
        OperationKind::IndependentVerification => "verify".to_string(),
        OperationKind::SurveyOrResearch => match cx {
            "CX1" | "CX2" => "fast".to_string(),
            _ => "standard".to_string(),
        },
        OperationKind::ImplementChange | OperationKind::ReviseImplementation => match cx {
            "CX1" => "fast".to_string(),
            "CX2" => "standard".to_string(),
            _ => "strong".to_string(),
        },
        OperationKind::FrameTaskPrompt | OperationKind::TechnicalReview => String::new(),
    }
}

/// Resolves requested effort against AGY runtime's reported `available_efforts` (`AAH-C04`):
/// - Returns `None` if `requested` is empty (e.g. `Codex`).
/// - If `available_efforts` is empty (adapter did not report capabilities), returns `Some(requested)`.
/// - Matches case-insensitively; if `"xhigh"` or `"high"` is requested and only `"high"` / `"max"` exists, maps cleanly;
///   if exact match missing, selects the closest supported effort `>= requested` (never silently downgrading unless no higher tier exists).
pub fn resolve_agy_effort_capability(
    requested: &str,
    available_efforts: &[String],
) -> Option<String> {
    let req = requested.trim();
    if req.is_empty() {
        return None;
    }
    let norm_req = normalize_effort_hint(req).unwrap_or("medium");
    if available_efforts.is_empty() {
        return Some(norm_req.to_string());
    }
    if let Some(exact) = available_efforts
        .iter()
        .find(|e| e.eq_ignore_ascii_case(req) || e.eq_ignore_ascii_case(norm_req))
    {
        return Some(exact.clone());
    }
    let rank = |s: &str| -> u8 {
        match s.trim().to_ascii_lowercase().as_str() {
            "minimal" | "low" => 1,
            "medium" | "med" | "normal" | "standard" => 2,
            "high" | "xhigh" | "max" | "deep" => 3,
            _ => 2,
        }
    };
    let target_rank = rank(norm_req);
    let mut best_ge: Option<(u8, &String)> = None;
    let mut best_max: Option<(u8, &String)> = None;
    for cand in available_efforts {
        let r = rank(cand);
        if r >= target_rank && best_ge.map(|(br, _)| r < br).unwrap_or(true) {
            best_ge = Some((r, cand));
        }
        if best_max.map(|(br, _)| r > br).unwrap_or(true) {
            best_max = Some((r, cand));
        }
    }
    best_ge
        .or(best_max)
        .map(|(_, c)| c.clone())
}

/// Resolves an AGY model ID against `available_models` discovered from the live AGY ACP session (`AAH-C04`, `Stage 3.4 §2.1`):
/// - Always returns `None` for `Slot 1 · Codex` (`AAH-R10` — Codex thread model is fixed/user-controlled).
/// - NEVER returns any internal AGY `Orchestrator` model (`is_prohibited_agy_orchestrator_model`).
/// - For fixed AGY slots (`Hydrogen`, `Neon`, `Carbon`): strictly pins to `expected_fixed_model()`
///   (`gemini-4-hydrogen`, `gemini-4-neon`, `gemini-4-carbon`) across ALL `CX1..CX4` complexity tiers
///   whenever `available_models` is empty or offers that canonical ID (falling back to non-orchestrator
///   list matching only in synthetic unit tests where `gemini-4-*` is absent).
/// - For `Slot 5 · Flexible`: filters out `Orchestrator` models and routes:
///   - `"verify"` / `"review"` / `"carbon"` hints -> `"gemini-4-carbon"`
///   - `"fast"` / `"light"` / `"low"` (`CX1`) -> `"gemini-4-hydrogen"`
///   - `"standard"` / `"strong"` / `"pro"` / `"deep"` / `"high"` (`CX2..CX4`) -> `"gemini-4-neon"`.
pub fn resolve_agy_model_capability(
    slot_id: SlotId,
    tier_or_hint: &str,
    complexity: &str,
    available_models: &[ModelOption],
) -> Option<String> {
    if slot_id == SlotId::Codex {
        return None;
    }
    if slot_id.is_orchestrator_slot() {
        return slot_id.expected_fixed_model().map(ToString::to_string);
    }

    let allowed_models: Vec<&ModelOption> = available_models
        .iter()
        .filter(|m| {
            !crate::adapters::is_prohibited_agy_orchestrator_model(&m.id)
                && !crate::adapters::is_prohibited_agy_orchestrator_model(&m.display_name)
        })
        .collect();

    if let Some(expected) = slot_id.expected_fixed_model() {
        if available_models.is_empty() {
            return Some(expected.to_string());
        }
        if let Some(exact_fixed) = allowed_models
            .iter()
            .find(|m| m.id.eq_ignore_ascii_case(expected))
        {
            return Some(exact_fixed.id.clone());
        }
        if allowed_models.is_empty() {
            return Some(expected.to_string());
        }
    } else if allowed_models.is_empty() {
        return if available_models.is_empty() {
            None
        } else {
            Some("gemini-4-neon".to_string())
        };
    }

    let hint = tier_or_hint.trim();
    if !hint.is_empty() && !crate::adapters::is_prohibited_agy_orchestrator_model(hint) {
        if let Some(exact) = allowed_models
            .iter()
            .find(|m| m.id.eq_ignore_ascii_case(hint) && slot_id.allows_model(&m.id))
        {
            return Some(exact.id.clone());
        }
    }

    let hint_lower = hint.to_ascii_lowercase();
    if slot_id == SlotId::Flexible
        && (hint_lower.contains("carbon")
            || hint_lower.contains("verify")
            || hint_lower.contains("review"))
    {
        if let Some(carbon) = allowed_models
            .iter()
            .find(|m| m.id.eq_ignore_ascii_case("gemini-4-carbon"))
        {
            return Some(carbon.id.clone());
        }
    }

    let tier = if !hint_lower.is_empty() {
        hint_lower
    } else {
        match normalize_complexity(complexity) {
            "CX1" => "fast".to_string(),
            "CX3" | "CX4" => "strong".to_string(),
            _ => "standard".to_string(),
        }
    };

    let find_id = |target_id: &str| -> Option<String> {
        allowed_models
            .iter()
            .find(|m| m.id.eq_ignore_ascii_case(target_id))
            .map(|m| m.id.clone())
    };
    let is_fast_model = |m: &ModelOption| -> bool {
        let s = format!("{} {}", m.id, m.display_name).to_ascii_lowercase();
        s.contains("hydrogen")
            || s.contains("helium")
            || s.contains("flash")
            || s.contains("lite")
            || s.contains("fast")
            || s.contains("mini")
    };
    let is_strong_model = |m: &ModelOption| -> bool {
        let s = format!("{} {}", m.id, m.display_name).to_ascii_lowercase();
        (s.contains("gemini-4-neon")
            || s.contains("pro")
            || s.contains("ultra")
            || s.contains("thinking")
            || s.contains("opus")
            || s.contains("sonnet"))
            && !s.contains("lite")
    };

    match tier.as_str() {
        "fast" | "light" | "low" => find_id("gemini-4-hydrogen").or_else(|| {
            allowed_models
                .iter()
                .find(|m| is_fast_model(m))
                .or_else(|| allowed_models.first())
                .map(|m| m.id.clone())
        }),
        "strong" | "pro" | "deep" | "high" => find_id("gemini-4-neon").or_else(|| {
            allowed_models
                .iter()
                .find(|m| is_strong_model(m))
                .or_else(|| allowed_models.first())
                .map(|m| m.id.clone())
        }),
        _ => find_id("gemini-4-neon").or_else(|| {
            allowed_models
                .iter()
                .find(|m| !m.id.to_ascii_lowercase().contains("lite"))
                .or_else(|| allowed_models.first())
                .map(|m| m.id.clone())
        }),
    }
}

/// Appends a compact structured planning instruction when `"✦ Ask Codex for Plan"`
/// is toggled ON in `Interaction` (`Slot 1 · Codex`), without ever modifying live `AGENTS.md`.
/// Layer 2 Localization: when `language == "vi"`, instructs Codex to write its plan prose and JSON text fields in Vietnamese.
#[allow(dead_code)]
pub fn append_plan_mode_instruction(
    user_prompt: &str,
    project_name: &str,
    workspace_path: &str,
) -> String {
    append_plan_mode_instruction_localized(user_prompt, project_name, workspace_path, "en")
}

pub fn append_plan_mode_instruction_localized(
    user_prompt: &str,
    project_name: &str,
    workspace_path: &str,
    language: &str,
) -> String {
    append_plan_mode_instruction_with_docs(
        user_prompt,
        project_name,
        workspace_path,
        language,
        ".bridge",
    )
}

pub fn append_plan_mode_instruction_with_docs(
    user_prompt: &str,
    project_name: &str,
    workspace_path: &str,
    language: &str,
    bridge_docs_folder: &str,
) -> String {
    let trimmed = user_prompt.trim();
    if trimmed.contains("```bridge-plan") {
        return trimmed.to_string();
    }
    let clean_docs_folder = crate::storage::sanitize_bridge_docs_folder(bridge_docs_folder);
    let lang_directive = if language.trim().eq_ignore_ascii_case("vi") {
        "\nYÊU CẦU NGÔN NGỮ: Viết toàn bộ phần phân tích, giải thích kế hoạch, và các trường văn bản (`title`, `objective`, `steps_summary`) bằng Tiếng Việt tự nhiên, rõ ràng (giữ nguyên tên file, hàm, lệnh kỹ thuật, mã `CX1..CX4`/`RK1..RK4` và định dạng JSON `bridge-plan`)."
    } else {
        ""
    };
    format!(
        "{trimmed}\n\n[Bridge V2 Plan Mode — Project: {project_name} ({workspace_path})]\n\
Analyze this request in read-only mode, classify complexity (`CX1` trivial | `CX2` standard | `CX3` complex | `CX4` architectural) and risk (`RK1..RK4`), explain your recommended technical plan concisely, and end your reply with a ```bridge-plan fenced JSON object:\n\
- CRITICAL `target_paths` RULE: `target_paths` (and every sub-task's `target_paths` inside `tasks`) MUST NEVER be empty (`[]`). List concrete workspace-relative source/config paths (never `\".\"` or `..`). NEVER add a dummy sub-task with empty `target_paths` solely for final acceptance testing.\n\
- Final Acceptance Planning (`acceptance_mode` + `acceptance_scenario_vi`): Choose accurately based on what this workflow actually touches (do NOT force `npm run dev` onto unrelated scripts/backend work):\n\
  * `\"dev_video\"`: ONLY when changes affect app UI / Electron runtime involving video playback, subtitles/captions, OCR, TTS/audio timeline, or export (Carbon tests on real dev runtime with the user's short local sample video).\n\
  * `\"dev_only\"`: ONLY when changes affect live app UI (`npm run dev`) without video processing.\n\
  * `\"no_dev\"`: When changes are backend/CLI/packaging/script/config only and should be verified by targeted tests/scripts without launching `npm run dev`.\n\
- Step Completion Mode (`step_mode`, optional per plan or sub-task): separate read-only diagnosis and packaging from code edits instead of bundling conditional edits with unverified live checks:\n\
  * `\"diagnostic\"`: Read-only reproduction, live endpoint/DB inspection, or root-cause report (completes with current-turn evidence report; 0 source file edits expected).\n\
  * `\"package\"`: Installer/release packaging build (`dist:win`, release binary + SHA-256; completes with exit code 0 and artifact verification; 0 source file edits expected).\n\
  * `\"implement\"` (default): Code/config modifications expected in `target_paths`.\n\
- Executor Routing (`RT-R18`): prefer `\"executor_slot\":\"hydrogen\"` (`Junior Executor · low`) for simple/local `CX1` tasks, and `\"executor_slot\":\"neon\"` for standard/complex `CX2–CX4` tasks (`\"verifier_slot\":\"carbon\"` for independent Blind-First verification).\n\
- Minimum Sufficient Decomposition: use single-task JSON for 1-unit work; ONLY add `\"tasks\":[{{\"id\":\"T01\",...}},{{\"id\":\"T02\",\"depends_on\":[\"T01\"],...}}]` with 2..4 sequential tasks when `CX3/CX4` work requires ordered stages.\n\
- Workspace Plan Storage Hygiene: Bridge automatically archives multi-plan records under `{clean_docs_folder}/plans/` & `{clean_docs_folder}/notes/` (`{clean_docs_folder}/INDEX.md`, git-ignored); keep `target_paths` focused on real project source/config files and touch official `docs/` ONLY when the user explicitly requests official project documentation.{lang_directive}\n\
```bridge-plan\n\
{{\"title\":\"Short workflow title\",\"objective\":\"Clear bounded implementation & verification objective\",\"target_paths\":[\"relative/path1.rs\"],\"include_survey\":false,\"step_mode\":\"implement|diagnostic|package\",\"complexity\":\"CX1|CX2|CX3|CX4\",\"risk_level\":\"RK1|RK2|RK3|RK4\",\"executor_slot\":\"hydrogen|neon\",\"executor_effort\":\"low|medium|high\",\"verifier_slot\":\"carbon\",\"verifier_effort\":\"low|medium|high\",\"acceptance_mode\":\"dev_video|dev_only|no_dev\",\"acceptance_scenario_vi\":\"Concrete Vietnamese acceptance test scenario for Carbon (or reason why npm run dev is not needed)\",\"steps_summary\":[\"Executor implements bounded changes\",\"Carbon performs independent verification\",\"Codex performs final technical review\"]}}\n\
```"
    )
}

/// Complexity-aware executor slot resolution (`I §§4–5`, `II.5 RT-R18`, `CSG10`):
/// When `raw` is empty (unspecified in JSON), defaults `CX1 -> SlotId::Hydrogen` and `CX2..CX4 -> SlotId::Neon`.
pub fn resolve_plan_executor_slot_for_complexity(
    raw: &str,
    complexity: &str,
) -> (SlotId, Option<String>) {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        let cx = normalize_complexity(complexity);
        let default_slot = if cx == "CX1" {
            SlotId::Hydrogen
        } else {
            SlotId::Neon
        };
        return (default_slot, None);
    }
    resolve_plan_executor_slot(trimmed)
}

/// Deterministically resolves a non-Codex executor slot (defaulting to `Neon` for `CX2` under `CSG10`).
pub fn resolve_plan_executor_slot(raw: &str) -> (SlotId, Option<String>) {
    match raw.trim().to_ascii_lowercase().as_str() {
        "" | "neon" | "slot3" | "slot 3" => (SlotId::Neon, None),
        "hydrogen" | "slot2" | "slot 2" => (SlotId::Hydrogen, None),
        "carbon" | "slot4" | "slot 4" => (SlotId::Carbon, None),
        "flexible" | "slot5" | "slot 5" => (SlotId::Flexible, None),
        "codex" | "slot1" | "slot 1" => (
            SlotId::Neon,
            Some("Executor normalized from Codex -> Neon (CSG10 keeps Codex as non-writing Technical Supervisor).".into()),
        ),
        other => (
            SlotId::Neon,
            Some(format!("Unknown executor_slot '{}' normalized to Neon.", other)),
        ),
    }
}

/// Deterministically resolves an independent non-Codex verifier slot (`verifier_slot != executor_slot`
/// and `verifier_slot != Codex`, satisfying `DEC-024` / `II.10` / `CSR-R59`).
pub fn resolve_plan_verifier_slot(raw: &str, executor: SlotId) -> (SlotId, Option<String>) {
    let requested = match raw.trim().to_ascii_lowercase().as_str() {
        "" => None,
        "carbon" | "slot4" | "slot 4" => Some(SlotId::Carbon),
        "neon" | "slot3" | "slot 3" => Some(SlotId::Neon),
        "hydrogen" | "slot2" | "slot 2" => Some(SlotId::Hydrogen),
        "flexible" | "slot5" | "slot 5" => Some(SlotId::Flexible),
        "codex" | "slot1" | "slot 1" => Some(SlotId::Codex),
        _ => None,
    };

    let pick_fallback = || {
        [
            SlotId::Carbon,
            SlotId::Hydrogen,
            SlotId::Neon,
            SlotId::Flexible,
        ]
        .into_iter()
        .find(|&s| s != executor)
        .unwrap_or(SlotId::Carbon)
    };

    match requested {
        None => {
            let chosen = pick_fallback();
            (chosen, None)
        }
        Some(SlotId::Codex) => {
            let chosen = pick_fallback();
            (
                chosen,
                Some(format!(
                    "Independent verifier normalized from Codex -> {} (Codex performs final TechnicalReview after independent verification).",
                    chosen.display_name()
                )),
            )
        }
        Some(slot) if slot == executor => {
            let chosen = pick_fallback();
            (
                chosen,
                Some(format!(
                    "Independent verifier normalized from {} -> {} to enforce Separation of Duties (verifier != executor).",
                    slot.display_name(),
                    chosen.display_name()
                )),
            )
        }
        Some(slot) => (slot, None),
    }
}

/// Extracts a `WorkflowPlanProposal` from assistant Markdown (` ```bridge-plan ` or ` ```json `
/// containing `"title"` and `"target_paths"`), returning `(cleaned_prose_markdown, Option<WorkflowPlanProposal>)`
/// so raw JSON fences never clutter the rendered chat message when a native Slint Plan Card is shown.
pub fn extract_plan_from_markdown(
    md: &str,
    workspace_path: &str,
) -> (String, Option<WorkflowPlanProposal>) {
    if md.trim().is_empty() {
        return (md.to_string(), None);
    }

    let lines: Vec<&str> = md.lines().collect();
    let mut i = 0usize;
    let mut found_range: Option<(usize, usize, String, bool)> = None;

    while i < lines.len() {
        let trimmed = lines[i].trim();
        if let Some(rest) = trimmed.strip_prefix("```") {
            let lang = rest.trim().to_ascii_lowercase();
            let is_bridge_plan = lang == "bridge-plan" || lang == "bridge_plan";
            let is_json_candidate = is_bridge_plan || lang == "json" || lang.is_empty();
            if is_json_candidate {
                let mut j = i + 1;
                let mut block_lines = Vec::new();
                let mut closed = false;
                while j < lines.len() {
                    if lines[j].trim().starts_with("```") {
                        closed = true;
                        break;
                    }
                    block_lines.push(lines[j]);
                    j += 1;
                }
                if closed {
                    let raw_block = block_lines.join("\n");
                    let looks_like_plan = if is_bridge_plan {
                        true
                    } else {
                        // Auto-detect ```json blocks ONLY when they clearly carry `"title"` + (`"target_paths"` or `"tasks"`)
                        serde_json::from_str::<Value>(raw_block.trim()).is_ok_and(|v| {
                            v.is_object()
                                && v.get("title").and_then(Value::as_str).is_some()
                                && (v.get("target_paths").and_then(Value::as_array).is_some()
                                    || v.get("tasks").and_then(Value::as_array).is_some())
                        })
                    };
                    if looks_like_plan {
                        found_range = Some((i, j, raw_block, is_bridge_plan));
                    }
                    i = j + 1;
                    continue;
                }
            }
        }
        i += 1;
    }

    let Some((start_line, end_line, raw_json, is_explicit_bridge_plan)) = found_range else {
        return (md.to_string(), None);
    };

    let parsed: RawPlanJson = match serde_json::from_str(raw_json.trim()) {
        Ok(p) => p,
        Err(err) => {
            if !is_explicit_bridge_plan {
                return (md.to_string(), None);
            }
            let cleaned = strip_line_range(&lines, start_line, end_line);
            let uid = format!("plan-{}", &sha256_bytes(raw_json.trim().as_bytes())[..16]);
            return (
                cleaned,
                Some(WorkflowPlanProposal {
                    plan_uid: uid,
                    title: "Malformed Workflow Plan Proposal".into(),
                    objective: "Codex emitted an invalid bridge-plan JSON block. Click Request Plan Revision to ask Codex for valid JSON.".into(),
                    target_paths: vec![],
                    include_survey: false,
                    executor_slot: SlotId::Neon,
                    verifier_slot: SlotId::Carbon,
                    steps_summary: vec![],
                    complexity: "CX2".into(),
                    risk_level: "RK2".into(),
                    survey_effort: "low".into(),
                    executor_effort: "medium".into(),
                    verifier_effort: "medium".into(),
                    executor_model_tier: "standard".into(),
                    verifier_model_tier: "strong".into(),
                    step_mode: String::new(),
                    tasks: vec![],
                    acceptance_mode: String::new(),
                    acceptance_scenario_vi: String::new(),
                    is_valid: false,
                    validation_warning: format!("Invalid bridge-plan JSON: {}", err),
                }),
            );
        }
    };

    let mut warnings: Vec<String> = Vec::new();
    let title = parsed.title.trim().to_string();
    let mut is_valid = true;
    if title.is_empty() {
        is_valid = false;
        warnings.push("Plan title cannot be empty.".into());
    }

    let complexity = normalize_complexity(&parsed.complexity).to_string();
    let risk_level = normalize_risk_level(&parsed.risk_level).to_string();
    let (mut executor_slot, exec_warn) =
        resolve_plan_executor_slot_for_complexity(&parsed.executor_slot, &complexity);
    if let Some(w) = exec_warn {
        warnings.push(w);
    }
    let (mut verifier_slot, ver_warn) =
        resolve_plan_verifier_slot(&parsed.verifier_slot, executor_slot);
    if let Some(w) = ver_warn {
        warnings.push(w);
    }

    let normalize_rel_paths = |raw_list: &[String]| -> (Vec<String>, bool) {
        let mut out = Vec::new();
        let mut dot_root = false;
        for raw_p in raw_list {
            let mut p = raw_p.trim().replace('\\', "/");
            while let Some(rest) = p.strip_prefix("./") {
                p = rest.trim().to_string();
            }
            if p == "." {
                dot_root = true;
                continue;
            }
            if !is_valid_workspace_target_path_token(&p) {
                continue;
            }
            if !p.is_empty() && !out.iter().any(|existing: &String| existing.eq_ignore_ascii_case(&p)) {
                out.push(p);
            }
        }
        (out, dot_root)
    };

    let (top_paths, had_dot_root) = normalize_rel_paths(&parsed.target_paths);
    let cleaned_preview = strip_line_range(&lines, start_line, end_line);

    // Multi-task decomposition parsing & cycle-free DAG validation (`III.5`, `III.7`, `X.9`)
    let mut sub_tasks: Vec<PlannedSubTaskProposal> = Vec::new();
    let mut union_paths: Vec<String> = Vec::new();
    if !parsed.tasks.is_empty() {
        if parsed.tasks.len() > 5 {
            is_valid = false;
            warnings.push(format!(
                "Multi-task plan has {} tasks (maximum bounded decomposition is 5 sequential tasks).",
                parsed.tasks.len()
            ));
        }
        let mut seen_ids: Vec<String> = Vec::new();
        for (idx, rt) in parsed.tasks.iter().enumerate() {
            let sym_id = if rt.id.trim().is_empty() {
                format!("T{:02}", idx + 1)
            } else {
                rt.id.trim().to_string()
            };
            if seen_ids.iter().any(|existing| existing.eq_ignore_ascii_case(&sym_id)) {
                is_valid = false;
                warnings.push(format!("Duplicate sub-task id '{}' in bridge-plan.", sym_id));
            } else {
                seen_ids.push(sym_id.clone());
            }

            let st_title = rt.title.trim().to_string();
            if st_title.is_empty() {
                is_valid = false;
                warnings.push(format!("Sub-task '{}' title cannot be empty.", sym_id));
            }
            let (mut st_paths, st_dot) = normalize_rel_paths(&rt.target_paths);
            if st_paths.is_empty() && !st_dot {
                if !top_paths.is_empty() {
                    st_paths = top_paths.clone();
                } else if !union_paths.is_empty() {
                    st_paths = union_paths.clone();
                } else {
                    st_paths = extract_existing_workspace_paths_from_text(
                        &format!("{} {}", rt.title, rt.objective),
                        workspace_path,
                    );
                }
            }
            if st_paths.is_empty() {
                is_valid = false;
                if st_dot {
                    warnings.push(format!(
                        "Sub-task '{}' target scope '.' is too broad — specify bounded relative paths.",
                        sym_id
                    ));
                } else {
                    warnings.push(format!(
                        "Sub-task '{}' must specify at least one bounded relative target_path.",
                        sym_id
                    ));
                }
            } else if !workspace_path.trim().is_empty()
                && !paths_within_workspace(workspace_path, &st_paths)
            {
                is_valid = false;
                warnings.push(format!(
                    "Sub-task '{}' target paths {:?} escape workspace '{}'.",
                    sym_id, st_paths, workspace_path
                ));
            }
            for p in &st_paths {
                if !union_paths.contains(p) {
                    union_paths.push(p.clone());
                }
            }

            let st_cx = normalize_complexity(if rt.complexity.trim().is_empty() {
                &parsed.complexity
            } else {
                &rt.complexity
            })
            .to_string();
            let st_rk = normalize_risk_level(if rt.risk_level.trim().is_empty() {
                &parsed.risk_level
            } else {
                &rt.risk_level
            })
            .to_string();

            let raw_exec = if rt.executor_slot.trim().is_empty() {
                parsed.executor_slot.as_str()
            } else {
                rt.executor_slot.as_str()
            };
            let (st_exec, st_ew) = resolve_plan_executor_slot_for_complexity(raw_exec, &st_cx);
            if let Some(w) = st_ew {
                warnings.push(format!("[{}] {}", sym_id, w));
            }
            let raw_ver = if rt.verifier_slot.trim().is_empty() {
                parsed.verifier_slot.as_str()
            } else {
                rt.verifier_slot.as_str()
            };
            let (st_ver, st_vw) = resolve_plan_verifier_slot(raw_ver, st_exec);
            if let Some(w) = st_vw {
                warnings.push(format!("[{}] {}", sym_id, w));
            }
            let st_survey = rt.include_survey || (idx == 0 && parsed.include_survey);
            let st_survey_eff = resolve_target_effort_for_operation(
                st_exec,
                OperationKind::SurveyOrResearch,
                &st_cx,
                &st_rk,
                if rt.survey_effort.trim().is_empty() {
                    &parsed.survey_effort
                } else {
                    &rt.survey_effort
                },
            );
            let st_exec_eff = resolve_target_effort_for_operation(
                st_exec,
                OperationKind::ImplementChange,
                &st_cx,
                &st_rk,
                if rt.executor_effort.trim().is_empty() {
                    &parsed.executor_effort
                } else {
                    &rt.executor_effort
                },
            );
            let st_ver_eff = resolve_target_effort_for_operation(
                st_ver,
                OperationKind::IndependentVerification,
                &st_cx,
                &st_rk,
                if rt.verifier_effort.trim().is_empty() {
                    &parsed.verifier_effort
                } else {
                    &rt.verifier_effort
                },
            );
            let st_exec_tier = default_target_model_tier(
                st_exec,
                OperationKind::ImplementChange,
                &st_cx,
                if rt.executor_model_tier.trim().is_empty() {
                    &parsed.executor_model_tier
                } else {
                    &rt.executor_model_tier
                },
            );
            let st_ver_tier = default_target_model_tier(
                st_ver,
                OperationKind::IndependentVerification,
                &st_cx,
                if rt.verifier_model_tier.trim().is_empty() {
                    &parsed.verifier_model_tier
                } else {
                    &rt.verifier_model_tier
                },
            );
            let st_obj = if rt.objective.trim().is_empty() {
                format!(
                    "Execute bounded sub-task '{}' in [{}].",
                    if st_title.is_empty() { &sym_id } else { &st_title },
                    st_paths.join(", ")
                )
            } else {
                rt.objective.trim().to_string()
            };
            let clean_deps: Vec<String> = rt
                .depends_on
                .iter()
                .map(|d| d.trim().to_string())
                .filter(|d| !d.is_empty())
                .collect();

            sub_tasks.push(PlannedSubTaskProposal {
                symbolic_id: sym_id,
                title: if st_title.is_empty() {
                    format!("Sub-task {}", idx + 1)
                } else {
                    st_title
                },
                objective: st_obj,
                target_paths: st_paths,
                depends_on: clean_deps,
                include_survey: st_survey,
                executor_slot: st_exec,
                verifier_slot: st_ver,
                complexity: st_cx,
                risk_level: st_rk,
                survey_effort: st_survey_eff,
                executor_effort: st_exec_eff,
                verifier_effort: st_ver_eff,
                executor_model_tier: st_exec_tier,
                verifier_model_tier: st_ver_tier,
                step_mode: if rt.step_mode.trim().is_empty() {
                    parsed.step_mode.trim().to_string()
                } else {
                    rt.step_mode.trim().to_string()
                },
            });
        }

        // Validate dependency references and reject cycles deterministically (Kahn topological sort)
        if let Err(dep_err) = sort_subtasks_topologically(&mut sub_tasks) {
            is_valid = false;
            warnings.push(dep_err);
        } else if let Some(first) = sub_tasks.first() {
            executor_slot = first.executor_slot;
            verifier_slot = first.verifier_slot;
        }
    }

    // Normalize top-level target_paths (or derive union from multi-task plan / prose fallback)
    let mut normalized_paths = top_paths;
    if normalized_paths.is_empty() && !union_paths.is_empty() {
        normalized_paths = union_paths;
    }
    if normalized_paths.is_empty() && !had_dot_root {
        normalized_paths = extract_existing_workspace_paths_from_text(
            &format!("{} {}\n{}", title, parsed.objective, cleaned_preview),
            workspace_path,
        );
    }

    if normalized_paths.is_empty() && sub_tasks.is_empty() {
        is_valid = false;
        if had_dot_root {
            warnings.push(
                "Target scope '.' (entire workspace root) is too broad — specify bounded relative file or directory paths (e.g. 'v2/src').".into(),
            );
        } else {
            warnings.push("Plan must specify at least one bounded relative target_path.".into());
        }
    } else if !normalized_paths.is_empty()
        && !workspace_path.trim().is_empty()
        && !paths_within_workspace(workspace_path, &normalized_paths)
    {
        is_valid = false;
        warnings.push(format!(
            "Target paths {:?} escape or lie outside active project workspace '{}'. Approval blocked.",
            normalized_paths, workspace_path
        ));
    }

    let objective = if parsed.objective.trim().is_empty() {
        if !sub_tasks.is_empty() {
            format!(
                "Execute {} sequential dependent tasks for '{}' in [{}].",
                sub_tasks.len(),
                if title.is_empty() { "planned workflow" } else { &title },
                normalized_paths.join(", ")
            )
        } else {
            format!(
                "Execute bounded changes for '{}' in [{}], followed by independent verification and Codex final technical review.",
                if title.is_empty() { "planned task" } else { &title },
                normalized_paths.join(", ")
            )
        }
    } else {
        parsed.objective.trim().to_string()
    };

    let mut steps_summary: Vec<String> = parsed
        .steps_summary
        .into_iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if steps_summary.is_empty() {
        if !sub_tasks.is_empty() {
            for st in &sub_tasks {
                let dep_note = if st.depends_on.is_empty() {
                    "root".to_string()
                } else {
                    format!("after {}", st.depends_on.join(", "))
                };
                steps_summary.push(format!(
                    "[{} · {}] {} ({} -> {} -> Codex)",
                    st.symbolic_id,
                    dep_note,
                    st.title,
                    st.executor_slot.display_name(),
                    st.verifier_slot.display_name()
                ));
            }
        } else {
            if parsed.include_survey {
                steps_summary.push(format!(
                    "{} conducts read-only workspace survey",
                    executor_slot.display_name()
                ));
            }
            steps_summary.push(format!(
                "{} implements bounded changes in {}",
                executor_slot.display_name(),
                if normalized_paths.is_empty() {
                    "target scope".to_string()
                } else {
                    normalized_paths.join(", ")
                }
            ));
            steps_summary.push(format!(
                "{} performs independent read-only verification",
                verifier_slot.display_name()
            ));
            steps_summary.push("Codex performs mandatory final technical review".into());
        }
    }

    let survey_effort = resolve_target_effort_for_operation(
        executor_slot,
        OperationKind::SurveyOrResearch,
        &complexity,
        &risk_level,
        &parsed.survey_effort,
    );
    let executor_effort = resolve_target_effort_for_operation(
        executor_slot,
        OperationKind::ImplementChange,
        &complexity,
        &risk_level,
        &parsed.executor_effort,
    );
    let verifier_effort = resolve_target_effort_for_operation(
        verifier_slot,
        OperationKind::IndependentVerification,
        &complexity,
        &risk_level,
        &parsed.verifier_effort,
    );
    let executor_model_tier = default_target_model_tier(
        executor_slot,
        OperationKind::ImplementChange,
        &complexity,
        &parsed.executor_model_tier,
    );
    let verifier_model_tier = default_target_model_tier(
        verifier_slot,
        OperationKind::IndependentVerification,
        &complexity,
        &parsed.verifier_model_tier,
    );

    let sub_uid_part: String = sub_tasks
        .iter()
        .map(|st| format!("{}:{}:{}", st.symbolic_id, st.title, st.depends_on.join("+")))
        .collect::<Vec<_>>()
        .join(";");
    let uid_material = format!(
        "{}|{}|{}|{}|{}|{}|{}|{}|{}",
        title,
        objective,
        normalized_paths.join(","),
        parsed.include_survey,
        executor_slot.id_str(),
        verifier_slot.id_str(),
        complexity,
        risk_level,
        sub_uid_part
    );
    let plan_uid = format!("plan-{}", &sha256_bytes(uid_material.as_bytes())[..16]);

    let cleaned = cleaned_preview;
    let proposal = WorkflowPlanProposal {
        plan_uid,
        title: if title.is_empty() {
            "Untitled Workflow Plan".into()
        } else {
            title
        },
        objective,
        target_paths: normalized_paths,
        include_survey: parsed.include_survey,
        executor_slot,
        verifier_slot,
        steps_summary,
        complexity,
        risk_level,
        survey_effort,
        executor_effort,
        verifier_effort,
        executor_model_tier,
        verifier_model_tier,
        step_mode: parsed.step_mode.trim().to_string(),
        tasks: sub_tasks,
        acceptance_mode: normalize_acceptance_mode(&parsed.acceptance_mode).to_string(),
        acceptance_scenario_vi: parsed.acceptance_scenario_vi.trim().to_string(),
        is_valid,
        validation_warning: warnings.join(" "),
    };
    (cleaned, Some(proposal))
}

/// Validates dependency references and orders `tasks` topologically (`III.7`).
/// Rejects self-dependencies, unknown dependency IDs, and dependency cycles (`T01 -> T02 -> T01`).
fn sort_subtasks_topologically(tasks: &mut Vec<PlannedSubTaskProposal>) -> Result<(), String> {
    let n = tasks.len();
    if n == 0 {
        return Ok(());
    }
    let mut id_to_idx = std::collections::HashMap::new();
    for (idx, t) in tasks.iter().enumerate() {
        id_to_idx.insert(t.symbolic_id.to_ascii_lowercase(), idx);
    }

    let mut in_degree = vec![0usize; n];
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
    for (idx, t) in tasks.iter().enumerate() {
        for dep in &t.depends_on {
            let key = dep.to_ascii_lowercase();
            let Some(&dep_idx) = id_to_idx.get(&key) else {
                return Err(format!(
                    "Sub-task '{}' depends_on unknown task id '{}'.",
                    t.symbolic_id, dep
                ));
            };
            if dep_idx == idx {
                return Err(format!(
                    "Dependency cycle detected: sub-task '{}' cannot depend on itself.",
                    t.symbolic_id
                ));
            }
            adj[dep_idx].push(idx);
            in_degree[idx] += 1;
        }
    }

    let mut ready: std::collections::VecDeque<usize> = std::collections::VecDeque::new();
    for (idx, &deg) in in_degree.iter().enumerate() {
        if deg == 0 {
            ready.push_back(idx);
        }
    }

    let mut order = Vec::with_capacity(n);
    while let Some(u) = ready.pop_front() {
        order.push(u);
        for &v in &adj[u] {
            in_degree[v] -= 1;
            if in_degree[v] == 0 {
                ready.push_back(v);
            }
        }
    }

    if order.len() != n {
        let cycled: Vec<String> = (0..n)
            .filter(|i| !order.contains(i))
            .map(|i| tasks[i].symbolic_id.clone())
            .collect();
        return Err(format!(
            "Dependency cycle detected in multi-task plan across [{}] (DAG must be cycle-free).",
            cycled.join(" <-> ")
        ));
    }

    // Normalize `depends_on` casing to exact declared `symbolic_id` and reorder topologically
    let canonical_ids: Vec<String> = tasks.iter().map(|t| t.symbolic_id.clone()).collect();
    let mut sorted = Vec::with_capacity(n);
    for idx in order {
        let mut item = tasks[idx].clone();
        item.depends_on = item
            .depends_on
            .iter()
            .filter_map(|d| {
                id_to_idx
                    .get(&d.to_ascii_lowercase())
                    .map(|&di| canonical_ids[di].clone())
            })
            .collect();
        sorted.push(item);
    }
    *tasks = sorted;
    Ok(())
}

fn strip_line_range(lines: &[&str], start: usize, end: usize) -> String {
    let mut kept = Vec::with_capacity(lines.len());
    for (idx, line) in lines.iter().enumerate() {
        if idx < start || idx > end {
            kept.push(*line);
        }
    }
    let joined = kept.join("\n").trim().to_string();
    if joined.is_empty() {
        "Proposed bounded multi-agent workflow plan below:".to_string()
    } else {
        joined
    }
}

/// Parses an explicit review/verification verdict marker (`VERDICT: APPROVE`, `VERDICT: PASS`,
/// `VERDICT: REVISE`, `VERDICT: FAIL`, `VERDICT: REJECT`) from the final response text.
/// Returns `true` when an explicit rejection/revision verdict was issued, and `false` otherwise
/// (preserving compatibility with existing deterministic tests that return generic summary prose).
pub fn response_requests_revision(text: &str) -> Option<String> {
    for raw_line in text.lines().rev() {
        let trimmed = raw_line
            .trim()
            .trim_matches('*')
            .trim_matches('`')
            .trim_matches('#')
            .trim();
        let upper = trimmed.to_ascii_uppercase();
        if let Some(idx) = upper.find("VERDICT:") {
            let after = trimmed[idx + "VERDICT:".len()..]
                .trim()
                .trim_matches('*')
                .trim_matches('`')
                .trim();
            let first_word = after
                .split(|c: char| c.is_whitespace() || c == '—' || c == '-' || c == ':' || c == ',')
                .next()
                .unwrap_or("")
                .to_ascii_uppercase();
            return match first_word.as_str() {
                "REVISE" | "FAIL" | "FAILED" | "REJECT" | "REJECTED" | "CHANGES_REQUESTED" => {
                    let detail = if after.len() > first_word.len() {
                        after.to_string()
                    } else {
                        format!("VERDICT: {}", first_word)
                    };
                    Some(detail)
                }
                "APPROVE" | "APPROVED" | "PASS" | "PASS_WITH_NOTES" | "PASSED" | "ACCEPT"
                | "ACCEPTED" | "UNVERIFIED" | "BLOCKED" | "NOT_APPLICABLE" => None,
                _ => None,
            };
        }
    }
    None
}

/// Detects an explicit structured blocker verdict/report emitted by an executor, survey, or
/// verifier turn so Bridge immediately parks the step instead of falsely advancing it or
/// ping-ponging into revision loops.
/// Avoids false positives on historical prose (e.g. "fixed the previously blocked bug").
pub fn response_reports_explicit_blocker(text: &str) -> Option<String> {
    let trimmed_all = text.trim();
    if trimmed_all.is_empty() {
        return None;
    }
    for raw_line in trimmed_all.lines() {
        let cleaned = raw_line
            .trim()
            .trim_matches('*')
            .trim_matches('`')
            .trim_matches('#')
            .trim_start_matches('-')
            .trim_start_matches('•')
            .trim();
        let upper = cleaned.to_ascii_uppercase();
        let lower = cleaned.to_lowercase();

        // Explicit verdict/status marker lines
        for prefix in [
            "VERDICT: BLOCKED",
            "TRẠNG THÁI: BLOCKED",
            "TRANG THAI: BLOCKED",
            "STATUS: BLOCKED",
            "KẾT LUẬN: BLOCKED",
            "KET LUAN: BLOCKED",
            "[BLOCKED]",
            "BLOCKED —",
            "BLOCKED -",
            "BLOCKED:",
        ] {
            if upper.starts_with(prefix) {
                return Some(cleaned.to_string());
            }
        }
        if let Some(idx) = upper.find("VERDICT:") {
            let after = cleaned[idx + "VERDICT:".len()..]
                .trim()
                .trim_matches('*')
                .trim_matches('`')
                .trim();
            let first = after
                .split(|c: char| c.is_whitespace() || c == '—' || c == '-' || c == ':' || c == ',')
                .next()
                .unwrap_or("")
                .to_ascii_uppercase();
            if matches!(
                first.as_str(),
                "BLOCKED" | "UNVERIFIED" | "WAITING_USER" | "WAITING_APPROVAL" | "INCONCLUSIVE"
            ) {
                return Some(cleaned.to_string());
            }
        }
        // Explicit remote operation rejection or unmet DA3 operational precondition lines
        if (lower.contains("unknown-operation")
            || lower.contains("unknown_operation")
            || lower.contains("unsupported_operation")
            || lower.contains("chờ phê duyệt vận hành")
            || lower.contains("precondition unmet")
            || lower.contains("điều kiện tiên quyết chưa đạt"))
            && !lower.contains("đã sửa")
            && !lower.contains("resolved")
            && !lower.contains("fixed ")
        {
            return Some(cleaned.to_string());
        }
    }
    None
}

/// Checks whether a live `IndependentVerification` response lacks an explicit positive pass
/// verdict (or explicitly states verification is still in progress / inconclusive).
/// Prevents inconclusive turns (e.g. "Đang kiểm tra hồ sơ bằng chứng...") from falsely
/// auto-approving `TechnicalReview`.
pub fn verification_turn_lacks_pass_verdict(text: &str, require_explicit_pass: bool) -> Option<String> {
    let trimmed_all = text.trim();
    if trimmed_all.is_empty() {
        return if require_explicit_pass {
            Some("Lượt kiểm chứng kết thúc nhưng không có báo cáo kết luận.".to_string())
        } else {
            None
        };
    }
    if let Some(blk) = response_reports_explicit_blocker(trimmed_all) {
        return Some(blk);
    }
    // V4.0 §10.1: If ANY structured `VERDICT:` line is present, decide STRICTLY from its token
    // (never let prose phrases like "unit test đạt kiểm tra" override `VERDICT: UNVERIFIED`/`FAIL`/`BLOCKED`!).
    let mut saw_verdict_token = false;
    let mut explicit_pass_token = false;
    let mut explicit_non_pass_detail: Option<String> = None;
    for raw_line in trimmed_all.lines() {
        let cleaned = raw_line
            .trim()
            .trim_matches('*')
            .trim_matches('`')
            .trim_matches('#')
            .trim();
        let upper = cleaned.to_ascii_uppercase();
        if let Some(idx) = upper.find("VERDICT:") {
            let after = cleaned[idx + "VERDICT:".len()..]
                .trim()
                .trim_matches('*')
                .trim_matches('`')
                .trim();
            let first = after
                .split(|c: char| c.is_whitespace() || c == '—' || c == '-' || c == ':' || c == ',')
                .next()
                .unwrap_or("")
                .to_ascii_uppercase();
            if !first.is_empty() {
                saw_verdict_token = true;
                if matches!(
                    first.as_str(),
                    "PASS" | "PASS_WITH_NOTES" | "PASSED" | "APPROVE" | "APPROVED" | "ACCEPT" | "ACCEPTED"
                ) {
                    explicit_pass_token = true;
                } else {
                    explicit_pass_token = false;
                    explicit_non_pass_detail = Some(if after.len() > first.len() {
                        after.to_string()
                    } else {
                        format!("VERDICT: {}", first)
                    });
                }
            }
        }
    }
    if saw_verdict_token {
        return if explicit_pass_token {
            None
        } else {
            Some(explicit_non_pass_detail.unwrap_or_else(|| {
                "Lượt kiểm chứng chưa kết luận ĐẠT (VERDICT không hợp lệ).".to_string()
            }))
        };
    }

    let low = trimmed_all.to_lowercase();
    let prose_negated = low.contains("chưa đạt kiểm tra")
        || low.contains("không đạt kiểm tra")
        || low.contains("chưa kiểm chứng đạt")
        || low.contains("không kiểm chứng đạt")
        || low.contains("unverified")
        || low.contains("not verified");
    let has_explicit_pass = !prose_negated
        && (low.contains("đạt kiểm tra") || low.contains("kiểm chứng đạt"));

    if has_explicit_pass {
        return None;
    }

    // Even when `require_explicit_pass` is false (unit tests with short mock prose like "Verified clean."),
    // reject clearly incomplete mid-flight text!
    let looks_in_progress = (low.contains("đang kiểm tra") && low.contains("trước khi kết luận"))
        || low.contains("chưa thể kết luận")
        || low.contains("chưa kết luận")
        || low.contains("inconclusive")
        || low.contains("still checking before concluding");
    if looks_in_progress {
        return Some(
            "Lượt kiểm chứng chưa hoàn tất kết luận (mới dừng ở bước thu thập bằng chứng)."
                .to_string(),
        );
    }
    if require_explicit_pass {
        return Some(
            "Lượt kiểm chứng không có dấu hiệu kết luận ĐẠT rõ ràng (VERDICT: PASS/APPROVE)."
                .to_string(),
        );
    }
    None
}

/// Strips leading machine verdict prefixes (`VERDICT:`, `REVISE —`, `FAIL:`, etc.) from a raw
/// verdict detail string so human-facing banners and Inspector cards display a clean explanation (`Stage 3.9 §2.1.3`).
pub fn extract_clean_verdict_reason(raw: &str) -> String {
    let mut s = raw
        .trim()
        .trim_matches('*')
        .trim_matches('`')
        .trim_matches('#')
        .trim();
    if s.is_char_boundary("VERDICT:".len())
        && s[.."VERDICT:".len()].eq_ignore_ascii_case("VERDICT:")
    {
        s = s["VERDICT:".len()..].trim();
    }
    for kw in [
        "CHANGES_REQUESTED",
        "REJECTED",
        "REJECT",
        "FAILED",
        "REVISE",
        "FAIL",
    ] {
        if s.len() >= kw.len()
            && s.is_char_boundary(kw.len())
            && s[..kw.len()].eq_ignore_ascii_case(kw)
        {
            let after = &s[kw.len()..];
            let next_is_sep = after.chars().next().is_none_or(|c| {
                c.is_whitespace() || c == '—' || c == '–' || c == '-' || c == ':'
            });
            if next_is_sep {
                let rest = after
                    .trim_start_matches(|c: char| {
                        c.is_whitespace() || c == '—' || c == '–' || c == '-' || c == ':'
                    })
                    .trim();
                if !rest.is_empty() {
                    return rest.to_string();
                }
            }
        }
    }
    s.to_string()
}

/// Prefix used to store structured scope-expansion metadata inside `ApprovalCondition.description`
/// without requiring any SQLite schema migration.
pub const SCOPE_EXPANSION_META_PREFIX: &str = "BRIDGE_SCOPE_META_V1:";

/// Evidence location reference attached to a scope-expansion proposal.
/// `line` is ONLY used to display/open evidence; the value added to `target_paths` is strictly `path`.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ScopeEvidenceRef {
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub line: Option<u32>,
    #[serde(default)]
    pub display_label: String,
}

impl ScopeEvidenceRef {
    pub fn from_path_and_line(path: &str, line: Option<u32>) -> Self {
        let clean_path = path.trim().replace('\\', "/");
        let display_label = match line {
            Some(l) if l > 0 => format!("{} · dòng {}", clean_path, l),
            _ => clean_path.clone(),
        };
        Self {
            path: clean_path,
            line: line.filter(|&l| l > 0),
            display_label,
        }
    }
}

/// Splits an optional `:LINE` suffix (e.g. `src/main/ipc/renderProjectVideo.test.ts:3433`)
/// into `(clean_path, Some(3433))`. Preserves Windows drive prefixes safely by only splitting
/// when the suffix after the final `:` parses as a positive line number.
pub fn split_scope_path_and_line(raw: &str) -> (String, Option<u32>) {
    let trimmed = raw
        .trim()
        .trim_matches(|c: char| matches!(c, '`' | '"' | '\'' | '(' | ')' | '[' | ']' | ',' | ';'))
        .replace('\\', "/");
    if let Some(colon_idx) = trimmed.rfind(':') {
        let maybe_line = &trimmed[colon_idx + 1..];
        let base = &trimmed[..colon_idx];
        if !base.is_empty()
            && !maybe_line.is_empty()
            && maybe_line.chars().all(|c| c.is_ascii_digit())
        {
            if let Ok(line_num) = maybe_line.parse::<u32>() {
                if line_num > 0 {
                    return (base.trim_end_matches('/').to_string(), Some(line_num));
                }
            }
        }
    }
    (trimmed, None)
}

/// Structured scope-expansion proposal parsed strictly from an explicit fenced JSON block
/// (` ```bridge-scope-request ... ``` `).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StructuredScopeExpansionRequest {
    #[serde(default)]
    pub task_id: Option<String>,
    #[serde(default)]
    pub add_paths: Vec<String>,
    #[serde(default)]
    pub candidate_paths: Vec<String>,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub summary: Option<String>,
    #[serde(default)]
    pub passed_summary: Option<String>,
    #[serde(default)]
    pub failure_reason: Option<String>,
    #[serde(default)]
    pub score_badge: Option<String>,
    #[serde(default)]
    pub evidence_excerpt: Option<String>,
    #[serde(default)]
    pub evidence_file: Option<String>,
    #[serde(default)]
    pub evidence_line: Option<u32>,
    #[serde(default)]
    pub evidence_refs: Vec<ScopeEvidenceRef>,
    #[serde(default)]
    pub next_step_note: Option<String>,
}

/// Strict extraction result from a legacy report (without a `bridge-scope-request` block).
/// Only populates paths from explicit fix/scope-expansion statements; passive citations are ignored.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LegacyScopeProposal {
    /// `"prefilled"` (1 unambiguous proposed file) | `"choose_candidates"` (>1 proposed files)
    pub selection_mode: String,
    pub candidate_paths: Vec<String>,
    pub evidence_refs: Vec<ScopeEvidenceRef>,
    pub score_badge: Option<String>,
    pub passed_summary: String,
    pub failure_reason: String,
    pub reason: String,
}

/// Persisted metadata for a flowcard `modify_task_target_scope` approval record.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ScopeExpansionMetadata {
    /// `"structured_block"` | `"legacy_report_proposal"` | `"manual_flowcard"` | `"workspace_picker"` | `"codex_permission"`
    #[serde(default)]
    pub source: String,
    #[serde(default)]
    pub proposer_label: String,
    #[serde(default)]
    pub detected_step_label: String,
    #[serde(default)]
    pub source_op_id: Option<String>,
    #[serde(default)]
    pub summary: String,
    #[serde(default)]
    pub passed_summary: String,
    #[serde(default)]
    pub failure_reason: String,
    #[serde(default)]
    pub evidence_excerpt: String,
    #[serde(default)]
    pub evidence_refs: Vec<ScopeEvidenceRef>,
    #[serde(default)]
    pub candidate_paths: Vec<String>,
    /// `"prefilled"` | `"choose_candidates"` | `"workspace_picker"`
    #[serde(default)]
    pub selection_mode: String,
    #[serde(default)]
    pub score_badge: Option<String>,
    #[serde(default)]
    pub next_step_note: String,
    #[serde(default)]
    pub base_paths: Vec<String>,
    #[serde(default)]
    pub saved_paths: Vec<String>,
    #[serde(default)]
    pub repair_dispatched_op_id: Option<String>,
    #[serde(default)]
    pub replaced_stale_op_id: Option<String>,
    #[serde(default)]
    pub replaced_stale_reason: Option<String>,
}

impl ScopeExpansionMetadata {
    pub fn encode_description(&self) -> String {
        let json = serde_json::to_string(self).unwrap_or_else(|_| "{}".to_string());
        format!("{}{}", SCOPE_EXPANSION_META_PREFIX, json)
    }

    pub fn decode_from_description(desc: &str) -> Option<Self> {
        let trimmed = desc.trim();
        let rest = trimmed.strip_prefix(SCOPE_EXPANSION_META_PREFIX)?;
        serde_json::from_str::<Self>(rest).ok()
    }
}

/// Strictly parses a fenced ` ```bridge-scope-request ... ``` ` JSON block from an agent report.
/// Returns `None` if no valid structured block is present. Strips any `:LINE` suffix into `evidence_refs`
/// so `add_paths` / `candidate_paths` strictly hold pure file paths.
pub fn extract_structured_scope_expansion_request(
    markdown: &str,
) -> Option<StructuredScopeExpansionRequest> {
    let lines: Vec<&str> = markdown.lines().collect();
    let mut i = 0usize;
    while i < lines.len() {
        let trimmed = lines[i].trim();
        if let Some(fence_rest) = trimmed.strip_prefix("```") {
            let lang = fence_rest.trim().to_ascii_lowercase();
            if lang == "bridge-scope-request" {
                let mut body_lines: Vec<&str> = Vec::new();
                let mut j = i + 1;
                let mut closed = false;
                while j < lines.len() {
                    if lines[j].trim().starts_with("```") {
                        closed = true;
                        break;
                    }
                    body_lines.push(lines[j]);
                    j += 1;
                }
                if closed {
                    let body = body_lines.join("\n");
                    if let Ok(mut parsed) =
                        serde_json::from_str::<StructuredScopeExpansionRequest>(body.trim())
                    {
                        let mut dedup_paths = Vec::new();
                        let mut refs: Vec<ScopeEvidenceRef> = Vec::new();
                        let mut push_ref = |path: &str, line: Option<u32>| {
                            let clean = path.trim().replace('\\', "/");
                            if clean.is_empty() {
                                return;
                            }
                            if let Some(existing) =
                                refs.iter_mut().find(|r| r.path.eq_ignore_ascii_case(&clean))
                            {
                                if existing.line.is_none() && line.is_some() {
                                    *existing = ScopeEvidenceRef::from_path_and_line(&clean, line);
                                }
                            } else {
                                refs.push(ScopeEvidenceRef::from_path_and_line(&clean, line));
                            }
                        };

                        for r in parsed.evidence_refs {
                            let (p, l) = split_scope_path_and_line(&r.path);
                            push_ref(&p, r.line.or(l));
                        }
                        if let Some(ref ef) = parsed.evidence_file {
                            let (p, l) = split_scope_path_and_line(ef);
                            push_ref(&p, parsed.evidence_line.or(l));
                        }

                        for p_raw in parsed.add_paths {
                            let (clean, maybe_line) = split_scope_path_and_line(&p_raw);
                            if !clean.is_empty()
                                && !dedup_paths.iter().any(|e: &String| e.eq_ignore_ascii_case(&clean))
                            {
                                dedup_paths.push(clean.clone());
                            }
                            if !clean.is_empty() {
                                let explicit_line = if parsed
                                    .evidence_file
                                    .as_deref()
                                    .map(|f| split_scope_path_and_line(f).0.eq_ignore_ascii_case(&clean))
                                    .unwrap_or(false)
                                {
                                    parsed.evidence_line.or(maybe_line)
                                } else {
                                    maybe_line
                                };
                                push_ref(&clean, explicit_line);
                            }
                        }

                        let mut dedup_candidates = Vec::new();
                        for p_raw in parsed.candidate_paths {
                            let (clean, maybe_line) = split_scope_path_and_line(&p_raw);
                            if !clean.is_empty()
                                && !dedup_candidates
                                    .iter()
                                    .any(|e: &String| e.eq_ignore_ascii_case(&clean))
                            {
                                dedup_candidates.push(clean.clone());
                            }
                            if !clean.is_empty() && maybe_line.is_some() {
                                push_ref(&clean, maybe_line);
                            }
                        }

                        parsed.add_paths = dedup_paths;
                        parsed.candidate_paths = dedup_candidates;
                        parsed.evidence_refs = refs;
                        parsed.reason = parsed.reason.trim().to_string();
                        parsed.task_id = parsed
                            .task_id
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty());
                        parsed.summary = parsed
                            .summary
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty());
                        parsed.passed_summary = parsed
                            .passed_summary
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty());
                        parsed.failure_reason = parsed
                            .failure_reason
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty());
                        parsed.score_badge = parsed
                            .score_badge
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty());
                        parsed.evidence_excerpt = parsed
                            .evidence_excerpt
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty());
                        parsed.next_step_note = parsed
                            .next_step_note
                            .map(|s| s.trim().to_string())
                            .filter(|s| !s.is_empty());
                        let has_any_path =
                            !parsed.add_paths.is_empty() || !parsed.candidate_paths.is_empty();
                        if has_any_path && !parsed.reason.is_empty() {
                            return Some(parsed);
                        }
                    }
                    i = j + 1;
                    continue;
                }
            }
        }
        i += 1;
    }
    None
}

/// Detects an `X/Y` partial test score (where `X < Y` and `Y > 1`, e.g. `94/95`) in a report.
pub fn extract_partial_test_score(markdown: &str) -> Option<(u32, u32)> {
    let bytes = markdown.as_bytes();
    let len = bytes.len();
    let mut i = 0usize;
    while i < len {
        if bytes[i].is_ascii_digit() {
            let start = i;
            while i < len && bytes[i].is_ascii_digit() {
                i += 1;
            }
            if i < len && bytes[i] == b'/' && i + 1 < len && bytes[i + 1].is_ascii_digit() {
                let left_str = &markdown[start..i];
                let right_start = i + 1;
                i += 1;
                while i < len && bytes[i].is_ascii_digit() {
                    i += 1;
                }
                let right_str = &markdown[right_start..i];
                // Skip dates like 16/12/2026 or 2026/12/16
                let followed_by_slash = i < len && bytes[i] == b'/';
                let preceded_by_slash = start > 0 && bytes[start - 1] == b'/';
                if !followed_by_slash && !preceded_by_slash {
                    if let (Ok(passed), Ok(total)) = (left_str.parse::<u32>(), right_str.parse::<u32>()) {
                        if total >= 2 && passed < total && total <= 100_000 {
                            // Ensure nearby context talks about tests/cases/checks (not random fractions/dates)
                            let ctx_start = markdown[..start]
                                .char_indices()
                                .rev()
                                .nth(28)
                                .map(|(idx, _)| idx)
                                .unwrap_or(0);
                            let ctx_end = markdown[i..]
                                .char_indices()
                                .nth(36)
                                .map(|(off, _)| i + off)
                                .unwrap_or(len);
                            let ctx = markdown[ctx_start..ctx_end].to_ascii_lowercase();
                            if ctx.contains("ca")
                                || ctx.contains("test")
                                || ctx.contains("pass")
                                || ctx.contains("đạt")
                                || ctx.contains("kiểm")
                                || ctx.contains("spec")
                                || ctx.contains("check")
                                || ctx.contains("suite")
                            {
                                return Some((passed, total));
                            }
                        }
                    }
                }
            }
        } else {
            i += 1;
        }
    }
    None
}

fn extract_existing_workspace_paths_from_text(
    text: &str,
    workspace_path: &str,
) -> Vec<String> {
    let ws = workspace_path.trim();
    if ws.is_empty() {
        return Vec::new();
    }
    let ws_root = std::path::Path::new(ws);
    if !ws_root.exists() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for raw in text.split(|c: char| {
        c.is_whitespace()
            || matches!(
                c,
                '`' | '"' | '\'' | '(' | ')' | '[' | ']' | '{' | '}' | ',' | ';' | '<' | '>'
            )
    }) {
        let mut tok = raw.trim().trim_end_matches(|c| matches!(c, '.' | ':' | '!' | '?'));
        while let Some(rest) = tok.strip_prefix("./").or_else(|| tok.strip_prefix(".\\")) {
            tok = rest;
        }
        let norm = tok.replace('\\', "/");
        if norm.is_empty()
            || !is_likely_relative_source_path(&norm)
            || norm.contains("..")
            || !paths_within_workspace(ws, std::slice::from_ref(&norm))
        {
            continue;
        }
        let candidate = ws_root.join(&norm);
        if candidate.exists() && !out.contains(&norm) {
            out.push(norm);
            if out.len() >= 12 {
                break;
            }
        }
    }
    out
}

fn is_likely_relative_source_path(candidate: &str) -> bool {
    let c = candidate.trim();
    if c.is_empty()
        || c.len() > 240
        || c.starts_with('/')
        || c.starts_with('\\')
        || c.contains("://")
        || c.contains("..")
        || c.contains(' ')
        || (c.len() >= 2 && c.as_bytes()[1] == b':')
    {
        return false;
    }
    let file_name = c.rsplit('/').next().unwrap_or(c);
    let stem = file_name.split('.').next().unwrap_or(file_name);
    if !c.contains('/') {
        // Allow root-level config/source files like `tsconfig.node.json`, `package.json`, `Cargo.toml`, `.eslintrc.cjs`
        let bytes = file_name.as_bytes();
        let starts_ok = bytes.first().is_some_and(|b| b.is_ascii_alphabetic())
            || (bytes.first() == Some(&b'.') && bytes.get(1).is_some_and(|b| b.is_ascii_alphabetic()));
        let has_alpha_stem = stem.bytes().any(|b| b.is_ascii_alphabetic())
            || (file_name.starts_with('.') && file_name[1..].bytes().any(|b| b.is_ascii_alphabetic()));
        if !starts_ok || !has_alpha_stem {
            return false;
        }
    }
    let lower = c.to_ascii_lowercase();
    const ALLOWED_EXTS: &[&str] = &[
        ".ts", ".tsx", ".js", ".jsx", ".mjs", ".cjs", ".rs", ".swift", ".slint", ".py", ".json",
        ".toml", ".yml", ".yaml", ".ps1", ".sh", ".css", ".scss", ".html", ".c", ".cc", ".cpp",
        ".h", ".hpp", ".go", ".java", ".kt", ".sql", ".md",
    ];
    ALLOWED_EXTS.iter().any(|ext| lower.ends_with(ext))
}

fn line_has_passive_citation_only_signal(lower: &str) -> bool {
    lower.contains("sha-256")
        || lower.contains("sha256")
        || lower.contains("file:///")
        || lower.contains("bất biến")
        || lower.contains("unchanged")
        || lower.contains("tham khảo")
        || lower.contains("reference only")
        || lower.contains("dẫn chứng")
        || lower.contains("đã đối chiếu")
        || lower.contains("candidate manifest")
        || lower.contains("artifact_id")
}

fn line_has_explicit_scope_proposal_signal(lower: &str) -> bool {
    const STRONG_PHRASES: &[&str] = &[
        "đề nghị sửa",
        "đề nghị bổ sung",
        "đề nghị mở rộng",
        "đề nghị thêm",
        "tệp đề nghị",
        "cần sửa",
        "cần bổ sung",
        "cần mở rộng phạm vi",
        "mở rộng target scope",
        "target scope",
        "cần cấp thêm",
        "cấp thêm quyền",
        "cấp thêm phạm vi",
        "xin cấp thêm",
        "cần thêm vào phạm vi",
        "mở rộng phạm vi",
        "bổ sung vào phạm vi",
        "thêm vào phạm vi",
        "thêm vào target_paths",
        "bổ sung vào target_paths",
        "expand scope",
        "add to scope",
        "add to target_paths",
        "propose adding",
        "proposed file",
        "needs edit",
        "need to edit",
        "needs fix",
        "must modify",
        "requires modifying",
    ];
    if STRONG_PHRASES.iter().any(|p| lower.contains(p)) {
        return true;
    }
    // "ngoài phạm vi" / "out of scope" qualifies ONLY when paired with an explicit edit/add verb
    let mentions_oos = lower.contains("ngoài phạm vi") || lower.contains("out of scope") || lower.contains("out-of-scope");
    let mentions_edit = lower.contains("sửa")
        || lower.contains("bổ sung")
        || lower.contains("thêm")
        || lower.contains("edit")
        || lower.contains("modify")
        || lower.contains("fix")
        || lower.contains("add");
    mentions_oos && mentions_edit
}

fn extract_line_number_near_token(line: &str, token_end: usize) -> Option<u32> {
    let tail = &line[token_end.min(line.len())..];
    let tail_lower = tail.to_ascii_lowercase();
    for kw in ["dòng ", "line ", "l.", "#l"] {
        if let Some(pos) = tail_lower.find(kw) {
            let after = &tail[pos + kw.len()..];
            let digits: String = after
                .trim_start_matches(|c: char| c == ':' || c == '#' || c.is_whitespace())
                .chars()
                .take_while(|c| c.is_ascii_digit())
                .collect();
            if let Ok(n) = digits.parse::<u32>() {
                if n > 0 {
                    return Some(n);
                }
            }
        }
    }
    None
}

/// Strictly extracts candidate scope-expansion files from a legacy report (without a fenced
/// `bridge-scope-request` block).
/// - NEVER turns passive citations, SHA-256 lines, `file:///` links, or read-only references into proposals.
/// - Extracts ONLY paths explicitly tied to a fix/scope-expansion proposal statement or proposal section.
/// - Strips `:LINE` into `ScopeEvidenceRef.line` while keeping clean file paths in `candidate_paths`.
pub fn extract_legacy_scope_expansion_proposal(
    markdown: &str,
    existing_target_paths: &[String],
) -> Option<LegacyScopeProposal> {
    let existing_norm: Vec<String> = existing_target_paths
        .iter()
        .map(|p| p.trim().replace('\\', "/"))
        .filter(|p| !p.is_empty())
        .collect();

    let mut candidates: Vec<String> = Vec::new();
    let mut evidence_refs: Vec<ScopeEvidenceRef> = Vec::new();
    let mut in_fence = false;
    let mut in_proposal_section = false;
    let mut passed_line: Option<String> = None;
    let mut failure_line: Option<String> = None;

    for raw_line in markdown.lines() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with("```") {
            in_fence = !in_fence;
            continue;
        }
        if in_fence || trimmed.is_empty() {
            continue;
        }
        let lower = trimmed.to_ascii_lowercase();

        // Detect heading / section label specifically for scope-expansion proposals
        let is_heading = trimmed.starts_with('#')
            || (trimmed.starts_with("**") && trimmed.ends_with(':'))
            || trimmed.ends_with(':');
        if is_heading {
            if line_has_explicit_scope_proposal_signal(&lower)
                && !line_has_passive_citation_only_signal(&lower)
            {
                in_proposal_section = true;
            } else if trimmed.starts_with('#') {
                in_proposal_section = false;
            }
        }

        // Capture concise passed summary & failure cause from non-hash prose lines
        if !line_has_passive_citation_only_signal(&lower) && !trimmed.starts_with('#') {
            let clean_sentence = trimmed
                .trim_start_matches(|c: char| matches!(c, '-' | '*' | '•' | ' '))
                .replace("**", "")
                .replace('`', "");
            if passed_line.is_none()
                && (lower.contains("màu bản xuất") || lower.contains("ca kiểm thử đạt") || lower.contains("đạt dung sai"))
                && clean_sentence.len() <= 220
            {
                passed_line = Some(clean_sentence.clone());
            }
            if failure_line.is_none()
                && (lower.contains("nguyên nhân")
                    || lower.contains("ssim")
                    || lower.contains("psnr")
                    || lower.contains("dùng chung")
                    || lower.contains("còn lỗi")
                    || lower.contains("blocker"))
                && !lower.starts_with("verdict:")
                && clean_sentence.len() <= 260
            {
                failure_line = Some(clean_sentence);
            }
        }

        if line_has_passive_citation_only_signal(&lower) {
            continue;
        }

        let is_bullet = trimmed.starts_with('-') || trimmed.starts_with('*') || trimmed.starts_with("•");
        let eligible_line = line_has_explicit_scope_proposal_signal(&lower)
            || (in_proposal_section && is_bullet);
        if !eligible_line {
            continue;
        }

        // Scan whitespace/punctuation-delimited tokens for workspace-relative paths
        let mut offset = 0usize;
        for raw_tok in trimmed.split_whitespace() {
            let tok_pos = trimmed[offset..].find(raw_tok).map(|p| offset + p).unwrap_or(offset);
            offset = tok_pos + raw_tok.len();
            let stripped = raw_tok.trim_matches(|c: char| {
                matches!(
                    c,
                    '`' | '"' | '\'' | '(' | ')' | '[' | ']' | ',' | ';' | '.' | '*' | ':'
                )
            });
            if stripped.is_empty() {
                continue;
            }
            let (clean_path, colon_line) = split_scope_path_and_line(stripped);
            if !is_likely_relative_source_path(&clean_path) {
                continue;
            }
            if existing_norm
                .iter()
                .any(|e| e.eq_ignore_ascii_case(&clean_path))
            {
                continue;
            }
            let nearby_line = colon_line.or_else(|| extract_line_number_near_token(trimmed, offset));
            if !candidates
                .iter()
                .any(|e| e.eq_ignore_ascii_case(&clean_path))
            {
                candidates.push(clean_path.clone());
            }
            if let Some(existing_ref) = evidence_refs
                .iter_mut()
                .find(|r| r.path.eq_ignore_ascii_case(&clean_path))
            {
                if existing_ref.line.is_none() && nearby_line.is_some() {
                    *existing_ref = ScopeEvidenceRef::from_path_and_line(&clean_path, nearby_line);
                }
            } else {
                evidence_refs.push(ScopeEvidenceRef::from_path_and_line(&clean_path, nearby_line));
            }
        }
    }

    if candidates.is_empty() {
        return None;
    }

    let score = extract_partial_test_score(markdown);
    let score_badge = score.map(|(p, t)| format!("{}/{}", p, t));
    let passed_summary = match (score, passed_line) {
        (Some((p, t)), Some(line)) => {
            if line.contains(&format!("{}/{}", p, t)) {
                line
            } else {
                format!("{}/{} ca kiểm thử đạt. {}", p, t, line)
            }
        }
        (Some((p, t)), None) => format!("{}/{} ca kiểm thử đạt.", p, t),
        (None, Some(line)) => line,
        (None, None) => String::new(),
    };
    let failure_reason = failure_line.unwrap_or_else(|| {
        if candidates.len() == 1 {
            format!(
                "Báo cáo kiểm chứng chỉ rõ cần sửa tệp {} ngoài phạm vi hiện tại.",
                candidates[0]
            )
        } else {
            format!(
                "Báo cáo kiểm chứng đề cập {} tệp liên quan ngoài phạm vi hiện tại — hãy chọn tệp cần bổ sung.",
                candidates.len()
            )
        }
    });

    let selection_mode = if candidates.len() == 1 {
        "prefilled".to_string()
    } else {
        "choose_candidates".to_string()
    };

    Some(LegacyScopeProposal {
        selection_mode,
        candidate_paths: candidates,
        evidence_refs,
        score_badge,
        passed_summary,
        failure_reason: failure_reason.clone(),
        reason: failure_reason,
    })
}
