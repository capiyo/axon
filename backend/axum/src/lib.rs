use uuid::Uuid;

#[path = "agents/runtime.rs"]
pub mod agent_runtime;
#[path = "providers/ai.rs"]
pub mod ai_provider;
#[path = "observability/audit.rs"]
pub mod audit;
#[path = "auth/middleware.rs"]
pub mod auth_middleware;
#[cfg(test)]
#[path = "auth/middleware_tests.rs"]
mod auth_middleware_tests;
pub mod cache;
#[path = "capabilities/domain.rs"]
pub mod capability;
pub mod chat_geometry;
pub mod consensus;
pub mod chat_memory;
#[path = "config/mod.rs"]
pub mod config;
pub mod explore;
pub mod diary;
pub mod image_edit;
pub mod whatsapp;
pub mod whatsapp_intelligence;
#[path = "auth/firebase.rs"]
pub mod firebase_auth;
pub mod firebase_messaging;
#[path = "auth/google.rs"]
pub mod google_auth;
pub(crate) mod handlers;
#[path = "auth/identity.rs"]
pub mod identity;
#[path = "memory/repository.rs"]
pub mod memory;
pub mod memory_architecture;
pub mod memory_documents;
pub mod memory_indexing;
pub mod memory_intelligence;
pub mod memory_outbox;
#[path = "memory/store.rs"]
pub mod memory_store;
#[path = "memory/system.rs"]
pub mod memory_system;
#[path = "memory/vector_provider.rs"]
pub mod memory_vector_provider;
pub mod model_discovery;
pub mod model_qualification;
pub mod provider_health;
pub mod intake_guard;
pub mod model_registry;
pub mod models;
pub mod mongo_backend;
pub mod provider_pool;
pub mod qoin_algorithm;
pub mod request_context;
pub mod realtime;
pub mod realtime_store;
pub mod robotics;
pub mod routes;
pub mod storage;
#[path = "supervisor/domain.rs"]
pub mod supervisor;
#[path = "supervisor/roles.rs"]
pub mod supervisor_roles;
#[path = "supervisor/task_graph.rs"]
pub mod task_graph;
pub mod task_graph_executor;
pub mod tool_execution;
#[path = "supervisor/task_graph_store.rs"]
pub mod task_graph_store;
#[path = "vectors/decision.rs"]
pub mod vector_decision;
pub mod worker_health;

#[cfg(test)]
#[path = "supervisor/run_tests.rs"]
mod supervisor_run_tests;

pub use routes::app;
pub use state::AppState;

/// Restart recovery for supervisor runs that were durably checkpointed before
/// the previous API process stopped.
pub async fn resume_pending_task_graphs(state: AppState) {
    let Some(store) = state.task_graph_store.clone() else {
        return;
    };
    match store.load_incomplete(100).await {
        Ok(graphs) => {
            // New supervisor-flow graphs are resumed by execute_assigned_run,
            // which uses registry-assigned specialist models and the installed
            // shared contract. Never let the legacy provider-pool executor
            // bypass that contract gate after a process restart.
            let (registry_supervisor_runs, execution_context_by_run) = {
                let runs = state.supervisor_runs.read().await;
                (
                    runs.values()
                        .filter(|run| !run.planned_nodes.is_empty())
                        .map(|run| run.id)
                        .collect::<std::collections::BTreeSet<_>>(),
                    runs.values()
                        .map(|run| (run.id, (run.workspace_id, run.created_by)))
                        .collect::<std::collections::BTreeMap<_, _>>(),
                )
            };
            let mut recovery_tasks = tokio::task::JoinSet::new();
            const MAX_RECOVERY_TASKS: usize = 8;
            for graph in graphs {
                if registry_supervisor_runs.contains(&graph.run_id) {
                    continue;
                }
                let Some((workspace_id, user_id)) = execution_context_by_run.get(&graph.run_id).copied() else {
                    tracing::warn!(run_id = %graph.run_id, "legacy task graph has no persisted owning workspace; refusing cross-workspace provider execution");
                    continue;
                };
                while recovery_tasks.len() >= MAX_RECOVERY_TASKS {
                    if let Some(Err(error)) = recovery_tasks.join_next().await {
                        tracing::warn!(%error, "legacy task graph recovery task failed");
                    }
                }
                let state = state.clone();
                let store = store.clone();
                let run_id = graph.run_id;
                recovery_tasks.spawn(async move {
                    let executor = std::sync::Arc::new(
                        crate::task_graph_executor::ProviderTaskNodeExecutor::new(state.clone(), workspace_id, user_id),
                    );
                    match store.execute_ready(
                        run_id,
                        Uuid::new_v4(),
                        std::time::Duration::from_secs(120),
                        4,
                        executor,
                    ).await {
                        Ok(graph) => match state.list_entities(
                            crate::storage::EntityKind::SupervisorRun,
                            None,
                        ).await {
                            Ok(entities) => {
                                if let Some(crate::storage::StoredEntity::SupervisorRun(run)) =
                                    entities.into_iter().find(|entity| {
                                        matches!(entity, crate::storage::StoredEntity::SupervisorRun(run) if run.id == run_id)
                                    })
                                {
                                    handlers::supervisor::publish_task_graph_memory(
                                        &state, run.workspace_id, run_id, &graph
                                    ).await;
                                } else {
                                    tracing::warn!(%run_id, "resumed task graph has no persisted supervisor run");
                                }
                            }
                            Err(error) => tracing::warn!(%error, %run_id, "resumed task graph run could not be loaded for memory indexing"),
                        },
                        Err(error) => tracing::warn!(%error, %run_id, "persisted provider task graph could not resume"),
                    }
                });
            }
            while let Some(result) = recovery_tasks.join_next().await {
                if let Err(error) = result {
                    tracing::warn!(%error, "legacy task graph recovery task failed");
                }
            }
        }
        Err(error) => {
            tracing::error!(%error, "persisted provider task graphs could not be loaded for recovery")
        }
    }
}

/// Resume assigned supervisor runs and all incomplete provider task graphs.
/// Background watchdog that keeps supervisor runs moving: it re-drives stalled
/// runs and assigns runs saved while no provider runtime was available.
pub async fn run_supervisor_watchdog(state: AppState) {
    handlers::supervisor::run_supervisor_watchdog(state).await;
}

/// Continuously reconcile durable Session messages whose autonomous intake
/// was interrupted or failed transiently.
pub async fn run_chat_intake_recovery(state: AppState) {
    handlers::supervisor::run_chat_intake_recovery(state).await;
}

pub async fn resume_pending_supervisor_runs(state: AppState) {
    handlers::supervisor::resume_pending_runs(state.clone()).await;
    resume_pending_task_graphs(state).await;
}

#[path = "app/state.rs"]
mod state;
pub mod model {
    pub use crate::models::*;
}
