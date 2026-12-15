//! Background derivation of workspace-scoped chat geometry.
//!
//! Source vectors in `chat_message_vectors` remain authoritative. Every
//! geometry collection is a disposable projection partitioned by workspace,
//! owner, and exact embedding model version.

use super::math::{cosine_similarity, normalized_centroid, pca_2d_adaptive, GeometryMathError};
use crate::mongo_backend::MongoBackend;
use chrono::Utc;
use futures_util::TryStreamExt;
use mongodb::{
    bson::{doc, Document},
    options::{FindOptions, IndexOptions, ReplaceOptions},
    IndexModel,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet, HashSet, VecDeque},
    sync::Arc,
    time::Duration,
};
use thiserror::Error;

const EDGE_SIMILARITY_THRESHOLD: f64 = 0.72;
const MAX_NEIGHBORS_PER_CHAT: usize = 8;

#[derive(Debug, Error)]
pub enum ChatGeometryError {
    #[error("MongoDB operation failed: {0}")]
    Mongo(#[from] mongodb::error::Error),
    #[error("geometry math failed: {0}")]
    Math(#[from] GeometryMathError),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SourceChatVector {
    workspace_id: String,
    owner_id: String,
    chat_id: String,
    message_id: String,
    model_version: String,
    values: Vec<f32>,
    created_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct PartitionKey {
    workspace_id: String,
    owner_id: String,
    model_version: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ChatCentroidDocument {
    id: String,
    workspace_id: String,
    owner_id: String,
    chat_id: String,
    model_version: String,
    values: Vec<f32>,
    message_count: i64,
    source_digest: String,
    drift: Option<f64>,
    updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ChatCoordinateDocument {
    id: String,
    workspace_id: String,
    owner_id: String,
    chat_id: String,
    model_version: String,
    x: f64,
    y: f64,
    updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct ChatEdgeDocument {
    id: String,
    workspace_id: String,
    owner_id: String,
    model_version: String,
    source_chat_id: String,
    target_chat_id: String,
    similarity: f64,
    updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ChatClusterDocument {
    id: String,
    workspace_id: String,
    owner_id: String,
    model_version: String,
    chat_ids: Vec<String>,
    centroid: Vec<f32>,
    updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct EmbeddingStatsDocument {
    id: String,
    workspace_id: String,
    owner_id: String,
    model_version: String,
    chat_count: i64,
    vector_count: i64,
    dimension: i64,
    neural_eligible: bool,
    coordinate_status: String,
    edge_status: String,
    source_digest: String,
    #[serde(default)]
    geometry_version: i32,
    updated_at: String,
}

/// Global model-space catalog discovered from actual persisted embedding vectors.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct DiscoveredEmbeddingModelDocument {
    model_version: String,
    provider_kind: String,
    model_name: String,
    dimension: i64,
    semantic: bool,
    #[serde(default)]
    discovery_state: String,
    discovery_source: String,
    first_seen_at: String,
    last_seen_at: String,
}

/// Computes disposable geometry from persisted message embeddings.
#[derive(Clone)]
pub struct ChatGeometryWorker {
    backend: MongoBackend,
    neural_model_versions: Arc<HashSet<String>>,
    dense_limit: usize,
}

impl ChatGeometryWorker {
    pub fn from_environment(backend: MongoBackend) -> Self {
        let neural_model_versions = std::env::var("FUTURE_CHAT_GEOMETRY_NEURAL_MODEL_VERSIONS")
            .unwrap_or_default()
            .split(',')
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(ToOwned::to_owned)
            .collect::<HashSet<_>>();
        Self {
            backend,
            neural_model_versions: Arc::new(neural_model_versions),
            dense_limit: super::DEFAULT_DENSE_EIGEN_LIMIT,
        }
    }

    pub fn with_neural_model_versions(
        backend: MongoBackend,
        versions: impl IntoIterator<Item = String>,
    ) -> Self {
        Self {
            backend,
            neural_model_versions: Arc::new(versions.into_iter().collect()),
            dense_limit: super::DEFAULT_DENSE_EIGEN_LIMIT,
        }
    }

    pub async fn ensure_indexes(&self) -> Result<(), ChatGeometryError> {
        // Match the full-rebuild cursor's ordering so MongoDB can stream
        // vectors in partition order without an in-memory blocking sort.
        self.backend
            .collection::<Document>("chat_message_vectors")
            .create_index(
                IndexModel::builder()
                    .keys(doc! {
                        "workspace_id": 1,
                        "owner_id": 1,
                        "model_version": 1,
                        "chat_id": 1,
                        "message_id": 1
                    })
                    .build(),
                None,
            )
            .await?;
        self.backend
            .collection::<Document>("chat_centroids")
            .create_index(
                IndexModel::builder()
                    .keys(doc! {
                        "workspace_id": 1,
                        "owner_id": 1,
                        "model_version": 1,
                        "chat_id": 1
                    })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
                None,
            )
            .await?;
        self.backend
            .collection::<Document>("chat_coords")
            .create_index(
                IndexModel::builder()
                    .keys(doc! {
                        "workspace_id": 1,
                        "owner_id": 1,
                        "model_version": 1,
                        "chat_id": 1
                    })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
                None,
            )
            .await?;
        self.backend
            .collection::<Document>("chat_edges")
            .create_index(
                IndexModel::builder()
                    .keys(doc! {
                        "workspace_id": 1,
                        "owner_id": 1,
                        "model_version": 1,
                        "source_chat_id": 1,
                        "target_chat_id": 1
                    })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
                None,
            )
            .await?;
        self.backend
            .collection::<Document>("chat_clusters")
            .create_index(
                IndexModel::builder()
                    .keys(doc! {
                        "workspace_id": 1,
                        "owner_id": 1,
                        "model_version": 1,
                        "id": 1
                    })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
                None,
            )
            .await?;
        self.backend
            .collection::<Document>("embedding_stats")
            .create_index(
                IndexModel::builder()
                    .keys(doc! {
                        "workspace_id": 1,
                        "owner_id": 1,
                        "model_version": 1
                    })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
                None,
            )
            .await?;
        self.backend
            .collection::<Document>("embedding_model_registry")
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "model_version": 1 })
                    .options(IndexOptions::builder().unique(true).build())
                    .build(),
                None,
            )
            .await?;
        Ok(())
    }

    /// Persist provider-catalog discoveries as candidates. Discovery does not
    /// assert that a model supports embeddings; observed vectors promote it.
    pub async fn register_discovered_models(
        &self,
        provider_kind: &str,
        model_ids: &[String],
    ) -> Result<(), ChatGeometryError> {
        let now = Utc::now().to_rfc3339();
        let collection = self
            .backend
            .collection::<DiscoveredEmbeddingModelDocument>("embedding_model_registry");
        for model_id in model_ids {
            if model_id.trim().is_empty() {
                continue;
            }
            let model_version = format!("{provider_kind}:{model_id}");
            collection
                .update_one(
                    doc! { "model_version": &model_version },
                    doc! {
                        "$setOnInsert": {
                            "model_version": &model_version,
                            "provider_kind": provider_kind,
                            "model_name": model_id,
                            "dimension": 0_i64,
                            "semantic": false,
                            "discovery_state": "discovered_candidate",
                            "discovery_source": "provider_model_catalog",
                            "first_seen_at": &now
                        },
                        "$set": { "last_seen_at": &now }
                    },
                    mongodb::options::UpdateOptions::builder()
                        .upsert(true)
                        .build(),
                )
                .await?;
        }
        Ok(())
    }

    /// One bounded derivation pass. The worker is idempotent and safe to retry.
    pub async fn process_once(&self) -> Result<usize, ChatGeometryError> {
        let mut cursor = self
            .backend
            .collection::<SourceChatVector>("chat_message_vectors")
            .find(
                doc! {},
                FindOptions::builder()
                    .sort(doc! {
                        "workspace_id": 1,
                        "owner_id": 1,
                        "model_version": 1,
                        "chat_id": 1,
                        "message_id": 1
                    })
                    .build(),
            )
            .await?;
        // The source cursor is sorted by the complete partition key. Stream
        // one workspace/owner/model partition at a time instead of retaining
        // every tenant's message vectors in memory during a full rebuild.
        let mut seen_partitions = BTreeSet::new();
        let mut active_partition: Option<PartitionKey> = None;
        let mut active_chats: BTreeMap<String, Vec<SourceChatVector>> = BTreeMap::new();
        let mut processed = 0usize;

        while let Some(vector) = cursor.try_next().await? {
            let key = PartitionKey {
                workspace_id: vector.workspace_id.clone(),
                owner_id: vector.owner_id.clone(),
                model_version: vector.model_version.clone(),
            };
            if active_partition
                .as_ref()
                .is_some_and(|active| active != &key)
            {
                if let Some(completed) = active_partition.take() {
                    self.process_partition(&completed, std::mem::take(&mut active_chats))
                        .await?;
                    seen_partitions.insert(completed);
                    processed += 1;
                }
            }
            if active_partition.is_none() {
                active_partition = Some(key.clone());
            }
            active_chats
                .entry(vector.chat_id.clone())
                .or_default()
                .push(vector);
        }

        if let Some(completed) = active_partition {
            self.process_partition(&completed, active_chats).await?;
            seen_partitions.insert(completed);
            processed += 1;
        }
        drop(cursor);
        self.prune_missing_partitions(&seen_partitions).await?;
        Ok(processed)
    }

    pub async fn run(self) {
        loop {
            match self.process_once().await {
                Ok(partitions) => tracing::info!(partitions, "chat geometry derivation pass completed"),
                Err(error) => tracing::error!(%error, "chat geometry derivation pass failed"),
            }
            tokio::time::sleep(Duration::from_secs(300)).await;
        }
    }

    /// Run the same idempotent pass while reporting health only after the
    /// MongoDB-backed derivation and pruning operation has completed.
    pub async fn run_with_health(self, health: crate::worker_health::WorkerHealthRegistry) {
        const NAME: &str = "chat_geometry";
        loop {
            match self.process_once().await {
                Ok(partitions) => {
                    health.mark_success(NAME);
                    tracing::info!(partitions, "chat geometry derivation pass completed");
                }
                Err(error) => {
                    health.mark_failure(NAME, error.to_string());
                    tracing::error!(%error, "chat geometry derivation pass failed");
                }
            }
            tokio::time::sleep(Duration::from_secs(300)).await;
        }
    }

    /// Remove derived topology for model/workspace partitions whose source
    /// vectors have all disappeared. A failed source scan never reaches here.
    async fn prune_missing_partitions(
        &self,
        seen_partitions: &BTreeSet<PartitionKey>,
    ) -> Result<(), ChatGeometryError> {
        let mut cursor = self
            .backend
            .collection::<EmbeddingStatsDocument>("embedding_stats")
            .find(doc! {}, None)
            .await?;
        let mut stale_partitions = Vec::new();
        while let Some(stats) = cursor.try_next().await? {
            let partition = PartitionKey {
                workspace_id: stats.workspace_id,
                owner_id: stats.owner_id,
                model_version: stats.model_version,
            };
            if !seen_partitions.contains(&partition) {
                stale_partitions.push(partition);
            }
        }
        drop(cursor);
        for partition in stale_partitions {
            let filter = partition_filter(&partition);
            for collection_name in [
                "chat_centroids",
                "chat_coords",
                "chat_edges",
                "chat_clusters",
                "embedding_stats",
            ] {
                self.backend
                    .collection::<Document>(collection_name)
                    .delete_many(filter.clone(), None)
                    .await?;
            }
        }
        Ok(())
    }

    async fn process_partition(
        &self,
        partition: &PartitionKey,
        source_chats: BTreeMap<String, Vec<SourceChatVector>>,
    ) -> Result<(), ChatGeometryError> {
        let scope = partition_filter(partition);
        let now = Utc::now().to_rfc3339();
        let neural_eligible =
            is_neural_model_version(&partition.model_version, &self.neural_model_versions);
        let source_digest = digest_partition(&source_chats);
        let stats_collection = self
            .backend
            .collection::<EmbeddingStatsDocument>("embedding_stats");
        let model_registry_collection = self
            .backend
            .collection::<DiscoveredEmbeddingModelDocument>("embedding_model_registry");
        let model_is_registered = model_registry_collection
            .find_one(doc! { "model_version": &partition.model_version }, None)
            .await?
            .is_some_and(|model| {
                model.discovery_state == "observed_vectors" && model.semantic == neural_eligible
            });
        if let Some(existing) = stats_collection.find_one(scope.clone(), None).await? {
            if existing.source_digest == source_digest
                && existing.neural_eligible == neural_eligible
                && existing.geometry_version == 2
                && model_is_registered
            {
                return Ok(());
            }
        }

        let mut chat_ids = Vec::new();
        let mut centroids = Vec::new();
        let mut vector_count = 0_i64;
        let mut dimension = 0_i64;
        let centroid_collection = self
            .backend
            .collection::<ChatCentroidDocument>("chat_centroids");

        for (chat_id, vectors) in source_chats {
            let usable = vectors
                .iter()
                .filter(|vector| vector.values.iter().all(|value| value.is_finite()))
                .map(|vector| vector.values.clone())
                .collect::<Vec<_>>();
            if usable.is_empty() || usable.iter().any(|values| values.len() != usable[0].len()) {
                continue;
            }
            let centroid = normalized_centroid(&usable)?;
            let centroid_dimension = centroid.len() as i64;
            if dimension != 0 && centroid_dimension != dimension {
                tracing::warn!(
                    chat_id,
                    expected_dimension = dimension,
                    observed_dimension = centroid_dimension,
                    "chat vectors with inconsistent model dimensions excluded from topology"
                );
                continue;
            }
            dimension = centroid_dimension;
            vector_count += usable.len() as i64;
            let source_digest = digest_vectors(&vectors);
            let id = geometry_id(partition, &chat_id);
            let previous = centroid_collection
                .find_one(
                    doc! {
                        "workspace_id": &partition.workspace_id,
                        "owner_id": &partition.owner_id,
                        "model_version": &partition.model_version,
                        "chat_id": &chat_id
                    },
                    None,
                )
                .await?;
            let drift = previous
                .and_then(|document| cosine_similarity(&document.values, &centroid))
                .map(|similarity| 1.0 - similarity);
            let document = ChatCentroidDocument {
                id,
                workspace_id: partition.workspace_id.clone(),
                owner_id: partition.owner_id.clone(),
                chat_id: chat_id.clone(),
                model_version: partition.model_version.clone(),
                values: centroid.clone(),
                message_count: usable.len() as i64,
                source_digest,
                drift,
                updated_at: now.clone(),
            };
            centroid_collection
                .replace_one(
                    doc! {
                        "workspace_id": &partition.workspace_id,
                        "owner_id": &partition.owner_id,
                        "model_version": &partition.model_version,
                        "chat_id": &chat_id
                    },
                    document,
                    ReplaceOptions::builder().upsert(true).build(),
                )
                .await?;
            chat_ids.push(chat_id);
            centroids.push(centroid);
        }

        centroid_collection
            .delete_many(
                doc! {
                    "workspace_id": &partition.workspace_id,
                    "owner_id": &partition.owner_id,
                    "model_version": &partition.model_version,
                    "chat_id": { "$nin": &chat_ids }
                },
                None,
            )
            .await?;

        // Remove derived centroids for chats whose source vectors were deleted
        // or became invalid. Without this reconciliation, old chats would
        // remain visible in topology after their final message vector vanished.
        let stale_centroid_filter = if chat_ids.is_empty() {
            scope.clone()
        } else {
            let mut filter = scope.clone();
            filter.insert("chat_id", doc! { "$nin": &chat_ids });
            filter
        };
        centroid_collection
            .delete_many(stale_centroid_filter, None)
            .await?;

        let chat_count = chat_ids.len();
        let mut coordinate_status = "disabled_for_non_neural_embeddings".to_owned();
        let mut edge_status = "disabled_for_non_neural_embeddings".to_owned();

        self.backend
            .collection::<Document>("chat_coords")
            .delete_many(scope.clone(), None)
            .await?;
        self.backend
            .collection::<Document>("chat_edges")
            .delete_many(scope.clone(), None)
            .await?;
        self.backend
            .collection::<Document>("chat_clusters")
            .delete_many(scope.clone(), None)
            .await?;

        if neural_eligible && chat_count > 0 {
            let coordinates = pca_2d_adaptive(&centroids, self.dense_limit)?;
            let coordinate_collection = self
                .backend
                .collection::<ChatCoordinateDocument>("chat_coords");
            for (chat_id, [x, y]) in chat_ids.iter().zip(coordinates) {
                coordinate_collection
                    .replace_one(
                        doc! {
                            "workspace_id": &partition.workspace_id,
                            "owner_id": &partition.owner_id,
                            "model_version": &partition.model_version,
                            "chat_id": chat_id
                        },
                        ChatCoordinateDocument {
                            id: geometry_id(partition, chat_id),
                            workspace_id: partition.workspace_id.clone(),
                            owner_id: partition.owner_id.clone(),
                            chat_id: chat_id.clone(),
                            model_version: partition.model_version.clone(),
                            x,
                            y,
                            updated_at: now.clone(),
                        },
                        ReplaceOptions::builder().upsert(true).build(),
                    )
                    .await?;
            }
            coordinate_status = "ready".to_owned();

            let (edges, components) = build_graph(partition, &chat_ids, &centroids, &now);
            let edge_collection = self.backend.collection::<ChatEdgeDocument>("chat_edges");
            if !edges.is_empty() {
                edge_collection.insert_many(edges, None).await?;
            }
            let cluster_collection = self
                .backend
                .collection::<ChatClusterDocument>("chat_clusters");
            if !components.is_empty() {
                let documents = components
                    .into_iter()
                    .map(|component| {
                        let indexes = component.iter().copied().collect::<Vec<_>>();
                        let component_ids = indexes
                            .iter()
                            .map(|index| chat_ids[*index].clone())
                            .collect::<Vec<_>>();
                        let component_vectors = indexes
                            .iter()
                            .map(|index| centroids[*index].clone())
                            .collect::<Vec<_>>();
                        ChatClusterDocument {
                            id: cluster_id(partition, &component_ids),
                            workspace_id: partition.workspace_id.clone(),
                            owner_id: partition.owner_id.clone(),
                            model_version: partition.model_version.clone(),
                            chat_ids: component_ids,
                            centroid: normalized_centroid(&component_vectors).unwrap_or_default(),
                            updated_at: now.clone(),
                        }
                    })
                    .collect::<Vec<_>>();
                cluster_collection.insert_many(documents, None).await?;
            }
            edge_status = "ready".to_owned();
        }

        let (provider_kind, model_name) = model_identity(&partition.model_version);
        model_registry_collection
            .update_one(
                doc! { "model_version": &partition.model_version },
                doc! {
                    "$setOnInsert": {
                        "model_version": &partition.model_version,
                        "provider_kind": provider_kind,
                        "model_name": model_name,
                        "discovery_source": "persisted_chat_vectors",
                        "first_seen_at": &now
                    },
                    "$set": {
                        "dimension": dimension,
                        "semantic": neural_eligible,
                        "discovery_state": "observed_vectors",
                        "last_seen_at": &now
                    }
                },
                mongodb::options::UpdateOptions::builder()
                    .upsert(true)
                    .build(),
            )
            .await?;

        stats_collection
            .replace_one(
                doc! {
                    "workspace_id": &partition.workspace_id,
                    "owner_id": &partition.owner_id,
                    "model_version": &partition.model_version
                },
                EmbeddingStatsDocument {
                    id: format!(
                        "{}:{}:{}",
                        partition.workspace_id, partition.owner_id, partition.model_version
                    ),
                    workspace_id: partition.workspace_id.clone(),
                    owner_id: partition.owner_id.clone(),
                    model_version: partition.model_version.clone(),
                    chat_count: chat_count as i64,
                    vector_count,
                    dimension,
                    neural_eligible,
                    coordinate_status,
                    edge_status,
                    source_digest,
                    geometry_version: 2,
                    updated_at: now,
                },
                ReplaceOptions::builder().upsert(true).build(),
            )
            .await?;
        Ok(())
    }
}

/// OpenAI-compatible versions are automatically recognized as semantic spaces.
/// Custom provider namespaces require an exact opt-in version allowlist.
fn is_neural_model_version(model_version: &str, allowlist: &HashSet<String>) -> bool {
    let excluded = model_version == crate::memory_vector_provider::LEXICAL_MEMORY_VECTOR_VERSION
        || model_version.starts_with("lexical:")
        || model_version.starts_with("qoin-algorithm-memory-");
    !excluded
        && (model_version.starts_with("openai-compatible:") || allowlist.contains(model_version))
}

fn model_identity(model_version: &str) -> (&str, &str) {
    model_version
        .split_once(':')
        .map(|(provider, model)| (provider, model))
        .unwrap_or(("custom", model_version))
}

fn partition_filter(partition: &PartitionKey) -> Document {
    doc! {
        "workspace_id": &partition.workspace_id,
        "owner_id": &partition.owner_id,
        "model_version": &partition.model_version
    }
}

fn geometry_id(partition: &PartitionKey, chat_id: &str) -> String {
    format!(
        "{}:{}:{}:{}",
        partition.workspace_id, partition.owner_id, partition.model_version, chat_id
    )
}

fn digest_partition(chats: &BTreeMap<String, Vec<SourceChatVector>>) -> String {
    let mut hasher = Sha256::new();
    for (chat_id, vectors) in chats {
        hasher.update(chat_id.as_bytes());
        hasher.update(digest_vectors(vectors).as_bytes());
    }
    format!("{:x}", hasher.finalize())
}

fn digest_vectors(vectors: &[SourceChatVector]) -> String {
    let mut sorted = vectors.iter().collect::<Vec<_>>();
    sorted.sort_by(|left, right| left.message_id.cmp(&right.message_id));
    let mut hasher = Sha256::new();
    for vector in sorted {
        hasher.update(vector.message_id.as_bytes());
        hasher.update(vector.created_at.as_bytes());
        for value in &vector.values {
            hasher.update(value.to_le_bytes());
        }
    }
    format!("{:x}", hasher.finalize())
}

fn cluster_id(partition: &PartitionKey, chat_ids: &[String]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(partition.workspace_id.as_bytes());
    hasher.update(partition.owner_id.as_bytes());
    hasher.update(partition.model_version.as_bytes());
    for chat_id in chat_ids {
        hasher.update(chat_id.as_bytes());
    }
    format!("{:x}", hasher.finalize())
}

/// Exact pair generation for small spaces; deterministic random-hyperplane
/// LSH for larger spaces. Similarity is still checked exactly before an edge
/// is emitted. Oversized buckets use bounded local windows to cap work.
fn graph_candidate_pairs(centroids: &[Vec<f32>]) -> BTreeSet<(usize, usize)> {
    const EXACT_LIMIT: usize = 512;
    const TABLES: u8 = 8;
    const BITS: u32 = 12;
    const MAX_BUCKET: usize = 256;
    const OVERSIZED_WINDOW: usize = 64;

    let count = centroids.len();
    let mut pairs = BTreeSet::new();
    if count <= EXACT_LIMIT {
        for left in 0..count {
            for right in (left + 1)..count {
                pairs.insert((left, right));
            }
        }
        return pairs;
    }

    let mut buckets: BTreeMap<(u8, u16), Vec<usize>> = BTreeMap::new();
    for (index, vector) in centroids.iter().enumerate() {
        for table in 0..TABLES {
            let mut signature = 0_u16;
            for bit in 0..BITS {
                let mut projection = 0.0_f64;
                // Sparse hyperplanes keep signature generation linear with a
                // small fixed constant even for high-dimensional embeddings.
                for sample in 0..64_u64 {
                    let seed = ((table as u64) << 56) ^ ((bit as u64) << 48) ^ sample;
                    let random = splitmix64(seed);
                    let dimension = (random as usize) % vector.len();
                    projection +=
                        f64::from(vector[dimension]) * if random >> 63 == 0 { 1.0 } else { -1.0 };
                }
                if projection >= 0.0 {
                    signature |= 1_u16 << bit;
                }
            }
            buckets.entry((table, signature)).or_default().push(index);
        }
    }

    for indexes in buckets.values() {
        if indexes.len() <= MAX_BUCKET {
            for left in 0..indexes.len() {
                for right in (left + 1)..indexes.len() {
                    pairs.insert((indexes[left], indexes[right]));
                }
            }
        } else {
            for position in 0..indexes.len() {
                let source = indexes[position];
                for offset in 1..=OVERSIZED_WINDOW {
                    let target = indexes[(position + offset) % indexes.len()];
                    if source != target {
                        pairs.insert((source.min(target), source.max(target)));
                    }
                }
            }
        }
    }
    pairs
}

fn splitmix64(mut value: u64) -> u64 {
    value = value.wrapping_add(0x9e3779b97f4a7c15);
    value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
    value ^ (value >> 31)
}

fn build_graph(
    partition: &PartitionKey,
    chat_ids: &[String],
    centroids: &[Vec<f32>],
    now: &str,
) -> (Vec<ChatEdgeDocument>, Vec<Vec<usize>>) {
    let mut candidates: Vec<Vec<(usize, f64)>> = vec![Vec::new(); chat_ids.len()];
    for (left, right) in graph_candidate_pairs(centroids) {
        let Some(similarity) = cosine_similarity(&centroids[left], &centroids[right]) else {
            continue;
        };
        if similarity >= EDGE_SIMILARITY_THRESHOLD {
            candidates[left].push((right, similarity));
            candidates[right].push((left, similarity));
        }
    }
    for neighbors in &mut candidates {
        neighbors.sort_by(|left, right| {
            right
                .1
                .total_cmp(&left.1)
                .then_with(|| left.0.cmp(&right.0))
        });
        neighbors.truncate(MAX_NEIGHBORS_PER_CHAT);
    }

    let mut edge_map: BTreeMap<(usize, usize), f64> = BTreeMap::new();
    for (source, neighbors) in candidates.iter().enumerate() {
        for (target, similarity) in neighbors {
            let key = (source.min(*target), source.max(*target));
            edge_map
                .entry(key)
                .and_modify(|existing| *existing = existing.max(*similarity))
                .or_insert(*similarity);
        }
    }
    let edges = edge_map
        .iter()
        .map(|((source, target), similarity)| ChatEdgeDocument {
            id: format!(
                "{}:{}",
                geometry_id(partition, &chat_ids[*source]),
                chat_ids[*target]
            ),
            workspace_id: partition.workspace_id.clone(),
            owner_id: partition.owner_id.clone(),
            model_version: partition.model_version.clone(),
            source_chat_id: chat_ids[*source].clone(),
            target_chat_id: chat_ids[*target].clone(),
            similarity: *similarity,
            updated_at: now.to_owned(),
        })
        .collect::<Vec<_>>();

    // The persisted edge map is undirected, but per-node top-K truncation
    // makes the candidate adjacency lists asymmetric. Build components from
    // the final edge set so cluster membership matches the graph we persist.
    let mut adjacency = vec![Vec::<usize>::new(); chat_ids.len()];
    for (source, target) in edge_map.keys() {
        adjacency[*source].push(*target);
        adjacency[*target].push(*source);
    }

    let mut visited = vec![false; chat_ids.len()];
    let mut components = Vec::new();
    for start in 0..chat_ids.len() {
        if visited[start] {
            continue;
        }
        let mut queue = VecDeque::from([start]);
        let mut component = Vec::new();
        visited[start] = true;
        while let Some(node) = queue.pop_front() {
            component.push(node);
            for neighbor in &adjacency[node] {
                if !visited[*neighbor] {
                    visited[*neighbor] = true;
                    queue.push_back(*neighbor);
                }
            }
        }
        component.sort_unstable();
        components.push(component);
    }
    (edges, components)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn partition() -> PartitionKey {
        PartitionKey {
            workspace_id: "workspace-a".into(),
            owner_id: "owner-a".into(),
            model_version: "neural:test-v1".into(),
        }
    }

    #[test]
    fn lexical_models_are_never_neural_eligible_even_if_allowlisted() {
        let allowlist = HashSet::from([
            crate::memory_vector_provider::LEXICAL_MEMORY_VECTOR_VERSION.to_owned(),
            "qoin-algorithm-memory-v2".to_owned(),
            "neural:approved-v1".to_owned(),
        ]);
        assert!(!is_neural_model_version(
            crate::memory_vector_provider::LEXICAL_MEMORY_VECTOR_VERSION,
            &allowlist
        ));
        assert!(!is_neural_model_version(
            "qoin-algorithm-memory-v2",
            &allowlist
        ));
        assert!(is_neural_model_version("neural:approved-v1", &allowlist));
        assert!(!is_neural_model_version("neural:not-approved", &allowlist));
    }

    #[test]
    fn embedding_model_versions_are_discovered_into_isolated_spaces() {
        assert!(is_neural_model_version(
            "openai-compatible:text-embedding-3-small",
            &HashSet::new()
        ));
        assert!(!is_neural_model_version(
            "local:custom-embedder",
            &HashSet::new()
        ));
        assert!(is_neural_model_version(
            "local:custom-embedder",
            &HashSet::from(["local:custom-embedder".to_owned()])
        ));
        assert_eq!(
            model_identity("openai-compatible:text-embedding-3-small"),
            ("openai-compatible", "text-embedding-3-small")
        );
    }

    #[test]
    fn partition_digest_is_stable_and_changes_with_source_vectors() {
        let first = SourceChatVector {
            workspace_id: "workspace-a".into(),
            owner_id: "owner-a".into(),
            chat_id: "chat-a".into(),
            message_id: "message-a".into(),
            model_version: "neural:test-v1".into(),
            values: vec![0.6, 0.8],
            created_at: "2026-01-01T00:00:00Z".into(),
        };
        let mut chats = BTreeMap::new();
        chats.insert("chat-a".to_owned(), vec![first.clone()]);
        let original = digest_partition(&chats);
        assert_eq!(original, digest_partition(&chats));
        let mut changed = first;
        changed.values = vec![0.8, 0.6];
        chats.insert("chat-a".to_owned(), vec![changed]);
        assert_ne!(original, digest_partition(&chats));
    }

    #[test]
    fn geometry_keys_include_workspace_owner_and_model_version() {
        let key = partition();
        let id = geometry_id(&key, "chat-a");
        assert!(id.contains("workspace-a"));
        assert!(id.contains("owner-a"));
        assert!(id.contains("neural:test-v1"));
        assert!(id.ends_with("chat-a"));
    }

    #[test]
    fn large_graph_candidate_search_is_deterministic_and_bounded() {
        let vectors = (0..2_000)
            .map(|index| {
                let angle = index as f32 * 0.013;
                vec![angle.cos(), angle.sin(), (angle * 0.7).cos()]
            })
            .collect::<Vec<_>>();
        let first = graph_candidate_pairs(&vectors);
        let second = graph_candidate_pairs(&vectors);
        assert_eq!(first, second);
        assert!(first.len() < vectors.len() * 8 * 128);
        assert!(first
            .iter()
            .all(|(left, right)| left < right && *right < vectors.len()));
    }

    #[test]
    fn graph_is_deterministic_and_emits_only_thresholded_neighbors() {
        let key = partition();
        let ids = vec!["a".into(), "b".into(), "c".into()];
        let vectors = vec![vec![1.0, 0.0], vec![0.99, 0.1], vec![0.0, 1.0]];
        let first = build_graph(&key, &ids, &vectors, "2026-01-01T00:00:00Z");
        let second = build_graph(&key, &ids, &vectors, "2026-01-01T00:00:00Z");
        assert_eq!(first.0.len(), 1);
        assert_eq!(first.0[0].source_chat_id, "a");
        assert_eq!(first.0[0].target_chat_id, "b");
        assert_eq!(first.0, second.0);
        assert_eq!(first.1, vec![vec![0, 1], vec![2]]);
    }

    #[test]
    fn graph_scope_is_not_shared_between_partitions() {
        let a = partition();
        let mut b = partition();
        b.workspace_id = "workspace-b".into();
        assert_ne!(geometry_id(&a, "chat-a"), geometry_id(&b, "chat-a"));
    }
}
