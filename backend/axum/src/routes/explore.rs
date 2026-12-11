//! Explore HTTP endpoints.
use crate::{explore, AppState};
use axum::{routing, Router};

pub(super) fn router() -> Router<AppState> {
    Router::new()
        .route("/api/v1/explore/people", routing::get(explore::list_people))
        .route("/api/v1/explore/people/match", routing::get(explore::match_people))
        .route("/api/v1/explore/agents/match", routing::get(explore::match_agents))
        .route("/api/v1/explore/people/profile", routing::get(explore::get_own_public_profile).put(explore::update_public_profile))
        .route("/api/v1/explore/people/:person_id/follow", routing::post(explore::follow_person))
        .route("/api/v1/explore/people/visibility", routing::get(explore::get_people_visibility).post(explore::set_people_visibility))
        .route("/api/v1/explore/agents", routing::get(explore::list_agents))
        .route(
            "/api/v1/explore/agents/:listing_id",
            routing::get(explore::get_agent),
        )
        .route(
            "/api/v1/workspaces/:workspace_id/agents/:agent_id/publish",
            routing::post(explore::publish_agent).delete(explore::unpublish_agent),
        )
        .route(
            "/api/v1/explore/agents/:listing_id/comments",
            routing::get(explore::list_comments).post(explore::create_comment),
        )
        .route(
            "/api/v1/explore/comments/:comment_id",
            routing::patch(explore::edit_comment).delete(explore::delete_comment),
        )
        .route(
            "/api/v1/explore/agents/:listing_id/like",
            routing::post(explore::like_listing),
        )
        .route(
            "/api/v1/explore/agents/:listing_id/follow",
            routing::post(explore::follow_listing),
        )
        .route(
            "/api/v1/explore/comments/:comment_id/like",
            routing::post(explore::like_comment),
        )
        .route(
            "/api/v1/explore/reports",
            routing::post(explore::report_content),
        )
        .route(
            "/api/v1/explore/agents/:listing_id/reports",
            routing::get(explore::list_reports),
        )
        .route(
            "/api/v1/explore/reports/:report_id/resolve",
            routing::post(explore::resolve_report),
        )
        .route(
            "/api/v1/notifications",
            routing::get(explore::list_notifications),
        )
        .route(
            "/api/v1/notifications/read-all",
            routing::post(explore::mark_all_notifications_read),
        )
        .route(
            "/api/v1/notifications/:notification_id/read",
            routing::post(explore::mark_notification_read),
        )
}
