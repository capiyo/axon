use async_trait::async_trait;
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// Logical work performed by a model. This is routing and audit metadata,
/// never a permission grant or user-selectable provider setting.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AiRole {
    Planner,
    Discussion,
    Arbiter,
    Specialist,
    Checker,
    ChecklistWriter,
    Worker,
    Supervisor,
}

/// Provider-neutral request. Credentials, provider headers and endpoint details
/// are owned by the adapter and never enter this value.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiRequest {
    pub role: AiRole,
    pub model_name: String,
    pub idempotency_key: String,
    pub system_prompt: String,
    pub input: String,
    pub max_output_tokens: u32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiUsage {
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub estimated_cost_micros: Option<u64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AiResponse {
    pub provider_id: String,
    pub model_id: String,
    pub content: String,
    pub usage: AiUsage,
    pub latency_ms: u64,
    pub tokens_estimated: bool,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum AiProviderError {
    #[error("provider request timed out")]
    Timeout,
    #[error("provider rate limit reached")]
    RateLimited { retry_after_seconds: Option<u64> },
    #[error("provider credentials were rejected")]
    Unauthorized,
    #[error("provider context limit was exceeded")]
    ContextTooLong,
    #[error("provider is temporarily unavailable")]
    Unavailable,
    #[error("provider returned an invalid response")]
    InvalidResponse,
    #[error("provider rejected the request: {0}")]
    Rejected(String),
}

/// Single provider boundary for supervisor model calls. Implementations must
/// obtain credentials from server-side configuration and never log prompt data.
#[async_trait]
pub trait AiProvider: Send + Sync {
    fn provider_id(&self) -> &str;
    fn model_id(&self) -> &str;

    async fn generate(&self, request: AiRequest) -> Result<AiResponse, AiProviderError>;

    /// Generate a response while forwarding transient text deltas to the caller.
    /// Providers without native streaming retain compatibility and emit one final chunk.
    async fn generate_stream(
        &self,
        request: AiRequest,
        deltas: tokio::sync::mpsc::Sender<String>,
    ) -> Result<AiResponse, AiProviderError> {
        let response = self.generate(request).await?;
        let _ = deltas.send(response.content.clone()).await;
        Ok(response)
    }
}
