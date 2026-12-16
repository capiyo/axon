use future_api::{
    app,
    cache::{CacheLayer, CachingMemoryVectorProvider},
    chat_geometry::ChatGeometryWorker,
    chat_memory::ChatMemoryStore,
    config::BackendConfig,
    memory::MemoryRepository,
    memory_architecture::MemoryEpochCoordinator,
    memory_documents::{MemoryDocumentRepository, MongoMemoryDocumentRepository},
    diary::DiaryStore,
    whatsapp::WhatsAppStore,
    whatsapp_intelligence::WhatsAppIntelligenceStore,
    memory_outbox::MemoryOutbox,
    memory_store::MemoryStore,
    memory_vector_provider::{
        LexicalMemoryVectorProvider, MemoryVectorProvider, OpenAiCompatibleMemoryVectorProvider,
    },
    mongo_backend::MongoBackend,
    provider_pool::reload_providers,
    realtime_store::MongoRealtimeEventStore,
    storage::mongo_entities::MongoEntityRepository,
    task_graph_store::MongoTaskGraphStore,
    AppState,
    worker_health::{shutdown_workers, spawn_managed, spawn_supervised, WorkerHealthRegistry},
};
use axum::{
    body::Body,
    extract::State,
    http::{header, Request, Response, StatusCode},
    routing::any,
    Router,
};
use std::{env, error::Error, future::Future, net::SocketAddr, sync::Arc, time::Instant};
use tokio::{net::TcpListener, sync::RwLock};
use tower::ServiceExt;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    // Keep the large startup future and its captured state on the heap. This
    // avoids exhausting the small Windows main-thread stack during bootstrap.
    Box::pin(run()).await
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    // Load local backend settings when present; hosted environments use injected secrets.
    let _ = dotenvy::from_path("backend/axum/.env").or_else(|_| dotenvy::dotenv().map(|_| ()));

    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "future_api=info,tower_http=info".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    // Open the platform-assigned socket immediately. During database and
    // recovery bootstrap the listener serves liveness and a truthful 503
    // readiness response; once initialization completes it delegates every
    // request to the fully configured API router.
    let platform_port = env::var("PORT")
        .ok()
        .filter(|value| !value.trim().is_empty());
    let host = resolve_listen_host(platform_port.as_deref(), env::var("FUTURE_HOST").ok());
    let port = resolve_listen_port(platform_port, env::var("FUTURE_PORT").ok())?;
    let address: SocketAddr = format!("{host}:{port}").parse()?;
    let listener = TcpListener::bind(address).await?;
    let bootstrap_state = Arc::new(RwLock::new(BootstrapState {
        stage: "listener_bound".to_owned(),
        router: None,
    }));
    let bootstrap_router = Router::new()
        .fallback(any(dispatch_bootstrap_request))
        .with_state(bootstrap_state.clone());
    let server = tokio::spawn(async move {
        axum::serve(listener, bootstrap_router)
            .with_graceful_shutdown(shutdown_signal())
            .await
    });
    tracing::info!(event = "http.listener.bound", component = "http", operation = "bind", status = "completed", %address, "Future HTTP listener bound");

    let firebase_started = Instant::now();
    tracing::info!(event = "startup.stage", component = "startup", operation = "firebase_initialization", status = "started");
    let firebase_project_id =
        env::var("FIREBASE_PROJECT_ID").map_err(|_| "FIREBASE_PROJECT_ID must be configured")?;
    let verifier = future_api::firebase_auth::FirebaseVerifier::new(firebase_project_id.clone())?;
    let firebase_messaging =
        future_api::firebase_messaging::FirebaseMessagingSender::from_environment()?.map(Arc::new);
    tracing::info!(event = "startup.stage", component = "startup", operation = "firebase_initialization", status = "completed", elapsed_ms = firebase_started.elapsed().as_millis() as u64, messaging_enabled = firebase_messaging.is_some());
    if let Some(sender) = &firebase_messaging {
        if sender.project_id() != firebase_project_id {
            return Err(
                "Firebase service-account project_id must match FIREBASE_PROJECT_ID".into(),
            );
        }
    }
    if firebase_messaging.is_none() {
        tracing::warn!(
            "Firebase push delivery is disabled; configure FIREBASE_SERVICE_ACCOUNT_JSON or FIREBASE_CLIENT_EMAIL and FIREBASE_PRIVATE_KEY"
        );
    }

    let config_started = Instant::now();
    tracing::info!(event = "startup.stage", component = "startup", operation = "backend_configuration", status = "started");
    let config = BackendConfig::from_env()?;
    tracing::info!(event = "startup.stage", component = "startup", operation = "backend_configuration", status = "completed", elapsed_ms = config_started.elapsed().as_millis() as u64);
    let settings = config
        .mongo
        .as_ref()
        .ok_or("FUTURE_MONGODB_URI is required; MongoDB is the only persistence backend")?;
    tracing::info!(event = "startup.configuration.validated", component = "startup", operation = "configuration", status = "completed", "Future configuration validated");
    let backend = startup_stage(&bootstrap_state, "mongodb_connect_and_schema_indexes", MongoBackend::connect(
        &settings.uri,
        &settings.database,
        settings.connect_timeout,
        settings.server_selection_timeout,
        settings.max_pool_size,
    )).await?;

    let diary_store = Arc::new(startup_stage(&bootstrap_state, "diary_store_initialization", DiaryStore::new(backend.clone())).await?);
    let whatsapp_store = Arc::new(startup_stage(&bootstrap_state, "whatsapp_store_initialization", WhatsAppStore::new(backend.clone())).await?);
    let whatsapp_intelligence_store = Arc::new(startup_stage(&bootstrap_state, "whatsapp_intelligence_store_initialization", WhatsAppIntelligenceStore::new(backend.clone())).await?);
    let realtime_event_store = Arc::new(MongoRealtimeEventStore::new(backend.clone()));
    startup_stage(&bootstrap_state, "realtime_indexes", realtime_event_store.ensure_indexes()).await?;

    let cache = Arc::new(startup_stage(&bootstrap_state, "cache_initialization", CacheLayer::new(&backend)).await?);
    let memory_epochs = MemoryEpochCoordinator::new(backend.clone())
        .with_qoin_scoring_version(config.qoin_memory_scoring.effective_version());
    startup_stage(&bootstrap_state, "memory_epoch_indexes", memory_epochs.ensure_indexes()).await?;
    let worker_health = WorkerHealthRegistry::default();
    worker_health.register("memory_epochs", false);
    worker_health.register("chat_geometry", false);
    tracing::info!(event = "worker.start", component = "memory_epoch", operation = "hourly_coordinator", status = "started");
    {
        let worker = memory_epochs.clone();
        let health = worker_health.clone();
        spawn_supervised("memory_epochs", worker_health.clone(), move || {
            let worker = worker.clone();
            let health = health.clone();
            async move { worker.run_hourly_with_health(health).await }
        });
    }
    let chat_geometry = ChatGeometryWorker::from_environment(backend.clone());
    startup_stage(&bootstrap_state, "chat_geometry_indexes", chat_geometry.ensure_indexes()).await?;
    tracing::info!(event = "worker.start", component = "chat_geometry", operation = "geometry_worker", status = "started");
    {
        let worker = chat_geometry.clone();
        let health = worker_health.clone();
        spawn_supervised("chat_geometry", worker_health.clone(), move || {
            let worker = worker.clone();
            let health = health.clone();
            async move { worker.run_with_health(health).await }
        });
    }
    let task_graph_store = if backend.transactions_supported() {
        Some(Arc::new(startup_stage(&bootstrap_state, "task_graph_store_initialization", MongoTaskGraphStore::new(backend.clone())).await?))
    } else {
        None
    };
    let entity_repository = Arc::new(MongoEntityRepository::new(backend.clone()));
    startup_stage(&bootstrap_state, "entity_repository_indexes", entity_repository.ensure_provider_usage_indexes()).await?;
    let memory_documents: Arc<dyn MemoryDocumentRepository> = Arc::new(
        startup_stage(&bootstrap_state, "memory_document_repository", MongoMemoryDocumentRepository::from_backend(backend.clone(), &settings.collection)).await?,
    );
    let capability_memory = Arc::new(
        startup_stage(&bootstrap_state, "capability_memory_repository", MemoryRepository::from_database(backend.database().clone())).await?,
    );
    let agent_memory = MemoryStore::new(backend.clone());
    let semantic_embeddings = OpenAiCompatibleMemoryVectorProvider::from_environment()?;
    if let Some(provider) = semantic_embeddings.as_ref() {
        worker_health.register_with_stale_after("embedding_model_discovery", false, 90_000);
        let provider = provider.clone();
        let geometry = chat_geometry.clone();
        let embedding_health = worker_health.clone();
        spawn_supervised("embedding_model_discovery", worker_health.clone(), move || {
            let provider = provider.clone();
            let geometry = geometry.clone();
            let embedding_health = embedding_health.clone();
            async move {
            loop {
                match provider.discover_models().await {
                    Ok(models) => {
                        let discovered = models.len();
                        if let Err(error) = geometry
                            .register_discovered_models("openai-compatible", &models)
                            .await
                        {
                            embedding_health.mark_failure("embedding_model_discovery", error.to_string());
                            tracing::warn!(%error, "embedding model catalog persistence failed");
                        } else {
                            embedding_health.mark_success("embedding_model_discovery");
                            tracing::info!(
                                discovered,
                                "embedding model catalog discovery completed"
                            );
                        }
                    }
                    Err(error) => {
                        embedding_health.mark_failure("embedding_model_discovery", error.to_string());
                        tracing::warn!(%error, "embedding model catalog discovery unavailable")
                    }
                }
                tokio::time::sleep(std::time::Duration::from_secs(6 * 60 * 60)).await;
            }
            }
        });
    }
    let memory_vector_provider: Arc<dyn MemoryVectorProvider> = match semantic_embeddings {
        Some(provider) => {
            tracing::info!(model_version = %provider.model_version(), "semantic chat embeddings enabled");
            Arc::new(provider)
        }
        None => {
            tracing::warn!(
                "semantic embeddings are not configured; using deterministic lexical fallback"
            );
            let dimension = config
                .qoin_algorithm_scoring
                .dimension_for(future_api::qoin_algorithm::MEMORY_MODEL_VERSION)
                .unwrap_or(future_api::qoin_algorithm::DEFAULT_EMBEDDING_DIMENSION);
            Arc::new(LexicalMemoryVectorProvider::with_dimension(dimension)?)
        }
    };

    let simulator_enabled = env::var("FUTURE_ENABLE_SIMULATOR")
        .ok()
        .map(|value| value.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    let chat_store = ChatMemoryStore::new(backend.clone());
    startup_stage(&bootstrap_state, "chat_supervisor_memory_indexes", chat_store.ensure_supervisor_memory_indexes()).await?;

    let state = AppState::default().with_worker_health(worker_health.clone());
    let state = if let Some(store) = task_graph_store.as_ref() {
        state.with_task_graph_store(store.clone())
    } else {
        state.with_execution_disabled_reason("mongodb_not_replica_set")
    };
    let state = state
        .with_realtime_event_store(realtime_event_store)
        .with_cache(cache.clone())
        .with_mongo_entity_repository(Some(entity_repository))
        .await?
        .with_chat_memory_store(Some(chat_store))
        .with_agent_memory_store(Some(agent_memory))
        .with_memory_document_repository(Some(memory_documents.clone()))
        .with_diary_store(Some(diary_store))
        .with_whatsapp_store(Some(whatsapp_store))
        .with_whatsapp_intelligence_store(Some(whatsapp_intelligence_store))
        .with_memory_outbox(Some(MemoryOutbox::new(
            backend.clone(),
            memory_documents.clone(),
        )))
        .with_memory_epoch_coordinator(Some(memory_epochs))
        .with_memory_repository(Some(capability_memory))
        .with_qoin_memory_scoring_config(config.qoin_memory_scoring)
        .with_qoin_algorithm_scoring_config(config.qoin_algorithm_scoring)
        .with_memory_vector_provider(Some(Arc::new(CachingMemoryVectorProvider::new(
            memory_vector_provider,
            cache.clone(),
        ))))
        .with_firebase_messaging_sender(firebase_messaging.clone())
        .with_firebase_verifier(verifier, simulator_enabled);

    // Keep the registry's provider/model catalog fresh without relying on a
    // user message or an open browser tab. Newly discovered records remain
    // candidates until the existing approval, privacy and canary gates pass.
    // Discovery can be configured to run as infrequently as once per day.
    worker_health.register_with_stale_after("model_discovery", false, 90_000);
    worker_health.register("model_qualification", false);
    tracing::info!(event = "worker.start", component = "model_discovery", operation = "discovery_scheduler", status = "started");
    {
        let worker_state = state.clone();
        spawn_supervised("model_discovery", worker_health.clone(), move || {
            let state = worker_state.clone();
            async move { future_api::model_discovery::run_discovery_scheduler(state).await }
        });
    }

    worker_health.register_with_stale_after("provider_refresh", false, 90_000);
    match reload_providers(&state).await {
        Ok(summary) => {
            worker_health.mark_success("provider_refresh");
            tracing::info!(
                configured_agents = summary.configured_agents,
                active_runtimes = summary.active_runtimes,
                warnings = ?summary.warnings,
                "Future provider pool startup completed"
            );
        }
        Err(error) => {
            worker_health.mark_failure("provider_refresh", error.to_string());
            tracing::error!(%error, "provider configuration reload failed; API remains available without newly loaded provider runtimes");
        }
    }

    // Refresh configured provider runtimes and discover newly exposed model
    // IDs periodically. Newly discovered models remain subject to the registry
    // candidate, privacy, approval and canary gates before they can execute.
    {
        let refresh_state = state.clone();
        spawn_supervised("provider_refresh", worker_health.clone(), move || {
            let refresh_state = refresh_state.clone();
            async move {
            let mut refresh = tokio::time::interval(std::time::Duration::from_secs(6 * 60 * 60));
            refresh.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
            refresh.tick().await;
            loop {
                refresh.tick().await;
                match reload_providers(&refresh_state).await {
                    Ok(summary) => {
                        refresh_state.worker_health.mark_success("provider_refresh");
                        tracing::info!(
                            configured_agents = summary.configured_agents,
                            active_runtimes = summary.active_runtimes,
                            warnings = ?summary.warnings,
                            "scheduled provider runtime refresh completed"
                        );
                    }
                    Err(error) => {
                        refresh_state.worker_health.mark_failure("provider_refresh", error.to_string());
                        tracing::warn!(%error, "scheduled provider runtime refresh failed; previous runtime snapshot retained")
                    }
                }
            }
            }
        });
    }

    // Backfill and retry persisted chat vectors. Message writes enqueue their
    // own asynchronous indexing; this worker recovers pending/failed rows and
    // lazily refreshes stale model versions without re-embedding unchanged text.
    if let (Some(chat_store), Some(memory_store), Some(vector_provider)) = (
        state.chat_memory.clone(),
        state.memory_store.clone(),
        state.memory_vector_provider.clone(),
    ) {
        worker_health.register("vector_backfill", false);
        let memory_epochs = state.memory_epochs.clone();
        let backfill_health = state.worker_health.clone();
        spawn_supervised("vector_backfill", worker_health.clone(), move || {
            let chat_store = chat_store.clone();
            let memory_store = memory_store.clone();
            let vector_provider = vector_provider.clone();
            let memory_epochs = memory_epochs.clone();
            let backfill_health = backfill_health.clone();
            async move {
            loop {
                let indexed_messages = future_api::memory_indexing::run_vector_backfill_pass(
                    &chat_store,
                    &memory_store,
                    vector_provider.as_ref(),
                    memory_epochs.clone(),
                    Some(backfill_health.clone()),
                )
                .await;
                tracing::info!(
                    indexed_messages,
                    "chat and supervisor memory vector retry/backfill pass completed"
                );
                tokio::time::sleep(std::time::Duration::from_secs(300)).await;
            }
            }
        });
    }

    // Reconcile durable user-message intake records before starting the
    // ordinary supervisor watchdog. This also recovers the narrow crash window
    // between accepting a chat message and creating its supervisor run.
    worker_health.register("chat_intake_recovery", false);
    tracing::info!(event = "worker.start", component = "chat_intake", operation = "recovery", status = "started");
    spawn_managed(future_api::run_chat_intake_recovery(state.clone()));

    // Supervisor recovery is durable and idempotent. Run it after the API
    // becomes available so a large backlog cannot hold Render's readiness
    // endpoint closed or prevent the frontend from connecting after a deploy.
    if let Some(task_graph_store) = task_graph_store.clone() {
        worker_health.register("supervisor_watchdog", false);
        let watchdog_interval = env::var("FUTURE_SUPERVISOR_WATCHDOG_SECS")
            .ok()
            .and_then(|value| value.trim().parse::<u64>().ok())
            .unwrap_or(30);
        if watchdog_interval == 0 {
            // Disabling the watchdog also disables its startup recovery pass;
            // do not launch drivers or task-graph recovery as a side effect.
            worker_health.mark_disabled("supervisor_watchdog");
            tracing::info!("supervisor watchdog and its recovery pass are disabled");
        } else {
            let recovery_state = state.clone();
            spawn_managed(async move {
                match task_graph_store.recover_interrupted().await {
                    Ok(recovered_nodes) => tracing::info!(
                        recovered_nodes,
                        "interrupted supervisor DAG nodes recovered from MongoDB"
                    ),
                    Err(error) => tracing::error!(
                        %error,
                        "interrupted supervisor recovery failed; continuing with durable run reconciliation"
                    ),
                }
                future_api::resume_pending_supervisor_runs(recovery_state.clone()).await;
                future_api::run_supervisor_watchdog(recovery_state).await;
            });
        }
    } else {
        tracing::warn!(
            reason = "mongodb_not_replica_set",
            "autonomous supervisor execution recovery is disabled; chat and other API features remain available"
        );
    }

    // Records baseline evaluations for candidate models of human-reviewed
    // providers and, only when FUTURE_AUTO_APPROVE_QUALIFIED_MODELS=true,
    // promotes the ones that clear the admin approval gates.
    // Qualification can be explicitly disabled by configuration; it is a
    // managed optional loop and must not be restarted when intentionally disabled.
    spawn_managed(future_api::model_qualification::run_qualification_loop(state.clone()));

    startup_stage(&bootstrap_state, "final_mongodb_ping", backend.ping()).await?;
    {
        let mut bootstrap = bootstrap_state.write().await;
        bootstrap.stage = "ready".to_owned();
        bootstrap.router = Some(app(state));
    }
    tracing::info!(
        %address,
        database = %settings.database,
        entity_repository = "mongodb",
        memory_documents = "mongodb",
        agent_memory = "mongodb",
        simulator_enabled,
        firebase_messaging_enabled = firebase_messaging.is_some(),
        event = "startup.ready",
        component = "startup",
        operation = "activate_api_router",
        status = "completed",
        "Future API ready with MongoDB as the authoritative persistence backend"
    );

    // Let Axum stop accepting requests and drain in-flight HTTP work first.
    // Only then stop background workers, with one bounded process-wide deadline.
    let server_result = server.await;
    shutdown_workers(std::time::Duration::from_secs(20)).await;
    server_result??;
    Ok(())
}


#[cfg(unix)]
async fn shutdown_signal() {
    use tokio::signal::unix::{signal, SignalKind};
    let mut terminate = signal(SignalKind::terminate()).expect("install SIGTERM handler");
    tokio::select! {
        result = tokio::signal::ctrl_c() => {
            if let Err(error) = result {
                tracing::warn!(%error, "failed to listen for Ctrl-C");
            }
        }
        _ = terminate.recv() => {}
    }
}

#[cfg(not(unix))]
async fn shutdown_signal() {
    if let Err(error) = tokio::signal::ctrl_c().await {
        tracing::warn!(%error, "failed to listen for Ctrl-C");
    }
}

struct BootstrapState {
    stage: String,
    router: Option<Router>,
}

async fn startup_stage<T, E, F>(
    state: &Arc<RwLock<BootstrapState>>,
    stage: &'static str,
    operation: F,
) -> Result<T, Box<dyn Error>>
where
    F: Future<Output = Result<T, E>>,
    E: std::fmt::Display,
{
    state.write().await.stage = stage.to_owned();
    let started = Instant::now();
    tracing::info!(event = "startup.stage", component = "startup", operation = stage, status = "started", "Startup stage started");
    match operation.await {
        Ok(value) => {
            tracing::info!(event = "startup.stage", component = "startup", operation = stage, status = "completed", elapsed_ms = started.elapsed().as_millis() as u64, "Startup stage completed");
            Ok(value)
        }
        Err(error) => {
            tracing::error!(event = "startup.stage", component = "startup", operation = stage, status = "failed", elapsed_ms = started.elapsed().as_millis() as u64, error = %error, "Startup stage failed");
            Err(format!("startup stage {stage} failed: {error}").into())
        }
    }
}

async fn dispatch_bootstrap_request(
    State(bootstrap_state): State<Arc<RwLock<BootstrapState>>>,
    request: Request<Body>,
) -> Response<Body> {
    let (router, stage) = {
        let bootstrap = bootstrap_state.read().await;
        (bootstrap.router.clone(), bootstrap.stage.clone())
    };
    if let Some(router) = router {
        return router.oneshot(request).await.unwrap_or_else(|never| match never {});
    }

    let path = request.uri().path();
    let (status, body) = if path == "/health" {
        (
            StatusCode::OK,
            serde_json::json!({
                "status": "starting",
                "service": "future-api",
                "stage": stage
            }),
        )
    } else {
        (
            StatusCode::SERVICE_UNAVAILABLE,
            serde_json::json!({
                "ready": false,
                "status": "starting",
                "stage": stage,
                "message": "Future is initializing its database and service components."
            }),
        )
    };

    let mut response = Response::new(Body::from(body.to_string()));
    *response.status_mut() = status;
    response.headers_mut().insert(
        header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("application/json"),
    );
    response
}

fn resolve_listen_host(platform_port: Option<&str>, future_host: Option<String>) -> String {
    if platform_port.is_some() {
        "0.0.0.0".to_owned()
    } else {
        future_host
            .filter(|host| !host.trim().is_empty())
            .unwrap_or_else(|| "127.0.0.1".to_owned())
    }
}

fn resolve_listen_port(
    platform_port: Option<String>,
    future_port: Option<String>,
) -> Result<u16, std::num::ParseIntError> {
    platform_port
        .or(future_port)
        .unwrap_or_else(|| "8080".to_owned())
        .parse::<u16>()
}

#[cfg(test)]
mod listen_port_tests {
    use super::resolve_listen_port;

    #[test]
    fn hosting_platform_port_takes_precedence_over_future_override() {
        assert_eq!(
            resolve_listen_port(Some("10000".to_owned()), Some("8080".to_owned())),
            Ok(10000)
        );
    }

    #[test]
    fn future_port_is_used_outside_hosted_platforms() {
        assert_eq!(
            resolve_listen_port(None, Some("9090".to_owned())),
            Ok(9090)
        );
    }

    #[test]
    fn default_port_is_used_when_no_port_is_configured() {
        assert_eq!(resolve_listen_port(None, None), Ok(8080));
    }

    #[test]
    fn hosted_service_always_binds_to_external_interface() {
        assert_eq!(
            super::resolve_listen_host(Some("10000"), Some("127.0.0.1".to_owned())),
            "0.0.0.0"
        );
    }

    #[test]
    fn local_service_can_use_configured_host() {
        assert_eq!(
            super::resolve_listen_host(None, Some("127.0.0.1".to_owned())),
            "127.0.0.1"
        );
    }

    #[test]
    fn local_service_defaults_to_loopback() {
        assert_eq!(super::resolve_listen_host(None, None), "127.0.0.1");
    }

    #[test]
    fn invalid_port_is_rejected() {
        assert!(resolve_listen_port(Some("not-a-port".to_owned()), None).is_err());
    }
}


#[cfg(test)]
mod bootstrap_dispatch_tests {
    use super::*;
    use axum::{body::to_bytes, routing::get};

    #[tokio::test]
    async fn liveness_is_available_while_readiness_fails_closed() {
        let bootstrap_state = Arc::new(RwLock::new(BootstrapState {
            stage: "listener_bound".to_owned(),
            router: None,
        }));
        let bootstrap = Router::new()
            .fallback(any(dispatch_bootstrap_request))
            .with_state(bootstrap_state);

        let health = bootstrap
            .clone()
            .oneshot(Request::builder().uri("/health").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(health.status(), StatusCode::OK);

        let ready = bootstrap
            .oneshot(Request::builder().uri("/ready").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(ready.status(), StatusCode::SERVICE_UNAVAILABLE);
        let body = to_bytes(ready.into_body(), usize::MAX).await.unwrap();
        let value: serde_json::Value = serde_json::from_slice(&body).unwrap();
        assert_eq!(value["ready"], false);
    }

    #[tokio::test]
    async fn bootstrap_dispatch_switches_to_the_fully_configured_router() {
        let bootstrap_state = Arc::new(RwLock::new(BootstrapState {
            stage: "listener_bound".to_owned(),
            router: None,
        }));
        let bootstrap = Router::new()
            .fallback(any(dispatch_bootstrap_request))
            .with_state(bootstrap_state.clone());
        {
            let mut state = bootstrap_state.write().await;
            state.stage = "ready".to_owned();
            state.router = Some(Router::new().route("/ready", get(|| async { "ready" })));
        }

        let response = bootstrap
            .oneshot(Request::builder().uri("/ready").body(Body::empty()).unwrap())
            .await
            .unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let body = to_bytes(response.into_body(), usize::MAX).await.unwrap();
        assert_eq!(&body[..], b"ready");
    }
}
