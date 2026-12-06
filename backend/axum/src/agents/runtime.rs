//! Server-side agent provider adapter.
//!
//! Credentials may be supplied by environment variables or an in-memory provider
//! configuration. They are never stored in Agent records, returned to clients, or audited.
//! The adapter implements the OpenAI Chat Completions wire format; compatible
//! gateways can be used for hosted or self-managed agents.
use crate::ai_provider::{AiProvider, AiProviderError, AiRequest, AiResponse, AiUsage};
use reqwest::{header, Url};
use serde::Deserialize;
use serde_json::json;
use std::{
    env,
    time::{Duration, Instant},
};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum AgentRuntimeError {
    #[error("agent provider configuration is incomplete for '{0}'")]
    MissingConfiguration(String),
    #[error("invalid agent provider endpoint: {0}")]
    InvalidEndpoint(String),
    #[error("agent provider request failed: {0}")]
    Request(#[from] reqwest::Error),
    #[error("agent provider returned HTTP {0}")]
    HttpStatus(reqwest::StatusCode),
    #[error("agent provider returned no assistant content")]
    EmptyResponse,
    #[error("agent provider response was invalid: {0}")]
    InvalidResponse(String),
    #[error(transparent)]
    Provider(#[from] ProviderError),
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProviderError {
    #[error("provider rate limit reached")]
    RateLimited { retry_after: Option<Duration> },
    #[error("provider request timed out")]
    Timeout,
    #[error("provider credentials were rejected")]
    Unauthorized,
    #[error("provider context limit was exceeded")]
    ContextTooLong,
    #[error("provider server is temporarily unavailable")]
    ServerError,
    #[error("provider response was malformed")]
    Malformed,
    #[error("provider request failed: {0}")]
    Other(String),
}

#[derive(Debug, Clone, Default)]
pub struct RateLimitHeaders {
    pub limit: Option<String>,
    pub remaining: Option<String>,
    pub reset: Option<String>,
    pub retry_after: Option<String>,
}

#[derive(Debug, Clone)]
pub struct AgentExecutionResult {
    pub content: String,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub tokens_estimated: bool,
    pub latency_ms: u64,
    pub rate_limit: Option<RateLimitHeaders>,
}

fn parse_retry_after(headers: &header::HeaderMap) -> Option<Duration> {
    let value = headers.get(header::RETRY_AFTER)?.to_str().ok()?;
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    let retry_at = chrono::DateTime::parse_from_rfc2822(value)
        .ok()?
        .with_timezone(&chrono::Utc);
    let remaining = retry_at.signed_duration_since(chrono::Utc::now());
    remaining.to_std().ok()
}

fn provider_error_for_status(
    status: reqwest::StatusCode,
    headers: &header::HeaderMap,
) -> ProviderError {
    match status.as_u16() {
        401 | 403 => ProviderError::Unauthorized,
        408 => ProviderError::Timeout,
        413 => ProviderError::ContextTooLong,
        429 => ProviderError::RateLimited {
            retry_after: parse_retry_after(headers),
        },
        500..=599 => ProviderError::ServerError,
        code => ProviderError::Other(format!("http_status_{code}")),
    }
}

fn response_header(headers: &header::HeaderMap, name: &str) -> Option<String> {
    headers
        .get(name)
        .and_then(|value| value.to_str().ok())
        .map(str::to_owned)
}

#[derive(Clone)]
pub struct AgentRuntime {
    client: reqwest::Client,
    endpoint: Url,
    api_key: Option<String>,
    model: String,
    provider: String,
    anthropic: bool,
}

impl std::fmt::Debug for AgentRuntime {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("AgentRuntime")
            .field("provider", &self.provider)
            .field("model", &self.model)
            .field("endpoint_host", &self.endpoint.host_str())
            .field("has_api_key", &self.api_key.is_some())
            .field("anthropic", &self.anthropic)
            .finish()
    }
}

#[derive(Debug, Deserialize)]
struct CompletionResponse {
    choices: Vec<CompletionChoice>,
    #[serde(default)]
    usage: Option<CompletionUsage>,
}

#[derive(Debug, Deserialize)]
struct CompletionUsage {
    #[serde(default)]
    prompt_tokens: u64,
    #[serde(default)]
    completion_tokens: u64,
}

#[derive(Debug, Deserialize)]
struct CompletionChoice {
    message: CompletionMessage,
}

#[derive(Debug, Deserialize)]
struct CompletionMessage {
    content: Option<String>,
}

#[derive(Debug, Deserialize)]
struct AnthropicResponse {
    content: Vec<AnthropicContent>,
    #[serde(default)]
    usage: Option<AnthropicUsage>,
}

#[derive(Debug, Deserialize)]
struct AnthropicUsage {
    #[serde(default)]
    input_tokens: u64,
    #[serde(default)]
    output_tokens: u64,
}

#[derive(Debug, Deserialize)]
struct AnthropicContent {
    text: Option<String>,
}

impl AgentRuntime {
    /// Load a provider's credentials from FUTURE_AGENT_<PROVIDER>_*.
    /// Provider names are normalized to uppercase ASCII alphanumeric slugs.
    pub fn from_environment(provider: &str) -> Result<Self, AgentRuntimeError> {
        let slug = provider
            .chars()
            .filter(|character| character.is_ascii_alphanumeric())
            .flat_map(char::to_uppercase)
            .collect::<String>();
        if slug.is_empty() {
            return Err(AgentRuntimeError::MissingConfiguration(provider.into()));
        }
        let prefix = format!("FUTURE_AGENT_{slug}");
        let base_url = env::var(format!("{prefix}_BASE_URL"))
            .map_err(|_| AgentRuntimeError::MissingConfiguration(provider.into()))?;
        let api_key = env::var(format!("{prefix}_API_KEY"))
            .map_err(|_| AgentRuntimeError::MissingConfiguration(provider.into()))?;
        let model = env::var(format!("{prefix}_MODEL"))
            .map_err(|_| AgentRuntimeError::MissingConfiguration(provider.into()))?;
        if api_key.trim().is_empty() || model.trim().is_empty() {
            return Err(AgentRuntimeError::MissingConfiguration(provider.into()));
        }

        let anthropic = provider.to_ascii_lowercase().contains("claude")
            || provider.to_ascii_lowercase().contains("anthropic");
        let mut endpoint = Url::parse(&base_url)
            .map_err(|_| AgentRuntimeError::InvalidEndpoint("invalid provider URL".into()))?;
        if !matches!(endpoint.scheme(), "https" | "http") || endpoint.host_str().is_none() {
            return Err(AgentRuntimeError::InvalidEndpoint(
                "only absolute HTTP(S) endpoints are supported".into(),
            ));
        }
        let path = endpoint.path().trim_end_matches('/').to_owned();
        endpoint.set_path(&format!(
            "{path}/{}",
            if anthropic {
                "messages"
            } else {
                "chat/completions"
            }
        ));
        endpoint.set_query(None);
        endpoint.set_fragment(None);

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(120))
            .build()?;
        Ok(Self {
            client,
            endpoint,
            api_key: Some(api_key),
            model,
            provider: provider.to_owned(),
            anthropic,
        })
    }

    /// Build a runtime from an already parsed, in-memory provider configuration.
    /// This is used for providers.json credentials; the key is never persisted.
    /// A missing key is supported for local providers such as Ollama.
    pub fn from_credentials(
        provider: &str,
        base_url: &str,
        api_key: Option<String>,
        model: &str,
    ) -> Result<Self, AgentRuntimeError> {
        Self::from_credentials_with_kind(provider, provider, base_url, api_key, model)
    }

    /// Build a runtime using an explicit wire-protocol kind from providers.json.
    pub fn from_credentials_with_kind(
        provider: &str,
        kind: &str,
        base_url: &str,
        api_key: Option<String>,
        model: &str,
    ) -> Result<Self, AgentRuntimeError> {
        if provider.trim().is_empty()
            || model.trim().is_empty()
            || api_key.as_ref().is_some_and(|key| key.trim().is_empty())
        {
            return Err(AgentRuntimeError::MissingConfiguration(provider.into()));
        }
        let mut endpoint = Url::parse(base_url)
            .map_err(|error| AgentRuntimeError::InvalidEndpoint(error.to_string()))?;
        if !matches!(endpoint.scheme(), "https" | "http") || endpoint.host_str().is_none() {
            return Err(AgentRuntimeError::InvalidEndpoint(
                "only absolute HTTP(S) endpoints are supported".into(),
            ));
        }
        let normalized_kind = kind.to_ascii_lowercase();
        let anthropic = normalized_kind.contains("anthropic")
            || normalized_kind.contains("claude")
            || provider.to_ascii_lowercase().contains("anthropic")
            || provider.to_ascii_lowercase().contains("claude");
        let path = endpoint.path().trim_end_matches('/').to_owned();
        endpoint.set_path(&format!(
            "{path}/{}",
            if anthropic {
                "messages"
            } else {
                "chat/completions"
            }
        ));
        endpoint.set_query(None);
        endpoint.set_fragment(None);

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(120))
            .build()?;
        Ok(Self {
            client,
            endpoint,
            api_key,
            model: model.to_owned(),
            provider: provider.to_owned(),
            anthropic,
        })
    }

    /// Build a runtime from an approved registry assignment. The selected
    /// ModelRecord is authoritative for the model name; provider credentials
    /// remain server-side and are resolved from the configured environment.
    pub fn from_registry(
        provider: &crate::model_registry::ModelProvider,
        model: &crate::model_registry::ModelRecord,
    ) -> Result<Self, AgentRuntimeError> {
        let slug = provider
            .name
            .chars()
            .filter(|character| character.is_ascii_alphanumeric())
            .flat_map(char::to_uppercase)
            .collect::<String>();
        if slug.is_empty() {
            return Err(AgentRuntimeError::MissingConfiguration(
                provider.name.clone(),
            ));
        }
        let key_name = provider
            .api_key_env
            .as_deref()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("FUTURE_AGENT_{slug}_API_KEY"));
        if !crate::config::is_future_environment_name(&key_name) {
            return Err(AgentRuntimeError::MissingConfiguration(
                provider.name.clone(),
            ));
        }
        let api_key = env::var(&key_name)
            .map_err(|_| AgentRuntimeError::MissingConfiguration(provider.name.clone()))?;
        if api_key.trim().is_empty() || model.model_name.trim().is_empty() {
            return Err(AgentRuntimeError::MissingConfiguration(
                provider.name.clone(),
            ));
        }

        let anthropic = provider.name.to_ascii_lowercase().contains("claude")
            || provider.name.to_ascii_lowercase().contains("anthropic");
        let mut endpoint = Url::parse(&provider.base_url)
            .map_err(|error| AgentRuntimeError::InvalidEndpoint(error.to_string()))?;
        if !matches!(endpoint.scheme(), "https" | "http") || endpoint.host_str().is_none() {
            return Err(AgentRuntimeError::InvalidEndpoint(
                "only absolute HTTP(S) endpoints are supported".into(),
            ));
        }
        let path = endpoint.path().trim_end_matches('/');
        endpoint.set_path(&format!(
            "{path}/{}",
            if anthropic {
                "messages"
            } else {
                "chat/completions"
            }
        ));
        endpoint.set_query(None);
        endpoint.set_fragment(None);

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(120))
            .build()?;
        Ok(Self {
            client,
            endpoint,
            api_key: Some(api_key),
            model: model.model_name.clone(),
            provider: provider.name.clone(),
            anthropic,
        })
    }

    pub fn provider(&self) -> &str {
        &self.provider
    }

    pub fn model_name(&self) -> &str {
        &self.model
    }

    /// Backwards-compatible content-only execution method.
    pub async fn execute(
        &self,
        system_context: &str,
        objective: &str,
        idempotency_key: &str,
    ) -> Result<String, AgentRuntimeError> {
        self.execute_detailed(system_context, objective, idempotency_key)
            .await
            .map(|result| result.content)
            .map_err(AgentRuntimeError::Provider)
    }

    /// Execute a task and return structured usage, latency and rate-limit metadata.
    pub async fn execute_detailed(
        &self,
        system_context: &str,
        objective: &str,
        idempotency_key: &str,
    ) -> Result<AgentExecutionResult, ProviderError> {
        self.execute_detailed_with_timeout(
            system_context,
            objective,
            idempotency_key,
            Duration::from_secs(120),
        )
        .await
    }

    /// Detailed execution with an explicit request timeout, used by bounded canary probes.
    pub async fn execute_detailed_with_timeout(
        &self,
        system_context: &str,
        objective: &str,
        idempotency_key: &str,
        timeout: Duration,
    ) -> Result<AgentExecutionResult, ProviderError> {
        self.execute_detailed_with_limits(system_context, objective, idempotency_key, timeout, 8192)
            .await
    }

    pub async fn execute_detailed_with_limits(
        &self,
        system_context: &str,
        objective: &str,
        idempotency_key: &str,
        timeout: Duration,
        max_output_tokens: u32,
    ) -> Result<AgentExecutionResult, ProviderError> {
        let max_output_tokens = max_output_tokens.clamp(1, 8192);
        let started = Instant::now();
        let request = self.client.post(self.endpoint.clone()).timeout(timeout);
        let response = if self.anthropic {
            let request = request.header("anthropic-version", "2023-06-01");
            let request = if let Some(api_key) = &self.api_key {
                request.header("x-api-key", api_key)
            } else {
                request
            };
            request
                .header("idempotency-key", idempotency_key)
                .header(header::CONTENT_TYPE, "application/json")
                .json(&json!({
                    "model": self.model,
                    "max_tokens": max_output_tokens,
                    "system": system_context,
                    "messages": [{"role": "user", "content": objective}]
                }))
                .send()
                .await
                .map_err(|error| {
                    if error.is_timeout() {
                        ProviderError::Timeout
                    } else {
                        ProviderError::Other("network request failed".into())
                    }
                })?
        } else {
            let request = if let Some(api_key) = &self.api_key {
                request.header(header::AUTHORIZATION, format!("Bearer {api_key}"))
            } else {
                request
            };
            request
                .header("idempotency-key", idempotency_key)
                .header(header::CONTENT_TYPE, "application/json")
                .json(&json!({
                    "model": self.model,
                    "temperature": 0.2,
                    "messages": [
                        {"role": "system", "content": system_context},
                        {"role": "user", "content": objective}
                    ],
                    "max_tokens": max_output_tokens
                }))
                .send()
                .await
                .map_err(|error| {
                    if error.is_timeout() {
                        ProviderError::Timeout
                    } else {
                        ProviderError::Other("network request failed".into())
                    }
                })?
        };

        let headers = response.headers().clone();
        let rate_limit = RateLimitHeaders {
            limit: response_header(&headers, "x-ratelimit-limit")
                .or_else(|| response_header(&headers, "x-ratelimit-limit-requests"))
                .or_else(|| response_header(&headers, "anthropic-ratelimit-requests-limit")),
            remaining: response_header(&headers, "x-ratelimit-remaining")
                .or_else(|| response_header(&headers, "x-ratelimit-remaining-requests"))
                .or_else(|| response_header(&headers, "anthropic-ratelimit-requests-remaining")),
            reset: response_header(&headers, "x-ratelimit-reset")
                .or_else(|| response_header(&headers, "x-ratelimit-reset-requests"))
                .or_else(|| response_header(&headers, "anthropic-ratelimit-requests-reset")),
            retry_after: response_header(&headers, "retry-after"),
        };
        if !response.status().is_success() {
            return Err(provider_error_for_status(response.status(), &headers));
        }

        let (content, input_tokens, output_tokens, tokens_estimated) = if self.anthropic {
            let body: AnthropicResponse = response
                .json()
                .await
                .map_err(|_| ProviderError::Malformed)?;
            let content = body
                .content
                .into_iter()
                .filter_map(|block| block.text)
                .collect::<Vec<_>>()
                .join("\n")
                .trim()
                .to_owned();
            let (input, output, estimated) = match body.usage {
                Some(usage) => (usage.input_tokens, usage.output_tokens, false),
                None => (
                    ((system_context.chars().count() + objective.chars().count()) as u64 / 4)
                        .max(1),
                    (content.chars().count() as u64 / 4).max(1),
                    true,
                ),
            };
            (content, input, output, estimated)
        } else {
            let body: CompletionResponse = response
                .json()
                .await
                .map_err(|_| ProviderError::Malformed)?;
            let content = body
                .choices
                .into_iter()
                .next()
                .and_then(|choice| choice.message.content)
                .unwrap_or_default()
                .trim()
                .to_owned();
            let (input, output, estimated) = match body.usage {
                Some(usage) => (usage.prompt_tokens, usage.completion_tokens, false),
                None => (
                    ((system_context.chars().count() + objective.chars().count()) as u64 / 4)
                        .max(1),
                    (content.chars().count() as u64 / 4).max(1),
                    true,
                ),
            };
            (content, input, output, estimated)
        };

        if content.is_empty() {
            return Err(ProviderError::Malformed);
        }
        Ok(AgentExecutionResult {
            content,
            input_tokens,
            output_tokens,
            tokens_estimated,
            latency_ms: started.elapsed().as_millis().min(u64::MAX as u128) as u64,
            rate_limit: if rate_limit.limit.is_some()
                || rate_limit.remaining.is_some()
                || rate_limit.reset.is_some()
                || rate_limit.retry_after.is_some()
            {
                Some(rate_limit)
            } else {
                None
            },
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn provider_slug_is_safe_and_stable() {
        let slug = "open-ai/gpt-4.1"
            .chars()
            .filter(|character| character.is_ascii_alphanumeric())
            .flat_map(char::to_uppercase)
            .collect::<String>();
        assert_eq!(slug, "OPENAIGPT41");
    }

    #[test]
    fn provider_http_statuses_map_to_structured_errors() {
        let headers = header::HeaderMap::new();
        assert_eq!(
            provider_error_for_status(reqwest::StatusCode::UNAUTHORIZED, &headers),
            ProviderError::Unauthorized
        );
        assert_eq!(
            provider_error_for_status(reqwest::StatusCode::FORBIDDEN, &headers),
            ProviderError::Unauthorized
        );
        assert_eq!(
            provider_error_for_status(reqwest::StatusCode::REQUEST_TIMEOUT, &headers),
            ProviderError::Timeout
        );
        assert_eq!(
            provider_error_for_status(reqwest::StatusCode::PAYLOAD_TOO_LARGE, &headers),
            ProviderError::ContextTooLong
        );
        assert_eq!(
            provider_error_for_status(reqwest::StatusCode::INTERNAL_SERVER_ERROR, &headers),
            ProviderError::ServerError
        );
        assert_eq!(
            provider_error_for_status(reqwest::StatusCode::BAD_REQUEST, &headers),
            ProviderError::Other("http_status_400".into())
        );
    }

    #[test]
    fn rate_limit_error_extracts_retry_after_without_response_body() {
        let mut headers = header::HeaderMap::new();
        headers.insert(header::RETRY_AFTER, header::HeaderValue::from_static("17"));
        assert_eq!(
            provider_error_for_status(reqwest::StatusCode::TOO_MANY_REQUESTS, &headers),
            ProviderError::RateLimited {
                retry_after: Some(Duration::from_secs(17))
            }
        );
    }

    #[test]
    fn completion_response_extracts_assistant_content() {
        let parsed: CompletionResponse = serde_json::from_value(json!({
            "choices": [{"message": {"content": "  completed  "}}]
        }))
        .unwrap();
        assert_eq!(
            parsed.choices[0].message.content.as_deref(),
            Some("  completed  ")
        );
    }

    #[tokio::test]
    async fn openai_compatible_adapter_sends_authenticated_idempotent_request_and_parses_usage() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = Vec::new();
            let mut chunk = [0_u8; 4096];
            loop {
                let read = stream.read(&mut chunk).await.unwrap();
                if read == 0 { break; }
                request.extend_from_slice(&chunk[..read]);
                let Some(header_end) = request.windows(4).position(|window| window == b"\\r\\n\\r\\n") else {
                    continue;
                };
                let headers = String::from_utf8_lossy(&request[..header_end]);
                let content_length = headers.lines()
                    .find_map(|line| line.to_ascii_lowercase().strip_prefix("content-length:").map(|value| value.trim().parse::<usize>().unwrap()))
                    .unwrap_or(0);
                if request.len() >= header_end + 4 + content_length { break; }
            }
            let request_text = String::from_utf8_lossy(&request).to_string();
            assert!(request_text.contains("POST /v1/chat/completions"));
            assert!(request_text.to_ascii_lowercase().contains("authorization: bearer test-secret"));
            assert!(request_text.to_ascii_lowercase().contains("idempotency-key: lifecycle-provider-test"));
            assert!(request_text.contains("fixture-model"));
            let body = json!({
                "choices": [{"message": {"content": "deterministic provider output"}}],
                "usage": {"prompt_tokens": 17, "completion_tokens": 9}
            }).to_string();
            let response = format!(
                "HTTP/1.1 200 OK\\r\\nContent-Type: application/json\\r\\nContent-Length: {}\\r\\nConnection: close\\r\\n\\r\\n{}",
                body.len(), body
            );
            stream.write_all(response.as_bytes()).await.unwrap();
        });

        let runtime = AgentRuntime::from_credentials(
            "deterministic-openai-compatible",
            &format!("http://{address}/v1"),
            Some("test-secret".into()),
            "fixture-model",
        ).unwrap();
        let result = runtime.execute_detailed_with_timeout(
            "system instructions",
            "run deterministic lifecycle step",
            "lifecycle-provider-test",
            Duration::from_secs(3),
        ).await.unwrap();
        server.await.unwrap();
        assert_eq!(result.content, "deterministic provider output");
        assert_eq!(result.input_tokens, 17);
        assert_eq!(result.output_tokens, 9);
        assert!(!result.tokens_estimated);
    }
}

#[async_trait::async_trait]
impl AiProvider for AgentRuntime {
    fn provider_id(&self) -> &str {
        self.provider()
    }
    fn model_id(&self) -> &str {
        self.model_name()
    }

    async fn generate(&self, request: AiRequest) -> Result<AiResponse, AiProviderError> {
        if request.model_name != self.model_name()
            || request.idempotency_key.trim().is_empty()
            || request.system_prompt.trim().is_empty()
            || request.input.trim().is_empty()
            || request.max_output_tokens == 0
        {
            return Err(AiProviderError::Rejected(
                "invalid or mismatched inference request".into(),
            ));
        }
        let result = self
            .execute_detailed_with_limits(
                &request.system_prompt,
                &request.input,
                &request.idempotency_key,
                Duration::from_secs(90),
                request.max_output_tokens,
            )
            .await
            .map_err(|error| match error {
                ProviderError::Timeout => AiProviderError::Timeout,
                ProviderError::RateLimited { retry_after } => AiProviderError::RateLimited {
                    retry_after_seconds: retry_after.map(|duration| duration.as_secs()),
                },
                ProviderError::Unauthorized => AiProviderError::Unauthorized,
                ProviderError::ContextTooLong => AiProviderError::ContextTooLong,
                ProviderError::ServerError | ProviderError::Other(_) => {
                    AiProviderError::Unavailable
                }
                ProviderError::Malformed => AiProviderError::InvalidResponse,
            })?;
        Ok(AiResponse {
            provider_id: self.provider.clone(),
            model_id: self.model.clone(),
            content: result.content,
            usage: AiUsage {
                input_tokens: result.input_tokens,
                output_tokens: result.output_tokens,
                estimated_cost_micros: None,
            },
            latency_ms: result.latency_ms,
            tokens_estimated: result.tokens_estimated,
        })
    }
}
