//! HTTP route composition and cross-cutting middleware.
mod admin;
mod agents;
mod capabilities;
mod chats;
mod explore;
mod memory;
mod projects;
mod push_devices;
mod robotics;
mod supervisor;
mod system;
mod tasks;

use crate::{auth_middleware, request_context, AppState};
use axum::{
    http::{header, HeaderValue, Method},
    middleware, Router,
};
use tower_http::{
    cors::{AllowOrigin, CorsLayer},
    limit::RequestBodyLimitLayer,
    trace::TraceLayer,
};

const EXPOSED_HEADERS: &[&str] = &["x-request-id"];
const ALLOWED_HEADERS: &[&str] = &[
    "authorization",
    "content-type",
    "idempotency-key",
    "x-image-prompt",
    "x-request-id",
];
// Production browser origins. Keep this exact-origin allowlist aligned with
// render.yaml; never default authenticated application routes to wildcard CORS.
const DEFAULT_ALLOWED_ORIGINS: &str =
    "https://futureap.netlify.app,https://future.co.ke,https://www.future.co.ke,http://tauri.localhost,tauri://localhost";
const ALLOWED_METHODS: [Method; 6] = [
    Method::GET,
    Method::HEAD,
    Method::POST,
    Method::PUT,
    Method::PATCH,
    Method::DELETE,
];

fn parse_allowed_origin(origin: &str) -> Option<HeaderValue> {
    // Tauri v2 uses this exact custom origin on macOS. It is a fixed local
    // application origin, not a wildcard or a reflected caller-supplied host.
    if origin == "tauri://localhost" {
        return HeaderValue::from_str(origin).ok();
    }
    let parsed = reqwest::Url::parse(origin).ok()?;
    if !matches!(parsed.scheme(), "http" | "https")
        || parsed.origin().ascii_serialization() == "null"
        || parsed.path() != "/"
        || parsed.query().is_some()
        || parsed.fragment().is_some()
        || !parsed.username().is_empty()
        || parsed.password().is_some()
    {
        return None;
    }
    HeaderValue::from_str(&parsed.origin().ascii_serialization()).ok()
}

/// Build a CORS policy from a comma-separated list of exact browser origins.
///
/// Every configured entry must be a valid HTTP(S) origin and is matched
/// exactly. Wildcards, absent/empty configuration, and invalid-only lists fail
/// closed; browser origins are never reflected dynamically.
/// CORS does not replace authentication: Firebase bearer-token authentication
/// remains enforced for every protected endpoint.
fn cors_layer_from_config(configured_origins: Option<&str>) -> CorsLayer {
    let configured = configured_origins.unwrap_or_default().trim();
    let exposed_headers = EXPOSED_HEADERS
        .iter()
        .filter_map(|name| header::HeaderName::from_bytes(name.as_bytes()).ok())
        .collect::<Vec<_>>();
    let allowed_headers = ALLOWED_HEADERS
        .iter()
        .filter_map(|name| header::HeaderName::from_bytes(name.as_bytes()).ok())
        .collect::<Vec<_>>();

    let base = CorsLayer::new()
        .allow_methods(ALLOWED_METHODS)
        .allow_headers(allowed_headers)
        .expose_headers(exposed_headers)
        .max_age(std::time::Duration::from_secs(600));

    let origins = configured
        .split(',')
        .map(str::trim)
        .filter(|origin| !origin.is_empty() && *origin != "*")
        .filter_map(|origin| match parse_allowed_origin(origin) {
            Some(value) => Some(value),
            None => {
                tracing::warn!(origin, "Ignoring invalid FUTURE_ALLOWED_ORIGINS entry");
                None
            }
        })
        .collect::<Vec<_>>();

    if origins.is_empty() {
        if !configured.is_empty() {
            tracing::error!("FUTURE_ALLOWED_ORIGINS contains no valid origins; browser access is disabled");
        }
        // Keep the safe method/header policy, but do not emit any allowed
        // origin. Browsers therefore reject cross-origin calls by default.
        return base;
    }

    base.allow_origin(AllowOrigin::list(origins))
}

pub fn app(state: AppState) -> Router {
    let configured_origins = std::env::var("FUTURE_ALLOWED_ORIGINS").ok();
    let cors = cors_layer_from_config(
        configured_origins.as_deref().or(Some(DEFAULT_ALLOWED_ORIGINS)),
    );

    Router::new()
        .merge(system::router())
        .merge(admin::router())
        .merge(capabilities::router())
        .merge(supervisor::router())
        .merge(explore::router())
        .merge(crate::diary::router())
        .merge(crate::image_edit::router())
        .merge(crate::whatsapp::router())
        .merge(crate::whatsapp_intelligence::router())
        .merge(chats::router())
        .merge(crate::realtime::router())
        .merge(memory::router())
        .merge(agents::router())
        .merge(projects::router())
        .merge(push_devices::router())
        .merge(tasks::router())
        .merge(robotics::router())
        .route_layer(middleware::from_fn_with_state(
            state.clone(),
            auth_middleware::authenticate,
        ))
        .with_state(state)
        // CORS is outside authentication so browser OPTIONS preflight requests
        // are answered before the Firebase bearer-token middleware runs.
        .layer(cors)
        .layer(RequestBodyLimitLayer::new(1024 * 1024))
        .layer(TraceLayer::new_for_http())
        .layer(middleware::from_fn(request_context::attach_request_id))
}

#[cfg(test)]
mod cors_tests {
    use super::*;
    use axum::{
        body::Body,
        http::{Request, StatusCode},
        routing::get,
        Router,
    };
    use tower::ServiceExt;

    fn test_router(config: Option<&str>) -> Router {
        Router::new()
            .route("/health", get(|| async { "ok" }))
            .layer(cors_layer_from_config(config))
    }

    #[tokio::test]
    async fn exact_origin_allows_authorization_preflight_and_put() {
        let response = test_router(Some("https://futureap.netlify.app"))
            .oneshot(
                Request::builder()
                    .method(Method::OPTIONS)
                    .uri("/health")
                    .header(header::ORIGIN, "https://futureap.netlify.app")
                    .header(header::ACCESS_CONTROL_REQUEST_METHOD, "PUT")
                    .header(
                        header::ACCESS_CONTROL_REQUEST_HEADERS,
                        "authorization,content-type,x-image-prompt",
                    )
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(
            response.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN).unwrap(),
            "https://futureap.netlify.app"
        );
        assert!(response.headers().contains_key(header::ACCESS_CONTROL_ALLOW_METHODS));
        assert!(response.headers().contains_key(header::ACCESS_CONTROL_ALLOW_HEADERS));
        assert_eq!(
            response.headers().get(header::ACCESS_CONTROL_MAX_AGE).unwrap(),
            "600"
        );
    }

    #[tokio::test]
    async fn default_policy_allows_only_the_three_production_origins() {
        for origin in [
            "https://futureap.netlify.app",
            "https://future.co.ke",
            "https://www.future.co.ke",
            "http://tauri.localhost",
            "tauri://localhost",
        ] {
            let response = test_router(Some(DEFAULT_ALLOWED_ORIGINS))
                .oneshot(
                    Request::builder()
                        .method(Method::GET)
                        .uri("/health")
                        .header(header::ORIGIN, origin)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert_eq!(
                response.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN).unwrap(),
                origin
            );
        }

        let response = test_router(Some(DEFAULT_ALLOWED_ORIGINS))
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/health")
                    .header(header::ORIGIN, "https://unlisted.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();
        assert!(!response.headers().contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
    }

    #[tokio::test]
    async fn wildcard_configuration_fails_closed() {
        let response = test_router(Some("*"))
            .oneshot(
                Request::builder()
                    .method(Method::OPTIONS)
                    .uri("/health")
                    .header(header::ORIGIN, "https://unlisted.example")
                    .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert!(!response.headers().contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
        assert!(!response.headers().contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS));
    }

    #[tokio::test]
    async fn preflight_exposes_only_the_declared_request_headers() {
        let response = test_router(Some(DEFAULT_ALLOWED_ORIGINS))
            .oneshot(
                Request::builder()
                    .method(Method::OPTIONS)
                    .uri("/health")
                    .header(header::ORIGIN, "https://future.co.ke")
                    .header(header::ACCESS_CONTROL_REQUEST_METHOD, "POST")
                    .header(
                        header::ACCESS_CONTROL_REQUEST_HEADERS,
                        "authorization,content-type,x-image-prompt,x-unapproved-header",
                    )
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        let allowed = response
            .headers()
            .get(header::ACCESS_CONTROL_ALLOW_HEADERS)
            .and_then(|value| value.to_str().ok())
            .unwrap_or_default()
            .to_ascii_lowercase();
        assert!(allowed.contains("authorization"));
        assert!(allowed.contains("content-type"));
        assert!(allowed.contains("x-image-prompt"));
        assert!(!allowed.contains("x-unapproved-header"));
    }

    #[tokio::test]
    async fn unlisted_origin_is_not_reflected() {
        let response = test_router(Some("https://futureap.netlify.app"))
            .oneshot(
                Request::builder()
                    .method(Method::GET)
                    .uri("/health")
                    .header(header::ORIGIN, "https://attacker.example")
                    .body(Body::empty())
                    .unwrap(),
            )
            .await
            .unwrap();

        assert!(!response.headers().contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
    }

    #[tokio::test]
    async fn production_origins_are_allowed_but_lookalike_origins_are_not() {
        let production_origins = Some(
            "https://futureap.netlify.app,https://future.co.ke,https://www.future.co.ke",
        );

        for origin in [
            "https://futureap.netlify.app",
            "https://future.co.ke",
            "https://www.future.co.ke",
        ] {
            let response = test_router(production_origins)
                .oneshot(
                    Request::builder()
                        .method(Method::GET)
                        .uri("/health")
                        .header(header::ORIGIN, origin)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();

            assert_eq!(
                response.headers().get(header::ACCESS_CONTROL_ALLOW_ORIGIN).unwrap(),
                origin
            );
            assert!(
                !response.headers().contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS),
                "Future bearer-token CORS must not enable ambient browser credentials"
            );
        }

        for origin in [
            "http://future.co.ke",
            "https://future.co.ke.attacker.example",
            "https://future.co.ke:444",
            "https://attacker.example",
        ] {
            let response = test_router(production_origins)
                .oneshot(
                    Request::builder()
                        .method(Method::GET)
                        .uri("/health")
                        .header(header::ORIGIN, origin)
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();

            assert!(
                !response.headers().contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN),
                "unlisted origin must not be reflected: {origin}"
            );
        }
    }

    #[tokio::test]
    async fn missing_or_invalid_origin_configuration_fails_closed() {
        for configured in [None, Some(""), Some("https://bad domain")] {
            let response = test_router(configured)
                .oneshot(
                    Request::builder()
                        .method(Method::GET)
                        .uri("/health")
                        .header(header::ORIGIN, "https://futureap.netlify.app")
                        .body(Body::empty())
                        .unwrap(),
                )
                .await
                .unwrap();
            assert!(!response.headers().contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN));
        }
    }
}
