//! Provider circuit breaker for autonomous broadcast execution.
//!
//! Broadcast mode sends every task to every connected runtime. A provider that
//! is down or timing out would otherwise cost one full timeout for each of its
//! models at every node and stage, which can stall a run for many minutes.
//! After a few consecutive infrastructure failures (timeouts, server errors,
//! network failures) a provider is put into the existing cooldown for an
//! exponentially growing time, and its remaining models are skipped by the
//! normal agent selection. When the cooldown ends, the next call is a trial: a
//! success clears the streak and a failure lengthens the cooldown again.
//!
//! Rate limits and credential failures already have their own cooldowns, and
//! malformed output is a model-quality signal, so none of those count here.

use chrono::{DateTime, Duration, Utc};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

/// Consecutive failures before a provider is cooled down. `0` disables.
pub const DEFAULT_THRESHOLD: u32 = 3;
pub const DEFAULT_BASE_COOLDOWN_SECS: u64 = 30;
pub const DEFAULT_MAX_COOLDOWN_SECS: u64 = 600;
/// A failure this long after the previous one starts a fresh streak. It must
/// exceed the maximum cooldown so a trial failure extends the same streak.
pub const STREAK_WINDOW_SECS: i64 = 1_800;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BreakerConfig {
    pub threshold: u32,
    pub base_cooldown_secs: u64,
    pub max_cooldown_secs: u64,
}

impl Default for BreakerConfig {
    fn default() -> Self {
        Self {
            threshold: DEFAULT_THRESHOLD,
            base_cooldown_secs: DEFAULT_BASE_COOLDOWN_SECS,
            max_cooldown_secs: DEFAULT_MAX_COOLDOWN_SECS,
        }
    }
}

impl BreakerConfig {
    pub fn from_environment() -> Self {
        let read = |name: &str, default: u64| {
            std::env::var(name)
                .ok()
                .and_then(|value| value.trim().parse::<u64>().ok())
                .unwrap_or(default)
        };
        Self {
            threshold: read("FUTURE_PROVIDER_BREAKER_THRESHOLD", u64::from(DEFAULT_THRESHOLD)).min(1_000) as u32,
            base_cooldown_secs: read("FUTURE_PROVIDER_BREAKER_BASE_SECS", DEFAULT_BASE_COOLDOWN_SECS).clamp(1, 3_600),
            max_cooldown_secs: read("FUTURE_PROVIDER_BREAKER_MAX_SECS", DEFAULT_MAX_COOLDOWN_SECS).clamp(1, 3_600),
        }
    }

    /// Cooldown owed after `failures` consecutive failures, if any.
    pub fn cooldown_for(&self, failures: u32) -> Option<u64> {
        if self.threshold == 0 || failures < self.threshold {
            return None;
        }
        let doublings = (failures - self.threshold).min(16);
        let seconds = self.base_cooldown_secs.saturating_mul(1_u64 << doublings);
        Some(seconds.min(self.max_cooldown_secs.max(self.base_cooldown_secs)))
    }
}

#[derive(Debug, Clone)]
struct Streak {
    failures: u32,
    last_failure: DateTime<Utc>,
}

#[derive(Debug, Default)]
pub struct HealthTracker {
    streaks: HashMap<String, Streak>,
}

impl HealthTracker {
    /// Record an infrastructure failure. Returns the cooldown to apply when
    /// the provider has now failed enough times in a row.
    pub fn failure(&mut self, provider_id: &str, now: DateTime<Utc>, config: &BreakerConfig) -> Option<u64> {
        let streak = self.streaks.entry(provider_id.to_owned()).or_insert(Streak {
            failures: 0,
            last_failure: now,
        });
        if now.signed_duration_since(streak.last_failure) > Duration::seconds(STREAK_WINDOW_SECS) {
            streak.failures = 0;
        }
        streak.failures = streak.failures.saturating_add(1);
        streak.last_failure = now;
        config.cooldown_for(streak.failures)
    }

    /// A successful call proves the provider works again.
    pub fn success(&mut self, provider_id: &str) {
        self.streaks.remove(provider_id);
    }

    pub fn consecutive_failures(&self, provider_id: &str) -> u32 {
        self.streaks.get(provider_id).map_or(0, |streak| streak.failures)
    }
}

static TRACKER: OnceLock<Mutex<HealthTracker>> = OnceLock::new();

fn tracker() -> std::sync::MutexGuard<'static, HealthTracker> {
    TRACKER
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Process-wide failure record. Returns the cooldown seconds when tripped.
pub fn record_failure(provider_id: &str) -> Option<u64> {
    tracker().failure(provider_id, Utc::now(), &BreakerConfig::from_environment())
}

pub fn record_success(provider_id: &str) {
    tracker().success(provider_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(seconds: i64) -> DateTime<Utc> {
        DateTime::<Utc>::from_timestamp(1_800_000_000 + seconds, 0).unwrap()
    }

    #[test]
    fn trips_only_after_the_threshold_and_then_backs_off_exponentially() {
        let config = BreakerConfig::default();
        let mut tracker = HealthTracker::default();
        assert_eq!(tracker.failure("p", at(0), &config), None);
        assert_eq!(tracker.failure("p", at(10), &config), None);
        assert_eq!(tracker.failure("p", at(20), &config), Some(30));
        assert_eq!(tracker.failure("p", at(60), &config), Some(60));
        assert_eq!(tracker.failure("p", at(130), &config), Some(120));
        assert_eq!(tracker.failure("p", at(260), &config), Some(240));
        assert_eq!(tracker.failure("p", at(510), &config), Some(480));
        assert_eq!(tracker.failure("p", at(1_000), &config), Some(600), "capped at the maximum");
        assert_eq!(tracker.failure("p", at(1_700), &config), Some(600));
    }

    #[test]
    fn a_success_resets_the_streak_and_providers_are_independent() {
        let config = BreakerConfig::default();
        let mut tracker = HealthTracker::default();
        for second in [0, 1] {
            tracker.failure("down", at(second), &config);
        }
        tracker.failure("other", at(2), &config);
        tracker.success("down");
        assert_eq!(tracker.consecutive_failures("down"), 0);
        assert_eq!(tracker.consecutive_failures("other"), 1);
        assert_eq!(tracker.failure("down", at(3), &config), None);
        assert_eq!(tracker.failure("down", at(4), &config), None);
        assert_eq!(tracker.failure("down", at(5), &config), Some(30));
    }

    #[test]
    fn an_old_streak_expires_so_rare_failures_never_trip_the_breaker() {
        let config = BreakerConfig::default();
        let mut tracker = HealthTracker::default();
        assert_eq!(tracker.failure("p", at(0), &config), None);
        assert_eq!(tracker.failure("p", at(1), &config), None);
        // More than the streak window later: counting starts over.
        assert_eq!(tracker.failure("p", at(1 + STREAK_WINDOW_SECS + 1), &config), None);
        assert_eq!(tracker.consecutive_failures("p"), 1);
    }

    #[test]
    fn a_trial_failure_after_the_longest_cooldown_extends_the_same_streak() {
        let config = BreakerConfig::default();
        let mut tracker = HealthTracker::default();
        for second in 0..8 {
            tracker.failure("p", at(second), &config);
        }
        let failures_before = tracker.consecutive_failures("p");
        let after_cooldown = at(7 + DEFAULT_MAX_COOLDOWN_SECS as i64 + 1);
        assert_eq!(tracker.failure("p", after_cooldown, &config), Some(600));
        assert_eq!(tracker.consecutive_failures("p"), failures_before + 1);
    }

    #[test]
    fn threshold_zero_disables_the_breaker_and_extremes_do_not_overflow() {
        let disabled = BreakerConfig { threshold: 0, ..BreakerConfig::default() };
        let mut tracker = HealthTracker::default();
        for second in 0..50 {
            assert_eq!(tracker.failure("p", at(second), &disabled), None);
        }
        let aggressive = BreakerConfig { threshold: 1, base_cooldown_secs: 3_600, max_cooldown_secs: 3_600 };
        assert_eq!(aggressive.cooldown_for(1), Some(3_600));
        assert_eq!(aggressive.cooldown_for(u32::MAX), Some(3_600));
        let inverted = BreakerConfig { threshold: 1, base_cooldown_secs: 100, max_cooldown_secs: 10 };
        assert_eq!(inverted.cooldown_for(5), Some(100), "never below the base cooldown");
    }

    #[test]
    fn process_wide_helpers_track_a_provider_until_it_succeeds() {
        let provider = format!("breaker-test-{}", uuid::Uuid::new_v4());
        assert_eq!(record_failure(&provider), None);
        assert_eq!(record_failure(&provider), None);
        assert!(record_failure(&provider).is_some());
        record_success(&provider);
        assert_eq!(record_failure(&provider), None);
    }
}
