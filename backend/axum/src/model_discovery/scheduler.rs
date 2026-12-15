// Supervised periodic model-catalog discovery.
// Discovery writes candidates only; approval, provider terms review, health
// checks and canary execution remain mandatory before a model can be assigned.

use crate::AppState;
use std::env;

pub async fn run_discovery_scheduler(state: AppState) {
    let seconds = env::var("FUTURE_MODEL_DISCOVERY_INTERVAL_SECONDS")
        .ok()
        .and_then(|value| value.parse::<u64>().ok())
        .filter(|value| (300..=86_400).contains(value))
        .unwrap_or(6 * 60 * 60);
    let mut schedule = tokio::time::interval(Duration::from_secs(seconds));
    schedule.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);

    loop {
        schedule.tick().await;
        let providers = match state.list_entities(EntityKind::Provider, None).await {
            Ok(entities) => entities.into_iter().filter_map(|entity| match entity {
                StoredEntity::Provider(provider)
                    if provider.discovery_enabled && provider.status == "active" =>
                {
                    Some(provider)
                }
                _ => None,
            }).collect::<Vec<_>>(),
            Err(error) => {
                state.worker_health.mark_failure("model_discovery", error.to_string());
                tracing::warn!(%error, "scheduled provider discovery could not load registry providers");
                continue;
            }
        };

        if providers.is_empty() {
            state.worker_health.mark_success("model_discovery");
            tracing::debug!("scheduled provider discovery found no enabled, active registry providers");
            continue;
        }

        match crate::handlers::supervisor::discover_models_for_task(&state, &providers).await {
            Ok(discovered) => {
                state.worker_health.mark_success("model_discovery");
                tracing::info!(
                    provider_count = providers.len(),
                    discovered_candidates = discovered,
                    "scheduled provider model discovery completed"
                );
            }
            Err(error) => {
                state.worker_health.mark_failure("model_discovery", error.to_string());
                tracing::warn!(
                    %error,
                    provider_count = providers.len(),
                    "scheduled provider model discovery failed; existing registry snapshot retained"
                );
            }
        }
    }
}
