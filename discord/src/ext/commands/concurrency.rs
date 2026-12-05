//! Per-command concurrent-invocation limits — discord.py's
//! `max_concurrency`.
//!
//! A command with a [`MaxConcurrency`] spec owns a per-bucket limiter:
//! invocations acquire a permit keyed by the spec's scope before the
//! callback runs and release it when the callback finishes (including
//! on error). With `wait = false` an invocation over the limit fails
//! immediately with [`MaxConcurrencyError`]; with `wait = true` it
//! queues until a slot frees. When the last permit of a bucket is
//! released and the bucket is full again, its semaphore is dropped
//! from the table, mirroring discord.py deleting idle buckets.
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
    /// Registration identity shared by both halves of a hybrid command,
    /// so they draw from one limiter (set by the macros).
    hybrid_key: Option<&'static str>,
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
            hybrid_key: None,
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

    /// Macro support: identify both registrations of the same hybrid callback.
    #[doc(hidden)]
    pub fn with_hybrid_key(mut self, key: &'static str) -> Self {
        self.hybrid_key = Some(key);
        self
    }
}

type SemaphoreTable = Mutex<HashMap<u64, Arc<Semaphore>>>;

/// A held concurrency slot. Dropping the guard releases the slot; when
/// it was the last outstanding permit of its bucket and the bucket is
/// full again, the bucket's semaphore is removed from the limiter's
/// table so idle buckets do not accumulate.
#[derive(Debug)]
pub(crate) struct ConcurrencyPermit {
    /// Held purely for its Drop effect (releasing the semaphore slot);
    /// the Drop impl below reads the table, key and limit, not this.
    #[allow(dead_code)]
    permit: OwnedSemaphorePermit,
    table: Arc<SemaphoreTable>,
    key: u64,
    number: u32,
}

impl Drop for ConcurrencyPermit {
    fn drop(&mut self) {
        let mut map = self
            .table
            .lock()
            .expect("concurrency semaphore map poisoned");
        if let Some(semaphore) = map.get(&self.key) {
            // Our own permit has not been released yet at this point,
            // so a full bucket reads as `number - 1` available. A
            // strong count of 2 means only the table and this guard's
            // permit reference the semaphore: nobody else holds a
            // permit or is between lookup and acquisition.
            let last_holder = semaphore.available_permits() + 1 == self.number as usize;
            if last_holder && Arc::strong_count(semaphore) == 2 {
                map.remove(&self.key);
            }
        }
    }
}

/// Per-command semaphore table, one semaphore per bucket key.
///
/// Entries are created lazily; an entry is removed when its last
/// permit is released and the bucket is full again (see
/// [`ConcurrencyPermit`]), so the table tracks only active buckets.
#[derive(Clone, Default)]
pub(crate) struct ConcurrencyLimiter {
    semaphores: Arc<SemaphoreTable>,
}

impl ConcurrencyLimiter {
    fn semaphore_for(&self, spec: &MaxConcurrency, key: u64) -> Arc<Semaphore> {
        let mut map = self
            .semaphores
            .lock()
            .expect("concurrency semaphore map poisoned");
        map.entry(key)
            .or_insert_with(|| Arc::new(Semaphore::new(spec.number as usize)))
            .clone()
    }

    fn guard(
        &self,
        spec: &MaxConcurrency,
        key: u64,
        permit: OwnedSemaphorePermit,
    ) -> ConcurrencyPermit {
        ConcurrencyPermit {
            permit,
            table: Arc::clone(&self.semaphores),
            key,
            number: spec.number,
        }
    }

    /// Take a slot without waiting, whatever `spec.wait` says; fails
    /// with [`MaxConcurrencyError`] when the bucket is full. Slash
    /// dispatch uses this first so it can defer the interaction before
    /// queueing (see [`ConcurrencyLimiter::acquire`]).
    pub(crate) fn try_acquire(
        &self,
        spec: &MaxConcurrency,
        author: UserId,
        guild: Option<GuildId>,
        channel: ChannelId,
    ) -> Result<ConcurrencyPermit> {
        let key = spec.per.key(author, guild, channel);
        let semaphore = self.semaphore_for(spec, key);
        let permit = semaphore.try_acquire_owned().map_err(|_| {
            let error: Error = MaxConcurrencyError {
                number: spec.number,
                per: spec.per.name(),
            }
            .into();
            error
        })?;
        Ok(self.guard(spec, key, permit))
    }

    /// Take a slot following `spec.wait`: queue until one frees, or
    /// fail immediately when `wait` is false.
    pub(crate) async fn acquire(
        &self,
        spec: &MaxConcurrency,
        author: UserId,
        guild: Option<GuildId>,
        channel: ChannelId,
    ) -> Result<ConcurrencyPermit> {
        if !spec.wait {
            return self.try_acquire(spec, author, guild, channel);
        }
        let key = spec.per.key(author, guild, channel);
        let semaphore = self.semaphore_for(spec, key);
        let permit = semaphore
            .acquire_owned()
            .await
            .map_err(|_| Error::other("concurrency semaphore closed"))?;
        Ok(self.guard(spec, key, permit))
    }
}

/// Registration-time interning of limiters for hybrid commands,
/// scoped to one Bot rather than process statics (mirrors
/// `HybridCooldowns`): both halves of a hybrid command end up sharing
/// one semaphore table, so the limit applies across prefix and slash
/// invocations combined.
#[derive(Default)]
pub(crate) struct HybridLimiters(Mutex<HashMap<&'static str, std::sync::Weak<SemaphoreTable>>>);

impl HybridLimiters {
    pub(crate) fn share(&self, spec: &Option<MaxConcurrency>, limiter: &mut ConcurrencyLimiter) {
        let Some(key) = spec.and_then(|spec| spec.hybrid_key) else {
            return;
        };
        let mut pool = self
            .0
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        pool.retain(|_, value| value.strong_count() != 0);
        if let Some(shared) = pool.get(key).and_then(std::sync::Weak::upgrade) {
            limiter.semaphores = shared;
        } else {
            pool.insert(key, Arc::downgrade(&limiter.semaphores));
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
        let _permit = limiter
            .acquire(&spec, author, guild, channel)
            .await
            .unwrap();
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
        let permit = limiter
            .acquire(&spec, author, guild, channel)
            .await
            .unwrap();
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
    async fn idle_buckets_are_removed_from_the_table() {
        let limiter = ConcurrencyLimiter::default();
        let spec = MaxConcurrency::new(1);
        let (author, guild, channel) = ids();
        {
            let _permit = limiter
                .acquire(&spec, author, guild, channel)
                .await
                .unwrap();
            assert_eq!(limiter.semaphores.lock().unwrap().len(), 1);
        }
        // Last permit dropped with the bucket full again: entry removed.
        assert_eq!(limiter.semaphores.lock().unwrap().len(), 0);
        // The bucket can be recreated and used again afterwards.
        assert!(limiter.acquire(&spec, author, guild, channel).await.is_ok());
    }

    #[tokio::test]
    async fn hybrid_halves_share_one_limiter() {
        let pool = HybridLimiters::default();
        let spec = MaxConcurrency::new(1).with_hybrid_key("test::hybrid");
        let mut prefix_limiter = ConcurrencyLimiter::default();
        let mut slash_limiter = ConcurrencyLimiter::default();
        pool.share(&Some(spec), &mut prefix_limiter);
        pool.share(&Some(spec), &mut slash_limiter);
        let (author, guild, channel) = ids();
        let _permit = prefix_limiter
            .acquire(&spec, author, guild, channel)
            .await
            .unwrap();
        // The other half sees the same bucket and fails fast.
        assert!(slash_limiter
            .acquire(&spec, author, guild, channel)
            .await
            .is_err());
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
