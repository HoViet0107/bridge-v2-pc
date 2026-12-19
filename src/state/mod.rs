pub mod demo_data;

/// Logical top-level pages of the Bridge V2 application shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppPage {
    Interaction,
    Workflows,
    Agents,
    Artifacts,
    Settings,
}

impl AppPage {
    pub fn as_index(self) -> i32 {
        match self {
            AppPage::Interaction => 0,
            AppPage::Workflows => 1,
            AppPage::Agents => 2,
            AppPage::Artifacts => 3,
            AppPage::Settings => 4,
        }
    }

    pub fn from_index(idx: i32) -> Self {
        match idx {
            1 => AppPage::Workflows,
            2 => AppPage::Agents,
            3 => AppPage::Artifacts,
            4 => AppPage::Settings,
            _ => AppPage::Interaction,
        }
    }
}

#[cfg(test)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionSnapshot {
    pub codex_connected: bool,
    pub agy_connected: bool,
    pub active_operations: usize,
    pub recovery_summary: &'static str,
    pub backend_ready: bool,
}

#[cfg(test)]
impl Default for ConnectionSnapshot {
    fn default() -> Self {
        Self {
            codex_connected: false,
            agy_connected: false,
            active_operations: 0,
            recovery_summary: "Clear (No Active Ops)",
            backend_ready: false,
        }
    }
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct BudgetCounter {
    pub label: &'static str,
    pub used: i32,
    pub limit: i32,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct AgentSlotSpec {
    pub id: &'static str,
    pub slot_number: &'static str,
    pub name: &'static str,
    pub short_role: &'static str,
    pub approved_role: &'static str,
    pub connection_status: &'static str,
    pub session_status: &'static str,
    pub current_assignment: &'static str,
    pub authority_summary: &'static str,
    pub model_policy: &'static str,
    pub settings_role_label: &'static str,
    pub role_locked: bool,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct WorkflowNodeSpec {
    pub id: &'static str,
    pub task_id: &'static str,
    pub title: &'static str,
    pub subtitle: &'static str,
    pub x: f32,
    pub y: f32,
    pub state_kind: &'static str, // "done" | "active" | "pending"
    pub status_label: &'static str,
    pub agent_slot: &'static str,
    pub dependencies: &'static str,
    pub required_gate: &'static str,
    pub objective: &'static str,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct WorkflowEdgeSpec {
    pub from_x: f32,
    pub from_y: f32,
    pub to_x: f32,
    pub to_y: f32,
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct WorkflowSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub subtitle: &'static str,
    pub revision_label: &'static str,
    pub completed_sample: i32,
    pub total_sample: i32,
    pub nodes: &'static [WorkflowNodeSpec],
    pub edges: &'static [WorkflowEdgeSpec],
}

#[allow(dead_code)]
#[derive(Debug, Clone)]
pub struct ArtifactEntry {
    pub id: &'static str,
    pub name: &'static str,
    pub category: &'static str,
    pub artifact_type: &'static str,
    pub agent: &'static str,
    pub workflow_id: &'static str,
    pub task_id: &'static str,
    pub validity: &'static str,
    pub location: &'static str,
    pub preview: &'static str,
}

#[derive(Debug, Clone)]
pub struct AuxRowSpec {
    pub tab: &'static str,
    pub code: &'static str,
    pub category: &'static str,
    pub message: &'static str,
    pub status: &'static str,
}

/// Phase 1 UI state container — cleanly isolated from Phase 2+ core execution state.
#[derive(Debug, Clone)]
pub struct UiShellState {
    pub page: AppPage,
    pub selected_project_index: usize,
    #[allow(dead_code)]
    pub selected_workflow_index: usize,
    pub selected_node_index: i32,
    pub selected_agent_index: usize,
    pub selected_artifact_index: usize,
    pub selected_settings_category: usize,
    pub inspector_collapsed: bool,
    pub auxiliary_open: bool,
    pub auxiliary_tab: &'static str,
    pub interaction_group_chat: bool,
    pub interaction_target_index: usize,
    pub artifact_filter_task_id: String,
    pub artifact_filter_category: &'static str,
    pub artifact_filter_validity: &'static str,
    pub artifact_search_query: String,
    pub notif_filter: &'static str,
    pub selected_notif_id: String,
}

impl Default for UiShellState {
    fn default() -> Self {
        Self {
            page: AppPage::Interaction,
            selected_project_index: 0,
            selected_workflow_index: 0,
            selected_node_index: -1,
            selected_agent_index: 0,
            selected_artifact_index: 0,
            selected_settings_category: 0,
            inspector_collapsed: false,
            auxiliary_open: false,
            auxiliary_tab: "operations",
            interaction_group_chat: false,
            interaction_target_index: 0,
            artifact_filter_task_id: String::new(),
            artifact_filter_category: "All",
            artifact_filter_validity: "All",
            artifact_search_query: String::new(),
            notif_filter: "all",
            selected_notif_id: String::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::demo_data::{APPROVED_AGENT_SLOTS, APPROVED_SHARED_BUDGETS, SETTINGS_CATEGORIES};
    use super::ConnectionSnapshot;

    #[test]
    fn phase1_has_six_approved_agent_slots_with_agent6() {
        assert_eq!(APPROVED_AGENT_SLOTS.len(), 8);
        let ids: Vec<&str> = APPROVED_AGENT_SLOTS.iter().map(|s| s.id).collect();
        assert_eq!(
            ids,
            vec![
                "codex",
                "hydrogen",
                "neon",
                "carbon",
                "flexible",
                "agent6",
                "neon_orchestrator",
                "carbon_orchestrator"
            ]
        );
        for slot in APPROVED_AGENT_SLOTS {
            assert_eq!(slot.connection_status, "Not Connected");
        }
    }

    #[test]
    fn shared_budgets_preserve_approved_limits() {
        let limits: Vec<i32> = APPROVED_SHARED_BUDGETS.iter().map(|b| b.limit).collect();
        assert_eq!(limits, vec![5, 5, 3, 3, 2]);
    }

    #[test]
    fn settings_categories_match_nine_approved_sections() {
        assert_eq!(SETTINGS_CATEGORIES.len(), 9);
        let ids: Vec<&str> = SETTINGS_CATEGORIES.iter().map(|c| c.0).collect();
        assert_eq!(
            ids,
            vec![
                "general",
                "connections",
                "agents",
                "workflow",
                "artifacts",
                "workspace",
                "execution",
                "security",
                "advanced"
            ]
        );
    }

    #[test]
    fn default_connection_snapshot_never_fakes_connection() {
        let conn = ConnectionSnapshot::default();
        assert!(!conn.codex_connected);
        assert!(!conn.agy_connected);
        assert!(!conn.backend_ready);
        assert_eq!(conn.active_operations, 0);
    }
}
