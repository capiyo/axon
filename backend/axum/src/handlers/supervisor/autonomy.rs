pub(super) const CHAT_DELIVERABLE_LIMIT: usize = 60_000;

/// Prefer the complete saved artifact over a short worker summary.
/// Only the Session copy is bounded; persisted artifacts remain unchanged.
pub(super) fn deliverable_for_chat(summary: &str, artifact: &str) -> String {
    let source = if artifact.trim().is_empty() {
        summary
    } else {
        artifact
    };

    if source.chars().count() <= CHAT_DELIVERABLE_LIMIT {
        return source.to_owned();
    }

    let marker = "\n\n[Shortened for chat. The complete artifact remains saved in Future.]";
    let available = CHAT_DELIVERABLE_LIMIT.saturating_sub(marker.chars().count());
    let prefix = source.chars().take(available).collect::<String>();
    format!("{prefix}{marker}")
}
// Autonomous driving of supervisor runs.
//
// `execute_assigned_run` makes one pass and returns an error on any provider,
// storage or lease problem. Without a driver, one transient failure paused the
// run until a person pressed retry, a restart raced the previous worker's still
// valid lease, and a run created before any provider runtime was available was never
// reconsidered. This file adds:
//   * `drive_run_autonomously`: bounded retries with backoff, patient about
//     lease conflicts, and at most two chat notices per streak.
//   * `run_supervisor_watchdog`: periodically re-drives stalled runs and
//     assigns runs that were saved while no eligible runtime was available.
// Execution uses available, validated provider runtimes; provider billing and technical limits still apply.

static ACTIVE_DRIVERS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<Uuid>>> =
    std::sync::OnceLock::new();
static REVIVALS: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<Uuid, (std::time::Instant, u32)>>> =
    std::sync::OnceLock::new();
static ASSIGNMENT_TRIES: std::sync::OnceLock<std::sync::Mutex<std::collections::HashMap<Uuid, std::time::Instant>>> =
    std::sync::OnceLock::new();

fn autonomy_env_u64(name: &str, default: u64) -> u64 {
    std::env::var(name)
        .ok()
        .and_then(|value| value.trim().parse().ok())
        .unwrap_or(default)
}

fn run_is_terminal(run: &SupervisorRun) -> bool {
    matches!(
        run.status,
        SupervisorRunStatus::Accepted | SupervisorRunStatus::Failed | SupervisorRunStatus::NeedsHuman
    )
}

/// Exponential backoff: 5s, 10s, 20s ... capped at five minutes.
fn autonomy_backoff(attempt: u32) -> std::time::Duration {
    std::time::Duration::from_secs((5u64 << attempt.min(6)).min(300))
}

/// Add stable per-run/per-attempt jitter so concurrent recoveries do not all
/// hammer a provider at the same instant. The total delay remains bounded.
fn autonomy_backoff_with_jitter(run_id: Uuid, attempt: u32) -> std::time::Duration {
    let base = autonomy_backoff(attempt);
    let jitter_ceiling = (base.as_secs() / 5).clamp(1, 30);
    let seed = run_id.as_bytes().iter().enumerate().fold(
        u64::from(attempt),
        |value, (index, byte)| value.wrapping_mul(33).wrapping_add(u64::from(*byte) + index as u64),
    );
    let jitter = seed % (jitter_ceiling + 1);
    std::time::Duration::from_secs(base.as_secs().saturating_add(jitter).min(330))
}

struct DriverGuard(Uuid);

impl DriverGuard {
    fn acquire(run_id: Uuid) -> Option<Self> {
        let drivers = ACTIVE_DRIVERS.get_or_init(Default::default);
        let mut active = drivers.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        active.insert(run_id).then(|| Self(run_id))
    }
}

impl Drop for DriverGuard {
    fn drop(&mut self) {
        if let Some(drivers) = ACTIVE_DRIVERS.get() {
            drivers
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .remove(&self.0);
        }
    }
}

fn is_driven(run_id: Uuid) -> bool {
    ACTIVE_DRIVERS
        .get()
        .is_some_and(|drivers| drivers.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).contains(&run_id))
}

fn recovery_user(run: &SupervisorRun) -> Arc<AuthenticatedUser> {
    Arc::new(AuthenticatedUser {
        user_id: run.created_by,
        identity_subject: format!("axon:supervisor-autonomy:{}", run.id),
        email: None,
        personal_workspace_id: run.workspace_id,
        is_platform_admin: false,
    })
}

/// Reconcile the durable user-message outbox into supervisor runs. The outbox
/// state lives on the original MongoDB chat_messages row, so a crash between
/// message persistence and task scheduling cannot discard accepted work.
pub async fn resume_pending_chat_intakes(state: AppState) -> Result<(), String> {
    let Some(chat_store) = state.chat_memory.clone() else {
        return Err("MongoDB chat store unavailable".to_owned());
    };
    let pending = match chat_store.list_pending_supervisor_intakes(250).await {
        Ok(items) => items,
        Err(error) => {
            tracing::error!(%error, "durable autonomous chat intake scan failed");
            return Err(error.to_string());
        }
    };
    for item in pending {
        let attempts = item.attempts.saturating_add(1);
        if crate::handlers::chats::is_trivial_message(&item.objective) {
            if let Err(error) = chat_store.record_supervisor_intake_result(
                item.message_id, true, false, None, attempts,
            ).await {
                tracing::error!(%error, message_id = %item.message_id, "trivial chat intake could not be acknowledged");
                return Err(error.to_string());
            }
            continue;
        }

        let title = if item.title.trim().is_empty() { "New conversation".to_owned() } else { item.title };
        let user = Arc::new(AuthenticatedUser {
            user_id: item.owner_id,
            identity_subject: format!("future:chat-intake-recovery:{}", item.message_id),
            email: None,
            personal_workspace_id: item.workspace_id,
            is_platform_admin: false,
        });
        let request = CreateSupervisorRun {
            title,
            objective: item.objective,
            category: "general".to_owned(),
            level: TaskLevel::Normal,
            required_abilities: Default::default(),
            required_context_tokens: 0,
            privacy: None,
            source_chat_id: Some(item.chat_id),
            source_message_id: Some(item.message_id),
        };
        let result = create_run(
            State(state.clone()),
            Extension(user),
            Path(item.workspace_id),
            Json(request),
        ).await;
        match result {
            Ok(_) => {
                if let Err(error) = chat_store.record_supervisor_intake_result(
                    item.message_id, true, false, None, attempts,
                ).await {
                    // Reconciliation will safely call create_run again; the
                    // deterministic source-message run ID makes this idempotent.
                    tracing::error!(%error, message_id = %item.message_id, "supervisor run started but intake acknowledgement failed");
                    return Err(error.to_string());
                }
            }
            Err((status, _)) => {
                tracing::warn!(
                    %status,
                    message_id = %item.message_id,
                    attempts,
                    "autonomous chat intake failed; durable outbox will retry"
                );
                let retryable = status.is_server_error()
                    || matches!(status.as_u16(), 408 | 409 | 425 | 429);
                let intake_error_code = status.as_u16().to_string();
                if let Err(error) = chat_store.record_supervisor_intake_result(
                    item.message_id,
                    false,
                    retryable,
                    Some(&intake_error_code),
                    attempts,
                ).await {
                    tracing::error!(%error, message_id = %item.message_id, "failed to record autonomous intake failure");
                    return Err(error.to_string());
                }
                if !retryable {
                    let notice = crate::chat_memory::CreateMessage {
                        role: "assistant".to_owned(),
                        content: format!(
                            "Future saved your prompt, but could not start autonomous execution ({}). The request needs an authorization or configuration correction before it can continue.",
                            status.as_u16()
                        ),
                        answered_by: Some("Future".to_owned()),
                        client_message_id: None,
                    };
                    match chat_store.append_message(
                        item.workspace_id,
                        item.chat_id,
                        &format!("human:{}", item.owner_id),
                        notice,
                    ).await {
                        Ok(Some(message)) => {
                            state.publish_realtime(crate::realtime::RealtimeEvent::new_for_user(
                                item.workspace_id,
                                Some(item.chat_id),
                                item.owner_id,
                                "chat.message.created",
                                json!({"message_id":message.id,"role":message.role,"created_at":message.created_at}),
                            )).await;
                            if let Some(cache) = &state.cache {
                                let namespace = format!("chat-detail:{}:{}", item.workspace_id, item.owner_id);
                                if let Err(error) = cache.invalidate_namespace(&namespace).await {
                                    tracing::warn!(%error, message_id = %item.message_id, "Session cache invalidation failed after intake failure notice");
                                }
                            }
                        }
                        Ok(None) => tracing::warn!(message_id = %item.message_id, "permanent intake failure notice could not find its Session"),
                        Err(error) => {
                            tracing::error!(%error, message_id = %item.message_id, "permanent intake failure notice could not be saved");
                            return Err(error.to_string());
                        },
                    }
                }
            }
        }
    }
    Ok(())
}

/// Continuously reconcile messages whose supervisor intake was interrupted or
/// failed transiently. Retry delay is persisted on the message, not in memory.
pub async fn run_chat_intake_recovery(state: AppState) {
    use futures_util::FutureExt;

    let interval = autonomy_env_u64("FUTURE_CHAT_INTAKE_RECOVERY_SECS", 30).clamp(5, 300);
    loop {
        let pass = std::panic::AssertUnwindSafe(resume_pending_chat_intakes(state.clone()))
            .catch_unwind()
            .await;
        match pass {
            Ok(Ok(())) => state.worker_health.mark_success("chat_intake_recovery"),
            Ok(Err(error)) => {
                state.worker_health.mark_failure("chat_intake_recovery", error);
                tracing::warn!("durable chat intake recovery did not complete; the worker will retry");
            }
            Err(_) => {
                state.worker_health.mark_failure("chat_intake_recovery", "recovery pass panicked");
                tracing::error!("durable chat intake recovery pass panicked; the worker will retry");
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(interval)).await;
    }
}

async fn publish_autonomy_notice(
    state: &AppState,
    user: &AuthenticatedUser,
    workspace_id: Uuid,
    run_id: Uuid,
    notice: String,
) {
    let run_lock = state.lock_supervisor_run(run_id).await;
    let _guard = run_lock.lock().await;
    let Ok(mut run) = find_run(state, workspace_id, run_id).await else {
        return;
    };
    if run_is_terminal(&run) {
        return;
    }
    let source_chat_id = run.source_chat_id;
    run.assignment_notice = Some(notice.clone());
    if let Err((status, _)) = persist_run(state, user, run, "supervisor_run.autonomy_notice").await {
        tracing::warn!(%status, %run_id, "could not persist autonomy notice");
    }
    if let (Some(chat_id), Some(chat_store)) = (source_chat_id, state.chat_memory.as_ref()) {
        if let Err(error) = chat_store
            .append_supervisor_response(workspace_id, chat_id, user.user_id, run_id, notice)
            .await
        {
            tracing::warn!(%error, %run_id, "could not publish autonomy notice to the source Session");
        }
        if let Some(cache) = &state.cache {
            let namespace = format!("chat-detail:{workspace_id}:{}", user.user_id);
            if let Err(error) = cache.invalidate_namespace(&namespace).await {
                tracing::warn!(%error, %run_id, "source Session cache invalidation failed after autonomy notice");
            }
        }
    }
}

/// Drive one assigned run to a terminal state, retrying transient failures.
/// Idempotent per process: a second caller for the same run returns at once.
pub(crate) async fn drive_run_autonomously(
    state: AppState,
    user: Arc<AuthenticatedUser>,
    workspace_id: Uuid,
    run_id: Uuid,
) {
    let Some(_guard) = DriverGuard::acquire(run_id) else {
        return;
    };
    let max_attempts = autonomy_env_u64("FUTURE_SUPERVISOR_MAX_ATTEMPTS", 6).clamp(1, 50) as u32;
    // The worker lease lasts 120s; waiting 12 x 15s outlasts a crashed owner.
    let max_conflict_waits = autonomy_env_u64("FUTURE_SUPERVISOR_CONFLICT_WAITS", 12).clamp(1, 120) as u32;
    let mut attempt = 0u32;
    let mut conflict_waits = 0u32;
    let mut notified = false;
    let mut last_status = StatusCode::INTERNAL_SERVER_ERROR;

    loop {
        match execute_assigned_run(&state, user.clone(), workspace_id, run_id).await {
            Ok(run) if run_is_terminal(&run) => {
                if let Some(revivals) = REVIVALS.get() {
                    revivals.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(&run_id);
                }
                return;
            }
            Ok(_) => {
                attempt += 1;
            }
            Err((status, _)) => {
                last_status = status;
                if status == StatusCode::CONFLICT && conflict_waits < max_conflict_waits {
                    conflict_waits += 1;
                    tokio::time::sleep(std::time::Duration::from_secs(15)).await;
                    if find_run(&state, workspace_id, run_id).await.is_ok_and(|run| run_is_terminal(&run)) {
                        return;
                    }
                    continue;
                }
                attempt += 1;
                if !notified && attempt < max_attempts {
                    notified = true;
                    publish_autonomy_notice(
                        &state,
                        &user,
                        workspace_id,
                        run_id,
                        format!(
                            "Automatic agent execution hit a problem ({status}). Future is retrying automatically; no action is needed."
                        ),
                    )
                    .await;
                }
            }
        }
        if attempt >= max_attempts {
            let cooldown_minutes = autonomy_env_u64("FUTURE_SUPERVISOR_COOLDOWN_SECS", 900) / 60;
            REVIVALS
                .get_or_init(Default::default)
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .entry(run_id)
                .and_modify(|entry| entry.0 = std::time::Instant::now())
                .or_insert((std::time::Instant::now(), 0));
            tracing::warn!(%run_id, %last_status, attempts = attempt, "autonomous supervisor execution exhausted its retries");
            publish_autonomy_notice(
                &state,
                &user,
                workspace_id,
                run_id,
                format!(
                    "Automatic execution could not complete after {attempt} attempts (last error {last_status}). Future will try again in about {cooldown_minutes} minutes; the saved run keeps all progress."
                ),
            )
            .await;
            return;
        }
        tokio::time::sleep(autonomy_backoff_with_jitter(run_id, attempt)).await;
        if find_run(&state, workspace_id, run_id).await.is_ok_and(|run| run_is_terminal(&run)) {
            return;
        }
    }
}

fn revival_allowed(run_id: Uuid) -> bool {
    let cooldown = std::time::Duration::from_secs(autonomy_env_u64("FUTURE_SUPERVISOR_COOLDOWN_SECS", 900));
    let mut revivals = REVIVALS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match revivals.get_mut(&run_id) {
        None => true,
        Some((last_exhausted, count)) => {
            if last_exhausted.elapsed() < cooldown {
                return false;
            }
            // The cooldown bounds retries; a lifetime retry cap would strand
            // durable work permanently after a long provider outage.
            *count = count.saturating_add(1);
            true
        }
    }
}

fn assignment_try_allowed(run_id: Uuid) -> bool {
    let spacing = std::time::Duration::from_secs(autonomy_env_u64("FUTURE_SUPERVISOR_ASSIGN_RETRY_SECS", 60));
    let mut tries = ASSIGNMENT_TRIES
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    match tries.get(&run_id) {
        Some(last) if last.elapsed() < spacing => false,
        _ => {
            tries.insert(run_id, std::time::Instant::now());
            true
        }
    }
}

/// A saved run without an agent team remains eligible indefinitely. Provider
/// outages must not turn persisted user work into an expired manual task.
fn awaiting_assignment(run: &SupervisorRun) -> bool {
    run.created_by != Uuid::nil()
        && run.source_chat_id.is_some()
        && run.assignment_level.is_none()
        && run.assignment_decisions.is_empty()
        && run.assignment_profile.is_some()
        && !run_is_terminal(run)
}

/// Try to assign an agent team to a run that was saved without one.
/// Returns true when execution was started.
async fn assign_waiting_run(state: &AppState, workspace_id: Uuid, run_id: Uuid) -> bool {
    let run_lock = state.lock_supervisor_run(run_id).await;
    let guard = run_lock.lock().await;
    let Ok(mut run) = find_run(state, workspace_id, run_id).await else {
        return false;
    };
    if run.assignment_level.is_some() || !run.assignment_decisions.is_empty() || run_is_terminal(&run) {
        return false;
    }
    let Some(mut profile) = run.assignment_profile.clone() else {
        return false;
    };
    let providers: Vec<ModelProvider> = match state.list_entities(EntityKind::Provider, None).await {
        Ok(entities) => entities
            .into_iter()
            .filter_map(|entity| match entity {
                StoredEntity::Provider(item) => Some(item),
                _ => None,
            })
            .collect(),
        Err(_) => return false,
    };
    if let Err(error) = discover_models_for_task(state, &providers).await {
        tracing::warn!(%error, %run_id, "provider model discovery refresh failed during assignment recovery; using persisted registry snapshot");
    }
    let models: Vec<ModelRecord> = match state.list_entities(EntityKind::Model, None).await {
        Ok(entities) => entities
            .into_iter()
            .filter_map(|entity| match entity {
                StoredEntity::Model(item) => Some(item),
                _ => None,
            })
            .collect(),
        Err(_) => return false,
    };
    let stats: Vec<ModelStat> = match state.list_entities(EntityKind::ModelStat, None).await {
        Ok(entities) => entities
            .into_iter()
            .filter_map(|entity| match entity {
                StoredEntity::ModelStat(item) => Some(item),
                _ => None,
            })
            .collect(),
        Err(_) => return false,
    };
    // Assignment recovery has no Future-imposed daily spend ceiling.
    // Provider billing and provider-side limits remain authoritative.
    profile.daily_budget_remaining_micros = u64::MAX;
    let Ok(plan) = state.assignment_engine().assign(&profile, &providers, &models, &stats) else {
        return false;
    };

    run.assignment_level = Some(plan.level);
    run.planner_model_id = plan
        .decisions
        .iter()
        .find(|decision| decision.role == AssignmentRole::ChecklistWriter)
        .map(|decision| decision.chosen_model_id);
    run.assignment_notice = if plan.notices.is_empty() {
        None
    } else {
        Some(plan.notices.join(" "))
    };
    run.assignment_decisions = plan.decisions;
    run.assignment_profile = Some(profile);
    run.updated_at = Utc::now();
    let related_entities = run
        .assignment_decisions
        .iter()
        .cloned()
        .map(StoredEntity::AssignmentDecision)
        .collect();
    if state
        .persist_entity(
            StoredEntity::SupervisorRun(run.clone()),
            related_entities,
            AuditEvent::attributed(
                "system:supervisor-autonomy",
                Some(workspace_id),
                "supervisor_run.assignment_recovered",
                "supervisor_run",
                run.id.to_string(),
                json!({
                    "assignment_level": run.assignment_level,
                    "assignment_decisions": run.assignment_decisions.len(),
                }),
            ),
        )
        .await
        .is_err()
    {
        return false;
    }
    state.supervisor_runs.write().await.insert(run.id, run.clone());
    if let (Some(chat_id), Some(chat_store)) = (run.source_chat_id, state.chat_memory.as_ref()) {
        if let Err(error) = chat_store
            .append_supervisor_response(
                workspace_id,
                chat_id,
                run.created_by,
                run.id,
                "An eligible agent runtime is now available. Future has resumed this request automatically."
                    .to_owned(),
            )
            .await
        {
            tracing::warn!(%error, %run_id, "could not publish late assignment notice to the source Session");
        }
        if let Some(cache) = &state.cache {
            let namespace = format!("chat-detail:{workspace_id}:{}", run.created_by);
            if let Err(error) = cache.invalidate_namespace(&namespace).await {
                tracing::warn!(%error, %run_id, "source Session cache invalidation failed after late assignment");
            }
        }
    }
    drop(guard);
    tracing::info!(%run_id, "assigned an agent team to a previously unassigned run");
    true
}

/// One watchdog pass over every persisted run.
pub(crate) async fn watchdog_sweep(state: &AppState) {
    const MAX_CONCURRENT_DRIVERS: usize = 8;
    let runs: Vec<SupervisorRun> = state.supervisor_runs.read().await.values().cloned().collect();
    // JoinSet owns every driver. Dropping this sweep on shutdown aborts its
    // children, while the durable MongoDB run/worker leases remain recoverable.
    let mut drivers = tokio::task::JoinSet::new();
    for run in runs {
        if run.created_by == Uuid::nil() || run_is_terminal(&run) || is_driven(run.id) {
            continue;
        }
        let should_drive = if run.assignment_level.is_some() {
            revival_allowed(run.id)
        } else if awaiting_assignment(&run) && assignment_try_allowed(run.id) {
            assign_waiting_run(state, run.workspace_id, run.id).await
        } else {
            false
        };
        if !should_drive {
            continue;
        }
        while drivers.len() >= MAX_CONCURRENT_DRIVERS {
            if let Some(Err(error)) = drivers.join_next().await {
                tracing::warn!(%error, "supervisor recovery driver task failed");
            }
        }
        let recovery_state = state.clone();
        let user = recovery_user(&run);
        drivers.spawn(drive_run_autonomously(
            recovery_state,
            user,
            run.workspace_id,
            run.id,
        ));
    }
    while let Some(result) = drivers.join_next().await {
        if let Err(error) = result {
            tracing::warn!(%error, "supervisor recovery driver task failed");
        }
    }
}

/// Background watchdog. `FUTURE_SUPERVISOR_WATCHDOG_SECS=0` disables it.
pub async fn run_supervisor_watchdog(state: AppState) {
    use futures_util::FutureExt;

    let interval = autonomy_env_u64("FUTURE_SUPERVISOR_WATCHDOG_SECS", 30);
    if interval == 0 {
        state.worker_health.mark_disabled("supervisor_watchdog");
        tracing::info!("supervisor autonomy watchdog is disabled");
        return;
    }
    tokio::time::sleep(std::time::Duration::from_secs(15)).await;
    loop {
        let pass = std::panic::AssertUnwindSafe(watchdog_sweep(&state))
            .catch_unwind()
            .await;
        match pass {
            Ok(()) => state.worker_health.mark_success("supervisor_watchdog"),
            Err(_) => {
                state.worker_health.mark_failure("supervisor_watchdog", "watchdog pass panicked");
                tracing::error!("supervisor watchdog pass panicked; the worker will retry");
            }
        }
        tokio::time::sleep(std::time::Duration::from_secs(interval)).await;
    }
}

#[cfg(test)]
mod autonomy_tests {
    use super::*;

    #[test]
    fn backoff_doubles_and_caps_at_five_minutes() {
        assert_eq!(autonomy_backoff(0), std::time::Duration::from_secs(5));
        assert_eq!(autonomy_backoff(1), std::time::Duration::from_secs(10));
        assert_eq!(autonomy_backoff(3), std::time::Duration::from_secs(40));
        assert_eq!(autonomy_backoff(6), std::time::Duration::from_secs(300));
        assert_eq!(autonomy_backoff(40), std::time::Duration::from_secs(300));
    }

    #[test]
    fn recovery_backoff_jitter_is_stable_and_bounded() {
        let run_id = Uuid::new_v4();
        for attempt in 0..100 {
            let base = autonomy_backoff(attempt);
            let jittered = autonomy_backoff_with_jitter(run_id, attempt);
            assert!(jittered >= base);
            assert!(jittered <= std::time::Duration::from_secs(330));
            assert_eq!(jittered, autonomy_backoff_with_jitter(run_id, attempt));
        }
    }

    #[test]
    fn only_one_driver_may_own_a_run() {
        let run_id = Uuid::new_v4();
        let first = DriverGuard::acquire(run_id).expect("first driver acquires the run");
        assert!(is_driven(run_id));
        assert!(DriverGuard::acquire(run_id).is_none());
        drop(first);
        assert!(!is_driven(run_id));
        assert!(DriverGuard::acquire(run_id).is_some());
    }

    #[test]
    fn revivals_respect_cooldown_without_stranding_runs_after_a_lifetime_cap() {
        let run_id = Uuid::new_v4();
        assert!(revival_allowed(run_id), "a run that never exhausted retries may be driven");
        REVIVALS
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .insert(run_id, (std::time::Instant::now(), 0));
        assert!(!revival_allowed(run_id), "cooldown has not elapsed");
        REVIVALS
            .get_or_init(Default::default)
            .lock()
            .unwrap()
            .insert(run_id, (std::time::Instant::now() - std::time::Duration::from_secs(3_600), 400));
        assert!(revival_allowed(run_id), "durable runs must remain recoverable after prolonged outages");
    }

    #[test]
    fn assignment_attempts_are_spaced() {
        let run_id = Uuid::new_v4();
        assert!(assignment_try_allowed(run_id));
        assert!(!assignment_try_allowed(run_id));
    }

    #[test]
    fn chat_delivery_prefers_the_full_artifact_and_bounds_its_size() {
        assert_eq!(deliverable_for_chat("short summary", "the full answer"), "the full answer");
        assert_eq!(deliverable_for_chat("short summary", "   "), "short summary");
        let long = "x".repeat(CHAT_DELIVERABLE_LIMIT + 500);
        let delivered = deliverable_for_chat("summary", &long);
        assert!(delivered.contains("Shortened for chat"));
        assert!(delivered.chars().count() < long.chars().count());
        let exact = "y".repeat(CHAT_DELIVERABLE_LIMIT);
        assert_eq!(deliverable_for_chat("summary", &exact), exact);
    }
}
