use chrono::Utc;
use future_api::{
    memory_system::{
        MemoryRecord, MemoryScope, MemorySensitivity, RetrievalContext, Verification,
    },
    memory_store::MemoryStore,
    memory_vector_provider::LexicalMemoryVectorProvider,
    mongo_backend::MongoBackend,
    qoin_algorithm::QoinMemoryScoringConfig,
};
use std::{collections::BTreeSet, time::Duration};
use uuid::Uuid;

#[path = "support/live_mongo.rs"]
mod live_mongo_test_support;

#[tokio::test]
async fn live_mongo_agent_memory_allocation_uses_qoin_geometry_and_qkv_attention() {
    let Some(uri) = live_mongo_test_support::mongo_uri(
        "live_mongo_agent_memory_allocation_uses_qoin_geometry_and_qkv_attention",
    ) else {
        return;
    };

    let database = format!("future_qoin_retrieval_{}", Uuid::new_v4().simple());
    let backend = MongoBackend::connect(
        &uri,
        &database,
        Duration::from_secs(10),
        Duration::from_secs(5),
        20,
    ).await.expect("MongoDB must connect");
    let store = MemoryStore::new(backend.clone());
    let workspace_id = Uuid::new_v4();
    let agent_id = Uuid::new_v4();
    let now = Utc::now();
    let memory_id = Uuid::new_v4();
    let content = "Design the secure workspace API endpoint with authentication and audit logging.";

    store.put(MemoryRecord {
        id: memory_id,
        workspace_id,
        scope: MemoryScope::Workspace,
        scope_id: None,
        owner_agent_id: None,
        content: content.into(),
        source: "accepted_workspace_decision".into(),
        confidence: 0.95,
        authority: 0.95,
        sensitivity: MemorySensitivity::Internal,
        verification: Verification::Verified,
        created_at: now,
        expires_at: None,
        version: 1,
        token_cost: 32,
    }, "deterministic-qoin-integration-test").await
        .expect("verified memory must be persisted");

    let context = RetrievalContext {
        workspace_id,
        task_id: None,
        agent_id,
        allowed_sensitivity: MemorySensitivity::Internal,
        granted_memory_ids: BTreeSet::new(),
        now,
    };
    let provider = LexicalMemoryVectorProvider::default();
    let allocation = store.allocate_attended(
        &context,
        "Design the secure workspace API endpoint with authentication and audit logging.",
        2_000,
        &provider,
        2,
        &QoinMemoryScoringConfig::default(),
    ).await.expect("Qoin geometry and QKV retrieval must complete");

    assert!(
        allocation.selected.iter().any(|item| item.memory_id == memory_id),
        "the exact relevant verified memory must influence the allocated agent context"
    );
    let selected_ids = allocation.selected.iter().map(|item| item.memory_id).collect::<Vec<_>>();
    let selected_records = store.selected_records(&context, &selected_ids).await.unwrap();
    assert!(selected_records.iter().any(|record| {
        record.id == memory_id && record.content == content
    }));

    backend.database().drop(None).await.expect("test database cleanup must succeed");
}
