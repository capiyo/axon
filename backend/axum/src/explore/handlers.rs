pub async fn list_agents(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Query(query): Query<ExploreQuery>,
) -> ApiResult<Json<Vec<ExploreAgent>>> {
    let store = state.explore.as_ref().ok_or_else(|| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Explore storage is unavailable.",
        )
    })?;
    let items = store
        .list_agents(
            user.user_id,
            query.sort.as_deref().unwrap_or("recent"),
            query.limit.unwrap_or(20),
            query.offset.unwrap_or(0),
        )
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not load Explore agents.",
            )
        })?;
    Ok(Json(items))
}

pub async fn get_agent(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(listing_id): Path<Uuid>,
) -> ApiResult<Json<ExploreAgent>> {
    let store = state.explore.as_ref().ok_or_else(|| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Explore storage is unavailable.",
        )
    })?;
    let listing = store
        .get_agent(listing_id, user.user_id)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not load agent details.",
            )
        })?
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "Agent listing not found."))?;
    Ok(Json(listing))
}

pub async fn publish_agent(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, agent_id)): Path<(Uuid, Uuid)>,
    Json(input): Json<PublishAgentInput>,
) -> ApiResult<(StatusCode, Json<Uuid>)> {
    if !state
        .is_workspace_member(user.user_id, workspace_id)
        .await
        .unwrap_or(false)
    {
        return Err(error(
            StatusCode::NOT_FOUND,
            "Workspace or agent not found.",
        ));
    }
    let agent = state
        .agents
        .read()
        .await
        .get(&agent_id)
        .cloned()
        .filter(|agent| agent.workspace_id == workspace_id)
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "Workspace or agent not found."))?;
    let description = input.description.trim();
    let category = input.category.trim();
    if description.is_empty()
        || description.len() > 4000
        || category.is_empty()
        || category.len() > 80
    {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Description must be 1–4000 characters and category 1–80 characters.",
        ));
    }
    let store = state.explore.as_ref().ok_or_else(|| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Explore storage is unavailable.",
        )
    })?;
    let id = store
        .publish(PublishAgentRecord {
            agent_id: agent.id,
            workspace_id,
            owner_id: user.user_id,
            title: &agent.display_name,
            provider: &agent.provider,
            description,
            category,
        })
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not publish this agent.",
            )
        })?
        .ok_or_else(|| {
            error(
                StatusCode::CONFLICT,
                "This agent is already published by another workspace owner.",
            )
        })?;
    Ok((StatusCode::CREATED, Json(id)))
}

pub async fn unpublish_agent(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path((workspace_id, agent_id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    if !state
        .is_workspace_member(user.user_id, workspace_id)
        .await
        .unwrap_or(false)
    {
        return Err(error(
            StatusCode::NOT_FOUND,
            "Workspace or agent not found.",
        ));
    }
    let store = state.explore.as_ref().ok_or_else(|| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Explore storage is unavailable.",
        )
    })?;
    if store
        .unpublish(agent_id, workspace_id, user.user_id)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not unpublish this agent.",
            )
        })?
    {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(error(StatusCode::NOT_FOUND, "Published agent not found."))
    }
}

pub async fn list_comments(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(listing_id): Path<Uuid>,
    Query(query): Query<ExploreQuery>,
) -> ApiResult<Json<Vec<ExploreComment>>> {
    let store = state.explore.as_ref().ok_or_else(|| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Explore storage is unavailable.",
        )
    })?;
    if !store.listing_exists(listing_id).await.map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
        error(
            StatusCode::INTERNAL_SERVER_ERROR,
            "Could not load agent listing.",
        )
    })? {
        return Err(error(StatusCode::NOT_FOUND, "Agent listing not found."));
    }
    let comments = store
        .list_comments(
            listing_id,
            user.user_id,
            query.limit.unwrap_or(50),
            query.offset.unwrap_or(0),
        )
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not load comments.",
            )
        })?;
    Ok(Json(comments))
}

pub async fn create_comment(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(listing_id): Path<Uuid>,
    Json(input): Json<CreateCommentInput>,
) -> ApiResult<(StatusCode, Json<ExploreComment>)> {
    let body = input.body.trim();
    if body.is_empty() || body.len() > 5000 {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Comment must contain 1–5000 characters.",
        ));
    }
    let store = state.explore.as_ref().ok_or_else(|| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Explore storage is unavailable.",
        )
    })?;
    let comment = store
        .create_comment(listing_id, user.user_id, input.parent_comment_id, body)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not create comment.",
            )
        })?
        .ok_or_else(|| {
            error(
                StatusCode::NOT_FOUND,
                "Agent listing or parent comment not found.",
            )
        })?;
    Ok((StatusCode::CREATED, Json(comment)))
}

pub async fn edit_comment(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(comment_id): Path<Uuid>,
    Json(input): Json<EditCommentInput>,
) -> ApiResult<Json<ExploreComment>> {
    let body = input.body.trim();
    if body.is_empty() || body.len() > 5000 {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Comment must contain 1–5000 characters.",
        ));
    }
    let store = state.explore.as_ref().ok_or_else(|| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Explore storage is unavailable.",
        )
    })?;
    store
        .edit_comment(comment_id, user.user_id, body)
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Could not edit comment."))?
        .map(Json)
        .ok_or_else(|| {
            error(
                StatusCode::NOT_FOUND,
                "Comment not found or not owned by caller.",
            )
        })
}

pub async fn delete_comment(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(comment_id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let store = state.explore.as_ref().ok_or_else(|| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Explore storage is unavailable.",
        )
    })?;
    if store
        .delete_comment(comment_id, user.user_id)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not delete comment.",
            )
        })?
    {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(error(
            StatusCode::NOT_FOUND,
            "Comment not found or not owned by caller.",
        ))
    }
}

pub async fn like_listing(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(listing_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let store = state.explore.as_ref().ok_or_else(|| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Explore storage is unavailable.",
        )
    })?;
    if !store
        .listing_exists(listing_id)
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Could not load listing."))?
    {
        return Err(error(StatusCode::NOT_FOUND, "Agent listing not found."));
    }
    let liked = store
        .toggle_listing_like(listing_id, user.user_id)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not update reaction.",
            )
        })?;
    Ok(Json(serde_json::json!({ "liked": liked })))
}

pub async fn follow_listing(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(listing_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let store = state.explore.as_ref().ok_or_else(|| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Explore storage is unavailable.",
        )
    })?;
    if !store
        .listing_exists(listing_id)
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Could not load listing."))?
    {
        return Err(error(StatusCode::NOT_FOUND, "Agent listing not found."));
    }
    let following = store
        .toggle_follow(listing_id, user.user_id)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not update follow.",
            )
        })?;
    Ok(Json(serde_json::json!({ "following": following })))
}

pub async fn like_comment(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(comment_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    let store = state.explore.as_ref().ok_or_else(|| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Explore storage is unavailable.",
        )
    })?;
    let liked = store
        .toggle_comment_like(comment_id, user.user_id)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not update comment reaction.",
            )
        })?;
    Ok(Json(serde_json::json!({ "liked": liked })))
}

pub async fn report_content(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Json(input): Json<ReportInput>,
) -> ApiResult<StatusCode> {
    let reason = input.reason.trim();
    if reason.is_empty() || reason.len() > 1000 {
        return Err(error(
            StatusCode::BAD_REQUEST,
            "Report reason must contain 1–1000 characters.",
        ));
    }
    let store = state.explore.as_ref().ok_or_else(|| {
        error(
            StatusCode::SERVICE_UNAVAILABLE,
            "Explore storage is unavailable.",
        )
    })?;
    if store
        .report(input.listing_id, input.comment_id, user.user_id, reason)
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "API operation failed");
            error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "Could not submit report.",
            )
        })?
    {
        Ok(StatusCode::CREATED)
    } else {
        Err(error(StatusCode::NOT_FOUND, "Reported content not found."))
    }
}

pub async fn list_reports(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(listing_id): Path<Uuid>,
    Query(query): Query<ExploreQuery>,
) -> ApiResult<Json<Vec<ModerationReport>>> {
    let store = state.explore.as_ref().ok_or_else(|| {
        error(StatusCode::SERVICE_UNAVAILABLE, "Explore storage is unavailable.")
    })?;
    let reports = store
        .list_reports(
            listing_id,
            user.user_id,
            query.limit.unwrap_or(50),
            query.offset.unwrap_or(0),
        )
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Could not load reports."))?
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "Agent listing not found or not owned by caller."))?;
    Ok(Json(reports))
}

pub async fn resolve_report(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(report_id): Path<Uuid>,
    Json(input): Json<ResolveReportInput>,
) -> ApiResult<StatusCode> {
    if input.action != "dismiss" && input.action != "hide_comment" {
        return Err(error(StatusCode::BAD_REQUEST, "Unsupported moderation action."));
    }
    let store = state.explore.as_ref().ok_or_else(|| {
        error(StatusCode::SERVICE_UNAVAILABLE, "Explore storage is unavailable.")
    })?;
    let resolved = store
        .resolve_report(report_id, user.user_id, &input.action)
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Could not resolve report."))?;
    if resolved.is_some() {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(error(StatusCode::NOT_FOUND, "Report not found or not owned by caller."))
    }
}

pub async fn list_notifications(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Query(query): Query<ExploreQuery>,
) -> ApiResult<Json<crate::storage::mongo_entities::MongoNotificationPage>> {
    let page = state
        .list_notifications(user.user_id, query.limit.unwrap_or(30), query.offset.unwrap_or(0))
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Could not load notifications."))?;
    Ok(Json(page))
}

pub async fn mark_notification_read(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(notification_id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    if state
        .mark_notification_read(notification_id, user.user_id)
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Could not mark notification as read."))?
    {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(error(StatusCode::NOT_FOUND, "Notification not found or already read."))
    }
}

pub async fn mark_all_notifications_read(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
) -> ApiResult<Json<serde_json::Value>> {
    let updated = state
        .mark_all_notifications_read(user.user_id)
        .await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Could not mark notifications as read."))?;
    Ok(Json(serde_json::json!({ "updated": updated })))
}


#[derive(Debug, Deserialize)]
pub struct SetPeopleVisibilityInput {
    pub discoverable: bool,
}

pub async fn list_people(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Query(query): Query<ExploreQuery>,
) -> ApiResult<Json<Vec<ExplorePerson>>> {
    let store = state.explore.as_ref().ok_or_else(|| error(StatusCode::SERVICE_UNAVAILABLE, "Explore storage is unavailable."))?;
    let people = store.list_people(user.user_id, query.limit.unwrap_or(20), query.offset.unwrap_or(0))
        .await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "people discovery failed");
            error(StatusCode::INTERNAL_SERVER_ERROR, "Could not load people.")
        })?;
    Ok(Json(people))
}

pub async fn get_people_visibility(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
) -> ApiResult<Json<serde_json::Value>> {
    let store = state.explore.as_ref().ok_or_else(|| error(StatusCode::SERVICE_UNAVAILABLE, "Explore storage is unavailable."))?;
    let discoverable = store.people_discoverable(user.user_id).await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Could not load profile visibility."))?;
    Ok(Json(serde_json::json!({ "discoverable": discoverable })))
}

pub async fn set_people_visibility(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Json(input): Json<SetPeopleVisibilityInput>,
) -> ApiResult<Json<serde_json::Value>> {
    let store = state.explore.as_ref().ok_or_else(|| error(StatusCode::SERVICE_UNAVAILABLE, "Explore storage is unavailable."))?;
    if !store.set_people_discoverable(user.user_id, input.discoverable).await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Could not update profile visibility."))? {
        return Err(error(StatusCode::NOT_FOUND, "Profile not found."));
    }
    Ok(Json(serde_json::json!({ "discoverable": input.discoverable })))
}


pub async fn follow_person(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Path(person_id): Path<Uuid>,
) -> ApiResult<Json<serde_json::Value>> {
    if person_id == user.user_id { return Err(error(StatusCode::BAD_REQUEST, "You cannot follow your own profile.")); }
    let store = state.explore.as_ref().ok_or_else(|| error(StatusCode::SERVICE_UNAVAILABLE, "Explore storage is unavailable."))?;
    if !store.person_is_discoverable(person_id).await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Could not load person profile."))? {
        return Err(error(StatusCode::NOT_FOUND, "Public profile not found."));
    }
    let following = store.toggle_person_follow(person_id, user.user_id).await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Could not update connection."))?;
    Ok(Json(serde_json::json!({ "following": following })))
}


#[derive(Debug, Deserialize)]
pub struct UpdatePublicProfileInput {
    pub headline: Option<String>,
    pub bio: Option<String>,
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub services: Vec<String>,
    pub location: Option<String>,
    pub discoverable: bool,
}

pub async fn update_public_profile(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Json(input): Json<UpdatePublicProfileInput>,
) -> ApiResult<Json<serde_json::Value>> {
    let store = state.explore.as_ref().ok_or_else(|| error(StatusCode::SERVICE_UNAVAILABLE, "Explore storage is unavailable."))?;
    let clean = |value: Option<String>, max: usize| value.map(|item| item.trim().chars().take(max).collect::<String>()).filter(|item| !item.is_empty());
    let skills = input.skills.into_iter().map(|v| v.trim().chars().take(60).collect::<String>()).filter(|v| !v.is_empty()).take(30).collect();
    let services = input.services.into_iter().map(|v| v.trim().chars().take(60).collect::<String>()).filter(|v| !v.is_empty()).take(30).collect();
    let updated = store.update_public_profile(user.user_id, clean(input.headline, 120), clean(input.bio, 800), skills, services, clean(input.location, 120), input.discoverable)
        .await.map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Could not update your public profile."))?;
    if !updated { return Err(error(StatusCode::NOT_FOUND, "Profile not found.")); }
    Ok(Json(serde_json::json!({ "updated": true })))
}

pub async fn match_people(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Query(query): Query<ExploreQuery>,
) -> ApiResult<Json<Vec<ExplorePerson>>> {
    let store = state.explore.as_ref().ok_or_else(|| error(StatusCode::SERVICE_UNAVAILABLE, "Explore storage is unavailable."))?;
    let term = query.q.as_deref().unwrap_or("");
    if term.trim().is_empty() { return Err(error(StatusCode::BAD_REQUEST, "A search query is required.")); }
    let people = store.match_people(user.user_id, term, query.limit.unwrap_or(10)).await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Could not match public profiles."))?;
    Ok(Json(people))
}


pub async fn match_agents(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
    Query(query): Query<ExploreQuery>,
) -> ApiResult<Json<Vec<ExploreAgent>>> {
    let store = state.explore.as_ref().ok_or_else(|| error(StatusCode::SERVICE_UNAVAILABLE, "Explore storage is unavailable."))?;
    let term = query.q.as_deref().unwrap_or("");
    if term.trim().is_empty() { return Err(error(StatusCode::BAD_REQUEST, "A search query is required.")); }
    let agents = store.match_agents(user.user_id, term, query.limit.unwrap_or(8)).await
        .map_err(|cause| {
            tracing::error!(error = %cause, module = module_path!(), "AI agent matching failed");
            error(StatusCode::INTERNAL_SERVER_ERROR, "Could not match published AI agents.")
        })?;
    Ok(Json(agents))
}

pub async fn get_own_public_profile(
    State(state): State<AppState>,
    Extension(user): Extension<Arc<AuthenticatedUser>>,
) -> ApiResult<Json<ExplorePerson>> {
    let store = state.explore.as_ref().ok_or_else(|| error(StatusCode::SERVICE_UNAVAILABLE, "Explore storage is unavailable."))?;
    let profile = store.get_own_public_profile(user.user_id).await
        .map_err(|_| error(StatusCode::INTERNAL_SERVER_ERROR, "Could not load your public profile."))?
        .ok_or_else(|| error(StatusCode::NOT_FOUND, "Profile not found."))?;
    Ok(Json(profile))
}
