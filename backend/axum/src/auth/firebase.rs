use jsonwebtoken::{decode, decode_header, Algorithm, DecodingKey, Validation};
use serde::Deserialize;
use std::{
    sync::Arc,
    time::{Duration, Instant},
};
use tokio::sync::RwLock;

const FIREBASE_JWKS_URL: &str =
    "https://www.googleapis.com/service_accounts/v1/jwk/securetoken@system.gserviceaccount.com";
const CLOCK_SKEW_SECONDS: u64 = 60;
const JWKS_REFRESH_COOLDOWN: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Deserialize)]
pub struct FirebaseClaims {
    pub iss: String,
    pub aud: String,
    pub sub: String,
    pub exp: u64,
    pub iat: u64,
    pub auth_time: Option<u64>,
    pub user_id: Option<String>,
    pub email: Option<String>,
    pub email_verified: Option<bool>,
    pub name: Option<String>,
    pub picture: Option<String>,
}

#[derive(Debug, Clone)]
pub struct FirebaseIdentity {
    pub uid: String,
    pub project_id: String,
    pub email: Option<String>,
    pub display_name: Option<String>,
    pub avatar_url: Option<String>,
}

#[derive(Debug, thiserror::Error)]
pub enum FirebaseAuthError {
    #[error("missing or malformed bearer token")]
    MissingToken,
    #[error("Firebase project ID is not configured")]
    MissingProject,
    #[error("Firebase signing keys are unavailable")]
    KeyService,
    #[error("token header is invalid")]
    InvalidHeader,
    #[error("token signing key is unknown")]
    UnknownKey,
    #[error("token signature or claims are invalid")]
    InvalidToken,
}

#[derive(Debug, Deserialize)]
struct JwksDocument {
    keys: Vec<Jwk>,
}

#[derive(Debug, Clone, Deserialize)]
struct Jwk {
    kid: String,
    kty: String,
    alg: Option<String>,
    n: String,
    e: String,
}

struct CachedJwks {
    keys: Vec<Jwk>,
    expires_at: Instant,
    refreshed_at: Instant,
}

#[derive(Clone)]
pub struct FirebaseVerifier {
    project_id: Arc<str>,
    client: reqwest::Client,
    cache: Arc<RwLock<Option<CachedJwks>>>,
}

impl FirebaseVerifier {
    pub fn new(project_id: String) -> Result<Self, FirebaseAuthError> {
        if project_id.trim().is_empty() {
            return Err(FirebaseAuthError::MissingProject);
        }

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(5))
            .user_agent("axon-api/firebase-auth")
            .build()
            .map_err(|_| FirebaseAuthError::KeyService)?;

        Ok(Self {
            project_id: Arc::from(project_id),
            client,
            cache: Arc::new(RwLock::new(None)),
        })
    }

    async fn keys(&self, force_refresh: bool) -> Result<Vec<Jwk>, FirebaseAuthError> {
        if let Some(cached) = self.cache.read().await.as_ref() {
            let now = Instant::now();
            if !force_refresh && cached.expires_at > now {
                return Ok(cached.keys.clone());
            }
            if force_refresh && now.duration_since(cached.refreshed_at) < JWKS_REFRESH_COOLDOWN {
                return Ok(cached.keys.clone());
            }
        }

        let response = self
            .client
            .get(FIREBASE_JWKS_URL)
            .send()
            .await
            .map_err(|_| FirebaseAuthError::KeyService)?;
        if !response.status().is_success() {
            return Err(FirebaseAuthError::KeyService);
        }

        let ttl = response
            .headers()
            .get(reqwest::header::CACHE_CONTROL)
            .and_then(|value| value.to_str().ok())
            .and_then(|value| {
                value
                    .split(',')
                    .find_map(|part| part.trim().strip_prefix("max-age="))
            })
            .and_then(|value| value.parse::<u64>().ok())
            .unwrap_or(3600)
            .clamp(60, 86_400);

        let document = response
            .json::<JwksDocument>()
            .await
            .map_err(|_| FirebaseAuthError::KeyService)?;
        let keys: Vec<Jwk> = document
            .keys
            .into_iter()
            .filter(|key| key.kty == "RSA" && key.alg.as_deref().unwrap_or("RS256") == "RS256")
            .collect();
        if keys.is_empty() {
            return Err(FirebaseAuthError::KeyService);
        }

        *self.cache.write().await = Some(CachedJwks {
            keys: keys.clone(),
            expires_at: Instant::now() + Duration::from_secs(ttl),
            refreshed_at: Instant::now(),
        });
        Ok(keys)
    }

    pub async fn verify(&self, token: &str) -> Result<FirebaseIdentity, FirebaseAuthError> {
        if token.is_empty() || token.len() > 16_384 {
            return Err(FirebaseAuthError::MissingToken);
        }

        let header = decode_header(token).map_err(|_| FirebaseAuthError::InvalidHeader)?;
        if header.alg != Algorithm::RS256 {
            return Err(FirebaseAuthError::InvalidHeader);
        }

        let kid = header.kid.ok_or(FirebaseAuthError::InvalidHeader)?;
        let mut keys = self.keys(false).await?;
        let mut key = keys.iter().find(|key| key.kid == kid).cloned();
        if key.is_none() {
            keys = self.keys(true).await?;
            key = keys.iter().find(|key| key.kid == kid).cloned();
        }
        let key = key.ok_or(FirebaseAuthError::UnknownKey)?;
        let decoding_key = DecodingKey::from_rsa_components(&key.n, &key.e)
            .map_err(|_| FirebaseAuthError::InvalidToken)?;

        let issuer = format!("https://securetoken.google.com/{}", self.project_id);
        let mut validation = Validation::new(Algorithm::RS256);
        validation.set_audience(&[self.project_id.as_ref()]);
        validation.set_issuer(&[issuer.as_str()]);
        validation.leeway = CLOCK_SKEW_SECONDS;
        validation.validate_exp = true;
        validation.validate_nbf = true;

        let claims = decode::<FirebaseClaims>(token, &decoding_key, &validation)
            .map_err(|_| FirebaseAuthError::InvalidToken)?
            .claims;

        if claims.sub.is_empty()
            || claims.sub.len() > 128
            || claims
                .user_id
                .as_deref()
                .is_some_and(|uid| uid != claims.sub.as_str())
        {
            return Err(FirebaseAuthError::InvalidToken);
        }

        let email = match (claims.email, claims.email_verified) {
            (Some(email), Some(true)) if !email.trim().is_empty() => Some(email),
            _ => None,
        };

        Ok(FirebaseIdentity {
            uid: claims.sub,
            project_id: self.project_id.to_string(),
            email,
            display_name: claims.name,
            avatar_url: claims.picture,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn verifier_requires_a_project_id() {
        assert!(matches!(
            FirebaseVerifier::new(" ".into()),
            Err(FirebaseAuthError::MissingProject)
        ));
    }

    #[test]
    fn firebase_issuer_is_project_scoped() {
        let project = "funzy-d56d7";
        assert_eq!(
            format!("https://securetoken.google.com/{project}"),
            "https://securetoken.google.com/funzy-d56d7"
        );
    }

    // A fixed test-only RSA key lets this exercise the complete signature,
    // audience, issuer and identity validation path without calling Google.
    const TEST_RSA_PRIVATE_KEY: &str = r#"-----BEGIN RSA PRIVATE KEY-----
MIIEowIBAAKCAQEApXJqOp0T0bWFBtqXIu3rvoO5O2gyZJ4U0BhdG4fJFff0u1mY
ekKV1Abv0vrijunUSrxeLafZ67sKphf+dgSaNL6WX6Xe8NewixBqlHt648gSHsgq
K+oom+hfBV9xpxE90X+bANT8YwRaqkN28tfdYvdTpLuMcYiQ/3ucmJO85zgCBFx0
6ttKrmByrVZUEK5ShxSWzFfO5LDzY1T2o6m0pjOw06k8PohJonIUpVL7QiMZo4jk
Fo+IYDCMomJfq4DyOhOXnE094SaQ7GjWx6uKf3VIiaoemYv5NQ0/fI6qCq+hA2CI
zER9MKSNKdmlQB6CIzzDNpg/IXzz0lGDo/zEZQIDAQABAoIBABbrIxEMil7OBOf+
ptoVWEdTavjyRazPgzWScm9qX242I4ZCco9ZIvU0oss4quK+PIS/1FIBwvvXNLHu
d/b0S0JMNnt4eEonrtKMyx7Xfh4IrI3sD3921/pE9cjCQHWyuzwGr7utRWsYAtE8
OEGKqqXXehRDUMC3eNKTVo2CRbRHwmZqR2hCEIhdY7zjFt52HkcBW5kF1pYic1tW
mQgOpd5136H+OzCkQqkE0J2k+Ywr6Xkir1TsK4G4rSIrfXLRltjcrmuJC4P2/WlA
RvCe7eqmA06s/UxPU5BrtkR8sqGEkEJnF4rkBgCtAgs8p1R66+xjbd07fYu4AOSo
ui71gh8CgYEAz9JS2t0SkUQpCd84qRZfuXTgC6ogIKN22rSuCUAKlbJFnWiEogyH
HO3lOLP5oLT4cMGn8r1VnUjUE13rKnHfJm/Me/TzfF8M1e0mlD23LNNNCL/MKz+H
mrAj/QM6tsbBbuUx3y+kYHnrIRhj0lXWIxV2jG7OntYcTVT+fumfFCcCgYEAy81D
4QOpX5rN/Id7yYeGgkFK/JDB5Hszta7r1YAq3+0ZXzvi2jWhJnctSmlYXIHRYRLT
qYYh3fQtrrGeWBV3ZRtRxfAz0DpAJ4a7sPss2K+rgBNmeW1Qv5XkmgKypsyPjccu
FgV6y2I6K5Xf8m/zV2rY+RPbbPegawdIMdcffpMCgYEAmZzDNZeXM90H4I4o2YL6
OqETQkv792QcZEiNI7U8na3qGxG4h/dun4mQlzsg1xMtWFssgxZEBEBi0fXn77W/
1i9pHG7Q0yuG11G15HlBvlZpaIAssAMDfumXkFskuRlsvUWYeXpDrDQyAoJ+tmhQ
IhqpR+BXxbxJqzeZ7cFNnp0CgYB66JwbQ/4Nrmqz9XFuJNG2FHKIxzRn+vVAiPGp
nNY+ndtDV/aD6vv5Gr6xtb6Ya6I+jQAhqMcb+HrkdDIupSOQUl2KpkZZOggezl67
aX+uXqNrZkfSy157bIalayMa/RtGQe1FUqCvr9mtF4Irz+BNxB5+eL9IhD62zXl4
tWhFCQKBgAlCPtimFykuKU0Y1G97vTC/pJl44YFGea+Wd5ul2SFAKBLhKO0AFoBp
sr0W5nSOSlz+4BKSvHJYYdPTFnKW//FF3YPS8YPJg75YiUa8sc0b65zjzao3PIub
M7MTM1CoTaRdBEceuqcqtZwecPnuyaEU3tmra1yLtfv295NK9KeM
-----END RSA PRIVATE KEY-----"#;

    const TEST_RSA_MODULUS: &str = "pXJqOp0T0bWFBtqXIu3rvoO5O2gyZJ4U0BhdG4fJFff0u1mYekKV1Abv0vrijunUSrxeLafZ67sKphf-dgSaNL6WX6Xe8NewixBqlHt648gSHsgqK-oom-hfBV9xpxE90X-bANT8YwRaqkN28tfdYvdTpLuMcYiQ_3ucmJO85zgCBFx06ttKrmByrVZUEK5ShxSWzFfO5LDzY1T2o6m0pjOw06k8PohJonIUpVL7QiMZo4jkFo-IYDCMomJfq4DyOhOXnE094SaQ7GjWx6uKf3VIiaoemYv5NQ0_fI6qCq-hA2CIzER9MKSNKdmlQB6CIzzDNpg_IXzz0lGDo_zEZQ";

    #[tokio::test]
    async fn verifier_accepts_a_signed_firebase_token_and_rejects_wrong_audience() {
        use jsonwebtoken::{encode, EncodingKey, Header};
        use std::time::SystemTime;

        let project_id = "future-auth-test";
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .expect("system clock must be after the Unix epoch")
            .as_secs();
        let key = Jwk {
            kid: "future-test-key".into(),
            kty: "RSA".into(),
            alg: Some("RS256".into()),
            n: TEST_RSA_MODULUS.into(),
            e: "AQAB".into(),
        };
        let verifier = FirebaseVerifier::new(project_id.into()).unwrap();
        *verifier.cache.write().await = Some(CachedJwks {
            keys: vec![key.clone()],
            expires_at: Instant::now() + Duration::from_secs(3_600),
            refreshed_at: Instant::now(),
        });

        let claims = serde_json::json!({
            "iss": format!("https://securetoken.google.com/{project_id}"),
            "aud": project_id,
            "sub": "firebase-test-user",
            "user_id": "firebase-test-user",
            "exp": now + 600,
            "iat": now,
            "auth_time": now,
            "email": "verified@example.test",
            "email_verified": true,
            "name": "Firebase Test User",
            "picture": "https://example.test/avatar.png"
        });
        let mut header = Header::new(Algorithm::RS256);
        header.kid = Some("future-test-key".into());
        let signing_key = EncodingKey::from_rsa_pem(TEST_RSA_PRIVATE_KEY.as_bytes()).unwrap();
        let token = encode(&header, &claims, &signing_key).unwrap();

        let identity = verifier.verify(&token).await
            .expect("valid signed Firebase identity must be accepted");
        assert_eq!(identity.uid, "firebase-test-user");
        assert_eq!(identity.project_id, project_id);
        assert_eq!(identity.email.as_deref(), Some("verified@example.test"));
        assert_eq!(identity.display_name.as_deref(), Some("Firebase Test User"));

        let wrong_audience_claims = serde_json::json!({
            "iss": format!("https://securetoken.google.com/{project_id}"),
            "aud": "another-firebase-project",
            "sub": "firebase-test-user",
            "exp": now + 600,
            "iat": now
        });
        let wrong_audience_token = encode(&header, &wrong_audience_claims, &signing_key).unwrap();
        assert!(matches!(
            verifier.verify(&wrong_audience_token).await,
            Err(FirebaseAuthError::InvalidToken)
        ), "a correctly signed token for another Firebase project must be rejected");

        let wrong_issuer_verifier = FirebaseVerifier::new("another-firebase-project".into()).unwrap();
        *wrong_issuer_verifier.cache.write().await = Some(CachedJwks {
            keys: vec![key],
            expires_at: Instant::now() + Duration::from_secs(3_600),
            refreshed_at: Instant::now(),
        });
        assert!(matches!(
            wrong_issuer_verifier.verify(&token).await,
            Err(FirebaseAuthError::InvalidToken)
        ), "a correctly signed token from another Firebase issuer must be rejected");
    }
}
