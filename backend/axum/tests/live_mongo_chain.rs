use async_trait::async_trait;
use futures_util::TryStreamExt;
use mongodb::bson::{doc, Document};
use std::{
    collections::{BTreeMap, HashMap, HashSet},
    time::Duration,
};
use uuid::Uuid;

use future_api::{
    chat_geometry::{cosine_similarity, ChatGeometryWorker},
    chat_memory::{ChatMemoryStore, CreateMessage},
    memory_architecture::{MemoryEpochCoordinator, QoinVector},
    memory_indexing::run_vector_backfill_pass,
    memory_intelligence::{geometry_neighbour_boosts, GeometryNeighbourEdge, QoinScoringConfig},
    memory_store::{ChatHistoryHit, MemoryStore},
    memory_vector_provider::{
        validate_memory_key, LexicalMemoryVectorProvider, MemoryVectorProvider,
        MemoryVectorProviderError, LEXICAL_MEMORY_VECTOR_VERSION,
    },
    mongo_backend::MongoBackend,
};

#[path = "support/live_mongo.rs"]
mod live_mongo_test_support;

const NEURAL_MODEL_VERSION: &str = "openai-compatible:fixture-v1";
const NEURAL_DIMENSION: usize = 11;

macro_rules! ensure {
    ($condition:expr, $($argument:tt)+) => {
        if !$condition {
            return Err(format!($($argument)+));
        }
    };
}

#[derive(Clone)]
struct FixtureVectorProvider {
    model_version: &'static str,
}

impl FixtureVectorProvider {
    fn neural() -> Self {
        Self {
            model_version: NEURAL_MODEL_VERSION,
        }
    }

    fn lexical() -> Self {
        Self {
            model_version: LEXICAL_MEMORY_VECTOR_VERSION,
        }
    }

    fn vector_for_neural_text(text: &str) -> Option<Vec<f32>> {
        let mut values = vec![0.0_f32; NEURAL_DIMENSION];

        if text.contains("retrieval-query") || text.contains("top8-hub") {
            values[0] = 1.0;
            return Some(values);
        }

        if text.contains("retrieval-source")
            || text.contains("foreign-owner")
            || text.contains("foreign-workspace")
        {
            values[0] = 0.95;
            values[1] = (1.0_f32 - values[0] * values[0]).sqrt();
            return Some(values);
        }

        if text.contains("retrieval-neighbor") {
            values[0] = 0.8;
            values[1] = 0.6;
            return Some(values);
        }

        if text.contains("retrieval-control") {
            values[0] = 0.8005;
            values[1] = -(1.0_f32 - values[0] * values[0]).sqrt();
            return Some(values);
        }

        for index in 0..9 {
            if text.contains(&format!("top8-neighbor-{index}")) {
                let component = 0.6_f32 * 0.70710677_f32;
                values[0] = 0.8;
                values[1] = component;
                values[index + 2] = component;
                return Some(values);
            }
        }

        None
    }
}

#[async_trait]
impl MemoryVectorProvider for FixtureVectorProvider {
    fn model_version(&self) -> &str {
        self.model_version
    }

    async fn key_for_text(&self, text: &str) -> Result<QoinVector, MemoryVectorProviderError> {
        if self.model_version == LEXICAL_MEMORY_VECTOR_VERSION {
            return LexicalMemoryVectorProvider::default()
                .key_for_text(text)
                .await;
        }

        let key = QoinVector {
            values: Self::vector_for_neural_text(text)
                .ok_or(MemoryVectorProviderError::ProviderUnavailable)?,
            model_version: self.model_version.to_owned(),
        };
        validate_memory_key(&key, self.model_version)?;
        Ok(key)
    }
}

async fn create_fixture_chat(
    store: &ChatMemoryStore,
    workspace_id: Uuid,
    owner_id: Uuid,
    label: &str,
) -> Result<Uuid, String> {
    let actor = format!("human:{owner_id}");
    let chat = store
        .create_chat(workspace_id, owner_id, &actor, label.to_owned())
        .await
        .map_err(|error| format!("create chat {label}: {error}"))?;
    let message = store
        .append_message(
            workspace_id,
            chat.id,
            &actor,
            CreateMessage {
                role: "user".to_owned(),
                content: label.to_owned(),
                answered_by: None,
            client_message_id: None,
            },
        )
        .await
        .map_err(|error| format!("append message to {label}: {error}"))?;
    if message.is_none() {
        return Err(format!("chat message was rejected for fixture {label}"));
    }
    Ok(chat.id)
}

fn scope_filter(workspace_id: Uuid, owner_id: Uuid, model_version: &str) -> Document {
    doc! {
        "workspace_id": workspace_id.to_string(),
        "owner_id": owner_id.to_string(),
        "model_version": model_version,
    }
}

async fn count_documents(
    backend: &MongoBackend,
    collection_name: &str,
    filter: Document,
) -> Result<u64, String> {
    backend
        .collection::<Document>(collection_name)
        .count_documents(filter, None)
        .await
        .map_err(|error| format!("count {collection_name}: {error}"))
}

async fn read_documents(
    backend: &MongoBackend,
    collection_name: &str,
    filter: Document,
) -> Result<Vec<Document>, String> {
    let mut cursor = backend
        .collection::<Document>(collection_name)
        .find(filter, None)
        .await
        .map_err(|error| format!("query {collection_name}: {error}"))?;
    let mut documents = Vec::new();
    while let Some(document) = cursor
        .try_next()
        .await
        .map_err(|error| format!("read {collection_name}: {error}"))?
    {
        documents.push(document);
    }
    Ok(documents)
}

async fn assert_stats(
    backend: &MongoBackend,
    workspace_id: Uuid,
    owner_id: Uuid,
    model_version: &str,
    neural_eligible: bool,
    chat_count: i64,
    vector_count: i64,
    dimension: i64,
    edge_status: &str,
    coordinate_status: &str,
) -> Result<(), String> {
    let stats = backend
        .collection::<Document>("embedding_stats")
        .find_one(scope_filter(workspace_id, owner_id, model_version), None)
        .await
        .map_err(|error| format!("read embedding stats: {error}"))?
        .ok_or_else(|| format!("missing embedding stats for {model_version}"))?;

    ensure!(
        stats
            .get_bool("neural_eligible")
            .map_err(|error| error.to_string())?
            == neural_eligible,
        "unexpected neural_eligible value for {model_version}"
    );
    ensure!(
        stats
            .get_i64("chat_count")
            .map_err(|error| error.to_string())?
            == chat_count,
        "unexpected chat_count for {model_version}"
    );
    ensure!(
        stats
            .get_i64("vector_count")
            .map_err(|error| error.to_string())?
            == vector_count,
        "unexpected vector_count for {model_version}"
    );
    ensure!(
        stats
            .get_i64("dimension")
            .map_err(|error| error.to_string())?
            == dimension,
        "unexpected embedding dimension for {model_version}"
    );
    ensure!(
        stats
            .get_str("edge_status")
            .map_err(|error| error.to_string())?
            == edge_status,
        "unexpected edge status for {model_version}"
    );
    ensure!(
        stats
            .get_str("coordinate_status")
            .map_err(|error| error.to_string())?
            == coordinate_status,
        "unexpected coordinate status for {model_version}"
    );
    Ok(())
}

async fn assert_unit_centroids(
    backend: &MongoBackend,
    workspace_id: Uuid,
    owner_id: Uuid,
    model_version: &str,
    expected_count: usize,
    expected_dimension: usize,
) -> Result<(), String> {
    let documents = read_documents(
        backend,
        "chat_centroids",
        scope_filter(workspace_id, owner_id, model_version),
    )
    .await?;
    ensure!(
        documents.len() == expected_count,
        "expected {expected_count} centroids for {model_version}, found {}",
        documents.len()
    );

    for document in documents {
        let values = document
            .get_array("values")
            .map_err(|error| error.to_string())?;
        ensure!(
            values.len() == expected_dimension,
            "centroid dimension mismatch for {model_version}"
        );
        let mut norm_squared = 0.0_f64;
        for value in values {
            let scalar = value
                .as_f64()
                .or_else(|| value.as_i32().map(f64::from))
                .ok_or_else(|| format!("centroid value is not numeric for {model_version}"))?;
            norm_squared += scalar * scalar;
        }
        ensure!(
            (norm_squared.sqrt() - 1.0).abs() < 1e-4,
            "centroid is not unit norm for {model_version}"
        );
    }
    Ok(())
}

async fn assert_coordinates(
    backend: &MongoBackend,
    workspace_id: Uuid,
    owner_id: Uuid,
    model_version: &str,
    expected_count: usize,
) -> Result<(), String> {
    let documents = read_documents(
        backend,
        "chat_coords",
        scope_filter(workspace_id, owner_id, model_version),
    )
    .await?;
    ensure!(
        documents.len() == expected_count,
        "expected {expected_count} coordinates for {model_version}, found {}",
        documents.len()
    );
    for document in documents {
        let x = document.get_f64("x").map_err(|error| error.to_string())?;
        let y = document.get_f64("y").map_err(|error| error.to_string())?;
        ensure!(
            x.is_finite() && y.is_finite(),
            "non-finite coordinate for {model_version}"
        );
    }
    Ok(())
}

async fn cluster_memberships(
    backend: &MongoBackend,
    workspace_id: Uuid,
    owner_id: Uuid,
    model_version: &str,
) -> Result<Vec<Vec<String>>, String> {
    let documents = read_documents(
        backend,
        "chat_clusters",
        scope_filter(workspace_id, owner_id, model_version),
    )
    .await?;
    let mut clusters = Vec::new();
    for document in documents {
        let values = document
            .get_array("chat_ids")
            .map_err(|error| error.to_string())?;
        let mut chat_ids = Vec::new();
        for value in values {
            chat_ids.push(
                value
                    .as_str()
                    .ok_or_else(|| "cluster chat_id is not a string".to_owned())?
                    .to_owned(),
            );
        }
        clusters.push(chat_ids);
    }
    Ok(clusters)
}

fn ranked_chat_scores(hits: &[ChatHistoryHit]) -> Vec<(Uuid, f64)> {
    let mut scores = HashMap::<Uuid, f64>::new();
    for hit in hits {
        scores
            .entry(hit.chat_id)
            .and_modify(|score| *score = score.max(hit.attention))
            .or_insert(hit.attention);
    }
    let mut ranked = scores.into_iter().collect::<Vec<_>>();
    ranked.sort_by(|left, right| {
        right
            .1
            .total_cmp(&left.1)
            .then_with(|| left.0.as_bytes().cmp(right.0.as_bytes()))
    });
    ranked
}

async fn run_live_chain(backend: &MongoBackend) -> Result<(), String> {
    ensure!(
        backend.transactions_supported(),
        "live chain test requires a MongoDB replica set with transaction support"
    );

    let chat_store = ChatMemoryStore::new(backend.clone());
    let memory_store = MemoryStore::new(backend.clone());
    let neural_provider = FixtureVectorProvider::neural();
    let lexical_provider = FixtureVectorProvider::lexical();
    let epoch_coordinator = MemoryEpochCoordinator::new(backend.clone());
    epoch_coordinator
        .ensure_indexes()
        .await
        .map_err(|error| format!("ensure Qoin memory epoch indexes: {error}"))?;

    let workspace_id = Uuid::new_v4();
    let owner_id = Uuid::new_v4();
    let top8_workspace_id = Uuid::new_v4();
    let foreign_owner_id = Uuid::new_v4();
    let foreign_workspace_id = Uuid::new_v4();

    let source_chat =
        create_fixture_chat(&chat_store, workspace_id, owner_id, "retrieval-source").await?;
    let neighbor_chat =
        create_fixture_chat(&chat_store, workspace_id, owner_id, "retrieval-neighbor").await?;
    let control_chat =
        create_fixture_chat(&chat_store, workspace_id, owner_id, "retrieval-control").await?;

    let top8_hub =
        create_fixture_chat(&chat_store, top8_workspace_id, owner_id, "top8-hub").await?;
    let mut top8_neighbors = Vec::new();
    for index in 0..9 {
        top8_neighbors.push(
            create_fixture_chat(
                &chat_store,
                top8_workspace_id,
                owner_id,
                &format!("top8-neighbor-{index}"),
            )
            .await?,
        );
    }

    let foreign_owner_chat =
        create_fixture_chat(&chat_store, workspace_id, foreign_owner_id, "foreign-owner").await?;
    let foreign_workspace_chat = create_fixture_chat(
        &chat_store,
        foreign_workspace_id,
        owner_id,
        "foreign-workspace",
    )
    .await?;

    // Backfill indexes every persisted chat message and durable supervisor-memory
    // outbox record. Count the actual stored records instead of duplicating fixture
    // arithmetic that can drift when chat creation gains additional messages.
    let chats = chat_store
        .list_chats_for_embedding_backfill_page(0, 500)
        .await
        .map_err(|error| format!("count chats for vector backfill: {error}"))?;
    let mut expected_chat_messages = 0usize;
    for chat in chats {
        if let Some(detail) = chat_store
            .get_chat_for_user(chat.workspace_id, chat.id, chat.owner_id)
            .await
            .map_err(|error| format!("count messages for vector backfill: {error}"))?
        {
            expected_chat_messages += detail.messages.len();
        }
    }
    let supervisor_item_count = chat_store
        .list_supervisor_memory_index_items_page(0, 500)
        .await
        .map_err(|error| format!("count supervisor memory backfill items: {error}"))?
        .len();
    let expected_indexed_items = expected_chat_messages + supervisor_item_count;
    let mut neural_indexed = 0usize;
    for _ in 0..8 {
        let pass_indexed = run_vector_backfill_pass(
            &chat_store,
            &memory_store,
            &neural_provider,
            Some(epoch_coordinator.clone()),
            None,
        )
        .await;
        neural_indexed += pass_indexed;
        if pass_indexed == 0 || neural_indexed >= expected_indexed_items {
            break;
        }
    }
    // A successful vector write can be retried when the subsequent epoch-index
    // write or status checkpoint fails. The pass counter records successful
    // attempts, not unique source IDs; exact collection cardinalities are checked
    // below by assert_stats, so retries may legitimately make this counter larger.
    ensure!(
        neural_indexed >= expected_indexed_items,
        "neural backfill indexed {neural_indexed} items after bounded retries, expected at least {expected_indexed_items}"
    );
    let mut lexical_indexed = 0usize;
    for _ in 0..8 {
        let pass_indexed = run_vector_backfill_pass(
            &chat_store,
            &memory_store,
            &lexical_provider,
            Some(epoch_coordinator.clone()),
            None,
        )
        .await;
        lexical_indexed += pass_indexed;
        if pass_indexed == 0 || lexical_indexed >= expected_indexed_items {
            break;
        }
    }
    ensure!(
        lexical_indexed >= expected_indexed_items,
        "lexical backfill indexed {lexical_indexed} items after bounded retries, expected at least {expected_indexed_items}"
    );

    let source_detail = chat_store
        .get_chat_for_user(workspace_id, source_chat, owner_id)
        .await
        .map_err(|error| format!("reload source chat: {error}"))?
        .ok_or_else(|| "source chat disappeared after backfill".to_owned())?;
    ensure!(
        source_detail.messages.len() == 1 && source_detail.messages[0].index_status == "indexed",
        "source message did not reach indexed status"
    );

    let worker = ChatGeometryWorker::with_neural_model_versions(
        backend.clone(),
        [NEURAL_MODEL_VERSION.to_owned()],
    );
    worker
        .ensure_indexes()
        .await
        .map_err(|error| format!("ensure geometry indexes: {error}"))?;
    let processed_partitions = worker
        .process_once()
        .await
        .map_err(|error| format!("process chat geometry: {error}"))?;
    ensure!(
        processed_partitions == 8,
        "geometry processed {processed_partitions} partitions, expected 8"
    );

    let source_key = neural_provider
        .key_for_text("retrieval-source")
        .await
        .map_err(|error| error.to_string())?;
    let neighbor_key = neural_provider
        .key_for_text("retrieval-neighbor")
        .await
        .map_err(|error| error.to_string())?;
    let control_key = neural_provider
        .key_for_text("retrieval-control")
        .await
        .map_err(|error| error.to_string())?;
    let source_neighbor_similarity = cosine_similarity(&source_key.values, &neighbor_key.values)
        .ok_or_else(|| "source-neighbor cosine was undefined".to_owned())?;
    let source_control_similarity = cosine_similarity(&source_key.values, &control_key.values)
        .ok_or_else(|| "source-control cosine was undefined".to_owned())?;
    ensure!(
        source_neighbor_similarity > 0.72,
        "fixture source-neighbor cosine {} did not exceed 0.72",
        source_neighbor_similarity
    );
    ensure!(
        source_control_similarity < 0.72,
        "fixture source-control cosine {} was not below 0.72",
        source_control_similarity
    );

    assert_stats(
        backend,
        workspace_id,
        owner_id,
        NEURAL_MODEL_VERSION,
        true,
        3,
        6,
        NEURAL_DIMENSION as i64,
        "ready",
        "ready",
    )
    .await?;
    assert_stats(
        backend,
        workspace_id,
        owner_id,
        LEXICAL_MEMORY_VECTOR_VERSION,
        false,
        3,
        6,
        64,
        "disabled_for_non_neural_embeddings",
        "disabled_for_non_neural_embeddings",
    )
    .await?;
    assert_stats(
        backend,
        top8_workspace_id,
        owner_id,
        NEURAL_MODEL_VERSION,
        true,
        10,
        20,
        NEURAL_DIMENSION as i64,
        "ready",
        "ready",
    )
    .await?;
    assert_stats(
        backend,
        workspace_id,
        foreign_owner_id,
        NEURAL_MODEL_VERSION,
        true,
        1,
        2,
        NEURAL_DIMENSION as i64,
        "ready",
        "ready",
    )
    .await?;
    assert_stats(
        backend,
        foreign_workspace_id,
        owner_id,
        NEURAL_MODEL_VERSION,
        true,
        1,
        2,
        NEURAL_DIMENSION as i64,
        "ready",
        "ready",
    )
    .await?;

    assert_unit_centroids(
        backend,
        workspace_id,
        owner_id,
        NEURAL_MODEL_VERSION,
        3,
        NEURAL_DIMENSION,
    )
    .await?;
    assert_unit_centroids(
        backend,
        top8_workspace_id,
        owner_id,
        NEURAL_MODEL_VERSION,
        10,
        NEURAL_DIMENSION,
    )
    .await?;
    assert_unit_centroids(
        backend,
        workspace_id,
        owner_id,
        LEXICAL_MEMORY_VECTOR_VERSION,
        3,
        64,
    )
    .await?;

    assert_coordinates(backend, workspace_id, owner_id, NEURAL_MODEL_VERSION, 3).await?;
    assert_coordinates(
        backend,
        top8_workspace_id,
        owner_id,
        NEURAL_MODEL_VERSION,
        10,
    )
    .await?;
    assert_coordinates(
        backend,
        workspace_id,
        owner_id,
        LEXICAL_MEMORY_VECTOR_VERSION,
        0,
    )
    .await?;

    let neural_edges = read_documents(
        backend,
        "chat_edges",
        scope_filter(workspace_id, owner_id, NEURAL_MODEL_VERSION),
    )
    .await?;
    ensure!(
        neural_edges.len() == 1,
        "retrieval partition expected one above-threshold edge, found {}",
        neural_edges.len()
    );
    let edge = &neural_edges[0];
    let edge_source = edge
        .get_str("source_chat_id")
        .map_err(|error| error.to_string())?;
    let edge_target = edge
        .get_str("target_chat_id")
        .map_err(|error| error.to_string())?;
    let source_id = source_chat.to_string();
    let neighbor_id = neighbor_chat.to_string();
    ensure!(
        (edge_source == source_id && edge_target == neighbor_id)
            || (edge_source == neighbor_id && edge_target == source_id),
        "persisted edge does not connect the expected source and neighbor chats"
    );
    let edge_similarity = edge
        .get_f64("similarity")
        .map_err(|error| error.to_string())?;
    ensure!(
        (edge_similarity - source_neighbor_similarity).abs() < 1e-5,
        "persisted edge similarity does not match the controlled fixture"
    );

    let control_edge_filter = doc! {
        "workspace_id": workspace_id.to_string(),
        "owner_id": owner_id.to_string(),
        "model_version": NEURAL_MODEL_VERSION,
        "$or": [
            { "source_chat_id": control_chat.to_string() },
            { "target_chat_id": control_chat.to_string() },
        ],
    };
    ensure!(
        count_documents(backend, "chat_edges", control_edge_filter).await? == 0,
        "below-threshold control chat unexpectedly has an edge"
    );

    let retrieval_clusters =
        cluster_memberships(backend, workspace_id, owner_id, NEURAL_MODEL_VERSION).await?;
    let source_id = source_chat.to_string();
    let neighbor_id = neighbor_chat.to_string();
    let control_id = control_chat.to_string();
    ensure!(
        retrieval_clusters.len() == 2,
        "retrieval partition expected one connected cluster and one singleton"
    );
    ensure!(
        retrieval_clusters.iter().any(|cluster| {
            cluster.len() == 2 && cluster.contains(&source_id) && cluster.contains(&neighbor_id)
        }),
        "source and above-threshold neighbor were not clustered together"
    );
    ensure!(
        retrieval_clusters
            .iter()
            .any(|cluster| cluster.len() == 1 && cluster[0] == control_id),
        "below-threshold control chat was not retained as a singleton cluster"
    );

    let top8_hub_filter = doc! {
        "workspace_id": top8_workspace_id.to_string(),
        "owner_id": owner_id.to_string(),
        "model_version": NEURAL_MODEL_VERSION,
        "$or": [
            { "source_chat_id": top8_hub.to_string() },
            { "target_chat_id": top8_hub.to_string() },
        ],
    };
    let top8_hub_degree = count_documents(backend, "chat_edges", top8_hub_filter).await?;
    ensure!(
        top8_hub_degree == 8,
        "top-8 fixture hub has {top8_hub_degree} persisted neighbors, expected 8"
    );
    let top8_edge_count = count_documents(
        backend,
        "chat_edges",
        scope_filter(top8_workspace_id, owner_id, NEURAL_MODEL_VERSION),
    )
    .await?;
    ensure!(
        top8_edge_count == 44,
        "top-8 fixture expected 44 undirected edges, found {top8_edge_count}"
    );
    let top8_clusters =
        cluster_memberships(backend, top8_workspace_id, owner_id, NEURAL_MODEL_VERSION).await?;
    ensure!(
        top8_clusters.len() == 1 && top8_clusters[0].len() == 10,
        "top-8 fixture did not produce one ten-chat connected component"
    );

    ensure!(
        count_documents(
            backend,
            "chat_edges",
            scope_filter(workspace_id, owner_id, LEXICAL_MEMORY_VECTOR_VERSION),
        )
        .await?
            == 0,
        "lexical vectors unexpectedly created chat geometry edges"
    );
    ensure!(
        count_documents(
            backend,
            "chat_clusters",
            scope_filter(workspace_id, owner_id, LEXICAL_MEMORY_VECTOR_VERSION),
        )
        .await?
            == 0,
        "lexical vectors unexpectedly created chat clusters"
    );
    ensure!(
        count_documents(
            backend,
            "chat_edges",
            scope_filter(workspace_id, foreign_owner_id, NEURAL_MODEL_VERSION),
        )
        .await?
            == 0,
        "foreign-owner partition unexpectedly contains cross-chat edges"
    );
    ensure!(
        count_documents(
            backend,
            "chat_edges",
            scope_filter(foreign_workspace_id, owner_id, NEURAL_MODEL_VERSION),
        )
        .await?
            == 0,
        "foreign-workspace partition unexpectedly contains cross-chat edges"
    );

    let neural_hits = memory_store
        .retrieve_chat_history(
            workspace_id,
            owner_id,
            "retrieval-query",
            4_096,
            &neural_provider,
            None,
            1,
        )
        .await
        .map_err(|error| format!("retrieve neural chat history: {error}"))?;
    let expected_chats = HashSet::from([source_chat, neighbor_chat, control_chat]);
    ensure!(
        neural_hits.len() == 6,
        "neural retrieval returned {} hits; expected three messages and three summaries",
        neural_hits.len()
    );
    ensure!(
        neural_hits
            .iter()
            .all(|hit| hit.workspace_id == workspace_id && expected_chats.contains(&hit.chat_id)),
        "neural retrieval leaked another owner, workspace or model partition"
    );
    ensure!(
        neural_hits
            .iter()
            .filter(|hit| hit.message_id.is_some())
            .count()
            == 3,
        "neural retrieval did not return exactly three original messages"
    );
    ensure!(
        neural_hits
            .iter()
            .filter(|hit| hit.message_id.is_none())
            .count()
            == 3,
        "neural retrieval did not return exactly three indexed chat summaries"
    );

    let ranked = ranked_chat_scores(&neural_hits);
    let neighbor_rank = ranked
        .iter()
        .position(|(chat_id, _)| *chat_id == neighbor_chat)
        .ok_or_else(|| "neighbor chat missing from retrieval ranking".to_owned())?;
    let control_rank = ranked
        .iter()
        .position(|(chat_id, _)| *chat_id == control_chat)
        .ok_or_else(|| "control chat missing from retrieval ranking".to_owned())?;
    let scoring_config =
        QoinScoringConfig::from_environment().map_err(|error| error.to_string())?;
    let geometry_boost_enabled = scoring_config.geometry_neighbour_weight > 0.0
        && scoring_config.geometry_neighbour_max_boost > 0.0;
    if geometry_boost_enabled {
        ensure!(
            neighbor_rank < control_rank,
            "enabled geometry neighbor boost did not move the linked neighbor above the higher-query-score control"
        );
    } else {
        ensure!(
            control_rank < neighbor_rank,
            "zero geometry boost changed the baseline query ranking"
        );
    }

    let lexical_hits = memory_store
        .retrieve_chat_history(
            workspace_id,
            owner_id,
            "retrieval-query",
            4_096,
            &lexical_provider,
            None,
            1,
        )
        .await
        .map_err(|error| format!("retrieve lexical chat history: {error}"))?;
    ensure!(
        lexical_hits.len() == 6
            && lexical_hits.iter().all(
                |hit| hit.workspace_id == workspace_id && expected_chats.contains(&hit.chat_id)
            ),
        "lexical retrieval mixed another workspace, owner or model version"
    );

    let mut scope_config = QoinScoringConfig::default();
    scope_config.geometry_neighbour_weight = 1.0;
    scope_config.geometry_neighbour_max_boost = 1.0;
    scope_config
        .validate()
        .map_err(|error| format!("validate isolated scoring config: {error}"))?;
    let candidate_scores = BTreeMap::from([(source_chat, 0.9)]);
    let scoped_edges = vec![
        GeometryNeighbourEdge {
            workspace_id,
            owner_id,
            model_version: NEURAL_MODEL_VERSION.to_owned(),
            source_chat_id: source_chat,
            target_chat_id: neighbor_chat,
            similarity: source_neighbor_similarity,
        },
        GeometryNeighbourEdge {
            workspace_id,
            owner_id: foreign_owner_id,
            model_version: NEURAL_MODEL_VERSION.to_owned(),
            source_chat_id: source_chat,
            target_chat_id: foreign_owner_chat,
            similarity: 1.0,
        },
        GeometryNeighbourEdge {
            workspace_id: foreign_workspace_id,
            owner_id,
            model_version: NEURAL_MODEL_VERSION.to_owned(),
            source_chat_id: source_chat,
            target_chat_id: foreign_workspace_chat,
            similarity: 1.0,
        },
        GeometryNeighbourEdge {
            workspace_id,
            owner_id,
            model_version: "openai-compatible:fixture-v2".to_owned(),
            source_chat_id: source_chat,
            target_chat_id: control_chat,
            similarity: 1.0,
        },
    ];
    let scoped_boosts = geometry_neighbour_boosts(
        workspace_id,
        owner_id,
        NEURAL_MODEL_VERSION,
        &candidate_scores,
        &scoped_edges,
        &scope_config,
    )
    .map_err(|error| format!("score scoped geometry neighbors: {error}"))?;
    ensure!(
        scoped_boosts.len() == 1 && scoped_boosts.contains_key(&neighbor_chat),
        "geometry scoring leaked a boost across owner, workspace or model-version boundaries"
    );

    let lexical_edge = GeometryNeighbourEdge {
        workspace_id,
        owner_id,
        model_version: LEXICAL_MEMORY_VECTOR_VERSION.to_owned(),
        source_chat_id: source_chat,
        target_chat_id: neighbor_chat,
        similarity: 1.0,
    };
    let lexical_boosts = geometry_neighbour_boosts(
        workspace_id,
        owner_id,
        LEXICAL_MEMORY_VECTOR_VERSION,
        &candidate_scores,
        &[lexical_edge],
        &scope_config,
    )
    .map_err(|error| format!("score lexical geometry edge: {error}"))?;
    ensure!(
        lexical_boosts.is_empty(),
        "lexical feature-hashing vectors unexpectedly received a geometry boost"
    );

    Ok(())
}

#[tokio::test]
async fn live_mongo_chat_index_geometry_and_retrieval_chain() {
    let Some(uri) =
        live_mongo_test_support::mongo_uri("live_mongo_chat_index_geometry_and_retrieval_chain")
    else {
        return;
    };
    let database_name = format!("future_live_mongo_chain_{}", Uuid::new_v4().simple());
    let backend = match MongoBackend::connect(
        &uri,
        &database_name,
        Duration::from_secs(10),
        Duration::from_secs(10),
        20,
    )
    .await
    {
        Ok(backend) => backend,
        Err(error) => panic!("connect live MongoDB chain test: {error}"),
    };

    let result = run_live_chain(&backend).await;
    let drop_result = backend.database().drop(None).await;
    if let Err(error) = drop_result {
        panic!("drop live MongoDB chain test database: {error}");
    }
    if let Err(error) = result {
        panic!("live MongoDB chat-index-geometry-retrieval chain failed: {error}");
    }
}
