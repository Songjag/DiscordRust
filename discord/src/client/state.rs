//! Shared bot state, accessible from any context.
//!
//! [`BotState`] is the single source of truth for runtime data that is shared
//! across all command invocations and event handlers.

use std::sync::Arc;
use tokio::sync::RwLock;

use crate::cache::Cache;
use crate::http::Http;
use crate::app_commands::CommandTree;
use crate::model::{GuildId, UserId};

/// Runtime state shared across the entire bot lifetime.
///
/// Wrapped in `Arc` everywhere so it can be cheaply cloned into async tasks.
#[derive(Clone, Debug)]
pub struct BotState {
    /// HTTP client for REST API calls.
    pub http: Http,
    /// In-memory object cache.
    pub cache: Cache,
    /// The bot's own user ID (available after `Ready`).
    pub self_id: Arc<RwLock<Option<UserId>>>,
    /// Configured owner IDs (used by `owner_only` checks).
    pub owner_ids: Arc<Vec<UserId>>,
    /// Shared live view, persistent view, and modal registry.
    pub ui: crate::ui::runtime::UiRuntime,
    pub(crate) messages: Arc<super::waiters::Waiters<crate::model::Message>>,
    pub(crate) reactions: Arc<super::waiters::Waiters<crate::model::Reaction>>,
    pub(crate) events: Arc<super::waiters::Waiters<crate::model::GatewayEvent>>,
    pub(crate) voice: Option<Arc<crate::voice::VoiceManager>>,
    pub(crate) gateway: super::telemetry::GatewayTelemetry,
    /// Command tree snapshot + guild-sync scope for runtime re-sync.
    pub(crate) command_sync: Option<(Arc<CommandTree>, Option<GuildId>)>,
}

impl BotState {
    /// Create a new bot state.
    pub(crate) fn new(http: Http, cache: Cache, owner_ids: Vec<UserId>) -> Self {
        Self {
            http,
            cache,
            self_id: Arc::new(RwLock::new(None)),
            owner_ids: Arc::new(owner_ids),
            ui: crate::ui::runtime::UiRuntime::default(),
            messages: Arc::default(),
            reactions: Arc::default(),
            events: Arc::default(),
            voice: None,
            gateway: super::telemetry::GatewayTelemetry::default(),
            command_sync: None,
        }
    }

    /// Latest heartbeat latency for every local runner, sorted by shard ID.
    /// A missing acknowledgement is `None`; an inactive run has no runners.
    pub async fn latencies(&self) -> Vec<super::ShardLatency> {
        self.gateway.latencies().await
    }

    /// Average of measured local heartbeat latencies, or `None` when none exist.
    /// Missing shard samples are excluded, never replaced by zero. Fractions of
    /// a nanosecond are truncated. This does not include other cluster processes.
    pub async fn latency(&self) -> Option<std::time::Duration> {
        self.gateway.latency().await
    }

    /// Latest heartbeat latency for one local shard. Returns `None` before startup,
    /// after shutdown, when the shard is absent from this process (for example,
    /// in another cluster process), or before its first heartbeat acknowledgement.
    /// A missing sample is never replaced by zero.
    pub async fn shard_latency(&self, shard_id: u32) -> Option<std::time::Duration> {
        self.gateway.shard_latency(shard_id).await
    }

    /// Last startup `/gateway/bot` limit snapshot; `None` before a successful fetch.
    /// Counts remain as observed, including after shutdown; a new run clears them.
    pub async fn session_start_limit(&self) -> Option<super::SessionStartLimit> {
        self.gateway.session_start_limit().await
    }

    /// Observe a message-create event. Register before sending a prompt to avoid races.
    pub fn wait_for_message(
        &self,
        check: impl Fn(&crate::model::Message) -> bool + Send + Sync + 'static,
        timeout: std::time::Duration,
    ) -> impl std::future::Future<Output = crate::error::Result<crate::model::Message>> + Send + '_
    {
        self.messages.wait(check, timeout)
    }

    /// Observe a reaction-add event without consuming it.
    pub fn wait_for_reaction(
        &self,
        check: impl Fn(&crate::model::Reaction) -> bool + Send + Sync + 'static,
        timeout: std::time::Duration,
    ) -> impl std::future::Future<Output = crate::error::Result<crate::model::Reaction>> + Send + '_
    {
        self.reactions.wait(check, timeout)
    }

    /// Observe any typed gateway event matching `check`, without consuming it.
    ///
    /// Includes message edits/deletes, reaction removal, member join/leave and
    /// component/modal interactions via [`crate::model::GatewayEvent`]. Only
    /// events delivered by the configured intents can be observed. Registration
    /// is immediate: call before sending a prompt. Dropping the returned future
    /// cancels it; timeout and bot shutdown also remove registrations. Filters
    /// must be short and nonblocking. Interaction observers do not acknowledge
    /// or replace the normal command/view/modal handler.
    pub fn wait_for(
        &self,
        check: impl Fn(&crate::model::GatewayEvent) -> bool + Send + Sync + 'static,
        timeout: std::time::Duration,
    ) -> impl std::future::Future<Output = crate::error::Result<crate::model::GatewayEvent>> + Send + '_
    {
        self.events.wait(check, timeout)
    }

    pub(crate) fn close_waiters(&self) {
        self.messages.close();
        self.reactions.close();
        self.events.close();
    }

    pub(crate) fn reopen_waiters(&self) {
        self.messages.reopen();
        self.reactions.reopen();
        self.events.reopen();
    }

    /// Returns `true` if `user_id` is in the configured owner list.
    pub async fn is_owner(&self, user_id: UserId) -> bool {
        self.owner_ids.contains(&user_id)
    }

    /// Store the bot's own user ID once the `Ready` event arrives.
    pub(crate) async fn set_self_id(&self, id: UserId) {
        *self.self_id.write().await = Some(id);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cloned_shard_state_shares_waiters_and_cache() -> crate::error::Result<()> {
        let state = BotState::new(
            Http::new(Arc::new(serenity::http::Http::new("test"))),
            Cache::new(Arc::new(serenity::cache::Cache::new())),
            vec![],
        );
        let other_shard = state.clone();
        assert!(Arc::ptr_eq(&state.messages, &other_shard.messages));
        assert!(Arc::ptr_eq(&state.reactions, &other_shard.reactions));
        assert!(std::ptr::eq(
            state.cache.serenity(),
            other_shard.cache.serenity()
        ));
        let waiter = state.wait_for_message(
            |message| message.content.is_empty(),
            std::time::Duration::from_secs(1),
        );
        let message = crate::model::Message::default();
        other_shard.messages.dispatch(&message);
        assert_eq!(waiter.await?.id, message.id);
        Ok(())
    }
}
