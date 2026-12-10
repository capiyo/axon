use crate::request_context::RequestId;
use crate::state::AppState;
use axum::{
    body::Body,
    extract::State,
    http::{header::AUTHORIZATION, Request, Response, StatusCode},
    middleware::Next,
};
use std::sync::Arc;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct AuthenticatedUser {
    pub user_id: Uuid,
    pub identity_subject: String,
    pub email: Option<String>,
    pub personal_workspace_id: Uuid,
    pub is_platform_admin: bool,
}


fn is_realtime_websocket_request(method: &axum::http::Method, path: &str) -> bool {
    let segments = path.split('/').collect::<Vec<_>>();
    method == axum::http::Method::GET
        && segments.len() == 6
        && segments.get(3) == Some(&"workspaces")
        && segments.get(5) == Some(&"realtime")
}

#[derive(Debug, Clone)]
pub struct AuthenticatedAgent {
    pub credential_id: Uuid,
    pub agent_id: Uuid,
    pub workspace_id: Uuid,
    pub owner_user_id: Uuid,
}

fn platform_admin_allowed(email: Option<&str>) -> bool {
    let Some(email) = email else {
        return false;
    };
    std::env::var("FUTURE_PLATFORM_ADMIN_EMAILS")
        .ok()
        .is_some_and(|items| {
            items
                .split(',')
                .any(|item| item.trim().eq_ignore_ascii_case(email))
        })
}

pub async fn authenticate(
    State(state): State<AppState>,
    mut request: Request<Body>,
    next: Next,
) -> Response<Body> {
    let request_id = request.extensions().get::<RequestId>().map(|value| value.0);
    // WebSocket handshakes cannot attach arbitrary Authorization headers in browsers.
    // Accept only a short-lived, single-use ticket minted by the authenticated HTTP endpoint.
    let path_segments = request.uri().path().split('/').collect::<Vec<_>>();
    if is_realtime_websocket_request(request.method(), request.uri().path()) {
        let workspace_id = path_segments.get(4).and_then(|value| Uuid::parse_str(value).ok());
        let ticket = request.uri().query().and_then(|query| query.split('&')
            .find_map(|part| part.strip_prefix("ticket=")));
        let Some(workspace_id) = workspace_id else { return response(StatusCode::NOT_FOUND, request_id); };
        let Some(ticket) = ticket else { return response(StatusCode::UNAUTHORIZED, request_id); };
        let Some(user) = state.consume_realtime_ticket(ticket, workspace_id).await else {
            return response_with_details(StatusCode::UNAUTHORIZED, request_id, "REALTIME_TICKET_INVALID", "Realtime connection could not be authenticated.", "Request a fresh realtime connection ticket.");
        };
        request.extensions_mut().insert(user);
        return next.run(request).await;
    }
    if matches!(request.uri().path(), "/health" | "/ready") {
        return next.run(request).await;
    }

    let Some(value) = request
        .headers()
        .get(AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
    else {
        return response_with_details(
            StatusCode::UNAUTHORIZED,
            request_id,
            "AUTHENTICATION_REQUIRED",
            "Your sign-in could not be verified.",
            "Sign out and sign in again with Google.",
        );
    };
    let Some(token) = value.strip_prefix("Bearer ") else {
        return response(StatusCode::UNAUTHORIZED, request_id);
    };
    if token.starts_with("axn_") {
        let segments: Vec<&str> = request.uri().path().split('/').collect();
        let allowed_agent_endpoint = segments.get(3) == Some(&"workspaces")
            && segments.get(5) == Some(&"agents")
            && segments.get(7).is_some_and(|endpoint| {
                *endpoint == "memory-documents"
                    || *endpoint == "memory-sessions"
                    || *endpoint == "memory-context"
            });
        if !allowed_agent_endpoint {
            return response_with_details(
                StatusCode::FORBIDDEN,
                request_id,
                "AGENT_CREDENTIAL_SCOPE_MISMATCH",
                "This agent credential cannot access the requested resource.",
                "Use a credential issued for this workspace and agent.",
            );
        }
        let Some(workspace_text) = segments.get(4) else {
            return response_with_details(
                StatusCode::NOT_FOUND,
                request_id,
                "RESOURCE_NOT_FOUND",
                "The requested resource could not be found.",
                "Check the workspace and agent identifiers.",
            );
        };
        let Some(agent_text) = segments.get(6) else {
            return response(StatusCode::NOT_FOUND, request_id);
        };
        let (Ok(request_workspace_id), Ok(request_agent_id)) =
            (Uuid::parse_str(workspace_text), Uuid::parse_str(agent_text))
        else {
            return response(StatusCode::NOT_FOUND, request_id);
        };
        let credential = match state.authenticate_agent_credential(token).await {
            Ok(Some(credential)) => credential,
            Ok(None) => return response(StatusCode::UNAUTHORIZED, request_id),
            Err(error) => {
                tracing::error!(error = %error, "Agent credential authentication failed");
                return response_with_details(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    request_id,
                    "AGENT_AUTHENTICATION_FAILED",
                    "Future could not complete agent authentication.",
                    "Retry the request. If it continues, share the request ID with support.",
                );
            }
        };
        if credential.workspace_id != request_workspace_id
            || credential.agent_id != request_agent_id
        {
            return response(StatusCode::FORBIDDEN, request_id);
        }
        let is_platform_admin = platform_admin_allowed(credential.email.as_deref());
        let user = Arc::new(AuthenticatedUser {
            user_id: credential.owner_user_id,
            identity_subject: credential.identity_subject,
            email: credential.email,
            personal_workspace_id: credential.personal_workspace_id,
            is_platform_admin,
        });
        request.extensions_mut().insert(user);
        request
            .extensions_mut()
            .insert(Arc::new(AuthenticatedAgent {
                credential_id: credential.credential_id,
                agent_id: credential.agent_id,
                workspace_id: credential.workspace_id,
                owner_user_id: credential.owner_user_id,
            }));
        return next.run(request).await;
    }

    let Some(verifier) = state.firebase_verifier.as_ref() else {
        tracing::error!("Firebase authentication middleware has no configured verifier");
        return response_with_details(
            StatusCode::SERVICE_UNAVAILABLE,
            request_id,
            "AUTHENTICATION_NOT_CONFIGURED",
            "Future authentication is not configured on this service.",
            "Contact the service administrator.",
        );
    };
    let identity = match verifier.verify(token).await {
        Ok(identity) => identity,
        Err(error) => {
            tracing::warn!(error = %error, "Firebase ID token verification failed");
            return response_with_details(StatusCode::UNAUTHORIZED, request_id, "GOOGLE_TOKEN_INVALID", "Google sign-in could not be verified by Future.", "Sign out and sign in again. If the problem continues, contact support with the request ID.");
        }
    };
    let account = match state
        .ensure_firebase_user(
            &identity.project_id,
            &identity.uid,
            identity.email.as_deref(),
            identity.display_name.as_deref(),
            identity.avatar_url.as_deref(),
        )
        .await
    {
        Ok(account) => account,
        Err(error) => {
            tracing::error!(
                error = %error,
                firebase_project_id = %identity.project_id,
                "Firebase user provisioning failed"
            );
            return response_with_details(StatusCode::INTERNAL_SERVER_ERROR, request_id, "ACCOUNT_PROVISIONING_FAILED", "Your Google account was verified, but Future could not finish setting up your account.", "Retry sign-in. If it continues, contact support with the request ID.");
        }
    };
    let is_platform_admin = platform_admin_allowed(identity.email.as_deref());
    let user = Arc::new(AuthenticatedUser {
        user_id: account.user_id,
        identity_subject: format!("firebase:{}:{}", identity.project_id, identity.uid),
        email: identity.email,
        personal_workspace_id: account.workspace.id,
        is_platform_admin,
    });
    state
        .workspaces
        .write()
        .await
        .entry(account.workspace.id)
        .or_insert(account.workspace.clone());

    let path: Vec<&str> = request.uri().path().split('/').collect();
    if path.get(3) == Some(&"workspaces") {
        if let Some(workspace_text) = path.get(4) {
            let Ok(workspace_id) = Uuid::parse_str(workspace_text) else {
                return response(StatusCode::NOT_FOUND, request_id);
            };
            let member = match state.is_workspace_member(user.user_id, workspace_id).await {
                Ok(member) => member,
                Err(error) => {
                    tracing::error!(%error, %workspace_id, "Workspace membership check failed during authentication");
                    return response_with_details(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        request_id,
                        "WORKSPACE_ACCESS_CHECK_FAILED",
                        "Future could not verify your access to this workspace.",
                        "Retry the request. If it continues, share the request ID with support.",
                    );
                }
            };
            if !member {
                return response(StatusCode::NOT_FOUND, request_id);
            }
        }
    } else if path.get(3) == Some(&"tasks") {
        if let Some(task_text) = path.get(4) {
            let Ok(task_id) = Uuid::parse_str(task_text) else {
                return response(StatusCode::NOT_FOUND, request_id);
            };
            let workspace_id = state
                .tasks
                .read()
                .await
                .get(&task_id)
                .map(|task| task.workspace_id);
            let Some(workspace_id) = workspace_id else {
                return response(StatusCode::NOT_FOUND, request_id);
            };
            let member = match state.is_workspace_member(user.user_id, workspace_id).await {
                Ok(member) => member,
                Err(error) => {
                    tracing::error!(%error, %workspace_id, "Workspace membership check failed during authentication");
                    return response_with_details(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        request_id,
                        "WORKSPACE_ACCESS_CHECK_FAILED",
                        "Future could not verify your access to this workspace.",
                        "Retry the request. If it continues, share the request ID with support.",
                    );
                }
            };
            if !member {
                return response(StatusCode::NOT_FOUND, request_id);
            }
        }
    } else if path.get(3) == Some(&"sim") && !state.simulator_enabled {
        return response(StatusCode::NOT_FOUND, request_id);
    }

    request.extensions_mut().insert(user);
    next.run(request).await
}

fn response(status: StatusCode, request_id: Option<Uuid>) -> Response<Body> {
    let (code, message, action) = match status {
        StatusCode::UNAUTHORIZED => (
            "AUTHENTICATION_REQUIRED",
            "Your sign-in could not be verified.",
            "Sign out and sign in again.",
        ),
        StatusCode::FORBIDDEN => (
            "ACCESS_DENIED",
            "You do not have permission to access this resource.",
            "Check that you are using the correct account and workspace.",
        ),
        StatusCode::NOT_FOUND => (
            "RESOURCE_NOT_FOUND",
            "The requested resource could not be found.",
            "Check the resource identifier and try again.",
        ),
        _ => (
            "REQUEST_FAILED",
            "Future could not complete the request.",
            "Retry the request. If it continues, share the request ID with support.",
        ),
    };
    response_with_details(status, request_id, code, message, action)
}

fn response_with_details(
    status: StatusCode,
    request_id: Option<Uuid>,
    code: &'static str,
    message: &'static str,
    action: &'static str,
) -> Response<Body> {
    let body = serde_json::json!({
        "error": message,
        "code": code,
        "message": message,
        "action": action,
        "request_id": request_id.map(|id| id.to_string()),
    })
    .to_string();
    let mut response = Response::new(Body::from(body));
    *response.status_mut() = status;
    response.headers_mut().insert(
        axum::http::header::CONTENT_TYPE,
        axum::http::HeaderValue::from_static("application/json"),
    );
    response
}

#[cfg(test)]
mod realtime_route_tests {
    use super::*;

    #[test]
    fn realtime_websocket_ticket_match_does_not_capture_event_history() {
        let method = axum::http::Method::GET;
        assert!(is_realtime_websocket_request(
            &method,
            "/api/v1/workspaces/00000000-0000-0000-0000-000000000001/realtime"
        ));
        assert!(!is_realtime_websocket_request(
            &method,
            "/api/v1/workspaces/00000000-0000-0000-0000-000000000001/realtime/events"
        ));
        assert!(!is_realtime_websocket_request(
            &axum::http::Method::POST,
            "/api/v1/workspaces/00000000-0000-0000-0000-000000000001/realtime"
        ));
    }
}
