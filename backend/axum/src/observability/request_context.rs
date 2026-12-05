use axum::{
    body::Body,
    http::{header::HeaderName, HeaderValue, Request, Response},
    middleware::Next,
};
use tracing::Instrument;
use uuid::Uuid;

/// Correlation identifier shared by the HTTP response and all logs in its span.
#[derive(Debug, Clone, Copy)]
pub struct RequestId(pub Uuid);

pub async fn attach_request_id(mut request: Request<Body>, next: Next) -> Response<Body> {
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

    let mut response = next.run(request).instrument(span.clone()).await;
    let status = response.status();
    if let Ok(value) = HeaderValue::from_str(&request_id.to_string()) {
        response.headers_mut().insert(
            HeaderName::from_static("x-request-id"),
            value,
        );
    }

    if status.is_server_error() {
        tracing::error!(%status, "HTTP request failed");
    } else if status.is_client_error() {
        tracing::warn!(%status, "HTTP request was rejected");
    }
    response
}
