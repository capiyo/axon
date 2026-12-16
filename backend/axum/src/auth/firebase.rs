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
MIIEowIBAAKCAQEAr/Eed97dB0E0Stf0mw2p1JntSGvdKsWhCK8Nw3N/hDxc2iJy7XJBr80UHnxnsy2o/TFnNgIDEkdGrLJkxiULbhACAJntef0l8sLjC0nHt8dbuX3lu1DyUElJcPoyxQ0+Q24DmXq4F30H/mvN5PPjCfnDAGX6PRH7T/VEDkWZzg/hDEiDgqFYPUTYJvrXuY5Q/ItkxMa8rzEzqMvSWxfkOBQGrraphKGRk7EHor5BI9UNeFJ47bEsEuwn54gqSx7UswD5HXsYi29FYk2YKORYOvvn4lNGsVC1DoDmO8eSdR/pVWRSHBZ6I8cPvh3pudM6aai3RQMFNg7BdYcSEbI35wIDAQABAoIBAAykUaEhVVZhHAXIsJ23hJ1vFfqfLXwWSTTbhyylDuOMhstxsDpZfFjKboimPblFLaBLvXPG/zt//ZcJFm6aWNDmu44ZgVPDmcdws2mrOnt9Cp0wa6Ji9ZZJPcqtX5qDEhc8P2v2wmWFqV5hlqC92XFtDdLogOuEcD9VizdPTvbcVFhi5EIzdfReil+Yzwm0IBRZckQUH4XFfJ4CdVpPyNHwWUxw+xW10Eh3+q/klPD0BUPBI6dUosEmxsWnDeU/AdLKwTfmlctd5Yl9YIKrPONDlqFVy/0TWQm2xkG4BRFw1UJp0ZZNnBrrhEgDditRkA1+kKMXkQNkwUkLOONUe7kCgYEA+Kuh4Agn1fkMUX86yxdeSDdrvWf5MiYw7LtGnwv0en+2JPRC8InT51K4qLsfQMqj1mNoxPBCUeUiaIzxSv2jBVeADwihOwORM3RuKT7KJzjusUi4zRAlEHchcMPl/fhUmXxJtDieneh1fQMX/ISSFC3HIV+PJ+7lGmO6t55Uju0CgYEAtSC0vPhXr52Dj/Gs4POPx/E9FekKc1PVJTH14JRj/X8cvaRddYfiKR+9Uq4I9z2T0dBWhIEyEZZbAx9XkBP4yfx/jgHxa+mhdZyacgK+LWSIhDxmfEzjVSmDcwypDZXcgdl68x/pBh4XZIv1Ohc0rggzqwIXYrB6dHe0AICqM6MCgYADIGVQo8mcbx0wiSD8HLcawVehcgU4FDLZRyGELmpMf/6SSF/vFkyLxAZ+WJvz/JhCwc03bK3oybC9D8iY4MeD8a2ygrFERK82rmgULK3uAFE/+WIZcfKFWnoZKN1jbBPkOiPTGEMmSR3xDHDow+HyTwEJ8mGiZuaKhmZ6mIsHoQKBgC0L3EdfEBe5+d1TwqYTjP+x7HpFgfbas5jTiw32ecOy2EgF18SCLeoCXchxRgOPSfMVeF7t7rDXDv2AzvsjLG23oVWFADDRYvloIDUYn4mUhis1BlwFl0g30dxMGsMpMTUODHjox8BgvXqhIDT5Tn21xnvSQlSmBV5v4tF5Lls3AoGBALoJX5i7Dxn43OaExpULrl2OwA09ZXLjP4STAgu+9Cs0AM8S8dvhxWPfVgsuEVrPO3Vn6Ww2a2fN616IqvifmnvxiBBI1nL9s9Ui2GrjHLURf8SCRCEMMtQX24l5eA8tAP57Kw13aGl7Ir/g/CitkmQRwMyR3DaZuw/1Bb0hpKW9
-----END RSA PRIVATE KEY-----"#;

    const TEST_RSA_MODULUS: &str = "r_Eed97dB0E0Stf0mw2p1JntSGvdKsWhCK8Nw3N_hDxc2iJy7XJBr80UHnxnsy2o_TFnNgIDEkdGrLJkxiULbhACAJntef0l8sLjC0nHt8dbuX3lu1DyUElJcPoyxQ0-Q24DmXq4F30H_mvN5PPjCfnDAGX6PRH7T_VEDkWZzg_hDEiDgqFYPUTYJvrXuY5Q_ItkxMa8rzEzqMvSWxfkOBQGrraphKGRk7EHor5BI9UNeFJ47bEsEuwn54gqSx7UswD5HXsYi29FYk2YKORYOvvn4lNGsVC1DoDmO8eSdR_pVWRSHBZ6I8cPvh3pudM6aai3RQMFNg7BdYcSEbI35w";

    #[tokio::test]
    async fn verifier_accepts_a_signed_firebase_token_and_rejects_wrong_audience() {
        use jsonwebtoken::{encode, EncodingKey, Header};
        use std::time::SystemTime;

        let project_id = "future-auth-test";
        let now = SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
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
