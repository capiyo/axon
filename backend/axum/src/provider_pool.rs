//! Server-side provider configuration and stable provider/model identities.
//! API keys remain in this process and are intentionally excluded from persisted records.
use crate::{
    audit::AuditEvent,
    model::{Agent, ConnectionMode},
    storage::StoredEntity,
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

pub const AXON_PROVIDER_AGENT_NAMESPACE: Uuid =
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

fn task_role_name(role: TaskRole) -> &'static str {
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
    if node.privacy == TaskPrivacy::Private && !(agent.local || !agent.data_may_be_trained_on) {
        return false;
    }
    let role = task_role_name(node.role);
    let role_matches = if agent.roles.is_empty() {
        node.role == TaskRole::General
    } else {
        agent.roles.iter().any(|candidate| candidate.eq_ignore_ascii_case(role))
    };
    role_matches
        && node.required_skills.iter().all(|required| {
            agent.skills.iter().any(|skill| skill.eq_ignore_ascii_case(required))
        })
        && node.min_context_tokens.is_none_or(|minimum| agent.context_length >= u64::from(minimum))
}

/// Select a live configured Agent without inferring policy from task text.
/// Private is fail-closed: only local or explicitly non-training providers qualify.
pub async fn select_provider_agent(state: &AppState, node: &TaskNode) -> Result<Uuid, String> {
    select_provider_agent_excluding(state, node, &HashSet::new()).await
}

pub async fn select_provider_agent_excluding(
    state: &AppState,
    node: &TaskNode,
    excluded_agents: &HashSet<Uuid>,
) -> Result<Uuid, String> {
    let agents: Vec<Agent> = state.agents.read().await.values()
        .filter(|agent| matches!(&agent.connection_mode, ConnectionMode::Configured))
        .cloned()
        .collect();
    let runtime_ids: HashSet<Uuid> = state.provider_runtimes.read().await.keys().copied().collect();
    let cooldowns = state.provider_cooldowns.read().await.clone();
    let provider_counts = state.provider_selection_counts.read().await.clone();
    let now = Utc::now();
    let usage_date = now.date_naive().to_string();
    let estimated_tokens = (node.objective.chars().count() as u64 / 4).saturating_add(1024).max(1);
    let mut minute_usage = state.provider_minute_usage.lock().await;
    let mut candidates: Vec<(f64, Uuid, String)> = Vec::new();

    for agent in agents {
        if agent.status != "active" || !runtime_ids.contains(&agent.id)
            || excluded_agents.contains(&agent.id)
            || !agent_matches_node(&agent, node)
        {
            continue;
        }
        if cooldowns.get(&agent.external_provider_id).is_some_and(|until| *until > now) {
            continue;
        }

        let daily = match state.provider_daily_usage(agent.id, &usage_date).await {
            Ok(usage) => usage,
            Err(_) if agent.rate_limit_per_day.is_some() || agent.token_limit_per_day.is_some() => continue,
            Err(_) => (0, 0),
        };
        if agent.rate_limit_per_day.is_some_and(|limit| daily.0 >= u64::from(limit)) {
            continue;
        }
        if agent.token_limit_per_day.is_some_and(|limit| daily.1.saturating_add(estimated_tokens) > limit) {
            continue;
        }

        let window = minute_usage.entry(agent.id).or_insert(ProviderMinuteUsage {
            window_started_at: now.clone(),
            requests: 0,
            tokens: 0,
        });
        if now.signed_duration_since(window.window_started_at.clone()) >= ChronoDuration::seconds(60) {
            window.window_started_at = now.clone();
            window.requests = 0;
            window.tokens = 0;
        }
        if agent.rate_limit_per_minute.is_some_and(|limit| window.requests >= limit) {
            continue;
        }
        if agent.token_limit_per_minute.is_some_and(|limit| window.tokens.saturating_add(estimated_tokens) > limit) {
            continue;
        }

        let reliability = if agent.verified_runs == 0 {
            500.0
        } else {
            agent.success_rate.clamp(0.0, 1.0) * 1000.0
        };
        let latency_penalty = agent.average_latency_ms as f64 / 100.0;
        let spread_penalty = provider_counts.get(&agent.external_provider_id).copied().unwrap_or(0).min(5) as f64 * 50.0;
        let context_bonus = (agent.context_length.saturating_sub(estimated_tokens).min(1_000_000) as f64) / 100_000.0;
        let score = reliability + context_bonus - latency_penalty - spread_penalty;
        candidates.push((score, agent.id, agent.external_provider_id));
    }

    candidates.sort_by(|left, right| {
        right.0.partial_cmp(&left.0).unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| left.1.cmp(&right.1))
    });
    let Some((_, agent_id, provider_id)) = candidates.into_iter().next() else {
        return Err("blocked_no_eligible_agent: no configured model satisfies role, skills, context, privacy, quota and cooldown".into());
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
    state.provider_cooldowns.write().await.insert(provider_id.to_owned(), until);
}

pub fn stable_agent_id(provider_id: &str, model_id: &str) -> Uuid {
    let name = format!("{provider_id}:{model_id}");
    Uuid::new_v5(&AXON_PROVIDER_AGENT_NAMESPACE, name.as_bytes())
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
        "openrouter" | "openrouter-1" => Some("OPENROUTER_API_KEY"),
        "groq" | "groq-1" => Some("GROQ_API_KEY"),
        "gemini" | "google-ai-studio" | "google-ai-studio-1" => Some("GEMINI_API_KEY"),
        "nvidia" | "nvidia-nim" | "nvidia-nim-1" => Some("NVIDIA_API_KEY"),
        "mistral" | "mistral-1" => Some("MISTRAL_API_KEY"),
        "cerebras" | "cerebras-1" => Some("CEREBRAS_API_KEY"),
        _ => None,
    }
}

fn default_base_url(provider_id: &str) -> Option<&'static str> {
    match provider_id.to_ascii_lowercase().as_str() {
        "openrouter" | "openrouter-1" => Some("https://openrouter.ai/api/v1"),
        "groq" | "groq-1" => Some("https://api.groq.com/openai/v1"),
        "gemini" | "google-ai-studio" | "google-ai-studio-1" => {
            Some("https://generativelanguage.googleapis.com/v1beta/openai")
        }
        "nvidia" | "nvidia-nim" | "nvidia-nim-1" => Some("https://integrate.api.nvidia.com/v1"),
        "mistral" | "mistral-1" => Some("https://api.mistral.ai/v1"),
        "cerebras" | "cerebras-1" => Some("https://api.cerebras.ai/v1"),
        _ => None,
    }
}

/// Synchronize configured provider/model pairs into the existing Agent entity store.
/// Stable UUIDv5 identities make this an upsert; credentials never enter Agent records.
pub async fn upsert_provider_agents(
    state: &AppState,
    loaded: &LoadedProviderFile,
) -> Result<(), String> {
    let mut configured_ids = HashSet::new();

    for provider in &loaded.providers {
        for model in &provider.config.models {
            let id = stable_agent_id(&provider.config.id, &model.id);
            configured_ids.insert(id);
            let existing = state.agents.read().await.get(&id).cloned();
            if existing.as_ref().is_some_and(|agent| {
                !matches!(&agent.connection_mode, ConnectionMode::Configured)
            }) {
                return Err(format!(
                    "provider agent identity collision for {}:{}",
                    provider.config.id, model.id
                ));
            }

            let agent = Agent {
                id,
                workspace_id: Uuid::nil(),
                created_by_user_id: existing.as_ref().and_then(|agent| agent.created_by_user_id),
                display_name: model.id.clone(),
                provider: provider.config.kind.clone(),
                connection_mode: ConnectionMode::Configured,
                created_at: existing.as_ref().map(|agent| agent.created_at.clone()).unwrap_or_else(Utc::now),
                external_provider_id: provider.config.id.clone(),
                model_id: model.id.clone(),
                roles: model.roles.clone(),
                skills: model.skills.clone(),
                context_length: model.context,
                rate_limit_per_minute: model.rpm,
                rate_limit_per_day: model.rpd,
                token_limit_per_minute: model.tpm,
                token_limit_per_day: model.tpd,
                success_rate: existing.as_ref().map(|agent| agent.success_rate).unwrap_or(0.0),
                verified_runs: existing.as_ref().map(|agent| agent.verified_runs).unwrap_or(0),
                average_latency_ms: existing.as_ref().map(|agent| agent.average_latency_ms).unwrap_or(0),
                status: existing.as_ref().map(|agent| if agent.status.is_empty() { "active".into() } else { agent.status.clone() }).unwrap_or_else(|| "active".into()),
                local: provider.config.local,
                data_may_be_trained_on: provider.config.data_may_be_trained_on,
            };

            state.persist_entity(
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
                        "model_id": model.id
                    }),
                ),
            ).await.map_err(|_| "provider agent could not be persisted".to_owned())?;
            state.agents.write().await.insert(id, agent);
        }
    }

    let vanished: Vec<Agent> = state.agents.read().await.values()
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
                serde_json::json!({
                    "provider_id": agent.external_provider_id,
                    "model_id": agent.model_id
                }),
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
    if provider.config.kind.to_ascii_lowercase().contains("anthropic") {
        request = request.header("anthropic-version", "2023-06-01");
        if let Some(key) = &provider.api_key {
            request = request.header("x-api-key", key);
        }
    } else if let Some(key) = &provider.api_key {
        request = request.bearer_auth(key);
    }
    let response = request.send().await.map_err(|_| "discovery request failed")?;
    if !response.status().is_success() {
        return Err("discovery endpoint returned a non-success status");
    }
    let list: DiscoveredModelList = response.json().await.map_err(|_| "discovery response was invalid")?;
    let entries = list.data.or(list.models).unwrap_or_default();
    let mut ids = entries.into_iter().filter_map(|model| {
        model.id.or(model.name).map(|name| {
            name.strip_prefix("models/").unwrap_or(&name).to_owned()
        })
    }).filter(|id| !id.trim().is_empty()).collect::<Vec<_>>();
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
        match runtime.execute_detailed_with_timeout(
            "You are performing a provider health check. Do not disclose secrets.",
            "Reply with exactly: OK",
            &format!("axon-provider-canary-{agent_id}"),
            std::time::Duration::from_secs(10),
        ).await {
            Ok(result) if result.content.trim().eq_ignore_ascii_case("OK") => return Ok(()),
            Ok(_) => return Err("canary response did not match the expected probe output"),
            Err(crate::agent_runtime::ProviderError::RateLimited { retry_after }) if attempt < 2 => {
                next_delay = retry_after.unwrap_or(next_delay.saturating_mul(2))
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
pub async fn reload_providers(
    state: &AppState,
) -> Result<ProviderReloadSummary, String> {
    let mut loaded = match ProviderFile::load() {
        Ok(loaded) => loaded,
        Err(error) => {
            *state.provider_reload_warnings.write().await = vec![error.to_string()];
            return Err(error.to_string());
        }
    };
    let mut warnings = loaded.warnings.clone();
    for provider in &mut loaded.providers {
        if provider.config.discover_models && provider.config.free_only {
            warnings.push(format!(
                "provider '{}' discovery skipped: catalog does not establish free-model eligibility",
                provider.config.id
            ));
        } else if provider.config.discover_models {
            match discover_openai_compatible_models(provider).await {
                Ok(discovered) => {
                    let mut known: HashSet<String> = provider.config.models.iter().map(|model| model.id.clone()).collect();
                    for model_id in discovered {
                        if known.insert(model_id.clone()) {
                            provider.config.models.push(ProviderModelConfig {
                                id: model_id,
                                roles: vec!["general".into()],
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
                Err(reason) => warnings.push(format!("provider '{}' model discovery unavailable: {}", provider.config.id, reason)),
            }
        }
    }
    if let Err(error) = upsert_provider_agents(state, &loaded).await {
        *state.provider_reload_warnings.write().await = vec![error.clone()];
        return Err(error);
    }

    let mut runtimes = std::collections::HashMap::new();
    let configured_agents = loaded.providers.iter().map(|provider| provider.config.models.len()).sum();

    for provider in &loaded.providers {
        for model in &provider.config.models {
            let agent_id = stable_agent_id(&provider.config.id, &model.id);
            match crate::agent_runtime::AgentRuntime::from_credentials_with_kind(
                &provider.config.id,
                &provider.config.kind,
                &provider.config.base_url,
                provider.api_key.clone(),
                &model.id,
            ) {
                Ok(runtime) => {
                    match canary_with_backoff(&runtime, agent_id).await {
                        Ok(()) => { runtimes.insert(agent_id, runtime); }
                        Err(reason) => warnings.push(format!("provider '{}' model '{}' failed canary: {}", provider.config.id, model.id, reason)),
                    }
                }
                Err(error) => warnings.push(format!(
                    "provider '{}' model '{}' runtime unavailable: {}",
                    provider.config.id, model.id, error
                )),
            }
        }
    }

    let active_runtimes = runtimes.len();
    *state.provider_runtimes.write().await = runtimes;
    *state.provider_reload_warnings.write().await = warnings.clone();
    *state.provider_cooldown_seconds.write().await = loaded.defaults.cooldown_seconds_on_429;
    let parallel_limit = loaded.defaults.max_parallel_per_provider.clamp(1, 64);
    let parallel_limits = loaded.providers.iter()
        .map(|provider| (
            provider.config.id.clone(),
            Arc::new(tokio::sync::Semaphore::new(parallel_limit)),
        ))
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
        let path = env::var_os("AXON_PROVIDERS_FILE")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("config/providers.json"));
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
            let parsed_url = Url::parse(&provider.base_url).map_err(|_| ProviderConfigError::Invalid {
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

    fn configured_agent(roles: Vec<String>, skills: Vec<String>, local: bool, training: bool, context: u64) -> Agent {
        Agent {
            id: Uuid::new_v4(),
            workspace_id: Uuid::nil(),
            created_by_user_id: None,
            display_name: "test-model".into(),
            provider: "openai_compatible".into(),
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
            local,
            data_may_be_trained_on: training,
        }
    }

    #[test]
    fn private_task_never_routes_to_training_enabled_cloud_agent() {
        let node = TaskNode::new("private", "Handle private workspace content");
        let cloud_training = configured_agent(vec!["general".into()], vec![], false, true, 32_000);
        let cloud_no_training = configured_agent(vec!["general".into()], vec![], false, false, 32_000);
        let local = configured_agent(vec!["general".into()], vec![], true, true, 32_000);
        assert!(!agent_matches_node(&cloud_training, &node));
        assert!(agent_matches_node(&cloud_no_training, &node));
        assert!(agent_matches_node(&local, &node));
    }

    #[test]
    fn role_and_all_required_skills_are_enforced() {
        let mut node = TaskNode::new("code", "Implement a Rust change");
        node.role = TaskRole::Coder;
        node.required_skills = vec!["rust".into(), "testing".into()];
        let wrong_role = configured_agent(vec!["reviewer".into()], vec!["rust".into(), "testing".into()], true, true, 32_000);
        let missing_skill = configured_agent(vec!["coder".into()], vec!["rust".into()], true, true, 32_000);
        let eligible = configured_agent(vec!["coder".into()], vec!["rust".into(), "testing".into()], true, true, 32_000);
        assert!(!agent_matches_node(&wrong_role, &node));
        assert!(!agent_matches_node(&missing_skill, &node));
        assert!(agent_matches_node(&eligible, &node));
    }

    #[test]
    fn minimum_context_is_enforced() {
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
    fn missing_file_is_a_valid_empty_provider_pool() {
        let loaded =
            ProviderFile::load_from_path(Path::new("this-file-should-not-exist.providers.json"))
                .unwrap();
        assert!(loaded.providers.is_empty());
        assert!(!loaded.warnings.is_empty());
    }
}
