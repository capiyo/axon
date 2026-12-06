//! Validated backend configuration. Secret-bearing values intentionally do not
//! implement a revealing Debug representation.

use std::{env, fmt, time::Duration};
use thiserror::Error;

use crate::{memory_intelligence::QoinScoringConfig, qoin_algorithm::QoinMemoryScoringConfig};

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ConfigError {
    #[error("{0} must be a valid boolean (true or false)")]
    InvalidBoolean(&'static str),
    #[error("{0} must be an integer in the supported range")]
    InvalidInteger(&'static str),
    #[error("{0} must not be empty")]
    EmptyValue(&'static str),
    #[error("FUTURE_MONGODB_URI is required; MongoDB is the only supported backend")]
    MissingMongoUri,
    #[error(
        "AXON_QOIN_MEMORY_SCORING_CONFIG must contain a valid versioned Qoin scoring configuration"
    )]
    InvalidQoinScoringConfig,
}

#[derive(Clone)]
pub struct MongoSettings {
    pub uri: String,
    pub database: String,
    pub collection: String,
    pub connect_timeout: Duration,
    pub server_selection_timeout: Duration,
    pub max_pool_size: u32,
}

impl fmt::Debug for MongoSettings {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("MongoSettings")
            .field("uri", &"[REDACTED]")
            .field("database", &self.database)
            .field("collection", &self.collection)
            .field("connect_timeout", &self.connect_timeout)
            .field("server_selection_timeout", &self.server_selection_timeout)
            .field("max_pool_size", &self.max_pool_size)
            .finish()
    }
}

#[derive(Clone, Debug)]
pub struct BackendConfig {
    pub mongo: Option<MongoSettings>,
    pub qoin_memory_scoring: QoinScoringConfig,
    pub qoin_algorithm_scoring: QoinMemoryScoringConfig,
}

impl BackendConfig {
    pub fn from_env() -> Result<Self, ConfigError> {
        let environment = env::var("FUTURE_ENV").ok().unwrap_or_default();
        // MongoDB is the required persistence backend in every environment.
        let required = mongo_is_required(
            &environment,
            env::var("FUTURE_MEMORY_DOCUMENTS_REQUIRED").ok().as_deref(),
        )?;
        let mongo_uri = env::var("FUTURE_MONGODB_URI").ok();
        let mongo = match mongo_uri {
            Some(uri) => {
                if uri.trim().is_empty() {
                    return Err(ConfigError::EmptyValue("FUTURE_MONGODB_URI"));
                }
                let database = env::var("FUTURE_MONGODB_DATABASE")
                    .ok()
                    .unwrap_or_else(|| "future".to_owned());
                let collection = env::var("FUTURE_MONGODB_COLLECTION")
                    .ok()
                    .unwrap_or_else(|| "memory_documents".to_owned());
                if database.trim().is_empty() {
                    return Err(ConfigError::EmptyValue("FUTURE_MONGODB_DATABASE"));
                }
                if collection.trim().is_empty() {
                    return Err(ConfigError::EmptyValue("FUTURE_MONGODB_COLLECTION"));
                }
                Some(MongoSettings {
                    uri,
                    database,
                    collection,
                    connect_timeout: duration_from_env(
                        "FUTURE_MONGODB_CONNECT_TIMEOUT_MS",
                        10_000,
                    )?,
                    server_selection_timeout: duration_from_env(
                        "FUTURE_MONGODB_SERVER_SELECTION_TIMEOUT_MS",
                        5_000,
                    )?,
                    max_pool_size: integer_from_env("FUTURE_MONGODB_MAX_POOL_SIZE", 20, 1, 500)?,
                })
            }
            None if required => return Err(ConfigError::MissingMongoUri),
            None => None,
        };

        // AXON_QOIN_MEMORY_SCORING_CONFIG is the canonical Qoin algorithm
        // contract. Keep the prior FUTURE_ name as a migration fallback only.
        let scoring_config = env::var(crate::qoin_algorithm::SCORING_CONFIG_ENV)
            .or_else(|_| env::var(crate::qoin_algorithm::LEGACY_SCORING_CONFIG_ENV));
        let (qoin_memory_scoring, qoin_algorithm_scoring) = match scoring_config {
            Ok(serialized) => parse_qoin_memory_configs(&serialized)?,
            Err(_) => (
                QoinScoringConfig::default(),
                QoinMemoryScoringConfig::default(),
            ),
        };

        Ok(Self {
            mongo,
            qoin_memory_scoring,
            qoin_algorithm_scoring,
        })
    }
}

/// Accept only environment-variable names in Future's namespace.
/// This prevents registry records from reviving retired AXON_/FORUM_ settings.
pub fn is_future_environment_name(name: &str) -> bool {
    let Some(suffix) = name.strip_prefix("FUTURE_") else {
        return false;
    };
    !suffix.is_empty()
        && suffix
            .bytes()
            .all(|byte| byte.is_ascii_uppercase() || byte.is_ascii_digit() || byte == b'_')
}

fn parse_bool(name: &'static str, value: &str) -> Result<bool, ConfigError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "true" | "1" | "yes" => Ok(true),
        "false" | "0" | "no" => Ok(false),
        _ => Err(ConfigError::InvalidBoolean(name)),
    }
}

fn mongo_is_required(environment: &str, override_value: Option<&str>) -> Result<bool, ConfigError> {
    if let Some(value) = override_value {
        // Validate the compatibility toggle, but never permit it to disable MongoDB.
        let _ = parse_bool("FUTURE_MEMORY_DOCUMENTS_REQUIRED", value)?;
    }
    let _ = environment;
    Ok(true)
}

fn integer_from_env(
    name: &'static str,
    default: u32,
    minimum: u32,
    maximum: u32,
) -> Result<u32, ConfigError> {
    match env::var(name) {
        Ok(value) => parse_bounded_integer(name, &value, minimum, maximum),
        Err(_) => Ok(default),
    }
}

fn parse_bounded_integer(
    name: &'static str,
    value: &str,
    minimum: u32,
    maximum: u32,
) -> Result<u32, ConfigError> {
    let parsed = value
        .parse::<u32>()
        .map_err(|_| ConfigError::InvalidInteger(name))?;
    if !(minimum..=maximum).contains(&parsed) {
        return Err(ConfigError::InvalidInteger(name));
    }
    Ok(parsed)
}

fn duration_from_env(name: &'static str, default_ms: u64) -> Result<Duration, ConfigError> {
    match env::var(name) {
        Ok(value) => parse_duration_ms(name, &value),
        Err(_) => Ok(Duration::from_millis(default_ms)),
    }
}

fn parse_duration_ms(name: &'static str, value: &str) -> Result<Duration, ConfigError> {
    let millis = value
        .parse::<u64>()
        .map_err(|_| ConfigError::InvalidInteger(name))?;
    if !(100..=120_000).contains(&millis) {
        return Err(ConfigError::InvalidInteger(name));
    }
    Ok(Duration::from_millis(millis))
}

fn parse_qoin_memory_configs(
    serialized: &str,
) -> Result<(QoinScoringConfig, QoinMemoryScoringConfig), ConfigError> {
    let value: serde_json::Value =
        serde_json::from_str(serialized).map_err(|_| ConfigError::InvalidQoinScoringConfig)?;
    if value.get("feature_version").is_some() {
        let algorithm: QoinMemoryScoringConfig =
            serde_json::from_value(value).map_err(|_| ConfigError::InvalidQoinScoringConfig)?;
        algorithm
            .validate()
            .map_err(|_| ConfigError::InvalidQoinScoringConfig)?;
        Ok((QoinScoringConfig::default(), algorithm))
    } else {
        let legacy: QoinScoringConfig =
            serde_json::from_value(value).map_err(|_| ConfigError::InvalidQoinScoringConfig)?;
        legacy
            .validate()
            .map_err(|_| ConfigError::InvalidQoinScoringConfig)?;
        Ok((legacy, QoinMemoryScoringConfig::default()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn canonical_qoin_scoring_environment_name_is_axons_requested_contract() {
        assert_eq!(
            crate::qoin_algorithm::SCORING_CONFIG_ENV,
            "AXON_QOIN_MEMORY_SCORING_CONFIG"
        );
        assert_eq!(
            crate::qoin_algorithm::LEGACY_SCORING_CONFIG_ENV,
            "FUTURE_QOIN_MEMORY_SCORING_CONFIG"
        );
    }

    #[test]
    fn environment_variable_names_must_use_future_namespace() {
        assert!(is_future_environment_name("FUTURE_MONGODB_URI"));
        assert!(is_future_environment_name(
            "FUTURE_AGENT_OPENROUTER_API_KEY"
        ));
        assert!(!is_future_environment_name("AXON_MONGODB_URI"));
        assert!(!is_future_environment_name("FORUM_PORT"));
        assert!(!is_future_environment_name("FUTURE_"));
        assert!(!is_future_environment_name("FUTURE_bad-name"));
    }

    #[test]
    fn boolean_parser_accepts_explicit_values_and_rejects_ambiguity() {
        assert_eq!(parse_bool("FLAG", "true"), Ok(true));
        assert_eq!(parse_bool("FLAG", "NO"), Ok(false));
        assert_eq!(
            parse_bool("FLAG", "sometimes"),
            Err(ConfigError::InvalidBoolean("FLAG"))
        );
    }

    #[test]
    fn mongodb_is_required_in_every_environment_and_cannot_be_disabled() {
        assert_eq!(mongo_is_required("production", Some("false")), Ok(true));
        assert_eq!(mongo_is_required("development", Some("false")), Ok(true));
        assert_eq!(mongo_is_required("test", Some("true")), Ok(true));
        assert!(mongo_is_required("development", Some("sometimes")).is_err());
    }

    #[test]
    fn pool_size_and_timeouts_are_bounded() {
        assert_eq!(parse_bounded_integer("POOL", "24", 1, 500), Ok(24));
        assert!(parse_bounded_integer("POOL", "0", 1, 500).is_err());
        assert!(parse_bounded_integer("POOL", "501", 1, 500).is_err());
        assert_eq!(
            parse_duration_ms("TIMEOUT", "10000"),
            Ok(Duration::from_secs(10))
        );
        assert!(parse_duration_ms("TIMEOUT", "99").is_err());
        assert!(parse_duration_ms("TIMEOUT", "120001").is_err());
    }

    #[test]
    fn custom_qoin_policy_is_validated_before_startup() {
        let legacy = QoinScoringConfig::default();
        let serialized = serde_json::to_string(&legacy).unwrap();
        let (parsed_legacy, default_algorithm) = parse_qoin_memory_configs(&serialized).unwrap();
        assert_eq!(parsed_legacy, legacy);
        assert_eq!(default_algorithm, QoinMemoryScoringConfig::default());

        let algorithm = QoinMemoryScoringConfig::default();
        let serialized = serde_json::to_string(&algorithm).unwrap();
        let (default_legacy, parsed_algorithm) = parse_qoin_memory_configs(&serialized).unwrap();
        assert_eq!(default_legacy, QoinScoringConfig::default());
        assert_eq!(parsed_algorithm, algorithm);
        assert!(parse_qoin_memory_configs("{").is_err());
    }

    #[test]
    fn mongo_debug_output_never_contains_uri_credentials() {
        let settings = MongoSettings {
            uri: "mongodb://secret-user:secret-password@db.example/future".into(),
            database: "future".into(),
            collection: "memory_documents".into(),
            connect_timeout: Duration::from_secs(10),
            server_selection_timeout: Duration::from_secs(5),
            max_pool_size: 20,
        };
        let rendered = format!("{settings:?}");
        assert!(!rendered.contains("secret-user"));
        assert!(!rendered.contains("secret-password"));
        assert!(rendered.contains("[REDACTED]"));
    }
}
