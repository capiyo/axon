//! Authenticated image editing proxy. The source image is streamed as the
//! request body and is never persisted by this endpoint.
use axum::{
    body::Bytes,
    extract::Extension,
    http::{HeaderMap, StatusCode},
    routing::post,
    Json, Router,
};
use crate::{auth_middleware::AuthenticatedUser, AppState};
use reqwest::Client;
use serde_json::{json, Value};
use std::{env, sync::Arc, time::Duration};
use uuid::Uuid;

fn error(status: StatusCode, message: &str) -> (StatusCode, Json<Value>) {
    (status, Json(json!({"error":message})))
}

fn image_mime(bytes: &[u8], declared: &str) -> Option<&'static str> {
    if declared == "image/png" && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if declared == "image/jpeg" && bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if declared == "image/webp" && bytes.len() >= 12
        && &bytes[..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

async fn edit_image(
    Extension(_user): Extension<Arc<AuthenticatedUser>>,
    headers: HeaderMap,
    image: Bytes,
) -> Result<Json<Value>, (StatusCode, Json<Value>)> {
    const MAX_IMAGE_BYTES: usize = 1024 * 1024;
    if image.is_empty() || image.len() > MAX_IMAGE_BYTES {
        return Err(error(StatusCode::PAYLOAD_TOO_LARGE, "Image must be between 1 byte and 1 MB."));
    }
    let prompt = headers.get("x-image-prompt").and_then(|value| value.to_str().ok())
        .map(str::trim).filter(|value| !value.is_empty() && value.chars().count() <= 4000)
        .ok_or_else(|| error(StatusCode::BAD_REQUEST, "Provide an x-image-prompt header of 1–4000 characters."))?;
    let declared = headers.get(axum::http::header::CONTENT_TYPE).and_then(|value| value.to_str().ok()).unwrap_or("");
    let mime = image_mime(&image, declared)
        .ok_or_else(|| error(StatusCode::UNSUPPORTED_MEDIA_TYPE, "Only valid PNG, JPEG, and WebP images are accepted."))?;
    let api_key = env::var("FUTURE_TOOL_IMAGE_EDIT_API_KEY").ok()
        .filter(|value| !value.trim().is_empty())
        .ok_or_else(|| error(StatusCode::SERVICE_UNAVAILABLE, "Image editing is not configured."))?;
    let model = env::var("FUTURE_TOOL_IMAGE_EDIT_MODEL").unwrap_or_else(|_| "gpt-image-1".into());
    if model.trim().is_empty() || model.len() > 100 {
        return Err(error(StatusCode::SERVICE_UNAVAILABLE, "Image editing model configuration is invalid."));
    }

    let boundary = format!("future-image-edit-{}", Uuid::new_v4().simple());
    let mut body = Vec::with_capacity(image.len() + prompt.len() + 2048);
    let mut field = |name: &str, value: &str| {
        body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"{name}\"\r\n\r\n{value}\r\n").as_bytes());
    };
    field("model", &model);
    field("prompt", prompt);
    drop(field);
    body.extend_from_slice(format!("--{boundary}\r\nContent-Disposition: form-data; name=\"image\"; filename=\"input.{}\"\r\nContent-Type: {mime}\r\n\r\n",
        if mime == "image/png" { "png" } else if mime == "image/jpeg" { "jpg" } else { "webp" }).as_bytes());
    body.extend_from_slice(&image);
    body.extend_from_slice(format!("\r\n--{boundary}--\r\n").as_bytes());

    let response = Client::new().post("https://api.openai.com/v1/images/edits")
        .bearer_auth(api_key)
        .header(reqwest::header::CONTENT_TYPE, format!("multipart/form-data; boundary={boundary}"))
        .timeout(Duration::from_secs(120))
        .body(body)
        .send().await
        .map_err(|_| error(StatusCode::BAD_GATEWAY, "Image editing provider could not be reached."))?;
    if !response.status().is_success() {
        return Err(error(StatusCode::BAD_GATEWAY, "Image editing provider rejected the request."));
    }
    let payload = response.json::<Value>().await
        .map_err(|_| error(StatusCode::BAD_GATEWAY, "Image editing provider returned an invalid response."))?;
    let encoded = payload.pointer("/data/0/b64_json").and_then(Value::as_str)
        .filter(|value| !value.is_empty())
        .ok_or_else(|| error(StatusCode::BAD_GATEWAY, "Image editing provider returned no image data."))?;
    Ok(Json(json!({"mime_type":"image/png","image_base64":encoded,"model":model})))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_type_must_match_declared_mime_and_magic_bytes() {
        assert_eq!(image_mime(b"\x89PNG\r\n\x1a\nrest", "image/png"), Some("image/png"));
        assert_eq!(image_mime(&[0xff, 0xd8, 0xff, 0x00], "image/jpeg"), Some("image/jpeg"));
        assert_eq!(image_mime(b"RIFF0000WEBP", "image/webp"), Some("image/webp"));
        assert_eq!(image_mime(b"<svg/>", "image/svg+xml"), None);
        assert_eq!(image_mime(b"not png", "image/png"), None);
    }
}

pub(crate) fn router() -> Router<AppState> {
    Router::new().route("/api/v1/tools/image-edit", post(edit_image))
}
