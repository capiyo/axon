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

/// Shared process shutdown signal used by all managed background work.
static SHUTDOWN: std::sync::OnceLock<tokio::sync::watch::Sender<bool>> = std::sync::OnceLock::new();
static WORKER_HANDLES: std::sync::OnceLock<std::sync::Mutex<Vec<tokio::task::JoinHandle<()>>>> = std::sync::OnceLock::new();

fn shutdown_channel() -> tokio::sync::watch::Sender<bool> {
    SHUTDOWN.get_or_init(|| {
        let (sender, _) = tokio::sync::watch::channel(false);
        sender
    }).clone()
}

/// Spawn and retain a managed task. It is cancelled and awaited during shutdown.
pub fn spawn_managed<F>(future: F)
where
    F: Future<Output = ()> + Send + 'static,
{
    let mut shutdown = shutdown_channel().subscribe();
    let handle = tokio::spawn(async move {
        tokio::select! {
            _ = future => {},
            _ = shutdown.changed() => {},
        }
    });
    let mut handles = WORKER_HANDLES.get_or_init(Default::default)
        .lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    // Finite managed jobs may complete long before shutdown. Reap their
    // finished JoinHandles on each registration instead of retaining an
    // ever-growing list for the lifetime of the API process.
    handles.retain(|task| !task.is_finished());
    handles.push(handle);
}

/// Signal every worker to stop, then await their completion within one deadline.
/// Remaining tasks are aborted and joined so no task is detached at process exit.
pub async fn shutdown_workers(deadline: StdDuration) {
    let _ = shutdown_channel().send(true);
    let handles = {
        let mut stored = WORKER_HANDLES.get_or_init(Default::default)
            .lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        std::mem::take(&mut *stored)
    };
    let mut handles = handles;
    let joined = tokio::time::timeout(
        deadline,
        futures_util::future::join_all(handles.iter_mut()),
    ).await;
    if joined.is_err() {
        tracing::warn!("worker shutdown deadline elapsed; aborting remaining managed tasks");
        for handle in &handles {
            handle.abort();
        }
        for handle in handles {
            let _ = handle.await;
        }
    }
}

/// Runs a worker under a retained JoinHandle. Unexpected return and panic are
/// treated as failures; recoverable workers restart with capped backoff.
pub fn spawn_supervised<F, Fut>(
    name: &'static str,
    registry: WorkerHealthRegistry,
    factory: F,
)
where
    F: Fn() -> Fut + Send + Sync + 'static,
    Fut: Future<Output = ()> + Send + 'static,
{
    let mut shutdown = shutdown_channel().subscribe();
    let handle = tokio::spawn(async move {
        let mut restart_delay = StdDuration::from_secs(1);
        loop {
            let mut task = tokio::spawn(factory());
            tokio::select! {
                result = &mut task => {
                    match result {
                        Ok(()) => registry.mark_failure(name, "worker exited unexpectedly"),
                        Err(error) => registry.mark_failure(name, format!("worker task terminated: {error}")),
                    }
                    registry.mark_restart(name);
                    tracing::error!(worker = name, retry_in_seconds = restart_delay.as_secs(), "background worker terminated; restarting");
                    tokio::select! {
                        _ = tokio::time::sleep(restart_delay) => {},
                        _ = shutdown.changed() => break,
                    }
                    restart_delay = (restart_delay * 2).min(StdDuration::from_secs(60));
                }
                _ = shutdown.changed() => {
                    task.abort();
                    let _ = task.await;
                    break;
                }
            }
        }
    });
    let mut handles = WORKER_HANDLES.get_or_init(Default::default)
        .lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    // Finite managed jobs may complete long before shutdown. Reap their
    // finished JoinHandles on each registration instead of retaining an
    // ever-growing list for the lifetime of the API process.
    handles.retain(|task| !task.is_finished());
    handles.push(handle);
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
    #[tokio::test]
    async fn supervised_workers_restart_after_panic_and_shutdown_joins_tasks() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::time::Duration as TestDuration;

        struct DropSignal(Arc<AtomicBool>);
        impl Drop for DropSignal {
            fn drop(&mut self) {
                self.0.store(true, Ordering::SeqCst);
            }
        }

        let registry = WorkerHealthRegistry::default();
        registry.register("managed_test", false);
        let attempts = Arc::new(AtomicUsize::new(0));
        let worker_dropped = Arc::new(AtomicBool::new(false));
        let worker_started = Arc::new(tokio::sync::Notify::new());
        let attempts_for_factory = attempts.clone();
        let dropped_for_factory = worker_dropped.clone();
        let started_for_factory = worker_started.clone();

        spawn_supervised("managed_test", registry.clone(), move || {
            let attempt = attempts_for_factory.fetch_add(1, Ordering::SeqCst);
            let dropped = dropped_for_factory.clone();
            let started = started_for_factory.clone();
            async move {
                if attempt == 0 {
                    panic!("exercise supervisor panic recovery");
                }
                if attempt == 1 {
                    // A clean but unexpected return must also restart.
                    return;
                }
                let _drop_signal = DropSignal(dropped);
                started.notify_one();
                std::future::pending::<()>().await;
            }
        });

        tokio::time::timeout(TestDuration::from_secs(8), async {
            loop {
                if registry.snapshot()[0].restart_count >= 2
                    && attempts.load(Ordering::SeqCst) >= 3
                {
                    break;
                }
                tokio::time::sleep(TestDuration::from_millis(10)).await;
            }
        })
        .await
        .expect("supervisor should restart after a panic and unexpected exit");
        tokio::time::timeout(TestDuration::from_secs(2), worker_started.notified())
            .await
            .expect("restarted worker should enter its body before shutdown");

        let managed_dropped = Arc::new(AtomicBool::new(false));
        let managed_signal = managed_dropped.clone();
        let nested_dropped = Arc::new(AtomicBool::new(false));
        let nested_signal = nested_dropped.clone();
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        spawn_managed(async move {
            let _managed_drop_signal = DropSignal(managed_signal);
            let mut nested_tasks = tokio::task::JoinSet::new();
            let child_started = Arc::new(tokio::sync::Notify::new());
            let child_started_signal = child_started.clone();
            nested_tasks.spawn(async move {
                let _nested_drop_signal = DropSignal(nested_signal);
                child_started_signal.notify_one();
                std::future::pending::<()>().await;
            });
            child_started.notified().await;
            let _ = started_tx.send(());
            while nested_tasks.join_next().await.is_some() {}
        });
        // Ensure the managed future has been polled and its drop guard exists
        // before signalling shutdown; otherwise shutdown may legitimately win
        // the select before the future is first polled.
        tokio::time::timeout(TestDuration::from_secs(2), started_rx)
            .await
            .expect("managed task should start before shutdown")
            .expect("managed task should signal startup");

        shutdown_workers(TestDuration::from_secs(2)).await;
        assert!(worker_dropped.load(Ordering::SeqCst));
        assert!(managed_dropped.load(Ordering::SeqCst));
        tokio::time::timeout(TestDuration::from_secs(2), async {
            while !nested_dropped.load(Ordering::SeqCst) {
                tokio::time::sleep(TestDuration::from_millis(5)).await;
            }
        })
        .await
        .expect("nested JoinSet child should be aborted and dropped");
    }

}
