use crate::ChangeSet;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiSuggestionRequest {
    pub project_id: String,
    pub user_prompt: String,
    pub context: AiDesignContext,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AiDesignContext {
    pub selected_component_ids: Vec<String>,
    pub selected_net_names: Vec<String>,
    pub constraint_hints: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiSuggestionResponse {
    pub suggestions: Vec<AiSuggestion>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiSuggestion {
    pub id: String,
    pub title: String,
    pub rationale: String,
    pub confidence: f32,
    pub changeset: ChangeSet,
}
