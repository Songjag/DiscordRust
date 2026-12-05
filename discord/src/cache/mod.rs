//! Cache abstraction.
//!
//! The [`Cache`] type is a thin wrapper around Serenity's cache, exposed via
//! the framework's own type so callers don't need to reach into Serenity
//! directly for common lookups.

use serenity::cache::{Cache as SerenityCache, GuildRef};
use serenity::model::id::GuildId;
use serenity::model::user::CurrentUser;
use std::sync::Arc;

/// A handle to the Discord object cache.
///
/// Cloning is cheap — the inner data is reference-counted.
#[derive(Clone, Debug)]
pub struct Cache {
    inner: Arc<SerenityCache>,
}

impl Cache {
    /// Wrap a Serenity cache.
    pub(crate) fn new(inner: Arc<SerenityCache>) -> Self {
        Self { inner }
    }

    /// Access the underlying Serenity cache for operations not yet wrapped here.
    #[inline]
    pub fn serenity(&self) -> &SerenityCache {
        &self.inner
    }

    // ── Common lookups ────────────────────────────────────────────────────────

    /// Look up a [`crate::model::Guild`] by ID.
    ///
    /// Returns a reference into the cache. The cache lock is held for the
    /// lifetime of the returned `GuildRef`.
    pub fn guild(&self, id: GuildId) -> Option<GuildRef<'_>> {
        self.inner.guild(id)
    }

    /// Return the current bot user.
    pub fn current_user(&self) -> CurrentUser {
        self.inner.current_user().clone()
    }

    /// Number of guilds in the cache.
    pub fn guild_count(&self) -> usize {
        self.inner.guild_count()
    }

    /// Number of users in the cache.
    pub fn user_count(&self) -> usize {
        self.inner.user_count()
    }
}
