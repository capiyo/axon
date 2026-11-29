use axon_api::{
    app,
    config::BackendConfig,
    explore::ExploreStore,
    google_auth::GoogleVerifier,
    memory::MemoryRepository,
    memory_documents::{MemoryDocumentRepository, MongoMemoryDocumentRepository},
    memory_store::MemoryStore,
    memory_vector_provider::LexicalMemoryVectorProvider,
    model_discovery::run_discovery_scheduler,
    mongo_backend::MongoBackend,
    qoin_vectors::QoinVectorClient,
    storage::{mongo_entities::MongoEntityRepository, SqliteStorage},
    AppState,
};
use std::{env, net::SocketAddr, sync::Arc};
use tokio::net::TcpListener;
use tracing_subscriber::{layer::SubscriberExt, util::SubscriberInitExt};

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::registry()
        .with(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "axon_api=info,tower_http=info".into()),
        )
        .with(tracing_subscriber::fmt::layer())
        .init();

    let client_ids = env::var("GOOGLE_OAUTH_CLIENT_IDS")
        .map_err(|_| "GOOGLE_OAUTH_CLIENT_IDS must be configured")?;
    let client_ids = client_ids
        .split(',')
        .map(str::trim)
        .filter(|id| !id.is_empty())
        .map(str::to_owned)
        .collect();
    let verifier = GoogleVerifier::new(client_ids)?;
    let platform_port = env::var("PORT").ok();
    let host = env::var("AXON_HOST").unwrap_or_else(|_| {
        if platform_port.is_some() {
            "0.0.0.0".to_owned()
        } else {
            "127.0.0.1".to_owned()
        }
    });
    let port = env::var("AXON_PORT")
        .ok()
        .or(platform_port)
        .unwrap_or_else(|| "8080".to_owned())
        .parse::<u16>()?;
    let address: SocketAddr = format!("{host}:{port}").parse()?;

    let config = BackendConfig::from_env()?;
    let mut storage = SqliteStorage::connect(&config.database_url).await?;
    let memory_outbox = storage.memory_outbox();

    let mut capability_memory: Option<Arc<MemoryRepository>> = None;
    let mut mongo_entity_repository: Option<Arc<MongoEntityRepository>> = None;
    let memory_documents: Option<Arc<dyn MemoryDocumentRepository>> = match config.mongo.as_ref() {
        Some(settings) => {
            capability_memory = Some(Arc::new(
                    MemoryRepository::connect(&settings.uri, &settings.database)
                        .await
                        .map_err(|_| {
                            "MongoDB capability and imported-memory repository failed its connection check"
                        })?,
                ));
            let mongo_backend = MongoBackend::connect(
                    &settings.uri,
                    &settings.database,
                    settings.connect_timeout,
                    settings.server_selection_timeout,
                    settings.max_pool_size,
                )
                .await
                .map_err(|_| {
                    "MongoDB backend connection or health check failed; verify the configured URI, network, and TLS settings"
                })?;
            mongo_entity_repository =
                Some(Arc::new(MongoEntityRepository::new(mongo_backend.clone())));
            let repository =
                MongoMemoryDocumentRepository::from_backend(mongo_backend, &settings.collection)
                    .await
                    .map_err(|_| "MongoDB memory document indexes could not be initialized")?;
            tracing::info!(
                database = %settings.database,
                collection = %settings.collection,
                max_pool_size = settings.max_pool_size,
                "Shared MongoDB backend connected"
            );
            Some(Arc::new(repository))
        }
        None => {
            tracing::warn!("MongoDB is not configured; SQLite remains the active backend store");
            None
        }
    };

    if let Some(repository) = mongo_entity_repository.as_ref() {
        storage.set_mongo_entity_repository(repository.clone());
    }

    let explore_store = Arc::new(if let Some(repository) = mongo_entity_repository.as_ref() {
        ExploreStore::new_with_mongo(storage.sqlite_pool(), repository.backend().clone())
    } else {
        ExploreStore::new(storage.sqlite_pool())
    });

    let memory_epochs = storage
        .memory_epoch_coordinator()
        .with_qoin_scoring_version(config.qoin_memory_scoring.effective_version());
    let memory_epochs = if let Some(repository) = mongo_entity_repository.as_ref() {
        memory_epochs.with_mongo_backend(repository.backend().clone())
    } else {
        memory_epochs
    };
    let (shutdown_tx, shutdown_rx) = tokio::sync::watch::channel(false);
    let epoch_worker = tokio::spawn(memory_epochs.run_hourly_until(shutdown_rx.clone()));

    // Start discovery only after MongoDB is attached so catalog writes use
    // the same durable repository as request-driven entity mutations.
    let discovery_storage = storage.clone().shared();
    let discovery_worker = tokio::spawn(run_discovery_scheduler(discovery_storage));

    let simulator_enabled = env::var("AXON_ENABLE_SIMULATOR")
        .map(|value| value.eq_ignore_ascii_case("true"))
        .unwrap_or(false);
    let qoin_vectors = env::var("QOIN_API_URL")
        .ok()
        .map(|url| QoinVectorClient::new(&url))
        .transpose()?;
    let outbox_worker = memory_documents.clone().map(|repository| {
        tokio::spawn(memory_outbox.clone().run(
            repository,
            format!("axon-memory-outbox-{}", uuid::Uuid::new_v4()),
            shutdown_rx,
        ))
    });

    let agent_memory_store = if let Some(repository) = mongo_entity_repository.as_ref() {
        MemoryStore::new(repository.backend().clone())
    } else {
        return Err(
            "MongoDB-backed agent memory store requires the configured MongoDB repository".into(),
        );
    };
    let state = AppState::with_storage(storage.shared())
        .await?
        .with_explore_store(explore_store)
        .with_mongo_entity_repository(mongo_entity_repository)
        .await?
        .with_agent_memory_store(Some(agent_memory_store))
        .with_memory_document_repository(memory_documents)
        .with_memory_repository(capability_memory)
        .with_memory_outbox(Some(memory_outbox))
        .with_qoin_vector_client(qoin_vectors)
        .with_qoin_memory_scoring_config(config.qoin_memory_scoring)
        .with_memory_vector_provider(Some(Arc::new(LexicalMemoryVectorProvider)))
        .with_google_verifier(verifier, simulator_enabled);

    let listener = TcpListener::bind(address).await?;
    tracing::info!(
        %address,
        storage = "sqlite_legacy",
        mongo_entity_repository = state.mongo_entities.is_some(),
        mongo_memory_documents = state.memory_documents.is_some(),
        simulator_enabled,
        qoin_vectors = env::var("QOIN_API_URL").is_ok(),
        "Axon API listening with Google authentication, legacy SQLite storage, and shared MongoDB repositories"
    );
    let serve_result = axum::serve(listener, app(state))
        .with_graceful_shutdown(async {
            shutdown_signal().await;
        })
        .await;

    let _ = shutdown_tx.send(true);
    discovery_worker.abort();
    // Both workers leave unclaimed work durable in SQLite. Bound shutdown
    // waiting so a stalled provider cannot prevent process termination.
    if let Some(worker) = outbox_worker {
        match tokio::time::timeout(std::time::Duration::from_secs(5), worker).await {
            Ok(Ok(())) => tracing::info!("memory outbox worker stopped cleanly"),
            Ok(Err(error)) => tracing::error!(error = %error, "memory outbox worker task failed"),
            Err(_) => tracing::warn!("memory outbox worker did not stop within five seconds; pending events remain recoverable"),
        }
    }
    match tokio::time::timeout(std::time::Duration::from_secs(5), epoch_worker).await {
        Ok(Ok(())) => tracing::info!("memory epoch worker stopped cleanly"),
        Ok(Err(error)) => tracing::error!(error = %error, "memory epoch worker task failed"),
        Err(_) => tracing::warn!("memory epoch worker did not stop within five seconds; next process can republish due epochs"),
    }
    serve_result?;
    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
    tracing::info!("shutdown signal received");
}
