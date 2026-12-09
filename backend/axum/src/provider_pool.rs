//! Server-side provider configuration and stable provider/model identities.
//! API keys remain in this process and are intentionally excluded from persisted records.
use crate::{
    audit::AuditEvent,
    model::{Agent, ConnectionMode},
    model_registry::{ModelProvider, ModelRecord, RegistryStatus},
    storage::{EntityKind, StoredEntity},
    task_graph::{TaskNode, TaskPrivacy, TaskRole},
    AppState,
};
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use reqwest::Url;
use serde::Deserialize;
use std::{
    collections::HashSet,
    env, fs,
    path::{Path, PathBuf},
    sync::Arc,
};
use thiserror::Error;
use uuid::Uuid;

pub const FUTURE_PROVIDER_AGENT_NAMESPACE: Uuid =
    Uuid::from_u128(0x8f1d_9b76_3a42_5c11_9e20_6d8a_4b73_c205);

#[derive(Debug, Error)]
pub enum ProviderConfigError {
    #[error("provider configuration could not be read: {0}")]
    Io(#[from] std::io::Error),
    #[error("provider configuration JSON is invalid: {0}")]
    Json(#[from] serde_json::Error),
    #[error("provider configuration contains duplicate id '{0}'")]
    DuplicateProvider(String),
    #[error("provider '{provider}' contains duplicate model id '{model}'")]
    DuplicateModel { provider: String, model: String },
    #[error("provider '{provider}' has invalid configuration: {reason}")]
    Invalid {
        provider: String,
        reason: &'static str,
    },
}

#[derive(Clone, Deserialize)]
pub struct ProviderFile {
    #[serde(default)]
    pub defaults: ProviderDefaults,
    #[serde(default)]
    pub providers: Vec<ProviderConfig>,
}

#[derive(Clone, Deserialize)]
pub struct ProviderDefaults {
    #[serde(default = "default_parallel")]
    pub max_parallel_per_provider: usize,
    #[serde(default = "default_cooldown")]
    pub cooldown_seconds_on_429: u64,
}
impl Default for ProviderDefaults {
    fn default() -> Self {
        Self {
            max_parallel_per_provider: default_parallel(),
            cooldown_seconds_on_429: default_cooldown(),
        }
    }
}
fn default_parallel() -> usize {
    2
}
fn default_cooldown() -> u64 {
    30
}

#[derive(Clone, Deserialize)]
pub struct ProviderConfig {
    pub id: String,
    pub kind: String,
    pub base_url: String,
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default = "enabled_default")]
    pub enabled: bool,
    #[serde(default)]
    pub free_only: bool,
    #[serde(default)]
    pub models: Vec<ProviderModelConfig>,
    #[serde(default)]
    pub discover_models: bool,
    #[serde(default = "training_default")]
    pub data_may_be_trained_on: bool,
    #[serde(default)]
    pub local: bool,
}
fn enabled_default() -> bool {
    true
}
fn training_default() -> bool {
    true
}

#[derive(Clone, Deserialize)]
pub struct ProviderModelConfig {
    pub id: String,
    #[serde(default)]
    pub roles: Vec<String>,
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub context: u64,
    #[serde(default)]
    pub rpm: Option<u32>,
    #[serde(default)]
    pub rpd: Option<u32>,
    #[serde(default)]
    pub tpm: Option<u64>,
    #[serde(default)]
    pub tpd: Option<u64>,
    #[serde(default)]
    pub free: bool,
}

#[derive(Clone)]
pub struct LoadedProvider {
    pub config: ProviderConfig,
    pub api_key: Option<String>,
}

pub struct LoadedProviderFile {
    pub defaults: ProviderDefaults,
    pub providers: Vec<LoadedProvider>,
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ProviderMinuteUsage {
    pub window_started_at: DateTime<Utc>,
    pub requests: u32,
    pub tokens: u64,
}

pub(crate) fn task_role_name(role: TaskRole) -> &'static str {
    match role {
        TaskRole::Planner => "planner",
        TaskRole::Coder => "coder",
        TaskRole::Reviewer => "reviewer",
        TaskRole::Tester => "tester",
        TaskRole::Researcher => "researcher",
        TaskRole::General => "general",
    }
}

fn agent_matches_node(agent: &Agent, node: &TaskNode) -> bool {
    // Private task context must never leave the trusted execution boundary.
    // Local runtimes are trusted; cloud runtimes require explicit non-training terms.
    if node.privacy == TaskPrivacy::Private && !agent.local && agent.data_may_be_trained_on {
        return false;
    }

    let role = task_role_name(node.role);
    let role_matches = agent.roles.is_empty()
        || agent.roles.iter().any(|candidate| {
            candidate.eq_ignore_ascii_case(role) || candidate.eq_ignore_ascii_case("general")
        });
    if !role_matches {
        return false;
    }

    // Empty capability metadata means "not yet measured", not "incapable".
    // Once a provider declares capabilities, enforce every requested capability.
    let mut required_skills = node.required_skills.clone();
    required_skills.extend(node.specialist_role.required_capabilities());
    let skills_match = agent.skills.is_empty()
        || required_skills.iter().all(|required| {
            agent.skills.iter().any(|available| available.eq_ignore_ascii_case(required))
        });
    let context_matches = node
        .min_context_tokens
        .is_none_or(|minimum| agent.context_length >= u64::from(minimum));

    skills_match && context_matches
}

/// Select a live configured Agent after workspace, privacy, capability, and health checks.
pub async fn select_provider_agent(state: &AppState, node: &TaskNode) -> Result<Uuid, String> {
    select_provider_agent_excluding(state, node, &HashSet::new()).await
}

pub async fn select_provider_agent_excluding(
    state: &AppState,
    node: &TaskNode,
    excluded_agents: &HashSet<Uuid>,
) -> Result<Uuid, String> {
    select_provider_agent_excluding_with_scope(state, None, node, excluded_agents).await
}

pub fn agent_is_in_workspace_scope(agent: &Agent, workspace_id: Uuid, user_id: Uuid) -> bool {
    agent.workspace_id == workspace_id
        || (agent.workspace_id.is_nil()
            && (agent.created_by_user_id.is_none()
                || agent.created_by_user_id == Some(user_id)))
}

pub async fn select_provider_agent_excluding_for_workspace(
    state: &AppState,
    workspace_id: Uuid,
    user_id: Uuid,
    node: &TaskNode,
    excluded_agents: &HashSet<Uuid>,
) -> Result<Uuid, String> {
    select_provider_agent_excluding_with_scope(state, Some((workspace_id, user_id)), node, excluded_agents).await
}

async fn select_provider_agent_excluding_with_scope(
    state: &AppState,
    workspace_scope: Option<(Uuid, Uuid)>,
    node: &TaskNode,
    excluded_agents: &HashSet<Uuid>,
) -> Result<Uuid, String> {
    let agents: Vec<Agent> = state
        .agents
        .read()
        .await
        .values()
        .filter(|agent| matches!(&agent.connection_mode, ConnectionMode::Configured))
        .filter(|agent| workspace_scope.is_none_or(|(workspace_id, user_id)| agent_is_in_workspace_scope(agent, workspace_id, user_id)))
        .cloned()
        .collect();
    let runtime_ids: HashSet<Uuid> = state
        .provider_runtimes
        .read()
        .await
        .keys()
        .copied()
        .collect();
    let cooldowns = state.provider_cooldowns.read().await.clone();
    let provider_counts = state.provider_selection_counts.read().await.clone();
    let approved_models = match approved_registry_model_ids(state).await {
        Ok(models) => models,
        Err(error) => {
            tracing::warn!(%error, "model registry unavailable; discovered models will remain ineligible");
            HashSet::new()
        }
    };
    let now = Utc::now();
    let estimated_tokens = (node.objective.chars().count() as u64 / 4)
        .saturating_add(1024)
        .max(1);
    let mut minute_usage = state.provider_minute_usage.lock().await;
    let mut candidates: Vec<(f64, Uuid, String)> = Vec::new();

    for agent in agents {
        if agent.status != "active"
            || !runtime_ids.contains(&agent.id)
            || excluded_agents.contains(&agent.id)
            || !agent_is_eligible(&agent, &approved_models)
            || !agent_matches_node(&agent, node)
        {
            continue;
        }
        if cooldowns
            .get(&agent.external_provider_id)
            .is_some_and(|until| *until > now)
        {
            continue;
        }

        // Do not apply Future-side daily request/token caps in unrestricted mode.
        let window = minute_usage.entry(agent.id).or_insert(ProviderMinuteUsage {
            window_started_at: now,
            requests: 0,
            tokens: 0,
        });
        if now.signed_duration_since(window.window_started_at) >= ChronoDuration::seconds(60) {
            window.window_started_at = now.clone();
            window.requests = 0;
            window.tokens = 0;
        }
        if agent
            .rate_limit_per_minute
            .is_some_and(|limit| window.requests >= limit)
        {
            continue;
        }
        if agent
            .token_limit_per_minute
            .is_some_and(|limit| window.tokens.saturating_add(estimated_tokens) > limit)
        {
            continue;
        }

        let reliability = if agent.verified_runs == 0 {
            500.0
        } else {
            agent.success_rate.clamp(0.0, 1.0) * 1000.0
        };
        let latency_penalty = agent.average_latency_ms as f64 / 100.0;
        let spread_penalty = provider_counts
            .get(&agent.external_provider_id)
            .copied()
            .unwrap_or(0)
            .min(5) as f64
            * 50.0;
        let context_bonus = (agent
            .context_length
            .saturating_sub(estimated_tokens)
            .min(1_000_000) as f64)
            / 100_000.0;
        let score = reliability + context_bonus - latency_penalty - spread_penalty;
        candidates.push((score, agent.id, agent.external_provider_id));
    }

    candidates.sort_by(|left, right| {
        right
            .0
            .partial_cmp(&left.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.1.cmp(&right.1))
    });
    let Some((_, agent_id, provider_id)) = candidates.into_iter().next() else {
        return Err("blocked_no_eligible_agent: no active, canary-passed workspace runtime is outside cooldown and provider rate limits".into());
    };

    let window = minute_usage.entry(agent_id).or_insert(ProviderMinuteUsage {
        window_started_at: now.clone(),
        requests: 0,
        tokens: 0,
    });
    if now.signed_duration_since(window.window_started_at.clone()) >= ChronoDuration::seconds(60) {
        window.window_started_at = now.clone();
        window.requests = 0;
        window.tokens = 0;
    }
    window.requests = window.requests.saturating_add(1);
    window.tokens = window.tokens.saturating_add(estimated_tokens);
    drop(minute_usage);
    let mut counts = state.provider_selection_counts.write().await;
    *counts.entry(provider_id).or_insert(0) += 1;
    Ok(agent_id)
}

pub async fn cooldown_provider(state: &AppState, provider_id: &str, seconds: u64) {
    let until = Utc::now() + ChronoDuration::seconds(seconds.min(i64::MAX as u64) as i64);
    state
        .provider_cooldowns
        .write()
        .await
        .insert(provider_id.to_owned(), until);
}

/// Count an infrastructure failure (timeout, server error, network failure)
/// against a provider. After enough consecutive failures the provider enters
/// the normal cooldown so broadcast execution stops spending a timeout on each
/// of its models. An existing longer cooldown is never shortened.
pub async fn note_provider_failure(state: &AppState, provider_id: &str) {
    let Some(seconds) = crate::provider_health::record_failure(provider_id) else {
        return;
    };
    let until = Utc::now() + ChronoDuration::seconds(seconds.min(i64::MAX as u64) as i64);
    let mut cooldowns = state.provider_cooldowns.write().await;
    if cooldowns.get(provider_id).is_some_and(|existing| *existing >= until) {
        return;
    }
    cooldowns.insert(provider_id.to_owned(), until);
    tracing::warn!(%provider_id, cooldown_seconds = seconds, "provider circuit breaker opened after repeated infrastructure failures");
}

/// A successful provider call closes its circuit.
pub fn note_provider_success(provider_id: &str) {
    crate::provider_health::record_success(provider_id);
}

pub fn stable_agent_id(provider_id: &str, model_id: &str) -> Uuid {
    let name = format!("{provider_id}:{model_id}");
    Uuid::new_v5(&FUTURE_PROVIDER_AGENT_NAMESPACE, name.as_bytes())
}

fn placeholder_key(value: &str) -> bool {
    let normalized = value.trim().to_ascii_lowercase();
    normalized.is_empty()
        || normalized.contains("your_")
        || normalized.contains("replace_me")
        || normalized.contains("placeholder")
        || normalized == "changeme"
        || normalized == "xxx"
}

fn env_key_name(provider_id: &str) -> Option<&'static str> {
    match provider_id.to_ascii_lowercase().as_str() {
        "openai" | "openai-1" => Some("FUTURE_AGENT_OPENAI_API_KEY"),
        "deepseek" | "deepseek-1" => Some("FUTURE_AGENT_DEEPSEEK_API_KEY"),
        "openrouter" | "openrouter-1" => Some("FUTURE_AGENT_OPENROUTER_API_KEY"),
        "groq" | "groq-1" => Some("FUTURE_AGENT_GROQ_API_KEY"),
        "gemini" | "google-ai-studio" | "google-ai-studio-1" => Some("FUTURE_AGENT_GEMINI_API_KEY"),
        "kimi" | "moonshot" | "kimi-1" => Some("FUTURE_AGENT_KIMI_API_KEY"),
        "mistral" | "mistral-1" => Some("FUTURE_AGENT_MISTRAL_API_KEY"),
        "nvidia" | "nvidia-nim" | "nvidia-nim-1" => Some("FUTURE_AGENT_NVIDIA_API_KEY"),
        "cerebras" | "cerebras-1" => Some("FUTURE_AGENT_CEREBRAS_API_KEY"),
        _ => None,
    }
}

fn default_base_url(provider_id: &str) -> Option<&'static str> {
    match provider_id.to_ascii_lowercase().as_str() {
        "openai" | "openai-1" => Some("https://api.openai.com/v1"),
        "deepseek" | "deepseek-1" => Some("https://api.deepseek.com"),
        "openrouter" | "openrouter-1" => Some("https://openrouter.ai/api/v1"),
        "groq" | "groq-1" => Some("https://api.groq.com/openai/v1"),
        "gemini" | "google-ai-studio" | "google-ai-studio-1" => {
            Some("https://generativelanguage.googleapis.com/v1beta/openai")
        }
        "kimi" | "moonshot" | "kimi-1" => Some("https://api.moonshot.ai/v1"),
        "mistral" | "mistral-1" => Some("https://api.mistral.ai/v1"),
        "nvidia" | "nvidia-nim" | "nvidia-nim-1" => Some("https://integrate.api.nvidia.com/v1"),
        "cerebras" | "cerebras-1" => Some("https://api.cerebras.ai/v1"),
        _ => None,
    }
}

/// Synchronize configured provider/model pairs into the existing Agent entity store.
/// Stable UUIDv5 identities make this an upsert; credentials never enter Agent records.
pub fn normalized_provider_base_url(value: &str) -> String {
    value.trim_end_matches('/').to_ascii_lowercase()
}

async fn load_registry_catalog(
    state: &AppState,
) -> Result<(Vec<ModelProvider>, Vec<ModelRecord>), String> {
    let providers = state
        .list_entities(EntityKind::Provider, None)
        .await
        .map_err(|_| "registered model providers could not be loaded".to_owned())?
        .into_iter()
        .filter_map(|entity| match entity {
            StoredEntity::Provider(provider) => Some(provider),
            _ => None,
        })
        .collect();
    let models = state
        .list_entities(EntityKind::Model, None)
        .await
        .map_err(|_| "model registry records could not be loaded".to_owned())?
        .into_iter()
        .filter_map(|entity| match entity {
            StoredEntity::Model(model) => Some(model),
            _ => None,
        })
        .collect();
    Ok((providers, models))
}

fn registry_eligibility_sets(
    providers: &[ModelProvider],
    models: &[ModelRecord],
) -> (HashSet<Uuid>, HashSet<Uuid>) {
    let mut approved = HashSet::new();
    let mut canary_eligible = HashSet::new();
    for model in models {
        let Some(provider) = providers
            .iter()
            .find(|provider| provider.id == model.provider_id)
        else {
            continue;
        };
        if provider.status != "active"
            || !provider.discovery_enabled
            || provider.terms_reviewed_at.is_none()
            || provider.reviewed_by.is_none()
            || model.flagged_for_review
        {
            continue;
        }
        if matches!(
            &model.status,
            RegistryStatus::Candidate | RegistryStatus::Approved
        ) {
            canary_eligible.insert(model.id);
        }
        if model.status == RegistryStatus::Approved && model.healthy {
            approved.insert(model.id);
        }
    }
    (approved, canary_eligible)
}

async fn approved_registry_model_ids(state: &AppState) -> Result<HashSet<Uuid>, String> {
    let (providers, models) = load_registry_catalog(state).await?;
    Ok(registry_eligibility_sets(&providers, &models).0)
}

fn agent_is_eligible(agent: &Agent, approved_models: &HashSet<Uuid>) -> bool {
    // Discovered models need both a successful live canary and a qualified,
    // healthy registry approval. Registry outages fail closed for discovered models.
    !agent.discovered
        || (agent.canary_passed
            && agent
                .registry_model_id
                .is_some_and(|model_id| approved_models.contains(&model_id)))
}

pub fn apply_verified_agent_capability(
    agent: &mut Agent,
    role: &str,
    skills: &[String],
    output_artifact_id: Uuid,
    verdict_artifact_id: Uuid,
) -> bool {
    if !agent.discovered
        || (agent.capability_evidence.contains(&output_artifact_id)
            && agent.capability_evidence.contains(&verdict_artifact_id))
    {
        return false;
    }
    if !agent
        .roles
        .iter()
        .any(|existing| existing.eq_ignore_ascii_case(role))
    {
        agent.roles.push(role.to_owned());
    }
    for skill in skills {
        if !agent
            .skills
            .iter()
            .any(|existing| existing.eq_ignore_ascii_case(skill))
        {
            agent.skills.push(skill.clone());
        }
    }
    for evidence_id in [output_artifact_id, verdict_artifact_id] {
        if !agent.capability_evidence.contains(&evidence_id) {
            agent.capability_evidence.push(evidence_id);
        }
    }
    if agent.capability_evidence.len() > 512 {
        let excess = agent.capability_evidence.len() - 512;
        agent.capability_evidence = agent.capability_evidence.split_off(excess);
    }
    let previous_runs = agent.verified_runs as f64;
    agent.verified_runs = agent.verified_runs.saturating_add(1);
    agent.success_rate = ((agent.success_rate * previous_runs) + 1.0) / (previous_runs + 1.0);
    true
}

async fn persist_agent_canary_result(
    state: &AppState,
    agent_id: Uuid,
    passed: bool,
 ) -> Result<(), String> {
    let Some(mut agent) = state.agents.read().await.get(&agent_id).cloned() else {
        return Err("provider Agent disappeared during canary".to_owned());
    };
    agent.canary_passed = passed;
    agent.canary_checked_at = Some(Utc::now());
    if agent.discovered {
        agent.status = if passed { "active" } else { "candidate" }.to_owned();
    } else {
        agent.status = if passed { "active" } else { "inactive" }.to_owned();
    }
    state
        .persist_entity(
            StoredEntity::Agent(agent.clone()),
            Vec::new(),
            AuditEvent::attributed(
                "system:provider-canary",
                None,
                if passed {
                    "provider_agent.canary_passed"
                } else {
                    "provider_agent.canary_failed"
                },
                "agent",
                agent.id.to_string(),
                serde_json::json!({
                    "discovered": agent.discovered,
                    "registry_model_id": agent.registry_model_id,
                    "canary_passed": passed
                }),
            ),
        )
        .await
        .map_err(|_| "provider canary result could not be persisted".to_owned())?;
    state.agents.write().await.insert(agent_id, agent);
    Ok(())
}

async fn upsert_provider_agents(
    state: &AppState,
    loaded: &LoadedProviderFile,
    discovered_models: &HashSet<(String, String)>,
) -> Result<(), String> {
    let (registry_providers, mut registry_models) = match load_registry_catalog(state).await {
        Ok(catalog) => catalog,
        Err(error) => {
            tracing::warn!(%error, "model registry unavailable; discovered provider agents remain candidates");
            (Vec::new(), Vec::new())
        }
    };
    let mut configured_ids = HashSet::new();

    for provider in &loaded.providers {
        for model in &provider.config.models {
            let id = stable_agent_id(&provider.config.id, &model.id);
            configured_ids.insert(id);
            let existing = state.agents.read().await.get(&id).cloned();
            if existing
                .as_ref()
                .is_some_and(|agent| !matches!(&agent.connection_mode, ConnectionMode::Configured))
            {
                return Err(format!(
                    "provider agent identity collision for {}:{}",
                    provider.config.id, model.id
                ));
            }

            let discovered = discovered_models
                .contains(&(provider.config.id.clone(), model.id.clone()))
                || existing.as_ref().is_some_and(|agent| agent.discovered);
            let registry_provider = if discovered {
                registry_providers
                    .iter()
                    .find(|registry_provider| {
                        registry_provider.status == "active"
                            && registry_provider.discovery_enabled
                            && normalized_provider_base_url(&registry_provider.base_url)
                                == normalized_provider_base_url(&provider.config.base_url)
                    })
                    .cloned()
            } else {
                None
            };
            let mut registry_model = registry_provider.as_ref().and_then(|registry_provider| {
                registry_models
                    .iter()
                    .find(|record| {
                        record.provider_id == registry_provider.id && record.model_name == model.id
                    })
                    .cloned()
            });

            if discovered && registry_model.is_none() {
                if let Some(registry_provider) = registry_provider.as_ref() {
                    let now = Utc::now();
                    let candidate = ModelRecord {
                        id: Uuid::new_v5(&registry_provider.id, model.id.as_bytes()),
                        provider_id: registry_provider.id,
                        model_name: model.id.clone(),
                        status: RegistryStatus::Candidate,
                        abilities: Default::default(),
                        categories: ["general".to_owned()].into_iter().collect(),
                        context_length: 0,
                        input_cost_per_million: 0,
                        output_cost_per_million: 0,
                        typical_latency_ms: 0,
                        regions: Default::default(),
                        version: None,
                        last_seen_at: now,
                        notes: "Discovered from the provider catalog; eligible for automatic live runtime validation and canary.".into(),
                        curated_rank: Default::default(),
                        healthy: false,
                        flagged_for_review: false,
                        created_at: now,
                        updated_at: now,
                    };
                    state
                        .persist_entity(
                            StoredEntity::Model(candidate.clone()),
                            Vec::new(),
                            AuditEvent::attributed(
                                "system:provider-model-discovery",
                                None,
                                "model.catalog_candidate_created",
                                "model",
                                candidate.id.to_string(),
                                serde_json::json!({
                                    "provider_id": registry_provider.id,
                                    "model_name": model.id
                                }),
                            ),
                        )
                        .await
                        .map_err(|_| {
                            "discovered model candidate could not be persisted".to_owned()
                        })?;
                    registry_models.push(candidate.clone());
                    registry_model = Some(candidate);
                }
            }

            let registry_model_id = registry_model.as_ref().map(|record| record.id);
            let canary_passed = existing.as_ref().is_some_and(|agent| agent.canary_passed);
            let roles = if discovered {
                existing
                    .as_ref()
                    .filter(|agent| agent.discovered)
                    .map(|agent| agent.roles.clone())
                    .unwrap_or_default()
            } else {
                model.roles.clone()
            };
            let skills = if discovered {
                existing
                    .as_ref()
                    .filter(|agent| agent.discovered)
                    .map(|agent| agent.skills.clone())
                    .unwrap_or_default()
            } else {
                model.skills.clone()
            };
            let status = if discovered {
                if canary_passed { "active" } else { "candidate" }.to_owned()
            } else {
                existing
                    .as_ref()
                    .map(|agent| {
                        if agent.status.is_empty() {
                            "active".into()
                        } else {
                            agent.status.clone()
                        }
                    })
                    .unwrap_or_else(|| "active".into())
            };
            let data_may_be_trained_on = registry_provider
                .as_ref()
                .and_then(|record| record.data_terms.trains_on_api_inputs)
                .unwrap_or(provider.config.data_may_be_trained_on);

            let agent = Agent {
                id,
                workspace_id: Uuid::nil(),
                created_by_user_id: existing.as_ref().and_then(|agent| agent.created_by_user_id),
                display_name: model.id.clone(),
                provider: provider.config.kind.clone(),
                avatar_url: existing.as_ref().and_then(|agent| agent.avatar_url.clone()),
                connection_mode: ConnectionMode::Configured,
                created_at: existing
                    .as_ref()
                    .map(|agent| agent.created_at)
                    .unwrap_or_else(Utc::now),
                external_provider_id: provider.config.id.clone(),
                model_id: model.id.clone(),
                roles,
                skills,
                context_length: model.context,
                rate_limit_per_minute: model.rpm,
                rate_limit_per_day: model.rpd,
                token_limit_per_minute: model.tpm,
                token_limit_per_day: model.tpd,
                success_rate: existing
                    .as_ref()
                    .map(|agent| agent.success_rate)
                    .unwrap_or(0.0),
                verified_runs: existing
                    .as_ref()
                    .map(|agent| agent.verified_runs)
                    .unwrap_or(0),
                average_latency_ms: existing
                    .as_ref()
                    .map(|agent| agent.average_latency_ms)
                    .unwrap_or(0),
                status,
                discovered,
                registry_model_id,
                canary_passed,
                canary_checked_at: existing.as_ref().and_then(|agent| agent.canary_checked_at),
                capability_evidence: existing
                    .as_ref()
                    .map(|agent| agent.capability_evidence.clone())
                    .unwrap_or_default(),
                local: provider.config.local,
                data_may_be_trained_on,
            };

            state
                .persist_entity(
                    StoredEntity::Agent(agent.clone()),
                    Vec::new(),
                    AuditEvent::attributed(
                        "system:provider-config-reload",
                        None,
                        "provider_agent.upserted",
                        "agent",
                        id.to_string(),
                        serde_json::json!({
                            "provider_id": provider.config.id,
                            "model_id": model.id,
                            "discovered": agent.discovered,
                            "registry_model_id": agent.registry_model_id,
                            "status": agent.status
                        }),
                    ),
                )
                .await
                .map_err(|_| "provider agent could not be persisted".to_owned())?;
            state.agents.write().await.insert(id, agent);
        }
    }

    let vanished: Vec<Agent> = state
        .agents
        .read()
        .await
        .values()
        .filter(|agent| {
            matches!(&agent.connection_mode, ConnectionMode::Configured)
                && !configured_ids.contains(&agent.id)
                && agent.status != "disabled"
        })
        .cloned()
        .collect();

    for mut agent in vanished {
        agent.status = "disabled".into();
        state.persist_entity(
            StoredEntity::Agent(agent.clone()),
            Vec::new(),
            AuditEvent::attributed(
                "system:provider-config-reload",
                None,
                "provider_agent.disabled",
                "agent",
                agent.id.to_string(),
                serde_json::json!({"reason": "model removed from providers.json or provider catalog"}),
            ),
        ).await.map_err(|_| "vanished provider agent could not be disabled".to_owned())?;
        state.agents.write().await.insert(agent.id, agent);
    }
    Ok(())
}

#[derive(Debug, Clone, serde::Serialize)]
pub struct ProviderReloadSummary {
    pub configured_agents: usize,
    pub active_runtimes: usize,
    pub warnings: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct DiscoveredModelList {
    data: Option<Vec<DiscoveredModel>>,
    models: Option<Vec<DiscoveredModel>>,
}

#[derive(Debug, Deserialize)]
struct DiscoveredModel {
    id: Option<String>,
    name: Option<String>,
}

async fn discover_openai_compatible_models(
    provider: &LoadedProvider,
) -> Result<Vec<String>, &'static str> {
    let client = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|_| "discovery client unavailable")?;
    let url = format!("{}/models", provider.config.base_url.trim_end_matches('/'));
    let mut request = client.get(url);
    if provider
        .config
        .kind
        .to_ascii_lowercase()
        .contains("anthropic")
    {
        request = request.header("anthropic-version", "2023-06-01");
        if let Some(key) = &provider.api_key {
            request = request.header("x-api-key", key);
        }
    } else if let Some(key) = &provider.api_key {
        request = request.bearer_auth(key);
    }
    let response = request
        .send()
        .await
        .map_err(|_| "discovery request failed")?;
    if !response.status().is_success() {
        return Err("discovery endpoint returned a non-success status");
    }
    let list: DiscoveredModelList = response
        .json()
        .await
        .map_err(|_| "discovery response was invalid")?;
    let entries = list.data.or(list.models).unwrap_or_default();
    let mut ids = entries
        .into_iter()
        .filter_map(|model| {
            model
                .id
                .or(model.name)
                .map(|name| name.strip_prefix("models/").unwrap_or(&name).to_owned())
        })
        .filter(|id| !id.trim().is_empty())
        .collect::<Vec<_>>();
    ids.sort();
    ids.dedup();
    Ok(ids)
}

async fn canary_with_backoff(
    runtime: &crate::agent_runtime::AgentRuntime,
    agent_id: Uuid,
) -> Result<(), &'static str> {
    let mut next_delay = std::time::Duration::from_millis(250);
    for attempt in 0..3u32 {
        if attempt > 0 {
            tokio::time::sleep(next_delay).await;
        }
        match runtime
            .execute_detailed_with_timeout(
                "You are performing a provider health check. Do not disclose secrets.",
                "Reply with exactly: OK",
                &format!("axon-provider-canary-{agent_id}"),
                std::time::Duration::from_secs(10),
            )
            .await
        {
            Ok(result) if result.content.trim().eq_ignore_ascii_case("OK") => return Ok(()),
            Ok(_) => return Err("canary response did not match the expected probe output"),
            Err(crate::agent_runtime::ProviderError::RateLimited { retry_after })
                if attempt < 2 =>
            {
                next_delay = retry_after
                    .unwrap_or(next_delay.saturating_mul(2))
                    .min(std::time::Duration::from_secs(30));
            }
            Err(_) if attempt < 2 => {
                next_delay = next_delay.saturating_mul(2);
            }
            Err(_) => return Err("canary request failed after bounded backoff"),
        }
    }
    Err("canary request failed after bounded backoff")
}

/// Atomically replace the process-local runtime map after durable Agent upserts.
/// Provider secrets are held only by AgentRuntime instances and never returned.
pub async fn reload_providers(state: &AppState) -> Result<ProviderReloadSummary, String> {
    let mut loaded = match ProviderFile::load() {
        Ok(loaded) => loaded,
        Err(error) => {
            *state.provider_reload_warnings.write().await = vec![error.to_string()];
            return Err(error.to_string());
        }
    };
    let mut warnings = loaded.warnings.clone();
    let mut discovered_models = HashSet::new();
    for provider in &mut loaded.providers {
        if provider.config.discover_models && provider.config.free_only {
            warnings.push(format!(
                "provider '{}' discovery skipped: catalog does not establish free-model eligibility",
                provider.config.id
            ));
        } else if provider.config.discover_models {
            match discover_openai_compatible_models(provider).await {
                Ok(discovered) => {
                    let mut known: HashSet<String> = provider
                        .config
                        .models
                        .iter()
                        .map(|model| model.id.clone())
                        .collect();
                    for model_id in discovered {
                        if known.insert(model_id.clone()) {
                            discovered_models
                                .insert((provider.config.id.clone(), model_id.clone()));
                            provider.config.models.push(ProviderModelConfig {
                                id: model_id,
                                roles: Vec::new(),
                                skills: Vec::new(),
                                context: 0,
                                rpm: None,
                                rpd: None,
                                tpm: None,
                                tpd: None,
                                free: false,
                            });
                        }
                    }
                }
                Err(reason) => warnings.push(format!(
                    "provider '{}' model discovery unavailable: {}",
                    provider.config.id, reason
                )),
            }
        }
    }
    if let Err(error) = upsert_provider_agents(state, &loaded, &discovered_models).await {
        *state.provider_reload_warnings.write().await = vec![error.clone()];
        return Err(error);
    }

    let mut runtimes = std::collections::HashMap::new();
    let configured_agents = loaded
        .providers
        .iter()
        .map(|provider| provider.config.models.len())
        .sum();

    for provider in &loaded.providers {
        for model in &provider.config.models {
            let agent_id = stable_agent_id(&provider.config.id, &model.id);
            let agent = state.agents.read().await.get(&agent_id).cloned();
            match crate::agent_runtime::AgentRuntime::from_credentials_with_kind(
                &provider.config.id,
                &provider.config.kind,
                &provider.config.base_url,
                provider.api_key.clone(),
                &model.id,
            ) {
                Ok(runtime) => match canary_with_backoff(&runtime, agent_id).await {
                    Ok(()) => {
                        match persist_agent_canary_result(state, agent_id, true).await {
                                Ok(()) => { runtimes.insert(agent_id, runtime); }
                                Err(error) => warnings.push(format!(
                                    "provider '{}' model '{}' canary passed but Agent eligibility could not be persisted: {}",
                                    provider.config.id, model.id, error
                                )),
                            }
                    }
                    Err(reason) => {
                        if let Err(error) =
                            persist_agent_canary_result(state, agent_id, false)
                                .await
                        {
                            warnings.push(format!("provider '{}' model '{}' canary failure state could not be persisted: {}", provider.config.id, model.id, error));
                        }
                        warnings.push(format!(
                            "provider '{}' model '{}' failed canary: {}",
                            provider.config.id, model.id, reason
                        ));
                    }
                },
                Err(error) => {
                    if let Err(persist_error) =
                        persist_agent_canary_result(state, agent_id, false)
                            .await
                    {
                        warnings.push(format!("provider '{}' model '{}' runtime failure state could not be persisted: {}", provider.config.id, model.id, persist_error));
                    }
                    warnings.push(format!(
                        "provider '{}' model '{}' runtime unavailable: {}",
                        provider.config.id, model.id, error
                    ));
                }
            }
        }
    }

    let active_runtimes = state
        .agents
        .read()
        .await
        .values()
        .filter(|agent| agent.status == "active" && runtimes.contains_key(&agent.id))
        .count();
    *state.provider_runtimes.write().await = runtimes;
    *state.provider_reload_warnings.write().await = warnings.clone();
    *state.provider_cooldown_seconds.write().await = loaded.defaults.cooldown_seconds_on_429;
    let parallel_limit = loaded.defaults.max_parallel_per_provider.clamp(1, 64);
    let parallel_limits = loaded
        .providers
        .iter()
        .map(|provider| {
            (
                provider.config.id.clone(),
                Arc::new(tokio::sync::Semaphore::new(parallel_limit)),
            )
        })
        .collect();
    *state.provider_parallel_limits.write().await = parallel_limits;

    Ok(ProviderReloadSummary {
        configured_agents,
        active_runtimes,
        warnings,
    })
}

impl ProviderFile {
    pub fn load() -> Result<LoadedProviderFile, ProviderConfigError> {
        let path = match env::var_os("FUTURE_PROVIDERS_FILE") {
            Some(path) => PathBuf::from(path),
            None => {
                // Render and local commands may start the binary from either
                // the repository root or backend/axum. Resolve the checked-in
                // provider catalog from both supported working directories.
                let service_relative = PathBuf::from("config/providers.json");
                if service_relative.is_file() {
                    service_relative
                } else {
                    PathBuf::from("backend/axum/config/providers.json")
                }
            }
        };
        Self::load_from_path(&path)
    }

    pub fn load_from_path(path: &Path) -> Result<LoadedProviderFile, ProviderConfigError> {
        let content = match fs::read_to_string(path) {
            Ok(content) => content,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                tracing::warn!(path = %path.display(), "provider configuration is missing; starting with zero cloud agents");
                return Ok(LoadedProviderFile {
                    defaults: ProviderDefaults::default(),
                    providers: Vec::new(),
                    warnings: vec![format!("provider file missing: {}", path.display())],
                });
            }
            Err(error) => return Err(error.into()),
        };
        let mut file: ProviderFile = serde_json::from_str(&content)?;
        let mut provider_ids = HashSet::new();
        let mut loaded = Vec::new();
        let mut warnings = Vec::new();
        for mut provider in file.providers.drain(..) {
            // Provider-specific overrides follow the same FUTURE_AGENT_<ID>_* names
            // documented in backend/axum/.env.example. Secrets remain process-local.
            let env_prefix = format!(
                "FUTURE_AGENT_{}",
                provider.id.to_ascii_uppercase().replace('-', "_")
            );
            if let Ok(base_url) = env::var(format!("{env_prefix}_BASE_URL")) {
                if !base_url.trim().is_empty() {
                    provider.base_url = base_url;
                }
            }
            if let Ok(model_id) = env::var(format!("{env_prefix}_MODEL")) {
                if !model_id.trim().is_empty() {
                    if let Some(model) = provider.models.first_mut() {
                        model.id = model_id;
                    } else {
                        provider.models.push(ProviderModelConfig {
                            id: model_id,
                            roles: Vec::new(),
                            skills: Vec::new(),
                            context: 0,
                            rpm: None,
                            rpd: None,
                            tpm: None,
                            tpd: None,
                            free: false,
                        });
                    }
                }
            }
            if provider.id.trim().is_empty() || !provider_ids.insert(provider.id.clone()) {
                return Err(ProviderConfigError::DuplicateProvider(provider.id));
            }
            if provider.base_url.trim().is_empty() {
                if let Some(url) = default_base_url(&provider.id) {
                    provider.base_url = url.to_owned();
                } else {
                    return Err(ProviderConfigError::Invalid {
                        provider: provider.id,
                        reason: "base_url is required",
                    });
                }
            }
            let parsed_url =
                Url::parse(&provider.base_url).map_err(|_| ProviderConfigError::Invalid {
                    provider: provider.id.clone(),
                    reason: "base_url must be a valid absolute URL",
                })?;
            let local_loopback = provider.local
                && parsed_url.scheme() == "http"
                && matches!(parsed_url.host_str(), Some("localhost" | "127.0.0.1"));
            if (parsed_url.scheme() != "https" && !local_loopback)
                || !parsed_url.username().is_empty()
                || parsed_url.password().is_some()
                || parsed_url.query().is_some()
                || parsed_url.fragment().is_some()
            {
                return Err(ProviderConfigError::Invalid {
                    provider: provider.id,
                    reason: "base_url must use HTTPS (or local loopback HTTP) without embedded credentials or query parameters",
                });
            }
            let mut model_ids = HashSet::new();
            for model in &provider.models {
                if model.id.trim().is_empty() || !model_ids.insert(model.id.clone()) {
                    return Err(ProviderConfigError::DuplicateModel {
                        provider: provider.id.clone(),
                        model: model.id.clone(),
                    });
                }
            }
            if !provider.enabled {
                continue;
            }
            let configured_key = provider.api_key.take().filter(|key| !placeholder_key(key));
            let environment_key = env_key_name(&provider.id).and_then(|name| env::var(name).ok());
            let api_key =
                configured_key.or_else(|| environment_key.filter(|key| !placeholder_key(key)));
            if !provider.local && api_key.is_none() {
                warnings.push(format!(
                    "provider '{}' skipped: API key is missing or is a placeholder",
                    provider.id
                ));
                continue;
            }
            if provider.free_only {
                provider.models.retain(|model| model.free);
            }
            loaded.push(LoadedProvider {
                config: provider,
                api_key,
            });
        }
        Ok(LoadedProviderFile {
            defaults: file.defaults,
            providers: loaded,
            warnings,
        })
    }
}

#[cfg(test)]
mod routing_policy_tests {
    use super::*;
    use chrono::Utc;

    fn configured_agent(
        roles: Vec<String>,
        skills: Vec<String>,
        local: bool,
        training: bool,
        context: u64,
    ) -> Agent {
        Agent {
            id: Uuid::new_v4(),
            workspace_id: Uuid::nil(),
            created_by_user_id: None,
            display_name: "test-model".into(),
            provider: "openai_compatible".into(),
            avatar_url: None,
            connection_mode: ConnectionMode::Configured,
            created_at: Utc::now(),
            external_provider_id: "test-provider".into(),
            model_id: "test-model".into(),
            roles,
            skills,
            context_length: context,
            rate_limit_per_minute: None,
            rate_limit_per_day: None,
            token_limit_per_minute: None,
            token_limit_per_day: None,
            success_rate: 0.0,
            verified_runs: 0,
            average_latency_ms: 0,
            status: "active".into(),
            discovered: false,
            registry_model_id: None,
            canary_passed: false,
            canary_checked_at: None,
            capability_evidence: Vec::new(),
            local,
            data_may_be_trained_on: training,
        }
    }

    #[test]
    fn private_tasks_exclude_cloud_providers_that_may_train_on_inputs() {
        let private_node = TaskNode::new("private", "Handle private workspace content");
        let cloud_training = configured_agent(vec!["general".into()], vec![], false, true, 32_000);
        let cloud_no_training =
            configured_agent(vec!["general".into()], vec![], false, false, 32_000);
        let local = configured_agent(vec!["general".into()], vec![], true, true, 32_000);
        assert!(!agent_matches_node(&cloud_training, &private_node));
        assert!(agent_matches_node(&cloud_no_training, &private_node));
        assert!(agent_matches_node(&local, &private_node));

        let mut public_node = TaskNode::new("public", "Handle public workspace content");
        public_node.privacy = TaskPrivacy::Public;
        assert!(agent_matches_node(&cloud_training, &public_node));
    }

    #[test]
    fn routing_respects_declared_roles_skills_and_specialist_capabilities() {
        let mut node = TaskNode::new("code", "Implement a Rust change");
        node.role = TaskRole::Coder;
        node.required_skills = vec!["rust".into(), "testing".into()];
        let wrong_role = configured_agent(
            vec!["reviewer".into()],
            vec!["rust".into(), "testing".into()],
            true,
            true,
            32_000,
        );
        let missing_skill = configured_agent(
            vec!["coder".into()],
            vec!["rust".into()],
            true,
            true,
            32_000,
        );
        let eligible = configured_agent(
            vec!["coder".into()],
            vec!["rust".into(), "testing".into()],
            true,
            true,
            32_000,
        );
        assert!(!agent_matches_node(&wrong_role, &node));
        assert!(!agent_matches_node(&missing_skill, &node), "declared but incomplete skills must not qualify");
        let unknown_skills = configured_agent(vec!["coder".into()], vec![], true, true, 32_000);
        assert!(agent_matches_node(&unknown_skills, &node), "unmeasured skills remain eligible as fallback");
        assert!(agent_matches_node(&eligible, &node));

        let mut frontend_node = TaskNode::new("frontend", "Build the user interface");
        frontend_node.role = TaskRole::Coder;
        frontend_node.specialist_role = crate::task_graph::SpecialistRole::Frontend;
        let generic = configured_agent(vec!["general".into()], vec![], true, true, 32_000);
        let frontend = configured_agent(vec!["coder".into()], vec!["frontend".into()], true, true, 32_000);
        let backend = configured_agent(vec!["coder".into()], vec!["backend".into()], true, true, 32_000);
        assert!(agent_matches_node(&generic, &frontend_node));
        assert!(agent_matches_node(&frontend, &frontend_node));
        assert!(!agent_matches_node(&backend, &frontend_node));
    }

    #[test]
    fn discovered_agent_requires_canary_and_registry_approval() {
        let mut agent = configured_agent(vec![], vec![], false, false, 32_000);
        agent.discovered = true;
        let model_id = Uuid::new_v4();
        agent.registry_model_id = Some(model_id);
        let mut approved = HashSet::new();

        assert!(!agent_is_eligible(&agent, &approved));
        agent.canary_passed = true;
        assert!(!agent_is_eligible(&agent, &approved));
        approved.insert(model_id);
        assert!(agent_is_eligible(&agent, &approved));

        let configured = configured_agent(vec!["general".into()], vec![], true, true, 32_000);
        assert!(agent_is_eligible(&configured, &HashSet::new()));
    }

    #[test]
    fn discovered_agent_capabilities_require_new_verified_output_and_verdict() {
        let mut agent = configured_agent(vec![], vec![], false, false, 32_000);
        agent.discovered = true;
        let output_id = Uuid::new_v4();
        let verdict_id = Uuid::new_v4();
        let skills = vec!["rust".to_owned(), "testing".to_owned()];

        assert!(apply_verified_agent_capability(
            &mut agent, "coder", &skills, output_id, verdict_id
        ));
        assert_eq!(agent.roles, vec!["coder"]);
        assert_eq!(agent.skills, skills);
        assert_eq!(agent.capability_evidence, vec![output_id, verdict_id]);
        assert_eq!(agent.verified_runs, 1);
        assert_eq!(agent.success_rate, 1.0);

        assert!(!apply_verified_agent_capability(
            &mut agent, "coder", &skills, output_id, verdict_id
        ));
        assert_eq!(agent.verified_runs, 1);

        let mut manually_configured = configured_agent(vec![], vec![], true, false, 32_000);
        assert!(!apply_verified_agent_capability(
            &mut manually_configured,
            "coder",
            &skills,
            Uuid::new_v4(),
            Uuid::new_v4()
        ));
    }

    #[test]
    fn provider_scope_allows_same_workspace_and_authorized_global_agents_only() {
        let workspace_id = Uuid::new_v4();
        let other_workspace_id = Uuid::new_v4();
        let owner_id = Uuid::new_v4();
        let mut agent = configured_agent(vec![], vec![], true, false, 32_000);

        assert!(agent_is_in_workspace_scope(&agent, workspace_id, owner_id));
        agent.created_by_user_id = Some(Uuid::new_v4());
        assert!(!agent_is_in_workspace_scope(&agent, workspace_id, owner_id));
        agent.created_by_user_id = Some(owner_id);
        assert!(agent_is_in_workspace_scope(&agent, workspace_id, owner_id));
        agent.workspace_id = other_workspace_id;
        assert!(!agent_is_in_workspace_scope(&agent, workspace_id, owner_id));
        agent.workspace_id = workspace_id;
        agent.created_by_user_id = Some(Uuid::new_v4());
        assert!(agent_is_in_workspace_scope(&agent, workspace_id, owner_id));
    }

    #[test]
    fn routing_rejects_models_below_the_declared_context_requirement() {
        let mut node = TaskNode::new("large-context", "Review a large source corpus");
        node.min_context_tokens = Some(64_000);
        let insufficient = configured_agent(vec!["general".into()], vec![], true, true, 32_000);
        let sufficient = configured_agent(vec!["general".into()], vec![], true, true, 128_000);
        assert!(!agent_matches_node(&insufficient, &node));
        assert!(agent_matches_node(&sufficient, &node));
    }
}

#[cfg(test)]
mod tests {

    #[tokio::test]
    async fn repeated_infrastructure_failures_open_a_cooldown_and_success_closes_the_circuit() {
        let state = AppState::default();
        let provider = format!("breaker-pool-{}", Uuid::new_v4());
        note_provider_failure(&state, &provider).await;
        note_provider_failure(&state, &provider).await;
        assert!(state.provider_cooldowns.read().await.get(&provider).is_none());
        note_provider_failure(&state, &provider).await;
        let opened = *state.provider_cooldowns.read().await.get(&provider).expect("third failure opens the circuit");
        assert!(opened > Utc::now());
        assert!(opened <= Utc::now() + ChronoDuration::seconds(31));

        // A later, shorter breaker window never shortens a longer existing cooldown.
        let longer = Utc::now() + ChronoDuration::seconds(3_000);
        state.provider_cooldowns.write().await.insert(provider.clone(), longer);
        note_provider_failure(&state, &provider).await;
        assert_eq!(*state.provider_cooldowns.read().await.get(&provider).unwrap(), longer);

        note_provider_success(&provider);
        let fresh = format!("breaker-pool-{}", Uuid::new_v4());
        note_provider_failure(&state, &fresh).await;
        note_provider_failure(&state, &fresh).await;
        note_provider_success(&fresh);
        note_provider_failure(&state, &fresh).await;
        assert!(state.provider_cooldowns.read().await.get(&fresh).is_none(), "success reset the streak");
    }
    use super::*;

    #[test]
    fn deterministic_pair_identity_is_stable_and_provider_scoped() {
        let a = stable_agent_id("openrouter-1", "model-a");
        assert_eq!(a, stable_agent_id("openrouter-1", "model-a"));
        assert_ne!(a, stable_agent_id("groq-1", "model-a"));
        assert_ne!(a, stable_agent_id("openrouter-1", "model-b"));
    }

    #[test]
    fn placeholder_detection_rejects_example_credentials() {
        assert!(placeholder_key("YOUR_API_KEY"));
        assert!(placeholder_key("replace_me"));
        assert!(!placeholder_key("real-secret"));
    }

    #[test]
    fn all_env_file_provider_names_resolve_to_keys_and_base_urls() {
        let providers = [
            (
                "openai",
                "FUTURE_AGENT_OPENAI_API_KEY",
                "https://api.openai.com/v1",
            ),
            (
                "deepseek",
                "FUTURE_AGENT_DEEPSEEK_API_KEY",
                "https://api.deepseek.com",
            ),
            (
                "gemini",
                "FUTURE_AGENT_GEMINI_API_KEY",
                "https://generativelanguage.googleapis.com/v1beta/openai",
            ),
            (
                "groq",
                "FUTURE_AGENT_GROQ_API_KEY",
                "https://api.groq.com/openai/v1",
            ),
            (
                "kimi",
                "FUTURE_AGENT_KIMI_API_KEY",
                "https://api.moonshot.ai/v1",
            ),
            (
                "mistral",
                "FUTURE_AGENT_MISTRAL_API_KEY",
                "https://api.mistral.ai/v1",
            ),
            (
                "openrouter",
                "FUTURE_AGENT_OPENROUTER_API_KEY",
                "https://openrouter.ai/api/v1",
            ),
        ];
        for (id, key, base_url) in providers {
            assert_eq!(env_key_name(id), Some(key));
            assert_eq!(default_base_url(id), Some(base_url));
        }
    }

    #[test]
    fn missing_file_is_a_valid_empty_provider_pool() {
        let loaded =
            ProviderFile::load_from_path(Path::new("this-file-should-not-exist.providers.json"))
                .unwrap();
        assert!(loaded.providers.is_empty());
        assert!(!loaded.warnings.is_empty());
    }
}
