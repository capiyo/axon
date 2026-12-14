use axum::{
    body::{to_bytes, Body},
    http::{header, HeaderName, HeaderValue, Request, Response, StatusCode},
    middleware::Next,
};
use std::time::Instant;
use tracing::Instrument;
use uuid::Uuid;

/// Correlation identifier shared by the HTTP response and all logs in its span.
#[derive(Debug, Clone, Copy)]
pub struct RequestId(pub Uuid);

pub async fn attach_request_id(mut request: Request<Body>, next: Next) -> Response<Body> {
    let started = Instant::now();
    let request_id = Uuid::new_v4();
    request.extensions_mut().insert(RequestId(request_id));
    let method = request.method().clone();
    let path = request.uri().path().to_owned();
    let span = tracing::info_span!(
        "http.request",
        request_id = %request_id,
        method = %method,
        path = %path
    );

    let response = next.run(request).instrument(span.clone()).await;
    let mut response = normalize_error_response(response, request_id).await;
    let status = response.status();
    if let Ok(value) = HeaderValue::from_str(&request_id.to_string()) {
        response.headers_mut().insert(HeaderName::from_static("x-request-id"), value);
    }

    let elapsed_ms = started.elapsed().as_millis() as u64;
    tracing::info!(
        event = "http.request.completed",
        component = "http",
        operation = "request",
        status_code = %status,
        elapsed_ms,
        %request_id,
        %method,
        path = %path,
        "HTTP request completed"
    );
    if status.is_server_error() {
        tracing::error!(event = "http.request.failed", component = "http", operation = "request", %request_id, %status, elapsed_ms, "HTTP request failed");
    } else if status.is_client_error() {
        tracing::warn!(event = "http.request.rejected", component = "http", operation = "request", %request_id, %status, elapsed_ms, "HTTP request was rejected");
    }
    response
}

/// Gives every non-success response the same safe, actionable JSON contract.
/// Existing handler messages are preserved; internal error details stay in logs.
async fn normalize_error_response(response: Response<Body>, request_id: Uuid) -> Response<Body> {
    let status = response.status();
    if status.is_success() || status.is_redirection() {
        return response;
    }

    let (mut parts, body) = response.into_parts();
    let bytes = match to_bytes(body, 64 * 1024).await {
        Ok(bytes) => bytes,
        Err(error) => {
            tracing::error!(%error, "Could not read an error response body for normalization");
            return error_response(parts, status, request_id, status_message(status));
        }
    };

    let mut value = serde_json::from_slice::<serde_json::Value>(&bytes)
        .unwrap_or_else(|_| serde_json::json!({}));
    let object = match value.as_object_mut() {
        Some(object) => object,
        None => {
            value = serde_json::json!({});
            value.as_object_mut().expect("new JSON object")
        }
    };

    let message = object
        .get("message")
        .and_then(serde_json::Value::as_str)
        .or_else(|| object.get("error").and_then(serde_json::Value::as_str))
        .filter(|message| !message.trim().is_empty())
        .unwrap_or_else(|| status_message(status))
        .to_owned();
    let code = object
        .get("code")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| status_code(status).to_owned());
    let action = object
        .get("action")
        .and_then(serde_json::Value::as_str)
        .map(str::to_owned)
        .unwrap_or_else(|| status_action(status).to_owned());

    object.insert("error".into(), serde_json::Value::String(message.clone()));
    object.insert("message".into(), serde_json::Value::String(message));
    object.insert("code".into(), serde_json::Value::String(code));
    object.insert("action".into(), serde_json::Value::String(action));
    object.insert(
        "request_id".into(),
        serde_json::Value::String(request_id.to_string()),
    );

    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    Response::from_parts(parts, Body::from(serde_json::Value::Object(object.clone()).to_string()))
}

fn error_response(
    mut parts: axum::http::response::Parts,
    status: StatusCode,
    request_id: Uuid,
    message: &str,
) -> Response<Body> {
    parts.headers.remove(header::CONTENT_LENGTH);
    parts.headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("application/json"),
    );
    let body = serde_json::json!({
        "error": message,
        "message": message,
        "code": status_code(status),
        "action": status_action(status),
        "request_id": request_id.to_string(),
    });
    Response::from_parts(parts, Body::from(body.to_string()))
}

fn status_code(status: StatusCode) -> &'static str {
    match status {
        StatusCode::BAD_REQUEST => "VALIDATION_ERROR",
        StatusCode::UNAUTHORIZED => "AUTHENTICATION_REQUIRED",
        StatusCode::FORBIDDEN => "ACCESS_DENIED",
        StatusCode::NOT_FOUND => "RESOURCE_NOT_FOUND",
        StatusCode::CONFLICT => "STATE_CONFLICT",
        StatusCode::UNPROCESSABLE_ENTITY => "UNPROCESSABLE_REQUEST",
        StatusCode::TOO_MANY_REQUESTS => "RATE_LIMITED",
        StatusCode::BAD_GATEWAY => "UPSTREAM_FAILURE",
        StatusCode::SERVICE_UNAVAILABLE => "SERVICE_UNAVAILABLE",
        StatusCode::GATEWAY_TIMEOUT => "UPSTREAM_TIMEOUT",
        _ if status.is_server_error() => "INTERNAL_ERROR",
        _ => "REQUEST_FAILED",
    }
}

fn status_message(status: StatusCode) -> &'static str {
    match status {
        StatusCode::BAD_REQUEST => "The request is invalid.",
        StatusCode::UNAUTHORIZED => "Authentication is required to complete this request.",
        StatusCode::FORBIDDEN => "You do not have permission to complete this request.",
        StatusCode::NOT_FOUND => "The requested resource could not be found.",
        StatusCode::CONFLICT => "The requested change conflicts with the current resource state.",
        StatusCode::UNPROCESSABLE_ENTITY => "The request could not be processed with the supplied data.",
        StatusCode::TOO_MANY_REQUESTS => "Too many requests were made. Please wait and retry.",
        StatusCode::BAD_GATEWAY => "A required upstream service returned an invalid response.",
        StatusCode::SERVICE_UNAVAILABLE => "A required Future service is temporarily unavailable.",
        StatusCode::GATEWAY_TIMEOUT => "A required upstream service did not respond in time.",
        _ if status.is_server_error() => "Future could not complete the request.",
        _ => "The request could not be completed.",
    }
}

fn status_action(status: StatusCode) -> &'static str {
    match status {
        StatusCode::BAD_REQUEST | StatusCode::UNPROCESSABLE_ENTITY => {
            "Review the request fields and try again."
        }
        StatusCode::UNAUTHORIZED => "Sign in again and retry the request.",
        StatusCode::FORBIDDEN => "Check your account, workspace, and permissions.",
        StatusCode::NOT_FOUND => "Check the resource identifier and try again.",
        StatusCode::CONFLICT => "Refresh the resource and retry using its latest state.",
        StatusCode::TOO_MANY_REQUESTS => "Wait briefly before trying again.",
        StatusCode::BAD_GATEWAY | StatusCode::SERVICE_UNAVAILABLE | StatusCode::GATEWAY_TIMEOUT => {
            "Retry shortly. If the issue persists, contact the service administrator."
        }
        _ => "Retry the request. If it continues, share the request ID with support.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn normalizes_legacy_error_bodies_without_losing_the_handler_message() {
        let request_id = Uuid::new_v4();
        let response = Response::builder()
            .status(StatusCode::INTERNAL_SERVER_ERROR)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(r#"{"error":"Could not load chats."}"#))
            .expect("test response should be valid");
        let normalized = normalize_error_response(response, request_id).await;
        assert_eq!(normalized.status(), StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(
            normalized.headers().get("content-type").and_then(|v| v.to_str().ok()),
            Some("application/json")
        );
        let body = to_bytes(normalized.into_body(), 64 * 1024)
            .await
            .expect("normalized body should be readable");
        let value: serde_json::Value =
            serde_json::from_slice(&body).expect("normalized body should be JSON");
        assert_eq!(value["error"], "Could not load chats.");
        assert_eq!(value["message"], "Could not load chats.");
        assert_eq!(value["code"], "INTERNAL_ERROR");
        assert!(value["action"].as_str().is_some());
        assert_eq!(value["request_id"], request_id.to_string());
    }

    #[tokio::test]
    async fn supplies_safe_defaults_for_non_json_errors() {
        let request_id = Uuid::new_v4();
        let response = Response::builder()
            .status(StatusCode::SERVICE_UNAVAILABLE)
            .body(Body::from("private infrastructure detail"))
            .expect("test response should be valid");
        let normalized = normalize_error_response(response, request_id).await;
        let body = to_bytes(normalized.into_body(), 64 * 1024)
            .await
            .expect("normalized body should be readable");
        let value: serde_json::Value =
            serde_json::from_slice(&body).expect("normalized body should be JSON");
        assert_eq!(value["code"], "SERVICE_UNAVAILABLE");
        assert_eq!(
            value["message"],
            "A required Future service is temporarily unavailable."
        );
        assert_ne!(value["message"], "private infrastructure detail");
    }
}
