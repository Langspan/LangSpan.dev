#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registration {
    pub workspace_id: String,
    pub root: std::path::PathBuf,
    pub revision: u32,
}

impl Registration {
    pub fn of(state: &langspan_core::State, workspace_id: &str) -> Option<Self> {
        let workspace = state.workspaces().get(workspace_id)?;
        Some(Self {
            workspace_id: workspace_id.to_owned(),
            root: workspace.root.clone().into(),
            revision: state
                .workspace_revisions()
                .get(workspace_id)
                .copied()
                .unwrap_or(0),
        })
    }

    pub fn is_current(&self, state: &langspan_core::State) -> bool {
        Self::of(state, &self.workspace_id).as_ref() == Some(self)
    }
}
