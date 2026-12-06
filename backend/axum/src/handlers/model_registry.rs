use crate::{
    audit::AuditEvent,
    auth_middleware::AuthenticatedUser,
    model::Agent,
    model_registry::{
        AssignmentDecision, ModelChangeFlag, ModelEvaluation, ModelProvider, ModelRecord,
        ModelStat, ProviderDataTerms, RegistryStatus,
    },
    storage::{EntityKind, StoredEntity},
    AppState,
};
use axum::{
    extract::{Extension, Path, State},
    http::StatusCode,
    Json,
};
use chrono::Utc;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};
use uuid::Uuid;

const MIN_APPROVAL_SCORE: f64 = 0.80;

#[derive(Debug, Serialize)]
pub struct AdminError {
    error: String,
}

type AdminResult<T> = Result<T, (StatusCode, Json<AdminError>)>;

fn error(status: StatusCode, message: impl Into<String>) -> (StatusCode, Json<AdminError>) {
    (
        status,
        Json(AdminError {
            error: message.into(),
        }),
    )
}

fn require_admin(user: &AuthenticatedUser) -> AdminResult<()> {
    if user.is_platform_admin {
        Ok(())
    } else {
        Err(error(
            StatusCode::FORBIDDEN,
            "Platform administrator access required.",
        ))
    }
}

#[derive(Debug, Deserialize)]
pub struct CreateProvider {
    pub name: String,
    pub base_url: String,
    pub model_discovery_url: Option<String>,
    pub pricing_source_url: Option<String>,
    pub api_key_env: Option<String>,
    #[serde(default)]
    pub discovery_enabled: bool,
    #[serde(default = "default_rate_limit")]
    pub rate_limit_per_minute: u16,
    #[serde(default = "active_status")]
    pub status: String,
}
fn active_status() -> String {
    "active".into()
}
fn default_rate_limit() -> u16 {
    10
}
fn valid_configured_url(value: &str) -> bool {
    let secure_origin = value.starts_with("https://")
        || value.starts_with("http://localhost")
        || value.starts_with("http://127.0.0.1");
    let lower = value.to_ascii_lowercase();
    let query_is_secret = lower.split_once('?').is_some_and(|(_, query)| {
        ["key=", "token=", "secret=", "password=", "authorization="]
            .iter()
            .any(|marker| query.contains(marker))
    });
    secure_origin && !value.contains('@') && !query_is_secret
}

#[derive(Debug, Deserialize)]
pub struct ReviewProviderTerms {
    pub processing_regions: Vec<String>,
    pub trains_on_api_inputs: Option<bool>,
    pub retention_days: Option<u32>,
    pub retention_description: String,
}

#[derive(Debug, Deserialize)]
pub struct CreateModel {
    pub provider_id: Uuid,
    pub model_name: String,
    pub abilities: BTreeSet<String>,
    pub categories: BTreeSet<String>,
    pub context_length: u64,
    pub input_cost_per_million: u64,
    pub output_cost_per_million: u64,
    pub typical_latency_ms: u64,
    pub regions: BTreeSet<String>,
    pub version: Option<String>,
    pub notes: String,
    #[serde(default)]
    pub curated_rank: BTreeMap<String, u16>,
}

#[derive(Debug, Deserialize)]
pub struct CandidateReview {
    pub action: String,
    pub note: String,
}

async fn persist(
    state: &AppState,
    user: &AuthenticatedUser,
    entity: StoredEntity,
    event_type: &str,
    entity_type: &str,
    id: Uuid,
    metadata: serde_json::Value,
) -> AdminResult<()> {
    state
        .persist_entity(
            entity,
            Vec::new(),
            AuditEvent::attributed(
                format!("human:{}", user.user_id),
                None,
                event_type,
                entity_type,
                id.to_string(),
                metadata,
            ),
        )
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Registry mutation could not be persisted.",
            )
        })?;
    Ok(())
}

#[derive(Debug, Serialize)]
pub struct ProviderAgentStatus {
    pub id: Uuid,
    pub provider_id: String,
    pub model_id: String,
    pub roles: Vec<String>,
    pub skills: Vec<String>,
    pub context_length: u64,
    pub status: String,
    pub local: bool,
    pub data_may_be_trained_on: bool,
    pub rate_limit_per_minute: Option<u32>,
    pub rate_limit_per_day: Option<u32>,
    pub token_limit_per_minute: Option<u64>,
    pub token_limit_per_day: Option<u64>,
    pub verified_runs: u64,
    pub success_rate: f64,
    pub average_latency_ms: u64,
    pub runtime_available: bool,
}

#[derive(Debug, Serialize)]
pub struct ProviderAdminStatus {
    pub providers: Vec<ModelProvider>,
    pub agents: Vec<ProviderAgentStatus>,
    pub execution_enabled: bool,
    pub reason: Option<String>,
    pub configured_agents: usize,
    pub active_runtimes: usize,
    pub warnings: Vec<String>,
    pub blocked_nodes: Vec<crate::task_graph_store::BlockedTaskNodeSummary>,
}

pub async fn list_providers(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
) -> AdminResult<Json<ProviderAdminStatus>> {
    require_admin(&user)?;
    let entities = state
        .list_entities(EntityKind::Provider, None)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Providers could not be loaded.",
            )
        })?;
    let blocked_nodes = match &state.task_graph_store {
        Some(store) => store.list_blocked_nodes().await.map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Blocked task nodes could not be loaded.",
            )
        })?,
        None => Vec::new(),
    };
    let runtime_ids: std::collections::HashSet<Uuid> = state
        .provider_runtimes
        .read()
        .await
        .keys()
        .copied()
        .collect();
    let agents = state
        .agents
        .read()
        .await
        .values()
        .filter(|agent| {
            matches!(
                &agent.connection_mode,
                crate::model::ConnectionMode::Configured
            )
        })
        .map(|agent| ProviderAgentStatus {
            id: agent.id,
            provider_id: agent.external_provider_id.clone(),
            model_id: agent.model_id.clone(),
            roles: agent.roles.clone(),
            skills: agent.skills.clone(),
            context_length: agent.context_length,
            status: agent.status.clone(),
            local: agent.local,
            data_may_be_trained_on: agent.data_may_be_trained_on,
            rate_limit_per_minute: agent.rate_limit_per_minute,
            rate_limit_per_day: agent.rate_limit_per_day,
            token_limit_per_minute: agent.token_limit_per_minute,
            token_limit_per_day: agent.token_limit_per_day,
            verified_runs: agent.verified_runs,
            success_rate: agent.success_rate,
            average_latency_ms: agent.average_latency_ms,
            runtime_available: runtime_ids.contains(&agent.id),
        })
        .collect();
    Ok(Json(ProviderAdminStatus {
        agents,
        providers: entities
            .into_iter()
            .filter_map(|entity| {
                if let StoredEntity::Provider(item) = entity {
                    Some(item)
                } else {
                    None
                }
            })
            .collect(),
        execution_enabled: state.execution_enabled(),
        reason: state.execution_disabled_reason.clone(),
        configured_agents: state
            .agents
            .read()
            .await
            .values()
            .filter(|agent| {
                matches!(
                    &agent.connection_mode,
                    crate::model::ConnectionMode::Configured
                )
            })
            .count(),
        active_runtimes: state.provider_runtimes.read().await.len(),
        warnings: state.provider_reload_warnings.read().await.clone(),
        blocked_nodes,
    }))
}

pub async fn reload_provider_configuration(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
) -> AdminResult<Json<crate::provider_pool::ProviderReloadSummary>> {
    require_admin(&user)?;
    let summary = crate::provider_pool::reload_providers(&state)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Provider configuration could not be reloaded.",
            )
        })?;
    crate::resume_pending_task_graphs(state.clone()).await;
    Ok(Json(summary))
}

pub async fn create_provider(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Json(input): Json<CreateProvider>,
) -> AdminResult<(StatusCode, Json<ModelProvider>)> {
    require_admin(&user)?;
    if input.name.trim().is_empty()
        || input.name.len() > 120
        || !valid_configured_url(&input.base_url)
        || input
            .model_discovery_url
            .as_deref()
            .is_some_and(|url| !valid_configured_url(url))
        || input
            .pricing_source_url
            .as_deref()
            .is_some_and(|url| !valid_configured_url(url))
        || input.discovery_enabled && input.model_discovery_url.is_none()
        || input
            .api_key_env
            .as_deref()
            .is_some_and(|name| !crate::config::is_future_environment_name(name))
        || input.status != "active" && input.status != "disabled"
    {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Provider name, HTTPS source URLs, FUTURE_-prefixed credential variable and status are invalid.",
        ));
    }
    let now = Utc::now();
    let provider = ModelProvider {
        id: Uuid::new_v4(),
        name: input.name.trim().into(),
        base_url: input.base_url.trim().into(),
        model_discovery_url: input.model_discovery_url,
        pricing_source_url: input.pricing_source_url,
        api_key_env: input.api_key_env,
        discovery_enabled: input.discovery_enabled,
        rate_limit_per_minute: input.rate_limit_per_minute.max(1),
        status: input.status,
        data_terms: ProviderDataTerms {
            processing_regions: Vec::new(),
            trains_on_api_inputs: None,
            retention_days: None,
            retention_description: "Not reviewed".into(),
        },
        terms_reviewed_at: None,
        reviewed_by: None,
        created_at: now,
        updated_at: now,
    };
    persist(
        &state,
        &user,
        StoredEntity::Provider(provider.clone()),
        "model_provider.created",
        "model_provider",
        provider.id,
        json!({"name": provider.name, "base_url": provider.base_url}),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(provider)))
}

pub async fn review_provider_terms(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(provider_id): Path<Uuid>,
    Json(input): Json<ReviewProviderTerms>,
) -> AdminResult<Json<ModelProvider>> {
    require_admin(&user)?;
    if input.processing_regions.is_empty() || input.retention_description.trim().is_empty() {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Processing regions and retention description are required.",
        ));
    }
    let mut providers: Vec<ModelProvider> = state
        .list_entities(EntityKind::Provider, None)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Providers could not be loaded.",
            )
        })?
        .into_iter()
        .filter_map(|entity| {
            if let StoredEntity::Provider(item) = entity {
                Some(item)
            } else {
                None
            }
        })
        .collect();
    let provider = providers
        .iter_mut()
        .find(|item| item.id == provider_id)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "Provider not found."))?;
    provider.data_terms = ProviderDataTerms {
        processing_regions: input.processing_regions,
        trains_on_api_inputs: input.trains_on_api_inputs,
        retention_days: input.retention_days,
        retention_description: input.retention_description.trim().into(),
    };
    provider.terms_reviewed_at = Some(Utc::now());
    provider.reviewed_by = Some(user.user_id);
    provider.updated_at = Utc::now();
    let updated = provider.clone();
    persist(
        &state,
        &user,
        StoredEntity::Provider(updated.clone()),
        "model_provider.terms_reviewed",
        "model_provider",
        provider_id,
        json!({"reviewed_by": user.user_id}),
    )
    .await?;
    Ok(Json(updated))
}

pub async fn list_models(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
) -> AdminResult<Json<Vec<ModelRecord>>> {
    require_admin(&user)?;
    let entities = state
        .list_entities(EntityKind::Model, None)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Models could not be loaded.",
            )
        })?;
    Ok(Json(
        entities
            .into_iter()
            .filter_map(|entity| {
                if let StoredEntity::Model(item) = entity {
                    Some(item)
                } else {
                    None
                }
            })
            .collect(),
    ))
}

pub async fn create_model(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Json(input): Json<CreateModel>,
) -> AdminResult<(StatusCode, Json<ModelRecord>)> {
    require_admin(&user)?;
    if input.model_name.trim().is_empty()
        || input.abilities.is_empty()
        || input.categories.is_empty()
        || input.context_length == 0
        || input.notes.len() > 4000
    {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Model name, abilities, categories and context length are required.",
        ));
    }
    let providers = state
        .list_entities(EntityKind::Provider, None)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Providers could not be loaded.",
            )
        })?;
    if !providers.iter().any(|entity| matches!(entity, StoredEntity::Provider(provider) if provider.id == input.provider_id && provider.status == "active")) {
        return Err(error(StatusCode::BAD_REQUEST, "An active provider must exist before registering a model."));
    }
    let now = Utc::now();
    let model = ModelRecord {
        id: Uuid::new_v4(),
        provider_id: input.provider_id,
        model_name: input.model_name.trim().into(),
        status: RegistryStatus::Candidate,
        abilities: input.abilities,
        categories: input.categories,
        context_length: input.context_length,
        input_cost_per_million: input.input_cost_per_million,
        output_cost_per_million: input.output_cost_per_million,
        typical_latency_ms: input.typical_latency_ms,
        regions: input.regions,
        version: input.version,
        last_seen_at: now,
        notes: input.notes,
        curated_rank: input.curated_rank,
        healthy: false,
        flagged_for_review: false,
        created_at: now,
        updated_at: now,
    };
    persist(
        &state,
        &user,
        StoredEntity::Model(model.clone()),
        "model.candidate_created",
        "model",
        model.id,
        json!({"provider_id": model.provider_id, "status": "candidate"}),
    )
    .await?;
    Ok((StatusCode::CREATED, Json(model)))
}

pub async fn review_candidate(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(model_id): Path<Uuid>,
    Json(input): Json<CandidateReview>,
) -> AdminResult<Json<ModelRecord>> {
    require_admin(&user)?;
    if input.note.trim().is_empty()
        || input.note.len() > 2000
        || !["approve", "reject"].contains(&input.action.as_str())
    {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "A valid approve/reject action and a review note are required.",
        ));
    }
    let mut models: Vec<ModelRecord> = state
        .list_entities(EntityKind::Model, None)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Models could not be loaded.",
            )
        })?
        .into_iter()
        .filter_map(|entity| {
            if let StoredEntity::Model(item) = entity {
                Some(item)
            } else {
                None
            }
        })
        .collect();
    let model = models
        .iter_mut()
        .find(|item| item.id == model_id)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "Model not found."))?;
    if model.status != RegistryStatus::Candidate {
        return Err(error(
            StatusCode::CONFLICT,
            "Only candidate models can be reviewed.",
        ));
    }
    let linked_agents: Vec<Agent> = state
        .list_entities(EntityKind::Agent, None)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Linked provider agents could not be loaded.",
            )
        })?
        .into_iter()
        .filter_map(|entity| match entity {
            StoredEntity::Agent(agent)
                if agent.discovered && agent.registry_model_id == Some(model_id) =>
            {
                Some(agent)
            }
            _ => None,
        })
        .collect();
    if input.action == "approve" && linked_agents.iter().any(|agent| !agent.canary_passed) {
        return Err(error(
            StatusCode::CONFLICT,
            "Every linked discovered agent must pass its provider canary before model approval.",
        ));
    }
    if input.action == "approve" {
        let providers = state
            .list_entities(EntityKind::Provider, None)
            .await
            .map_err(|cause| {
                tracing::error!(error = %cause, module = module_path!(), "API operation failed");
                error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Provider terms could not be loaded.",
                )
            })?;
        let terms_reviewed = providers.iter().any(|entity| matches!(entity, StoredEntity::Provider(provider)
            if provider.id == model.provider_id && provider.terms_reviewed_at.is_some() && provider.reviewed_by.is_some()));
        if !terms_reviewed {
            return Err(error(
                StatusCode::CONFLICT,
                "Provider data terms must be explicitly reviewed before model approval.",
            ));
        }
        let evaluations: Vec<ModelEvaluation> = state
            .list_entities(EntityKind::ModelEvaluation, None)
            .await
            .map_err(|cause| {
                tracing::error!(error = %cause, module = module_path!(), "API operation failed");
                error(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "Model evaluations could not be loaded.",
                )
            })?
            .into_iter()
            .filter_map(|entity| {
                if let StoredEntity::ModelEvaluation(item) = entity {
                    Some(item)
                } else {
                    None
                }
            })
            .collect();
        for category in &model.categories {
            let latest = evaluations
                .iter()
                .filter(|evaluation| {
                    evaluation.model_id == model_id && evaluation.category == *category
                })
                .max_by_key(|evaluation| evaluation.run_at);
            if !latest.is_some_and(|evaluation| evaluation.score >= MIN_APPROVAL_SCORE) {
                return Err(error(StatusCode::CONFLICT, "Every supported category must pass the current evaluation threshold before approval."));
            }
        }
        model.status = RegistryStatus::Approved;
        model.healthy = true;
        model.flagged_for_review = false;
    } else {
        model.status = RegistryStatus::Disabled;
        model.healthy = false;
    }
    model.updated_at = Utc::now();
    let updated = model.clone();
    let mut related_agents = Vec::new();
    let mut updated_agents = Vec::new();
    for mut agent in linked_agents {
        agent.status = if input.action == "approve" {
            "active"
        } else {
            "disabled"
        }
        .into();
        related_agents.push(StoredEntity::Agent(agent.clone()));
        updated_agents.push(agent);
    }
    let actor = format!("user:{}", user.user_id);
    state.persist_entity(
        StoredEntity::Model(updated.clone()),
        related_agents,
        AuditEvent::attributed(
            actor.as_str(),
            Some(user.user_id),
            if input.action == "approve" { "model.approved" } else { "model.rejected" },
            "model",
            model_id.to_string(),
            json!({
                "action": input.action,
                "note": input.note.trim(),
                "reviewed_by": user.user_id,
                "linked_agent_ids": updated_agents.iter().map(|agent| agent.id).collect::<Vec<_>>()
            }),
        ),
    ).await.map_err(|cause| { tracing::error!(error = %cause, module = module_path!(), "API operation failed"); error(StatusCode::INTERNAL_SERVER_ERROR, "Model and linked Agent eligibility could not be persisted.") })?;
    let mut agents = state.agents.write().await;
    for agent in updated_agents {
        agents.insert(agent.id, agent);
    }
    Ok(Json(updated))
}

pub async fn list_evaluations(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
) -> AdminResult<Json<Vec<ModelEvaluation>>> {
    require_admin(&user)?;
    let entities = state
        .list_entities(EntityKind::ModelEvaluation, None)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Evaluations could not be loaded.",
            )
        })?;
    Ok(Json(
        entities
            .into_iter()
            .filter_map(|entity| {
                if let StoredEntity::ModelEvaluation(item) = entity {
                    Some(item)
                } else {
                    None
                }
            })
            .collect(),
    ))
}

pub async fn list_stats(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
) -> AdminResult<Json<Vec<ModelStat>>> {
    require_admin(&user)?;
    let entities = state
        .list_entities(EntityKind::ModelStat, None)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Model statistics could not be loaded.",
            )
        })?;
    Ok(Json(
        entities
            .into_iter()
            .filter_map(|entity| {
                if let StoredEntity::ModelStat(item) = entity {
                    Some(item)
                } else {
                    None
                }
            })
            .collect(),
    ))
}

pub async fn list_assignments(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
) -> AdminResult<Json<Vec<AssignmentDecision>>> {
    require_admin(&user)?;
    let entities = state
        .list_entities(EntityKind::AssignmentDecision, None)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Assignment decisions could not be loaded.",
            )
        })?;
    Ok(Json(
        entities
            .into_iter()
            .filter_map(|entity| {
                if let StoredEntity::AssignmentDecision(item) = entity {
                    Some(item)
                } else {
                    None
                }
            })
            .collect(),
    ))
}

#[derive(Debug, Deserialize)]
pub struct ClearFlagRequest {
    pub note: String,
}

pub async fn list_flags(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
) -> AdminResult<Json<Vec<ModelChangeFlag>>> {
    require_admin(&user)?;
    let entities = state
        .list_entities(EntityKind::ModelChangeFlag, None)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Model change flags could not be loaded.",
            )
        })?;
    Ok(Json(
        entities
            .into_iter()
            .filter_map(|entity| {
                if let StoredEntity::ModelChangeFlag(item) = entity {
                    Some(item)
                } else {
                    None
                }
            })
            .collect(),
    ))
}

pub async fn clear_flag(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(flag_id): Path<Uuid>,
    Json(input): Json<ClearFlagRequest>,
) -> AdminResult<Json<ModelChangeFlag>> {
    require_admin(&user)?;
    if input.note.trim().is_empty() || input.note.len() > 2000 {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "A resolution note is required.",
        ));
    }
    let mut flags: Vec<ModelChangeFlag> = state
        .list_entities(EntityKind::ModelChangeFlag, None)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Model change flags could not be loaded.",
            )
        })?
        .into_iter()
        .filter_map(|entity| {
            if let StoredEntity::ModelChangeFlag(item) = entity {
                Some(item)
            } else {
                None
            }
        })
        .collect();
    let (updated_flag, model_id) = {
        let flag = flags
            .iter_mut()
            .find(|item| item.id == flag_id)
            .ok_or_else(|| error(StatusCode::NOT_FOUND, "Model change flag not found."))?;
        if flag.cleared_at.is_some() {
            return Err(error(
                StatusCode::CONFLICT,
                "This model change flag is already cleared.",
            ));
        }
        flag.cleared_at = Some(Utc::now());
        flag.cleared_by = Some(user.user_id);
        flag.resolution_note = Some(input.note.trim().into());
        (flag.clone(), flag.model_id)
    };

    let mut models: Vec<ModelRecord> = state
        .list_entities(EntityKind::Model, None)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Models could not be loaded.",
            )
        })?
        .into_iter()
        .filter_map(|entity| {
            if let StoredEntity::Model(item) = entity {
                Some(item)
            } else {
                None
            }
        })
        .collect();
    let model = models
        .iter_mut()
        .find(|item| item.id == model_id)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "Flagged model not found."))?;
    match updated_flag.change_kind.as_str() {
        "price_changed" => {
            if let Some(value) = updated_flag.observed_value.as_deref() {
                for part in value.split(',') {
                    if let Some((key, raw)) = part.split_once('=') {
                        if let Ok(amount) = raw.parse::<u64>() {
                            match key {
                                "input" => model.input_cost_per_million = amount,
                                "output" => model.output_cost_per_million = amount,
                                _ => {}
                            }
                        }
                    }
                }
            }
        }
        "version_changed" => model.version = updated_flag.observed_value.clone(),
        "retired" => model.status = RegistryStatus::Disabled,
        _ => {}
    }
    let has_open_flags = flags
        .iter()
        .any(|item| item.model_id == model.id && item.cleared_at.is_none());
    model.flagged_for_review = has_open_flags;
    model.healthy = model.status == RegistryStatus::Approved && !has_open_flags;
    model.updated_at = Utc::now();
    let updated_model = model.clone();
    state
        .persist_entity(
            StoredEntity::ModelChangeFlag(updated_flag.clone()),
            vec![StoredEntity::Model(updated_model)],
            AuditEvent::attributed(
                format!("human:{}", user.user_id),
                None,
                "model_change_flag.cleared",
                "model_change_flag",
                flag_id.to_string(),
                json!({"model_id": model_id, "note": input.note.trim()}),
            ),
        )
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Flag resolution could not be persisted.",
            )
        })?;
    Ok(Json(updated_flag))
}
