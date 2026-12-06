//! Deterministic memory-key provider used by the QKV document retrieval path.
//!
//! The default implementation is lexical feature hashing, not a neural
//! embedding. A neural provider can implement this trait later without
//! changing the QKV/Qoin ranking pipeline or mixing vector model versions.

use crate::memory_architecture::QoinVector;
use async_trait::async_trait;
use serde::Deserialize;
use std::time::Duration;
use thiserror::Error;

pub const LEXICAL_MEMORY_VECTOR_VERSION: &str = "qoin-algorithm-memory-v1";

#[derive(Debug, Error, PartialEq, Eq)]
pub enum MemoryVectorProviderError {
    #[error("memory query contains no searchable terms")]
    EmptyQuery,
    #[error("configured memory embedding provider is unavailable")]
    ProviderUnavailable,
    #[error("memory embedding provider returned an invalid vector")]
    InvalidVector,
    #[error("memory embedding provider returned an incompatible model version")]
    ModelVersionMismatch,
}

#[async_trait]
pub trait MemoryVectorProvider: Send + Sync {
    fn model_version(&self) -> &str;
    async fn key_for_text(&self, text: &str) -> Result<QoinVector, MemoryVectorProviderError>;
}

pub fn validate_memory_key(
    key: &QoinVector,
    expected_model_version: &str,
) -> Result<(), MemoryVectorProviderError> {
    if key.model_version != expected_model_version {
        return Err(MemoryVectorProviderError::ModelVersionMismatch);
    }
    if key.values.is_empty()
        || key.values.len() > 4096
        || key.values.iter().any(|value| !value.is_finite())
    {
        return Err(MemoryVectorProviderError::InvalidVector);
    }
    let norm = key
        .values
        .iter()
        .map(|value| (*value as f64).powi(2))
        .sum::<f64>()
        .sqrt();
    if !norm.is_finite() || (norm - 1.0).abs() > 1e-4 {
        return Err(MemoryVectorProviderError::InvalidVector);
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
pub struct LexicalMemoryVectorProvider {
    dimension: usize,
}

impl Default for LexicalMemoryVectorProvider {
    fn default() -> Self {
        Self {
            dimension: crate::qoin_algorithm::DEFAULT_EMBEDDING_DIMENSION,
        }
    }
}

impl LexicalMemoryVectorProvider {
    pub fn with_dimension(dimension: usize) -> Result<Self, MemoryVectorProviderError> {
        if dimension == 0 || dimension > 4096 {
            return Err(MemoryVectorProviderError::InvalidVector);
        }
        Ok(Self { dimension })
    }
}

#[async_trait]
impl MemoryVectorProvider for LexicalMemoryVectorProvider {
    fn model_version(&self) -> &str {
        LEXICAL_MEMORY_VECTOR_VERSION
    }

    async fn key_for_text(&self, text: &str) -> Result<QoinVector, MemoryVectorProviderError> {
        let mut values = vec![0.0_f32; self.dimension];
        for token in text
            .split(|character: char| !character.is_alphanumeric())
            .filter(|token| !token.is_empty())
        {
            // FNV-1a is stable across processes and platforms.
            let mut hash = 0xcbf29ce484222325_u64;
            for byte in token.to_lowercase().bytes() {
                hash ^= u64::from(byte);
                hash = hash.wrapping_mul(0x100000001b3);
            }
            let index = (hash as usize) % self.dimension;
            let sign = if (hash >> 8) & 1 == 0 { 1.0 } else { -1.0 };
            values[index] += sign;
        }

        let norm = values
            .iter()
            .map(|value| f64::from(*value) * f64::from(*value))
            .sum::<f64>()
            .sqrt();
        if norm == 0.0 {
            return Err(MemoryVectorProviderError::EmptyQuery);
        }
        for value in &mut values {
            *value = (f64::from(*value) / norm) as f32;
        }

        Ok(QoinVector {
            values,
            model_version: self.model_version().into(),
        })
    }
}

/// OpenAI-compatible semantic embeddings. Configure FUTURE_EMBEDDING_API_KEY,
/// FUTURE_EMBEDDING_BASE_URL (optional), and FUTURE_EMBEDDING_MODEL (optional).
#[derive(Clone)]
pub struct OpenAiCompatibleMemoryVectorProvider {
    client: reqwest::Client,
    endpoint: String,
    api_key: String,
    model: String,
    model_version: String,
}

#[derive(Deserialize)]
struct EmbeddingResponse {
    data: Vec<EmbeddingItem>,
}

#[derive(Deserialize)]
struct EmbeddingItem {
    embedding: Vec<f32>,
}

#[derive(Deserialize)]
struct ModelCatalogResponse {
    data: Option<Vec<ModelCatalogItem>>,
    models: Option<Vec<ModelCatalogItem>>,
}

#[derive(Deserialize)]
struct ModelCatalogItem {
    id: Option<String>,
    name: Option<String>,
}

impl OpenAiCompatibleMemoryVectorProvider {
    pub fn from_environment() -> Result<Option<Self>, MemoryVectorProviderError> {
        let api_key = std::env::var("FUTURE_EMBEDDING_API_KEY").ok();
        let base_url = std::env::var("FUTURE_EMBEDDING_BASE_URL").ok();
        let model = std::env::var("FUTURE_EMBEDDING_MODEL").ok();
        let (api_key, base_url, model) = match (api_key, base_url, model) {
            (None, None, None) => return Ok(None),
            (Some(key), Some(base), Some(model))
                if !key.trim().is_empty()
                    && !base.trim().is_empty()
                    && !model.trim().is_empty() =>
            {
                (key, base, model)
            }
            _ => return Err(MemoryVectorProviderError::ProviderUnavailable),
        };
        let endpoint = format!("{}/embeddings", base_url.trim_end_matches('/'));
        let model_version = format!("openai-compatible:{}", model);
        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|_| MemoryVectorProviderError::ProviderUnavailable)?;
        Ok(Some(Self {
            client,
            endpoint,
            api_key,
            model,
            model_version,
        }))
    }

    /// Discover model identifiers exposed by the configured OpenAI-compatible
    /// provider. Discovery is informational: a model becomes an active vector
    /// space only after it is explicitly configured and produces persisted vectors.
    pub async fn discover_models(&self) -> Result<Vec<String>, MemoryVectorProviderError> {
        let catalog_url = self
            .endpoint
            .strip_suffix("/embeddings")
            .map(|base| format!("{base}/models"))
            .ok_or(MemoryVectorProviderError::ProviderUnavailable)?;
        let response = self
            .client
            .get(catalog_url)
            .bearer_auth(&self.api_key)
            .send()
            .await
            .map_err(|_| MemoryVectorProviderError::ProviderUnavailable)?;
        if !response.status().is_success() {
            return Err(MemoryVectorProviderError::ProviderUnavailable);
        }
        let catalog: ModelCatalogResponse = response
            .json()
            .await
            .map_err(|_| MemoryVectorProviderError::InvalidVector)?;
        let mut models = catalog
            .data
            .or(catalog.models)
            .unwrap_or_default()
            .into_iter()
            .filter_map(|item| item.id.or(item.name))
            .map(|name| name.strip_prefix("models/").unwrap_or(&name).to_owned())
            .filter(|name| !name.trim().is_empty())
            .collect::<Vec<_>>();
        models.sort();
        models.dedup();
        Ok(models)
    }
}

#[async_trait]
impl MemoryVectorProvider for OpenAiCompatibleMemoryVectorProvider {
    fn model_version(&self) -> &str {
        &self.model_version
    }

    async fn key_for_text(&self, text: &str) -> Result<QoinVector, MemoryVectorProviderError> {
        if text.trim().is_empty() {
            return Err(MemoryVectorProviderError::EmptyQuery);
        }
        let response = self
            .client
            .post(&self.endpoint)
            .bearer_auth(&self.api_key)
            .json(&serde_json::json!({
                "model": self.model,
                "input": text,
                "encoding_format": "float"
            }))
            .send()
            .await
            .map_err(|_| MemoryVectorProviderError::ProviderUnavailable)?;
        if !response.status().is_success() {
            return Err(MemoryVectorProviderError::ProviderUnavailable);
        }
        let payload: EmbeddingResponse = response
            .json()
            .await
            .map_err(|_| MemoryVectorProviderError::InvalidVector)?;
        let mut values = payload
            .data
            .into_iter()
            .next()
            .ok_or(MemoryVectorProviderError::InvalidVector)?
            .embedding;
        if values.is_empty() || values.len() > 4096 || values.iter().any(|value| !value.is_finite())
        {
            return Err(MemoryVectorProviderError::InvalidVector);
        }
        let norm = values
            .iter()
            .map(|value| f64::from(*value).powi(2))
            .sum::<f64>()
            .sqrt();
        if !norm.is_finite() || norm <= f64::EPSILON {
            return Err(MemoryVectorProviderError::InvalidVector);
        }
        for value in &mut values {
            *value = (f64::from(*value) / norm) as f32;
        }
        let vector = QoinVector {
            values,
            model_version: self.model_version.clone(),
        };
        validate_memory_key(&vector, self.model_version())?;
        Ok(vector)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn lexical_keys_are_stable_and_normalized() {
        let provider = LexicalMemoryVectorProvider::default();
        let first = provider
            .key_for_text("Axon memory QKV retrieval")
            .await
            .unwrap();
        let second = provider
            .key_for_text("Axon memory QKV retrieval")
            .await
            .unwrap();
        assert_eq!(first.values, second.values);
        assert_eq!(
            first.values.len(),
            crate::qoin_algorithm::DEFAULT_EMBEDDING_DIMENSION
        );
        assert_eq!(first.model_version, LEXICAL_MEMORY_VECTOR_VERSION);
        let norm = first
            .values
            .iter()
            .map(|value| f64::from(*value) * f64::from(*value))
            .sum::<f64>()
            .sqrt();
        assert!((norm - 1.0).abs() < 1e-5);
    }

    #[tokio::test]
    async fn lexical_dimension_is_configurable_for_a_model_version() {
        let provider = LexicalMemoryVectorProvider::with_dimension(128).unwrap();
        let vector = provider
            .key_for_text("configurable memory vector")
            .await
            .unwrap();
        assert_eq!(vector.values.len(), 128);
        assert_eq!(vector.model_version, LEXICAL_MEMORY_VECTOR_VERSION);
        assert!(LexicalMemoryVectorProvider::with_dimension(0).is_err());
    }

    #[tokio::test]
    async fn punctuation_only_text_is_rejected() {
        let provider = LexicalMemoryVectorProvider::default();
        assert_eq!(
            provider.key_for_text("... !!! ---").await.unwrap_err(),
            MemoryVectorProviderError::EmptyQuery
        );
    }

    #[test]
    fn provider_key_validation_checks_version_dimension_and_normalization() {
        let valid = QoinVector {
            values: vec![0.6, 0.8],
            model_version: "test-v1".into(),
        };
        assert!(validate_memory_key(&valid, "test-v1").is_ok());
        assert_eq!(
            validate_memory_key(&valid, "test-v2"),
            Err(MemoryVectorProviderError::ModelVersionMismatch),
        );
        let invalid_norm = QoinVector {
            values: vec![2.0, 0.0],
            model_version: "test-v1".into(),
        };
        assert_eq!(
            validate_memory_key(&invalid_norm, "test-v1"),
            Err(MemoryVectorProviderError::InvalidVector),
        );
    }

    #[tokio::test]
    async fn unrelated_text_produces_different_keys() {
        let provider = LexicalMemoryVectorProvider::default();
        let memory = provider
            .key_for_text("workspace memory document retrieval")
            .await
            .unwrap();
        let market = provider
            .key_for_text("volatility liquidity orderbook futures")
            .await
            .unwrap();
        assert_ne!(memory.values, market.values);
    }
}
