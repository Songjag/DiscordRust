//! Core [`Client`] — manages the gateway connection and event dispatch.
//!
//! `Client` is the low-level Discord connection object, analogous to
//! `discord.py`'s `discord.Client`. It does not know about prefix commands or
//! cogs — those live in [`crate::ext::commands::Bot`].

use std::sync::Arc;

use serenity::client::ClientBuilder as SerenityClientBuilder;

use crate::cache::Cache;
use crate::client::builder::ClientBuilder;
use crate::client::state::BotState;
use crate::error::{ApiError, Error, Result};
use crate::gateway::{EventHandler, Intents, SerenityEventAdapter};
use crate::http::Http;

/// Low-level Discord client.
///
/// Handles the gateway connection, event dispatch, and HTTP. For a batteries-
/// included bot experience use [`crate::ext::commands::Bot`] instead.
pub struct Client {
    /// The underlying Serenity client.
    inner: serenity::Client,
    shards: super::sharding::ShardStart,
    /// Shared bot state (HTTP + cache + owner IDs).
    pub state: Arc<BotState>,
}

impl Client {
    /// Build a [`Client`] from a [`ClientBuilder`] and an event handler.
    ///
    /// # Errors
    ///
    /// Returns an error if the token is missing or Serenity fails to
    /// initialise.
    pub async fn build<H: EventHandler>(builder: ClientBuilder, handler: H) -> Result<Self> {
        let shards = builder.shards.validate()?;
        let token = builder
            .token
            .ok_or_else(|| Error::other("Discord token not set — call .token()"))?;

        let event_state = Arc::new(std::sync::OnceLock::new());
        let adapter = SerenityEventAdapter {
            handler: Arc::new(handler),
            state: event_state.clone(),
        };
        let serenity_client = SerenityClientBuilder::new(&token, builder.intents)
            .event_handler(adapter.clone())
            .raw_event_handler(adapter)
            .await
            .map_err(ApiError)?;

        let cache = Cache::new(Arc::clone(&serenity_client.cache));
        let http = Http::new(Arc::clone(&serenity_client.http));
        let state = Arc::new(BotState::new(http, cache, builder.owner_ids));

        let _ = event_state.set(state.clone());

        Ok(Self {
            inner: serenity_client,
            shards,
            state,
        })
    }

    /// Connect to Discord and start processing events.
    ///
    /// This future runs until the bot is shut down.
    pub async fn run(&mut self) -> Result<()> {
        self.state.reopen_waiters();
        self.state.gateway.begin(&self.inner.shard_manager).await;
        let result = self.shards.run(&mut self.inner, &self.state.gateway).await;
        self.inner.shard_manager.shutdown_all().await;
        self.state.gateway.finish().await;
        self.state.close_waiters();
        result
    }

    /// Local per-shard heartbeat samples, sorted by ID; missing samples are `None`.
    /// During `run`, inspect a clone of [`Self::state`] through `BotState` instead.
    pub async fn latencies(&self) -> Vec<super::ShardLatency> {
        self.state.latencies().await
    }

    /// Average of measured local shards, or `None` without any heartbeat data.
    pub async fn latency(&self) -> Option<std::time::Duration> {
        self.state.latency().await
    }

    /// Read the last startup gateway session-limit snapshot, if available.
    pub async fn session_start_limit(&self) -> Option<super::SessionStartLimit> {
        self.state.session_start_limit().await
    }

    /// Snapshot of shard runners currently instantiated in this process.
    pub async fn shard_info(&self) -> super::ShardInfo {
        super::sharding::inspect(&self.inner.shard_manager).await
    }

    /// Return a reference to the shared bot state.
    pub fn state(&self) -> &Arc<BotState> {
        &self.state
    }

    /// Return a reference to the HTTP client.
    pub fn http(&self) -> &crate::http::Http {
        &self.state.http
    }

    /// Return a reference to the cache.
    pub fn cache(&self) -> &crate::cache::Cache {
        &self.state.cache
    }

    /// Gateway intents this client was configured with.
    pub fn intents(&self) -> Intents {
        self.inner.shard_manager.intents()
    }
}
