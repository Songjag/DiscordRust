//! Per-command concurrent-invocation limits — discord.py's
//! `max_concurrency`.
//!
//! A command with a [`MaxConcurrency`] spec owns a [`ConcurrencyLimiter`]:
//! invocations acquire a permit keyed by the spec's scope before the
//! callback runs and release it when the callback finishes (including
//! on error). With `wait = false` an invocation over the limit fails
//! immediately with [`MaxConcurrencyError`]; with `wait = true` it
//! queues until a slot frees.
//!
//! [`MaxConcurrencyError`]: crate::error::MaxConcurrencyError

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use tokio::sync::{OwnedSemaphorePermit, Semaphore};

use crate::error::{Error, MaxConcurrencyError, Result};
use crate::model::{ChannelId, GuildId, UserId};

/// Which bucket a concurrency limit applies to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConcurrencyScope {
    /// One shared bucket for the whole bot.
    Global,
    /// One bucket per invoking user (discord.py's default).
    User,
    /// One bucket per guild; in DMs the bucket falls back to the user.
    Guild,
    /// One bucket per channel.
    Channel,
}

impl ConcurrencyScope {
    /// Short lowercase name, as used in the `per = "..."` attribute.
    pub fn name(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::User => "user",
            Self::Guild => "guild",
            Self::Channel => "channel",
        }
    }

    fn key(self, author: UserId, guild: Option<GuildId>, channel: ChannelId) -> u64 {
        match self {
            Self::Global => 0,
            Self::User => author.get(),
            Self::Guild => guild.map_or_else(|| author.get(), |guild| guild.get()),
            Self::Channel => channel.get(),
        }
    }
}

/// A concurrent-invocation limit for one command.
///
/// Set it with `#[command(max_concurrency = 2, per = "user",
/// wait = true)]` (or the same keys on `#[slash]`/`#[hybrid]`), or
/// through the builders' `.max_concurrency(...)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MaxConcurrency {
    /// Maximum simultaneous invocations per bucket. Must be at least 1.
    pub number: u32,
    /// The bucket the limit applies to.
    pub per: ConcurrencyScope,
    /// Queue instead of failing when the limit is reached.
    pub wait: bool,
}

impl MaxConcurrency {
    /// A limit of `number` simultaneous invocations per user,
    /// failing fast when exceeded.
    pub fn new(number: u32) -> Self {
        assert!(number >= 1, "max_concurrency number must be at least 1");
        Self {
            number,
            per: ConcurrencyScope::User,
            wait: false,
        }
    }

    /// Change the bucket the limit applies to.
    pub fn per(mut self, per: ConcurrencyScope) -> Self {
        self.per = per;
        self
    }

    /// Queue invocations instead of failing when the limit is reached.
    pub fn wait(mut self, wait: bool) -> Self {
        self.wait = wait;
        self
    }
}

/// Per-command semaphore table, one semaphore per bucket key.
///
/// Entries are created lazily and kept for the command's lifetime;
/// the table grows with the number of distinct users/guilds/channels
/// that invoke the command, like discord.py's semaphore cache.
#[derive(Clone, Default)]
pub(crate) struct ConcurrencyLimiter {
    semaphores: Arc<Mutex<HashMap<u64, Arc<Semaphore>>>>,
}

impl ConcurrencyLimiter {
    pub(crate) async fn acquire(
        &self,
        spec: &MaxConcurrency,
        author: UserId,
        guild: Option<GuildId>,
        channel: ChannelId,
    ) -> Result<OwnedSemaphorePermit> {
        let key = spec.per.key(author, guild, channel);
        let semaphore = {
            let mut map = self
                .semaphores
                .lock()
                .expect("concurrency semaphore map poisoned");
            map.entry(key)
                .or_insert_with(|| Arc::new(Semaphore::new(spec.number as usize)))
                .clone()
        };
        if spec.wait {
            semaphore
                .acquire_owned()
                .await
                .map_err(|_| Error::other("concurrency semaphore closed"))
        } else {
            semaphore.try_acquire_owned().map_err(|_| {
                MaxConcurrencyError {
                    number: spec.number,
                    per: spec.per.name(),
                }
                .into()
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids() -> (UserId, Option<GuildId>, ChannelId) {
        (UserId::new(7), Some(GuildId::new(9)), ChannelId::new(11))
    }

    #[tokio::test]
    async fn fail_fast_when_the_bucket_is_full() {
        let limiter = ConcurrencyLimiter::default();
        let spec = MaxConcurrency::new(1);
        let (author, guild, channel) = ids();
        let _permit = limiter.acquire(&spec, author, guild, channel).await.unwrap();
        let error = limiter
            .acquire(&spec, author, guild, channel)
            .await
            .unwrap_err();
        assert!(error.to_string().contains("concurrent"), "{error}");
        // A different user has an independent bucket.
        assert!(limiter
            .acquire(&spec, UserId::new(8), guild, channel)
            .await
            .is_ok());
        // Releasing frees the slot again.
        drop(_permit);
        assert!(limiter.acquire(&spec, author, guild, channel).await.is_ok());
    }

    #[tokio::test]
    async fn wait_queues_until_a_slot_frees() {
        let limiter = ConcurrencyLimiter::default();
        let spec = MaxConcurrency::new(1).wait(true);
        let (author, guild, channel) = ids();
        let permit = limiter.acquire(&spec, author, guild, channel).await.unwrap();
        let waiting = {
            let limiter = limiter.clone();
            tokio::spawn(async move { limiter.acquire(&spec, author, guild, channel).await })
        };
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
        assert!(!waiting.is_finished());
        drop(permit);
        assert!(waiting.await.unwrap().is_ok());
    }

    #[tokio::test]
    async fn guild_scope_falls_back_to_the_user_in_dms() {
        let limiter = ConcurrencyLimiter::default();
        let spec = MaxConcurrency::new(1).per(ConcurrencyScope::Guild);
        let (author, _, channel) = ids();
        let _permit = limiter.acquire(&spec, author, None, channel).await.unwrap();
        // Same user in another DM channel shares the fallback bucket.
        assert!(limiter
            .acquire(&spec, author, None, ChannelId::new(12))
            .await
            .is_err());
    }
}
