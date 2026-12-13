//! Command cooldown system.
//!
//! Cooldowns rate-limit command invocations on a per-user, per-channel,
//! per-guild, or global basis, mirroring `discord.py`'s cooldown model.
//!
//! # Example
//!
//! ```rust
//! use discord::ext::commands::{Cooldown, CooldownType};
//! use std::time::Duration;
//! // Allow 3 uses every 10 seconds per user.
//! let _cd = Cooldown::new(3, Duration::from_secs(10), CooldownType::User);
//! ```

use std::collections::HashMap;
use std::time::{Duration, Instant};

use tokio::sync::Mutex;

use crate::error::{CooldownError, Error, Result};
use crate::model::{ChannelId, GuildId, UserId};

/// Determines which scope the cooldown is tracked against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CooldownType {
    /// One bucket per user (the most common kind).
    User,
    /// One bucket per channel.
    Channel,
    /// One bucket per guild.
    Guild,
    /// A single global bucket shared by all invocations.
    Global,
}

/// A key that identifies a single cooldown bucket.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum BucketKey {
    User(UserId),
    Channel(ChannelId),
    Guild(GuildId),
    Global,
}

/// Tracks remaining uses and the window reset time for one bucket.
#[derive(Debug)]
struct BucketState {
    /// How many uses remain in the current window.
    remaining: u32,
    /// When the current window resets.
    reset_at: Instant,
}

/// A cooldown configuration for a command.
///
/// Create with [`Cooldown::new`] and attach it to a [`super::command::Command`].
#[derive(Debug)]
pub struct Cooldown {
    /// Maximum uses per window.
    rate: u32,
    /// Length of the window.
    per: Duration,
    /// Scope of the cooldown.
    cooldown_type: CooldownType,
    /// Per-bucket state.
    buckets: Mutex<HashMap<BucketKey, BucketState>>,
    hybrid_key: Option<&'static str>,
}

/// Registration-time interning, scoped to one Bot rather than process statics.
#[derive(Default)]
pub(crate) struct HybridCooldowns(
    std::sync::Mutex<HashMap<&'static str, std::sync::Weak<Cooldown>>>,
);

impl HybridCooldowns {
    pub(crate) fn share(&self, slot: &mut Option<std::sync::Arc<Cooldown>>) {
        let Some(cooldown) = slot else {
            return;
        };
        let Some(key) = cooldown.hybrid_key else {
            return;
        };
        let mut pool = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        pool.retain(|_, value| value.strong_count() != 0);
        if let Some(shared) = pool.get(key).and_then(std::sync::Weak::upgrade) {
            *slot = Some(shared);
        } else {
            pool.insert(key, std::sync::Arc::downgrade(cooldown));
        }
    }
}

impl Cooldown {
    /// Create a new cooldown: `rate` uses per `per` duration of type `scope`.
    pub fn new(rate: u32, per: Duration, scope: CooldownType) -> Self {
        Self {
            rate,
            per,
            cooldown_type: scope,
            buckets: Mutex::new(HashMap::new()),
            hybrid_key: None,
        }
    }

    /// Macro support: identify both registrations of the same hybrid callback.
    #[doc(hidden)]
    pub fn with_hybrid_key(mut self, key: &'static str) -> Self {
        self.hybrid_key = Some(key);
        self
    }

    /// Parse a cooldown spec string like `"1/day, per = user"` or
    /// `"3 / 3600, per = guild"`.
    ///
    /// Shortcuts: `day`=86400s, `hour`=3600s, `minute`=60s.
    /// Scope: `user` (default), `guild`, `channel`, `member`, `global`.
    pub fn parse(spec: &str) -> Result<Self> {
        let parts: Vec<&str> = spec.split(',').map(|s| s.trim()).collect();
        let rate_part = parts[0];

        let (rate, per) = if rate_part.contains('/') {
            let halves: Vec<&str> = rate_part.split('/').map(|s| s.trim()).collect();
            if halves.len() != 2 {
                return Err(Error::other(format!("invalid cooldown spec: {spec}")));
            }
            let rate: u32 = halves[0]
                .parse()
                .map_err(|_| Error::other(format!("invalid cooldown rate: {}", halves[0])))?;
            let per_str = halves[1].trim();
            let per = match per_str.to_lowercase().as_str() {
                "day" | "daily" => Duration::from_secs(86400),
                "hour" | "hourly" => Duration::from_secs(3600),
                "minute" => Duration::from_secs(60),
                "second" | "seconds" => Duration::from_secs(1),
                _ => {
                    let secs: u64 = per_str.parse().map_err(|_| {
                        Error::other(format!("invalid cooldown duration: {per_str}"))
                    })?;
                    Duration::from_secs(secs)
                }
            };
            (rate, per)
        } else {
            return Err(Error::other(format!("invalid cooldown spec: {spec}")));
        };

        let scope = parts
            .iter()
            .skip(1)
            .find_map(|p| {
                p.trim()
                    .strip_prefix("per")
                    .map(|s| s.trim().trim_start_matches('=').trim())
            })
            .unwrap_or("user");

        let cooldown_type = match scope.to_lowercase().as_str() {
            "user" => CooldownType::User,
            "guild" => CooldownType::Guild,
            "channel" => CooldownType::Channel,
            "member" => CooldownType::User,
            "global" => CooldownType::Global,
            _ => CooldownType::User,
        };

        Ok(Cooldown::new(rate, per, cooldown_type))
    }

    fn make_key(
        &self,
        user_id: UserId,
        channel_id: ChannelId,
        guild_id: Option<GuildId>,
    ) -> BucketKey {
        match self.cooldown_type {
            CooldownType::User => BucketKey::User(user_id),
            CooldownType::Channel => BucketKey::Channel(channel_id),
            CooldownType::Guild => match guild_id {
                Some(g) => BucketKey::Guild(g),
                None => BucketKey::Channel(channel_id), // fallback for DMs
            },
            CooldownType::Global => BucketKey::Global,
        }
    }

    /// Check and consume one use from the appropriate bucket.
    ///
    /// Returns `Ok(())` if the command may proceed, or
    /// `Err(Error::Cooldown(...))` with the remaining wait duration.
    pub async fn check(
        &self,
        user_id: UserId,
        channel_id: ChannelId,
        guild_id: Option<GuildId>,
    ) -> Result<()> {
        let key = self.make_key(user_id, channel_id, guild_id);
        let now = Instant::now();
        let mut buckets = self.buckets.lock().await;

        let bucket = buckets.entry(key).or_insert_with(|| BucketState {
            remaining: self.rate,
            reset_at: now + self.per,
        });

        // Reset the window if it has expired.
        if now >= bucket.reset_at {
            bucket.remaining = self.rate;
            bucket.reset_at = now + self.per;
        }

        if bucket.remaining == 0 {
            let retry_after = bucket.reset_at.saturating_duration_since(now);
            return Err(Error::Cooldown(CooldownError { retry_after }));
        }

        bucket.remaining -= 1;
        Ok(())
    }

    /// Reset all buckets (e.g. after a bot owner override).
    pub async fn reset_all(&self) {
        self.buckets.lock().await.clear();
    }

    /// Reset the bucket for a specific user.
    pub async fn reset_user(&self, user_id: UserId) {
        self.buckets.lock().await.remove(&BucketKey::User(user_id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cooldown_rejects_the_next_use_in_same_bucket() {
        let cooldown = Cooldown::new(1, Duration::from_secs(60), CooldownType::User);
        let user = UserId::new(10);
        let channel = ChannelId::new(20);

        assert!(cooldown.check(user, channel, None).await.is_ok());
        assert!(matches!(
            cooldown.check(user, channel, None).await,
            Err(Error::Cooldown(_))
        ));
    }

    #[tokio::test]
    async fn cooldown_buckets_are_isolated_by_user() {
        let cooldown = Cooldown::new(1, Duration::from_secs(60), CooldownType::User);
        let channel = ChannelId::new(20);

        assert!(cooldown.check(UserId::new(10), channel, None).await.is_ok());
        assert!(cooldown.check(UserId::new(11), channel, None).await.is_ok());
    }
}
