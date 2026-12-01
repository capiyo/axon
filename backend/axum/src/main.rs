use axon_api::{
    cache::{CacheLayer, CachingMemoryVectorProvider},
    chat_memory::ChatMemoryStore,
    app,
    config::BackendConfig,
    memory::MemoryRepository,
    memory_documents::{MemoryDocumentRepository, MongoMemoryDocumentRepository},
    memory_store::MemoryStore,
    memory_vector_provider::{LexicalMemoryVectorProvider, MemoryVectorProvider, OpenAiCompatibleMemoryVectorProvider},
    mongo_backend::MongoBackend,
    qoin_vectors::QoinVectorClient,
    storage::mongo_entities::MongoEntityRepository,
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
    let verifier = axon_api::google_auth::GoogleVerifier::new(client_ids)?;

    let config = BackendConfig::from_env()?;
    let settings = config.mongo.as_ref()
        .ok_or("AXON_MONGODB_URI is required; MongoDB is the only persistence backend")?;
    let backend = MongoBackend::connect(
        &settings.uri,
        &settings.database,
        settings.connect_timeout,
        settings.server_selection_timeout,
        settings.max_pool_size,
    ).await?;

    let cache = Arc::new(CacheLayer::new(&backend).await?);
    let entity_repository = Arc::new(MongoEntityRepository::new(backend.clone()));
    let memory_documents: Arc<dyn MemoryDocumentRepository> =
        Arc::new(MongoMemoryDocumentRepository::from_backend(backend.clone(), &settings.collection).await?);
    let capability_memory = Arc::new(
        MemoryRepository::connect(&settings.uri, &settings.database).await?
    );
    let agent_memory = MemoryStore::new(backend.clone());
    let semantic_embeddings = OpenAiCompatibleMemoryVectorProvider::from_environment()?;
    let memory_vector_provider: Arc<dyn MemoryVectorProvider> = match semantic_embeddings {
        Some(provider) => {
            tracing::info!(model_version = %provider.model_version(), "semantic chat embeddings enabled");
            Arc::new(provider)
        }
        None => {
            tracing::warn!("semantic embeddings are not configured; using deterministic lexical fallback");
            Arc::new(LexicalMemoryVectorProvider)
        }
    };

    let qoin_vectors = env::var("QOIN_API_URL")
        .ok()
        .map(|url| QoinVectorClient::new(&url))
        .transpose()?;
    let simulator_enabled = env::var("AXON_ENABLE_SIMULATOR")
        .map(|value| value.eq_ignore_ascii_case("true"))
        .unwrap_or(false);

    let state = AppState::default()
        .with_cache(cache)
        .with_mongo_entity_repository(Some(entity_repository))
        .await?
        .with_chat_memory_store(Some(ChatMemoryStore::new(backend.clone())))
        .with_agent_memory_store(Some(agent_memory))
        .with_memory_document_repository(Some(memory_documents))
        .with_memory_repository(Some(capability_memory))
        .with_qoin_vector_client(qoin_vectors)
        .with_qoin_memory_scoring_config(config.qoin_memory_scoring)
        .with_memory_vector_provider(Some(Arc::new(CachingMemoryVectorProvider::new(
            memory_vector_provider,
            cache.clone(),
        ))))
        .with_google_verifier(verifier, simulator_enabled);

    let platform_port = env::var("PORT").ok();
    let host = env::var("AXON_HOST").unwrap_or_else(|_| {
        if platform_port.is_some() { "0.0.0.0".to_owned() } else { "127.0.0.1".to_owned() }
    });
    let port = env::var("AXON_PORT").ok()
        .or(platform_port).unwrap_or_else(|| "8080".to_owned()).parse::<u16>()?;
    let address: SocketAddr = format!("{host}:{port}").parse()?;

    backend.ping().await?;
    let listener = TcpListener::bind(address).await?;
    tracing::info!(
        %address,
        database = %settings.database,
        entity_repository = "mongodb",
        memory_documents = "mongodb",
        agent_memory = "mongodb",
        simulator_enabled,
        qoin_vectors = env::var("QOIN_API_URL").is_ok(),
        "Axon API listening with MongoDB as the authoritative persistence backend"
    );

    axum::serve(listener, app(state)).await?;
    Ok(())
}
