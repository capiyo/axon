//! Firebase Cloud Messaging HTTP v1 sender.
//!
//! Credentials are loaded from the server-only FIREBASE_SERVICE_ACCOUNT_JSON
//! environment variable. This module deliberately refuses APNs tokens: iOS
//! must register an FCM token or use a separate APNs provider implementation.

use jsonwebtoken::{encode, Algorithm, EncodingKey, Header};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::{
    sync::Arc,
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use thiserror::Error;
use tokio::sync::Mutex;

const TOKEN_ENDPOINT: &str = "https://oauth2.googleapis.com/token";
const FCM_SCOPE: &str = "https://www.googleapis.com/auth/firebase.messaging";

#[derive(Debug, Error)]
pub enum FirebaseMessagingError {
    #[error("configure FIREBASE_SERVICE_ACCOUNT_JSON or FIREBASE_CLIENT_EMAIL with FIREBASE_PRIVATE_KEY")]
    MissingCredentials,
    #[error("Firebase service account JSON is invalid: {0}")]
    InvalidCredentials(String),
    #[error("Firebase service account private key is invalid: {0}")]
    InvalidPrivateKey(String),
    #[error("Firebase OAuth token request failed: {0}")]
    OAuth(String),
    #[error("Firebase Cloud Messaging request failed: {0}")]
    Delivery(String),
    #[error("Firebase registration token is no longer registered")]
    UnregisteredToken,
    #[error("system clock is before the Unix epoch")]
    Clock,
}

#[derive(Debug, Deserialize)]
struct ServiceAccount {
    project_id: String,
    client_email: String,
    private_key: String,
    token_uri: Option<String>,
}

#[derive(Debug, Serialize)]
struct AssertionClaims<'a> {
    iss: &'a str,
    scope: &'a str,
    aud: &'a str,
    iat: u64,
    exp: u64,
}

#[derive(Debug, Deserialize)]
struct OAuthTokenResponse {
    access_token: String,
    expires_in: u64,
}

#[derive(Debug, Serialize)]
struct FcmRequest<'a> {
    message: FcmMessage<'a>,
}

#[derive(Debug, Serialize)]
struct FcmMessage<'a> {
    token: &'a str,
    notification: FcmNotification<'a>,
    data: &'a std::collections::HashMap<String, String>,
}

#[derive(Debug, Serialize)]
struct FcmNotification<'a> {
    title: &'a str,
    body: &'a str,
}

#[derive(Clone)]
pub struct FirebaseMessagingSender {
    account: Arc<ServiceAccount>,
    key: Arc<EncodingKey>,
    client: Client,
    cached_token: Arc<Mutex<Option<(String, Instant)>>>,
}

impl FirebaseMessagingSender {
    /// Returns None when no service-account secret is configured.
    pub fn from_environment() -> Result<Option<Self>, FirebaseMessagingError> {
        let account: ServiceAccount =
            if let Ok(raw) = std::env::var("FIREBASE_SERVICE_ACCOUNT_JSON") {
                serde_json::from_str(&raw).map_err(|error| {
                    FirebaseMessagingError::InvalidCredentials(error.to_string())
                })?
            } else {
                match (
                    std::env::var("FIREBASE_CLIENT_EMAIL").ok(),
                    std::env::var("FIREBASE_PRIVATE_KEY").ok(),
                ) {
                    (Some(client_email), Some(private_key)) => ServiceAccount {
                        project_id: std::env::var("FIREBASE_PROJECT_ID").unwrap_or_default(),
                        client_email,
                        private_key: private_key.replace("\\n", "\n"),
                        token_uri: std::env::var("FIREBASE_TOKEN_URI").ok(),
                    },
                    (None, None) => return Ok(None),
                    _ => {
                        return Err(FirebaseMessagingError::InvalidCredentials(
                            "FIREBASE_CLIENT_EMAIL and FIREBASE_PRIVATE_KEY must both be set".into(),
                        ));
                    }
                }
            };
        if account.project_id.trim().is_empty() || account.client_email.trim().is_empty() {
            return Err(FirebaseMessagingError::InvalidCredentials(
                "project_id and client_email are required".into(),
            ));
        }
        let key = EncodingKey::from_rsa_pem(account.private_key.as_bytes())
            .map_err(|error| FirebaseMessagingError::InvalidPrivateKey(error.to_string()))?;
        Ok(Some(Self {
            account: Arc::new(account),
            key: Arc::new(key),
            client: Client::new(),
            cached_token: Arc::new(Mutex::new(None)),
        }))
    }

    pub fn project_id(&self) -> &str {
        &self.account.project_id
    }

    async fn access_token(&self) -> Result<String, FirebaseMessagingError> {
        {
            let cached = self.cached_token.lock().await;
            if let Some((token, expiry)) = cached.as_ref() {
                if *expiry > Instant::now() + Duration::from_secs(60) {
                    return Ok(token.clone());
                }
            }
        }

        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| FirebaseMessagingError::Clock)?
            .as_secs();
        let claims = AssertionClaims {
            iss: &self.account.client_email,
            scope: FCM_SCOPE,
            aud: self.account.token_uri.as_deref().unwrap_or(TOKEN_ENDPOINT),
            iat: now,
            exp: now + 3_300,
        };
        let assertion = encode(&Header::new(Algorithm::RS256), &claims, &self.key)
            .map_err(|error| FirebaseMessagingError::OAuth(error.to_string()))?;
        let token_uri = self.account.token_uri.as_deref().unwrap_or(TOKEN_ENDPOINT);
        let response = self
            .client
            .post(token_uri)
            .form(&[
                ("grant_type", "urn:ietf:params:oauth:grant-type:jwt-bearer"),
                ("assertion", assertion.as_str()),
            ])
            .send()
            .await
            .map_err(|error| FirebaseMessagingError::OAuth(error.to_string()))?;
        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            return Err(FirebaseMessagingError::OAuth(format!("{status}: {body}")));
        }
        let token: OAuthTokenResponse = response
            .json()
            .await
            .map_err(|error| FirebaseMessagingError::OAuth(error.to_string()))?;
        let ttl = token.expires_in.saturating_sub(60).max(60);
        *self.cached_token.lock().await = Some((
            token.access_token.clone(),
            Instant::now() + Duration::from_secs(ttl),
        ));
        Ok(token.access_token)
    }

    /// Send a notification to a Firebase registration token on any platform.
    /// The caller must pass an FCM registration token, including for iOS.
    pub async fn send_to_fcm_token(
        &self,
        token: &str,
        platform: &str,
        title: &str,
        body: &str,
        data: &std::collections::HashMap<String, String>,
    ) -> Result<(), FirebaseMessagingError> {
        if !matches!(platform, "android" | "ios" | "web") {
            return Err(FirebaseMessagingError::Delivery(
                "unsupported platform".into(),
            ));
        }
        if token.trim().is_empty() {
            return Err(FirebaseMessagingError::Delivery(
                "empty registration token".into(),
            ));
        }
        let access_token = self.access_token().await?;
        let endpoint = format!(
            "https://fcm.googleapis.com/v1/projects/{}/messages:send",
            self.account.project_id
        );
        let payload = FcmRequest {
            message: FcmMessage {
                token,
                notification: FcmNotification { title, body },
                data,
            },
        };
        let response = self
            .client
            .post(endpoint)
            .bearer_auth(access_token)
            .json(&payload)
            .send()
            .await
            .map_err(|error| FirebaseMessagingError::Delivery(error.to_string()))?;
        if !response.status().is_success() {
            let status = response.status();
            let body = response.text().await.unwrap_or_default();
            if is_unregistered_token_response(&body) {
                return Err(FirebaseMessagingError::UnregisteredToken);
            }
            return Err(FirebaseMessagingError::Delivery(format!(
                "{status}: {body}"
            )));
        }
        Ok(())
    }
}

fn is_unregistered_token_response(body: &str) -> bool {
    let Ok(payload) = serde_json::from_str::<serde_json::Value>(body) else {
        return false;
    };
    payload
        .pointer("/error/details")
        .and_then(serde_json::Value::as_array)
        .is_some_and(|details| {
            details.iter().any(|detail| {
                detail.get("errorCode").and_then(serde_json::Value::as_str) == Some("UNREGISTERED")
            })
        })
}
