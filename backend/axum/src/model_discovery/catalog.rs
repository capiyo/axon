#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CatalogModel {
    pub model_name: String,
    #[serde(default)]
    pub abilities: BTreeSet<String>,
    #[serde(default)]
    pub categories: BTreeSet<String>,
    pub context_length: u64,
    #[serde(default)]
    pub typical_latency_ms: u64,
    #[serde(default)]
    pub regions: BTreeSet<String>,
    pub version: Option<String>,
    #[serde(default)]
    pub retired: bool,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CatalogPrice {
    pub model_name: String,
    pub input_cost_per_million: u64,
    pub output_cost_per_million: u64,
}

#[derive(Debug, Error)]
pub enum DiscoveryError {
    #[error("provider has no configured model discovery source")]
    SourceNotConfigured,
    #[error("provider API key environment variable is not configured")]
    MissingCredential,
    #[error("provider API key environment variable must use the FUTURE_ namespace")]
    InvalidCredentialEnvironment,
    #[error("configured catalog source request failed")]
    RequestFailed,
    #[error("configured catalog source returned invalid data")]
    InvalidCatalog,
    #[error("registry storage operation failed")]
    StorageFailed,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DiscoveryReport {
    pub models_seen: usize,
    pub candidates_added: usize,
    pub changes_flagged: usize,
}

#[async_trait]
pub trait ModelCatalogSource: Send + Sync {
    async fn discover(&self, provider: &ModelProvider)
        -> Result<Vec<CatalogModel>, DiscoveryError>;
    async fn prices(&self, provider: &ModelProvider) -> Result<Vec<CatalogPrice>, DiscoveryError>;
}

/// Fetches only explicitly configured JSON endpoints. It does not search or
/// crawl websites. The optional credential is read from server environment.
#[derive(Clone, Default)]
pub struct ConfiguredHttpCatalog {
    client: reqwest::Client,
}

impl ConfiguredHttpCatalog {
    pub fn new() -> Self {
        Self {
            client: reqwest::Client::builder()
                .timeout(Duration::from_secs(20))
                .build()
                .unwrap_or_else(|_| reqwest::Client::new()),
        }
    }

    async fn get_json<T: for<'de> Deserialize<'de>>(
        &self,
        provider: &ModelProvider,
        url: &str,
    ) -> Result<T, DiscoveryError> {
        let mut request = self.client.get(url);
        if let Some(env_name) = &provider.api_key_env {
            if !crate::config::is_future_environment_name(env_name) {
                return Err(DiscoveryError::InvalidCredentialEnvironment);
            }
            let key = std::env::var(env_name).map_err(|_| DiscoveryError::MissingCredential)?;
            request = request.bearer_auth(key);
        }
        let response = request
            .send()
            .await
            .map_err(|_| DiscoveryError::RequestFailed)?;
        if !response.status().is_success() {
            return Err(DiscoveryError::RequestFailed);
        }
        response
            .json::<T>()
            .await
            .map_err(|_| DiscoveryError::InvalidCatalog)
    }
}

impl ConfiguredHttpCatalog {
    /// OpenRouter exposes a public model catalogue. Discovery intentionally
    /// uses the unauthenticated catalogue endpoint; inference credentials are
    /// only needed later when a candidate is qualified or assigned.
    async fn openrouter_catalog(&self) -> Result<Vec<serde_json::Value>, DiscoveryError> {
        let response = self.client
            .get("https://openrouter.ai/api/v1/models")
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await
            .map_err(|_| DiscoveryError::RequestFailed)?;
        if !response.status().is_success() {
            return Err(DiscoveryError::RequestFailed);
        }
        let payload = response.json::<serde_json::Value>()
            .await
            .map_err(|_| DiscoveryError::InvalidCatalog)?;
        payload.get("data")
            .and_then(serde_json::Value::as_array)
            .cloned()
            .ok_or(DiscoveryError::InvalidCatalog)
    }

    fn openrouter_model(item: &serde_json::Value) -> Option<CatalogModel> {
        let model_name = item.get("id")?.as_str()?.trim();
        let context_length = item.get("context_length")?.as_u64()?;
        let architecture = item.get("architecture")?;
        let inputs = architecture.get("input_modalities")?.as_array()?;
        let outputs = architecture.get("output_modalities")?.as_array()?;
        let supports_text_output = outputs.iter().any(|value| value.as_str() == Some("text"));
        if model_name.is_empty() || context_length == 0 || !supports_text_output {
            return None;
        }
        let mut abilities = BTreeSet::from(["text".to_owned(), "chat".to_owned()]);
        if inputs.iter().any(|value| value.as_str() == Some("image")) {
            abilities.insert("vision".to_owned());
        }
        if item.get("supported_parameters")
            .and_then(serde_json::Value::as_array)
            .is_some_and(|parameters| parameters.iter().any(|value| value.as_str() == Some("tools")))
        {
            abilities.insert("tool_calling".to_owned());
        }
        Some(CatalogModel {
            model_name: model_name.to_owned(),
            abilities,
            categories: BTreeSet::from(["general".to_owned()]),
            context_length,
            typical_latency_ms: 0,
            regions: BTreeSet::new(),
            version: None,
            retired: false,
        })
    }

    fn openrouter_price(item: &serde_json::Value) -> Option<CatalogPrice> {
        let model_name = item.get("id")?.as_str()?.trim();
        let pricing = item.get("pricing")?;
        let per_million_micros = |field: &str| -> Option<u64> {
            let value = pricing.get(field)?;
            let dollars_per_token = value.as_str()
                .and_then(|text| text.parse::<f64>().ok())
                .or_else(|| value.as_f64())?;
            if !dollars_per_token.is_finite() || dollars_per_token < 0.0 {
                return None;
            }
            // Registry costs are micro-dollars per million tokens.
            let scaled = dollars_per_token * 1_000_000_000_000.0;
            (scaled <= u64::MAX as f64).then_some(scaled.round() as u64)
        };
        Some(CatalogPrice {
            model_name: model_name.to_owned(),
            input_cost_per_million: per_million_micros("prompt")?,
            output_cost_per_million: per_million_micros("completion")?,
        })
    }
}

#[async_trait]
impl ModelCatalogSource for ConfiguredHttpCatalog {
    async fn discover(
        &self,
        provider: &ModelProvider,
    ) -> Result<Vec<CatalogModel>, DiscoveryError> {
        if provider.name.eq_ignore_ascii_case("openrouter") {
            return Ok(self.openrouter_catalog().await?
                .iter()
                .filter_map(Self::openrouter_model)
                .collect());
        }
        let url = provider
            .model_discovery_url
            .as_deref()
            .ok_or(DiscoveryError::SourceNotConfigured)?;
        self.get_json(provider, url).await
    }

    async fn prices(&self, provider: &ModelProvider) -> Result<Vec<CatalogPrice>, DiscoveryError> {
        if provider.name.eq_ignore_ascii_case("openrouter") {
            return Ok(self.openrouter_catalog().await?
                .iter()
                .filter_map(Self::openrouter_price)
                .collect());
        }
        match provider.pricing_source_url.as_deref() {
            Some(url) => self.get_json(provider, url).await,
            None => Ok(Vec::new()),
        }
    }
}



#[cfg(test)]
mod openrouter_catalog_tests {
    use super::*;

    #[test]
    fn parses_public_text_model_metadata_and_costs() {
        let model = serde_json::json!({
            "id": "example/open-model",
            "context_length": 131072,
            "architecture": {
                "input_modalities": ["text", "image"],
                "output_modalities": ["text"]
            },
            "supported_parameters": ["tools"]
        });
        let parsed = ConfiguredHttpCatalog::openrouter_model(&model).unwrap();
        assert_eq!(parsed.model_name, "example/open-model");
        assert_eq!(parsed.context_length, 131072);
        assert!(parsed.abilities.contains("text"));
        assert!(parsed.abilities.contains("vision"));
        assert!(parsed.abilities.contains("tool_calling"));
        assert!(parsed.categories.contains("general"));

        let priced = serde_json::json!({
            "id": "example/open-model",
            "pricing": {"prompt": "0.000001", "completion": "0.000002"}
        });
        let price = ConfiguredHttpCatalog::openrouter_price(&priced).unwrap();
        assert_eq!(price.input_cost_per_million, 1_000_000);
        assert_eq!(price.output_cost_per_million, 2_000_000);
    }

    #[test]
    fn excludes_models_without_text_output_or_context_metadata() {
        let image_model = serde_json::json!({
            "id": "example/image",
            "context_length": 4096,
            "architecture": {
                "input_modalities": ["text"],
                "output_modalities": ["image"]
            }
        });
        assert!(ConfiguredHttpCatalog::openrouter_model(&image_model).is_none());

        let incomplete = serde_json::json!({
            "id": "example/incomplete",
            "architecture": {
                "input_modalities": ["text"],
                "output_modalities": ["text"]
            }
        });
        assert!(ConfiguredHttpCatalog::openrouter_model(&incomplete).is_none());
    }
}
