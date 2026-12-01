//! Bounded two-tier cache for disposable derived Axon data.
//! MongoDB remains authoritative. Callers must include user/workspace/chat scope
//! and source versions in keys. Cache values never make authorization decisions.

use crate::{
    memory_architecture::QoinVector,
    memory_vector_provider::{
        validate_memory_key, MemoryVectorProvider, MemoryVectorProviderError,
    },
};
use async_trait::async_trait;
use chrono::{DateTime, Duration as ChronoDuration, Utc};
use mongodb::{
    bson::{doc, DateTime as BsonDateTime},
    options::{IndexOptions, ReplaceOptions},
    Collection, IndexModel,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{collections::HashMap, sync::Arc, time::Duration};
use tokio::sync::RwLock;

const COLLECTION: &str = "axon_derived_cache";
const DEFAULT_MAX_ENTRIES: usize = 2_048;
const MAX_VALUE_BYTES: usize = 1_048_576;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CacheDocument {
    #[serde(rename = "_id")]
    id: String,
    namespace: String,
    value: Value,
    expires_at: BsonDateTime,
    created_at: BsonDateTime,
}

#[derive(Debug, Clone)]
struct MemoryEntry {
    namespace: String,
    value: Value,
    expires_at: DateTime<Utc>,
    touched_at: u64,
}

#[derive(Default)]
struct MemoryCache {
    entries: HashMap<String, MemoryEntry>,
    clock: u64,
}

impl MemoryCache {
    fn get(&mut self, key: &str, now: DateTime<Utc>) -> Option<Value> {
        let entry = self.entries.get_mut(key)?;
        if entry.expires_at <= now {
            self.entries.remove(key);
            return None;
        }
        self.clock = self.clock.wrapping_add(1);
        entry.touched_at = self.clock;
        Some(entry.value.clone())
    }

    fn insert(
        &mut self,
        key: String,
        namespace: String,
        value: Value,
        expires_at: DateTime<Utc>,
        max: usize,
    ) {
        self.clock = self.clock.wrapping_add(1);
        self.entries.insert(
            key,
            MemoryEntry {
                namespace,
                value,
                expires_at,
                touched_at: self.clock,
            },
        );
        if self.entries.len() > max {
            if let Some(oldest) = self
                .entries
                .iter()
                .min_by_key(|(_, entry)| entry.touched_at)
                .map(|(key, _)| key.clone())
            {
                self.entries.remove(&oldest);
            }
        }
    }

    fn remove(&mut self, key: &str) {
        self.entries.remove(key);
    }

    fn remove_namespace(&mut self, namespace: &str) {
        self.entries.retain(|_, entry| entry.namespace != namespace);
    }

    fn purge_expired(&mut self, now: DateTime<Utc>) {
        self.entries.retain(|_, entry| entry.expires_at > now);
    }
}

#[derive(Debug, thiserror::Error)]
pub enum CacheError {
    #[error("MongoDB cache operation failed: {0}")]
    Mongo(#[from] mongodb::error::Error),
    #[error("cache value exceeds the one-megabyte limit")]
    ValueTooLarge,
    #[error("cache TTL must be positive")]
    InvalidTtl,
    #[error("cache serialization failed: {0}")]
    Serialization(#[from] serde_json::Error),
}

/// Process-local bounded LRU-like cache backed by expiring MongoDB documents.
#[derive(Clone)]
pub struct CacheLayer {
    memory: Arc<RwLock<MemoryCache>>,
    collection: Collection<CacheDocument>,
    max_entries: usize,
}

impl CacheLayer {
    pub async fn new(backend: &crate::mongo_backend::MongoBackend) -> Result<Self, CacheError> {
        let collection = backend.collection::<CacheDocument>(COLLECTION);
        collection
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "expires_at": 1 })
                    .options(
                        IndexOptions::builder()
                            .expire_after(Some(Duration::from_secs(0)))
                            .name(Some("axon_derived_cache_ttl".to_owned()))
                            .build(),
                    )
                    .build(),
                None,
            )
            .await?;
        collection
            .create_index(
                IndexModel::builder()
                    .keys(doc! { "namespace": 1, "expires_at": 1 })
                    .options(
                        IndexOptions::builder()
                            .name(Some("axon_derived_cache_namespace_expiry".to_owned()))
                            .build(),
                    )
                    .build(),
                None,
            )
            .await?;
        Ok(Self {
            memory: Arc::new(RwLock::new(MemoryCache::default())),
            collection,
            max_entries: DEFAULT_MAX_ENTRIES,
        })
    }

    /// Reads memory first, then MongoDB. Keys must be tenant-scoped by caller.
    pub async fn get(&self, namespace: &str, key: &str) -> Result<Option<Value>, CacheError> {
        let cache_key = Self::cache_key(namespace, key);
        let now = Utc::now();
        if let Some(value) = self.memory.write().await.get(&cache_key, now) {
            return Ok(Some(value));
        }
        let Some(document) = self
            .collection
            .find_one(
                doc! {
                    "_id": &cache_key,
                    "namespace": namespace,
                    "expires_at": { "$gt": BsonDateTime::from_millis(now.timestamp_millis()) },
                },
                None,
            )
            .await?
        else {
            return Ok(None);
        };
        self.memory.write().await.insert(
            cache_key,
            namespace.to_owned(),
            document.value.clone(),
            DateTime::<Utc>::from_timestamp_millis(document.expires_at.timestamp_millis())
                .unwrap_or_else(Utc::now),
            self.max_entries,
        );
        Ok(Some(document.value))
    }

    /// Writes MongoDB first, then publishes into process-local memory.
    pub async fn set(
        &self,
        namespace: &str,
        key: &str,
        value: Value,
        ttl: Duration,
    ) -> Result<(), CacheError> {
        if ttl.is_zero() {
            return Err(CacheError::InvalidTtl);
        }
        if serde_json::to_vec(&value)?.len() > MAX_VALUE_BYTES {
            return Err(CacheError::ValueTooLarge);
        }
        let now = Utc::now();
        let expires_at = now + ChronoDuration::from_std(ttl).map_err(|_| CacheError::InvalidTtl)?;
        let cache_key = Self::cache_key(namespace, key);
        let document = CacheDocument {
            id: cache_key.clone(),
            namespace: namespace.to_owned(),
            value: value.clone(),
            expires_at: BsonDateTime::from_millis(expires_at.timestamp_millis()),
            created_at: BsonDateTime::from_millis(now.timestamp_millis()),
        };
        self.collection
            .replace_one(
                doc! { "_id": &cache_key },
                document,
                ReplaceOptions::builder().upsert(true).build(),
            )
            .await?;
        let mut memory = self.memory.write().await;
        memory.purge_expired(now);
        memory.insert(
            cache_key,
            namespace.to_owned(),
            value,
            expires_at,
            self.max_entries,
        );
        Ok(())
    }

    pub async fn invalidate(&self, namespace: &str, key: &str) -> Result<(), CacheError> {
        let cache_key = Self::cache_key(namespace, key);
        self.memory.write().await.remove(&cache_key);
        self.collection
            .delete_one(doc! { "_id": cache_key, "namespace": namespace }, None)
            .await?;
        Ok(())
    }

    pub async fn invalidate_namespace(&self, namespace: &str) -> Result<(), CacheError> {
        self.collection
            .delete_many(doc! { "namespace": namespace }, None)
            .await?;
        self.memory.write().await.remove_namespace(namespace);
        Ok(())
    }

    fn cache_key(namespace: &str, key: &str) -> String {
        let mut digest = Sha256::new();
        digest.update(namespace.as_bytes());
        digest.update([0]);
        digest.update(key.as_bytes());
        let bytes = digest.finalize();
        let mut output = String::with_capacity(bytes.len() * 2);
        const HEX: &[u8; 16] = b"0123456789abcdef";
        for byte in bytes {
            output.push(HEX[(byte >> 4) as usize] as char);
            output.push(HEX[(byte & 0x0f) as usize] as char);
        }
        output
    }
}

/// Adds shared two-tier caching to any embedding/key provider without changing
/// its vector contract or mixing model versions.
#[derive(Clone)]
pub struct CachingMemoryVectorProvider {
    inner: Arc<dyn MemoryVectorProvider>,
    cache: Arc<CacheLayer>,
    ttl: Duration,
}

impl CachingMemoryVectorProvider {
    pub fn new(inner: Arc<dyn MemoryVectorProvider>, cache: Arc<CacheLayer>) -> Self {
        Self {
            inner,
            cache,
            ttl: Duration::from_secs(365 * 24 * 60 * 60),
        }
    }
}

#[async_trait]
impl MemoryVectorProvider for CachingMemoryVectorProvider {
    fn model_version(&self) -> &str {
        self.inner.model_version()
    }

    async fn key_for_text(&self, text: &str) -> Result<QoinVector, MemoryVectorProviderError> {
        let key = text; // CacheLayer hashes the full scoped key before persistence.
        let namespace = format!("memory-embedding:{}", self.inner.model_version());
        if let Ok(Some(value)) = self.cache.get(&namespace, &key).await {
            if let Ok(vector) = serde_json::from_value::<QoinVector>(value) {
                if validate_memory_key(&vector, self.inner.model_version()).is_ok() {
                    return Ok(vector);
                }
            }
            let _ = self.cache.invalidate(&namespace, &key).await;
        }

        let vector = self.inner.key_for_text(text).await?;
        validate_memory_key(&vector, self.inner.model_version())?;
        if let Ok(value) = serde_json::to_value(&vector) {
            if let Err(cache_error) = self.cache.set(&namespace, &key, value, self.ttl).await {
                tracing::warn!(%cache_error, "memory embedding cache write failed");
            }
        }
        Ok(vector)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn memory_cache_expires_and_evicts_oldest_entries() {
        let mut cache = MemoryCache::default();
        let now = Utc::now();
        cache.insert(
            "a".into(),
            "test".into(),
            serde_json::json!(1),
            now + ChronoDuration::seconds(30),
            1,
        );
        assert_eq!(cache.get("a", now), Some(serde_json::json!(1)));
        cache.insert(
            "b".into(),
            "test".into(),
            serde_json::json!(2),
            now + ChronoDuration::seconds(30),
            1,
        );
        assert_eq!(cache.get("a", now), None);
        assert_eq!(cache.get("b", now), Some(serde_json::json!(2)));
        assert_eq!(cache.get("b", now + ChronoDuration::seconds(31)), None);
    }

    #[test]
    fn cache_keys_are_scoped_and_hashed() {
        assert_ne!(
            CacheLayer::cache_key("workspace-a", "chat-1"),
            CacheLayer::cache_key("workspace-b", "chat-1")
        );
        assert_ne!(
            CacheLayer::cache_key("workspace-a", "chat-1"),
            CacheLayer::cache_key("workspace-a", "chat-2")
        );
        assert!(!CacheLayer::cache_key("workspace-a", "chat-1").contains("chat-1"));
    }
}
