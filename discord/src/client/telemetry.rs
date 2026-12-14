//! Read-only snapshots of gateway heartbeat measurements and startup limits.

use serenity::gateway::ShardManager;
use serenity::model::id::ShardId;
use std::{
    collections::HashMap,
    fmt,
    sync::{Arc, Weak},
    time::{Duration, SystemTime},
};
use tokio::sync::RwLock;

/// Latest heartbeat-to-acknowledgement latency reported by a local shard runner.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShardLatency {
    /// ID of the shard in this process.
    pub shard_id: u32,
    /// Latest measurement, or `None` before a heartbeat acknowledgement exists.
    /// This is Serenity's most recent sample, not an HTTP latency or readiness test.
    pub latency: Option<Duration>,
}

impl fmt::Display for ShardLatency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.latency {
            Some(latency) => write!(
                f,
                "shard {}: {:.3} ms",
                self.shard_id,
                latency.as_secs_f64() * 1000.0
            ),
            None => write!(f, "shard {}: no heartbeat data", self.shard_id),
        }
    }
}

/// Session-start limits returned by `/gateway/bot` before starting this run.
///
/// This is a detached, read-only observation of the gateway's response, not a
/// live reservation or identify-rate limiter. `remaining` is not decremented
/// locally and the snapshot is not automatically refreshed at reset time.
/// Modifying a returned copy does not change bot state. A new run replaces it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SessionStartLimit {
    /// Total session starts allowed in the gateway's current limit window.
    pub total: u64,
    /// Session starts remaining when the startup response was received.
    pub remaining: u64,
    /// Reset delay returned by Discord, in milliseconds converted to a duration.
    pub reset_after: Duration,
    /// Local wall-clock time at which the startup response was observed.
    pub observed_at: SystemTime,
    /// Estimated reset time: observation plus reset delay, or `None` if out of range.
    /// Includes local clock/HTTP timing uncertainty; no server clock is fabricated.
    pub reset_at: Option<SystemTime>,
    /// Identify requests allowed per five seconds, as reported by Discord.
    pub max_concurrency: u64,
}

impl SessionStartLimit {
    fn from_gateway(
        limit: &serenity::model::gateway::SessionStartLimit,
        observed_at: SystemTime,
    ) -> Self {
        let reset_after = Duration::from_millis(limit.reset_after);
        Self {
            total: limit.total,
            remaining: limit.remaining,
            reset_after,
            observed_at,
            reset_at: observed_at.checked_add(reset_after),
            max_concurrency: limit.max_concurrency,
        }
    }

    /// Time until the estimated reset, saturated at zero after that time.
    /// `None` means the reset timestamp is not representable; it is not a refresh.
    pub fn reset_in(&self, now: SystemTime) -> Option<Duration> {
        self.reset_at
            .map(|reset| reset.duration_since(now).unwrap_or_default())
    }
}

#[derive(Default)]
struct Runtime {
    manager: Option<Weak<ShardManager>>,
    session: Option<SessionStartLimit>,
}

#[derive(Clone, Default)]
pub(crate) struct GatewayTelemetry(Arc<RwLock<Runtime>>);

impl fmt::Debug for GatewayTelemetry {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GatewayTelemetry").finish_non_exhaustive()
    }
}

impl GatewayTelemetry {
    pub(crate) async fn begin(&self, manager: &Arc<ShardManager>) {
        *self.0.write().await = Runtime {
            manager: Some(Arc::downgrade(manager)),
            session: None,
        };
    }

    pub(crate) async fn finish(&self) {
        // Retain the last startup observation for inspection after shutdown.
        self.0.write().await.manager = None;
    }

    pub(crate) async fn manager(&self) -> Option<Arc<ShardManager>> {
        self.0.read().await.manager.as_ref().and_then(Weak::upgrade)
    }

    pub(crate) async fn record_session(
        &self,
        limit: &serenity::model::gateway::SessionStartLimit,
        observed_at: SystemTime,
    ) {
        self.0.write().await.session = Some(SessionStartLimit::from_gateway(limit, observed_at));
    }

    pub(crate) async fn session_start_limit(&self) -> Option<SessionStartLimit> {
        self.0.read().await.session.clone()
    }

    pub(crate) async fn latencies(&self) -> Vec<ShardLatency> {
        let Some(manager) = self.manager().await else {
            return Vec::new();
        };
        let runners = manager.runners.lock().await;
        sorted_samples(runners.iter().map(|(id, runner)| (id.0, runner.latency)))
    }

    pub(crate) async fn latency(&self) -> Option<Duration> {
        average_latency(&self.latencies().await)
    }

    /// Latest heartbeat sample for one local runner, if available.
    pub(crate) async fn shard_latency(&self, shard_id: u32) -> Option<Duration> {
        let manager = self.manager().await?;
        let runners = manager.runners.lock().await;
        runner_latency(&runners, shard_id, |runner| runner.latency)
    }
}

// Keep the lookup testable without constructing a connected Serenity runner.
fn runner_latency<R>(
    runners: &HashMap<ShardId, R>,
    shard_id: u32,
    sample: impl FnOnce(&R) -> Option<Duration>,
) -> Option<Duration> {
    runners.get(&ShardId(shard_id)).and_then(sample)
}

fn sorted_samples(samples: impl IntoIterator<Item = (u32, Option<Duration>)>) -> Vec<ShardLatency> {
    let mut samples: Vec<_> = samples
        .into_iter()
        .map(|(shard_id, latency)| ShardLatency { shard_id, latency })
        .collect();
    samples.sort_unstable_by_key(|sample| sample.shard_id);
    samples
}

fn average_latency(samples: &[ShardLatency]) -> Option<Duration> {
    let mut total = 0u128;
    let mut count = 0u128;
    for latency in samples.iter().filter_map(|sample| sample.latency) {
        total = total.checked_add(latency.as_nanos())?;
        count += 1;
    }
    let nanos = total.checked_div(count)?;
    Some(Duration::new(
        (nanos / 1_000_000_000).try_into().ok()?,
        (nanos % 1_000_000_000) as u32,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::UNIX_EPOCH;

    fn limit(reset_after: u64) -> serenity::model::gateway::SessionStartLimit {
        serde_json::from_value(serde_json::json!({"total":1000,"remaining":987,"reset_after":reset_after,"max_concurrency":2})).unwrap()
    }

    #[test]
    fn shard_latency_reads_the_latest_sample_for_the_requested_runner() {
        let sample = Duration::from_micros(1234);
        let mut runners = HashMap::from([
            (ShardId(0), Some(Duration::from_millis(42))),
            (ShardId(7), Some(sample)),
        ]);
        assert_eq!(runner_latency(&runners, 7, |&d| d), Some(sample));

        runners.insert(ShardId(7), Some(Duration::ZERO));
        assert_eq!(runner_latency(&runners, 7, |&d| d), Some(Duration::ZERO));
    }

    #[test]
    fn shard_latency_is_missing_before_the_first_ack() {
        let runners = HashMap::from([(ShardId(1), Some(Duration::ZERO)), (ShardId(2), None)]);
        assert_eq!(runner_latency(&runners, 2, |&d| d), None);
    }

    #[test]
    fn shard_latency_is_missing_for_a_nonlocal_shard() {
        let runners = HashMap::from([(ShardId(1), Some(Duration::from_millis(42)))]);
        assert_eq!(runner_latency(&runners, 2, |&d| d), None);
    }

    #[tokio::test]
    async fn shard_latency_is_missing_without_a_manager() {
        let gateway = GatewayTelemetry::default();
        assert_eq!(gateway.shard_latency(0).await, None);
        gateway.0.write().await.manager = Some(Weak::new());
        assert_eq!(gateway.shard_latency(0).await, None);
    }

    #[test]
    fn shard_samples_are_sorted_and_missing_measurements_stay_missing() {
        let samples = sorted_samples([
            (u32::MAX, None),
            (4, Some(Duration::ZERO)),
            (0, Some(Duration::from_millis(10))),
        ]);
        assert_eq!(
            samples
                .iter()
                .map(|sample| sample.shard_id)
                .collect::<Vec<_>>(),
            [0, 4, u32::MAX]
        );
        assert_eq!(samples[1].latency, Some(Duration::ZERO));
        assert_eq!(samples[2].latency, None);
    }

    #[test]
    fn average_uses_only_actual_measurements_and_preserves_nanoseconds() {
        assert_eq!(average_latency(&[]), None);
        assert_eq!(
            average_latency(&sorted_samples([(0, None), (1, None)])),
            None
        );
        assert_eq!(
            average_latency(&sorted_samples([
                (0, Some(Duration::from_nanos(1))),
                (1, None),
                (2, Some(Duration::from_nanos(4)))
            ])),
            Some(Duration::from_nanos(2))
        );
        assert_eq!(
            average_latency(&sorted_samples([(0, Some(Duration::ZERO)), (1, None)])),
            Some(Duration::ZERO)
        );
    }

    #[test]
    fn average_does_not_overflow_when_summing_large_durations() {
        let samples = sorted_samples([(0, Some(Duration::MAX)), (1, Some(Duration::MAX))]);
        assert_eq!(average_latency(&samples), Some(Duration::MAX));
    }

    #[test]
    fn latency_display_distinguishes_no_data_from_zero() {
        assert_eq!(
            ShardLatency {
                shard_id: 3,
                latency: None
            }
            .to_string(),
            "shard 3: no heartbeat data"
        );
        assert_eq!(
            ShardLatency {
                shard_id: 3,
                latency: Some(Duration::ZERO)
            }
            .to_string(),
            "shard 3: 0.000 ms"
        );
        assert_eq!(
            ShardLatency {
                shard_id: 7,
                latency: Some(Duration::from_micros(1500))
            }
            .to_string(),
            "shard 7: 1.500 ms"
        );
    }

    #[test]
    fn session_snapshot_preserves_gateway_counts_and_millisecond_reset() {
        let observed = UNIX_EPOCH + Duration::from_secs(10);
        let snapshot = SessionStartLimit::from_gateway(&limit(1501), observed);
        assert_eq!(
            (snapshot.total, snapshot.remaining, snapshot.max_concurrency),
            (1000, 987, 2)
        );
        assert_eq!(snapshot.observed_at, observed);
        assert_eq!(snapshot.reset_after, Duration::from_millis(1501));
        assert_eq!(
            snapshot.reset_at,
            Some(observed + Duration::from_millis(1501))
        );
        assert_eq!(
            snapshot.reset_in(observed),
            Some(Duration::from_millis(1501))
        );
        assert_eq!(
            snapshot.reset_in(observed + Duration::from_secs(2)),
            Some(Duration::ZERO)
        );
        let mut unknown = snapshot.clone();
        unknown.reset_at = None;
        assert_eq!(unknown.reset_in(observed), None);
        assert_eq!(
            SessionStartLimit::from_gateway(&limit(0), observed).reset_in(observed),
            Some(Duration::ZERO)
        );
    }

    #[tokio::test]
    async fn shared_state_returns_detached_startup_snapshots_without_fabricating_data() {
        let state = crate::client::BotState::new(
            crate::http::Http::new(Arc::new(serenity::http::Http::new("test"))),
            crate::cache::Cache::new(Arc::new(serenity::cache::Cache::new())),
            vec![],
        );
        let clone = state.clone();
        assert!(state.latencies().await.is_empty());
        assert_eq!(state.latency().await, None);
        assert_eq!(state.shard_latency(0).await, None);
        assert_eq!(state.session_start_limit().await, None);
        state.gateway.record_session(&limit(100), UNIX_EPOCH).await;
        let mut snapshot = clone.session_start_limit().await.unwrap();
        snapshot.remaining = 0;
        assert_eq!(snapshot.remaining, 0);
        assert_eq!(state.session_start_limit().await.unwrap().remaining, 987);
        state.gateway.finish().await;
        assert_eq!(clone.session_start_limit().await.unwrap().remaining, 987);
        assert_eq!(clone.latency().await, None);
        assert_eq!(clone.shard_latency(0).await, None);
    }

    #[tokio::test]
    async fn bot_before_startup_reports_explicit_no_data() {
        let bot = crate::ext::commands::Bot::new("!");
        assert!(bot.latencies().await.is_empty());
        assert_eq!(bot.latency().await, None);
        assert_eq!(bot.shard_latency(0).await, None);
        assert_eq!(bot.session_start_limit().await, None);
    }
}
