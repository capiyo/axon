//! Cost guard for autonomous run intake.
//!
//! Every non-trivial chat message can start a multi-agent run that spends
//! provider quota. These limits are per account and are decided from the
//! persisted run records, so they survive restarts and cannot be bypassed by
//! sending messages faster than runs finish.

use crate::supervisor::{SupervisorRun, SupervisorRunStatus};
use chrono::{DateTime, Duration, Utc};
use uuid::Uuid;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IntakeLimits {
    pub max_active_runs: usize,
    pub max_runs_per_hour: usize,
    pub max_runs_per_day: usize,
}

impl Default for IntakeLimits {
    fn default() -> Self {
        Self { max_active_runs: 5, max_runs_per_hour: 12, max_runs_per_day: 60 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntakeDecision {
    Allow,
    TooManyActive,
    HourlyLimit,
    DailyLimit,
}

impl IntakeDecision {
    /// Plain-language notice for the Session. None when the run may start.
    pub fn notice(self, limits: &IntakeLimits) -> Option<String> {
        match self {
            IntakeDecision::Allow => None,
            IntakeDecision::TooManyActive => Some(format!(
                "Future is already working on {} requests for you. Your message was saved, but a new run will not start until one finishes. Send it again afterwards.",
                limits.max_active_runs
            )),
            IntakeDecision::HourlyLimit => Some(format!(
                "You have reached the limit of {} autonomous runs per hour. Your message was saved; send it again later.",
                limits.max_runs_per_hour
            )),
            IntakeDecision::DailyLimit => Some(format!(
                "You have reached the limit of {} autonomous runs per day. Your message was saved; send it again tomorrow.",
                limits.max_runs_per_day
            )),
        }
    }
}

impl IntakeLimits {
    /// Limits from `FUTURE_INTAKE_MAX_ACTIVE_RUNS`, `FUTURE_INTAKE_MAX_RUNS_PER_HOUR`
    /// and `FUTURE_INTAKE_MAX_RUNS_PER_DAY`. Invalid or out-of-range values
    /// (outside 1..=10000) fall back to the defaults rather than disabling a limit.
    pub fn from_env() -> Self {
        let defaults = Self::default();
        let read = |name: &str, fallback: usize| {
            std::env::var(name)
                .ok()
                .and_then(|value| value.trim().parse::<usize>().ok())
                .filter(|value| (1..=10_000).contains(value))
                .unwrap_or(fallback)
        };
        Self {
            max_active_runs: read("FUTURE_INTAKE_MAX_ACTIVE_RUNS", defaults.max_active_runs),
            max_runs_per_hour: read("FUTURE_INTAKE_MAX_RUNS_PER_HOUR", defaults.max_runs_per_hour),
            max_runs_per_day: read("FUTURE_INTAKE_MAX_RUNS_PER_DAY", defaults.max_runs_per_day),
        }
    }
}

fn is_terminal(status: &SupervisorRunStatus) -> bool {
    matches!(
        status,
        SupervisorRunStatus::Accepted | SupervisorRunStatus::Failed | SupervisorRunStatus::NeedsHuman
    )
}

/// Decide whether `user_id` may start another autonomous run now.
pub fn evaluate_intake<'a>(
    runs: impl Iterator<Item = &'a SupervisorRun>,
    user_id: Uuid,
    now: DateTime<Utc>,
    limits: &IntakeLimits,
) -> IntakeDecision {
    let (mut active, mut last_hour, mut last_day) = (0usize, 0usize, 0usize);
    for run in runs.filter(|run| run.created_by == user_id) {
        if !is_terminal(&run.status) {
            active += 1;
        }
        let age = now - run.created_at;
        if age < Duration::hours(1) {
            last_hour += 1;
        }
        if age < Duration::days(1) {
            last_day += 1;
        }
    }
    if active >= limits.max_active_runs {
        IntakeDecision::TooManyActive
    } else if last_hour >= limits.max_runs_per_hour {
        IntakeDecision::HourlyLimit
    } else if last_day >= limits.max_runs_per_day {
        IntakeDecision::DailyLimit
    } else {
        IntakeDecision::Allow
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(user: Uuid, status: SupervisorRunStatus, age: Duration, now: DateTime<Utc>) -> SupervisorRun {
        let mut run = SupervisorRun::new(Uuid::new_v4(), "T".into(), "O".into()).unwrap();
        run.created_by = user;
        run.status = status;
        run.created_at = now - age;
        run
    }

    #[test]
    fn active_runs_are_capped_per_user_and_finished_runs_do_not_count() {
        let now = Utc::now();
        let (me, other) = (Uuid::new_v4(), Uuid::new_v4());
        let limits = IntakeLimits { max_active_runs: 2, max_runs_per_hour: 100, max_runs_per_day: 100 };
        let mut runs = vec![
            run(me, SupervisorRunStatus::WorkersRunning, Duration::minutes(5), now),
            run(other, SupervisorRunStatus::WorkersRunning, Duration::minutes(5), now),
            run(me, SupervisorRunStatus::Accepted, Duration::minutes(10), now),
        ];
        assert_eq!(evaluate_intake(runs.iter(), me, now, &limits), IntakeDecision::Allow);
        runs.push(run(me, SupervisorRunStatus::Discussing, Duration::minutes(1), now));
        assert_eq!(evaluate_intake(runs.iter(), me, now, &limits), IntakeDecision::TooManyActive);
        // Another account is unaffected by my runs.
        assert_eq!(evaluate_intake(runs.iter(), Uuid::new_v4(), now, &limits), IntakeDecision::Allow);
    }

    #[test]
    fn hourly_and_daily_windows_use_the_run_creation_time() {
        let now = Utc::now();
        let me = Uuid::new_v4();
        let limits = IntakeLimits { max_active_runs: 50, max_runs_per_hour: 3, max_runs_per_day: 5 };
        let finished = SupervisorRunStatus::Accepted;
        let mut runs: Vec<SupervisorRun> = (0..3)
            .map(|i| run(me, finished.clone(), Duration::minutes(10 + i), now))
            .collect();
        assert_eq!(evaluate_intake(runs.iter(), me, now, &limits), IntakeDecision::HourlyLimit);

        // Older than an hour no longer counts towards the hourly limit.
        runs = (0..3).map(|i| run(me, finished.clone(), Duration::hours(2 + i), now)).collect();
        assert_eq!(evaluate_intake(runs.iter(), me, now, &limits), IntakeDecision::Allow);
        runs.extend((0..2).map(|i| run(me, finished.clone(), Duration::hours(5 + i), now)));
        assert_eq!(evaluate_intake(runs.iter(), me, now, &limits), IntakeDecision::DailyLimit);

        // Older than a day no longer counts at all.
        let old: Vec<SupervisorRun> = (0..9).map(|_| run(me, finished.clone(), Duration::hours(30), now)).collect();
        assert_eq!(evaluate_intake(old.iter(), me, now, &limits), IntakeDecision::Allow);
    }

    #[test]
    fn notices_explain_the_limit_and_allow_has_none() {
        let limits = IntakeLimits::default();
        assert!(IntakeDecision::Allow.notice(&limits).is_none());
        assert!(IntakeDecision::TooManyActive.notice(&limits).unwrap().contains('5'));
        assert!(IntakeDecision::HourlyLimit.notice(&limits).unwrap().contains("12"));
        assert!(IntakeDecision::DailyLimit.notice(&limits).unwrap().contains("60"));
    }

    #[test]
    fn invalid_environment_values_fall_back_to_defaults() {
        std::env::set_var("FUTURE_INTAKE_MAX_ACTIVE_RUNS", "0");
        std::env::set_var("FUTURE_INTAKE_MAX_RUNS_PER_HOUR", "abc");
        std::env::set_var("FUTURE_INTAKE_MAX_RUNS_PER_DAY", "250");
        let limits = IntakeLimits::from_env();
        std::env::remove_var("FUTURE_INTAKE_MAX_ACTIVE_RUNS");
        std::env::remove_var("FUTURE_INTAKE_MAX_RUNS_PER_HOUR");
        std::env::remove_var("FUTURE_INTAKE_MAX_RUNS_PER_DAY");
        assert_eq!(limits.max_active_runs, 5);
        assert_eq!(limits.max_runs_per_hour, 12);
        assert_eq!(limits.max_runs_per_day, 250);
    }
}
