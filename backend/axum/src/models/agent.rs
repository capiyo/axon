use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Agent {
    pub id: Uuid,
    pub workspace_id: Uuid,
    #[serde(default)]
    pub created_by_user_id: Option<Uuid>,
    pub display_name: String,
    pub provider: String,
    /// Real profile image supplied by the discovered agent registry, when available.
    #[serde(default)]
    pub avatar_url: Option<String>,
    pub connection_mode: ConnectionMode,
    pub created_at: DateTime<Utc>,
    /// Stable external provider id from providers.json (never a credential).
    #[serde(default)]
    pub external_provider_id: String,
    #[serde(default)]
    pub model_id: String,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub context_length: u64,
    #[serde(default)]
    pub rate_limit_per_minute: Option<u32>,
    #[serde(default)]
    pub rate_limit_per_day: Option<u32>,
    #[serde(default)]
    pub token_limit_per_minute: Option<u64>,
    #[serde(default)]
    pub token_limit_per_day: Option<u64>,
    #[serde(default)]
    pub success_rate: f64,
    #[serde(default)]
    pub verified_runs: u64,
    #[serde(default)]
    pub average_latency_ms: u64,
    #[serde(default)]
    pub status: String,
    /// True only when this Agent originated from a provider model catalog.
    #[serde(default)]
    pub discovered: bool,
    /// Exact ModelRecord created by the registered model-discovery pipeline.
    #[serde(default)]
    pub registry_model_id: Option<Uuid>,
    /// Result of the existing bounded provider canary; not a substitute for registry approval.
    #[serde(default)]
    pub canary_passed: bool,
    #[serde(default)]
    pub canary_checked_at: Option<DateTime<Utc>>,
    /// Output/verdict artifact IDs that prove discovered-agent role and skill capabilities.
    #[serde(default)]
    pub capability_evidence: Vec<Uuid>,
    /// Provider is safe for private task data only when local or explicitly non-training.
    #[serde(default)]
    pub local: bool,
    #[serde(default = "training_allowed_by_default")]
    pub data_may_be_trained_on: bool,
}

fn training_allowed_by_default() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConnectionMode {
    Manual,
    Configured,
}

#[derive(Debug, Deserialize)]
pub struct RegisterAgent {
    pub display_name: String,
    pub provider: String,
}
