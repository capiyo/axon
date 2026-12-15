//! Process-local health for background workers. A heartbeat is recorded only
//! after the worker's real unit of work completes successfully.
use chrono::{DateTime, Duration, Utc};
use serde::Serialize;
use std::{collections::BTreeMap, future::Future, sync::{Arc, Mutex}, time::Duration as StdDuration};

#[derive(Debug, Clone, Serialize)]
pub struct WorkerHealth {
    pub name: String,
    pub required_for_readiness: bool,
    pub status: String,
    pub started_at: DateTime<Utc>,
    pub last_success_at: Option<DateTime<Utc>>,
    pub last_error: Option<String>,
    pub consecutive_failures: u64,
    pub restart_count: u64,
    pub stale_after_seconds: i64,
}

#[derive(Clone, Default)]
pub struct WorkerHealthRegistry {
    workers: Arc<Mutex<BTreeMap<String, WorkerHealth>>>,
}

impl WorkerHealthRegistry {
    pub fn register(&self, name: impl Into<String>, required_for_readiness: bool) {
        self.register_with_stale_after(name, required_for_readiness, 900);
    }

    pub fn register_with_stale_after(
        &self,
        name: impl Into<String>,
        required_for_readiness: bool,
        stale_after_seconds: i64,
    ) {
        let name = name.into();
        if let Ok(mut workers) = self.workers.lock() {
            workers.entry(name.clone()).or_insert_with(|| WorkerHealth {
                name,
                required_for_readiness,
                status: "starting".into(),
                started_at: Utc::now(),
                last_success_at: None,
                last_error: None,
                consecutive_failures: 0,
                restart_count: 0,
                stale_after_seconds: stale_after_seconds.max(60),
            });
        }
    }

    pub fn mark_success(&self, name: &str) {
        if let Ok(mut workers) = self.workers.lock() {
            if let Some(worker) = workers.get_mut(name) {
                worker.status = "healthy".into();
                worker.last_success_at = Some(Utc::now());
                worker.last_error = None;
                worker.consecutive_failures = 0;
            }
        }
    }

    pub fn mark_restart(&self, name: &str) {
        if let Ok(mut workers) = self.workers.lock() {
            if let Some(worker) = workers.get_mut(name) {
                worker.restart_count = worker.restart_count.saturating_add(1);
                worker.status = "restarting".into();
            }
        }
    }

    pub fn mark_disabled(&self, name: &str) {
        if let Ok(mut workers) = self.workers.lock() {
            if let Some(worker) = workers.get_mut(name) {
                worker.status = "disabled".into();
                worker.last_error = None;
            }
        }
    }

    pub fn mark_failure(&self, name: &str, error: impl Into<String>) {
        if let Ok(mut workers) = self.workers.lock() {
            if let Some(worker) = workers.get_mut(name) {
                worker.status = "degraded".into();
                worker.last_error = Some(error.into());
                worker.consecutive_failures = worker.consecutive_failures.saturating_add(1);
            }
        }
    }

    pub fn snapshot(&self) -> Vec<WorkerHealth> {
        self.snapshot_at(Utc::now())
    }

    fn snapshot_at(&self, now: DateTime<Utc>) -> Vec<WorkerHealth> {
        let Ok(workers) = self.workers.lock() else { return Vec::new() };
        workers.values().cloned().map(|mut worker| {
            let reference_time = worker.last_success_at.unwrap_or(worker.started_at);
            if worker.status != "disabled" && now - reference_time > Duration::seconds(worker.stale_after_seconds) {
                worker.status = "stale".into();
            }
            // /ready is public; never serialize provider, database, or secret-bearing
            // error strings. Detailed causes remain in structured server logs.
            if worker.last_error.is_some() {
                worker.last_error = Some("worker operation failed; details are in server logs".into());
            }
            worker
        }).collect()
    }

    pub fn required_workers_ready(&self) -> bool {
        self.required_workers_ready_at(Utc::now())
    }

    fn required_workers_ready_at(&self, now: DateTime<Utc>) -> bool {
        self.snapshot_at(now).iter().filter(|worker| worker.required_for_readiness)
            .all(|worker| worker.status == "healthy")
    }
}

/// Runs a worker under a retained JoinHandle. Unexpected return and panic are
/// treated as failures; recoverable workers are restarted with capped backoff.
/// Worker code must report success only after completing its real operation.
pub fn spawn_supervised<F, Fut>(
    name: &'static str,
    registry: WorkerHealthRegistry,
    factory: F,
) -> tokio::task::JoinHandle<()>
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    tokio::spawn(async move {
        let mut restart_delay = StdDuration::from_secs(1);
        loop {
            let task = tokio::spawn(factory());
            match task.await {
                Ok(()) => registry.mark_failure(name, "worker exited unexpectedly"),
                Err(error) => registry.mark_failure(name, format!("worker task terminated: {error}")),
            }
            registry.mark_restart(name);
            tracing::error!(worker = name, retry_in_seconds = restart_delay.as_secs(), "background worker terminated; restarting");
            tokio::time::sleep(restart_delay).await;
            restart_delay = (restart_delay * 2).min(StdDuration::from_secs(60));
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn worker_transitions_from_starting_to_healthy_and_degraded() {
        let registry = WorkerHealthRegistry::default();
        registry.register("geometry", false);
        assert_eq!(registry.snapshot()[0].status, "starting");
        registry.mark_success("geometry");
        assert_eq!(registry.snapshot()[0].status, "healthy");
        registry.mark_failure("geometry", "temporary MongoDB failure");
        let worker = &registry.snapshot()[0];
        assert_eq!(worker.status, "degraded");
        assert_eq!(worker.consecutive_failures, 1);
    }

    #[test]
    fn workers_that_never_complete_a_pass_become_stale() {
        let registry = WorkerHealthRegistry::default();
        registry.register("geometry", false);
        let now = Utc::now() + Duration::minutes(16);
        assert_eq!(registry.snapshot_at(now)[0].status, "stale");
    }

    #[test]
    fn stale_success_is_not_reported_as_healthy() {
        let registry = WorkerHealthRegistry::default();
        registry.register("geometry", true);
        registry.mark_success("geometry");
        let now = Utc::now() + Duration::minutes(16);
        assert_eq!(registry.snapshot_at(now)[0].status, "stale");
        assert!(!registry.required_workers_ready_at(now));
    }

    #[test]
    fn intentionally_disabled_workers_do_not_become_stale() {
        let registry = WorkerHealthRegistry::default();
        registry.register("qualification", false);
        registry.mark_disabled("qualification");
        let now = Utc::now() + Duration::days(2);
        assert_eq!(registry.snapshot_at(now)[0].status, "disabled");
    }

    #[test]
    fn restart_attempts_are_counted_and_not_reported_healthy() {
        let registry = WorkerHealthRegistry::default();
        registry.register("geometry", false);
        registry.mark_restart("geometry");
        let worker = &registry.snapshot()[0];
        assert_eq!(worker.restart_count, 1);
        assert_eq!(worker.status, "restarting");
    }

    #[test]
    fn required_workers_must_complete_a_real_pass_before_readiness() {
        let registry = WorkerHealthRegistry::default();
        registry.register("memory_epochs", true);
        assert!(!registry.required_workers_ready());
        registry.mark_success("memory_epochs");
        assert!(registry.required_workers_ready());
    }

    #[test]
    fn optional_starting_workers_do_not_block_readiness() {
        let registry = WorkerHealthRegistry::default();
        registry.register("geometry", false);
        assert!(registry.required_workers_ready());
    }
}
