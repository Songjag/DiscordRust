//! Builder for [`super::core::Client`] and [`super::super::ext::commands::Bot`].
//!
//! The builder pattern lets users configure the bot before connecting, keeping
//! the constructor ergonomic while allowing optional fields.

use crate::gateway::Intents;
use crate::model::UserId;

/// Builder for a low-level [`super::Client`].
///
/// # Example
///
/// ```rust
/// use discord::client::{Client, ClientBuilder};
/// use discord::gateway::{EventHandler, Intents};
/// use discord::prelude::Result;
/// struct Handler;
/// impl EventHandler for Handler {}
/// # async fn connect(token: String) -> Result<()> {
/// let builder = ClientBuilder::new()
///     .token(token)
///     .intents(Intents::GUILDS | Intents::GUILD_MESSAGES);
/// let mut client = Client::build(builder, Handler).await?;
/// client.run().await
/// # }
/// # #[tokio::main(flavor = "current_thread")]
/// # async fn main() -> Result<()> {
/// // Missing-token validation runs offline, before creating an HTTP client.
/// assert!(Client::build(ClientBuilder::new(), Handler).await.is_err());
/// # Ok(())
/// # }
/// ```
#[derive(Default)]
pub struct ClientBuilder {
    pub(crate) token: Option<String>,
    pub(crate) intents: Intents,
    pub(crate) owner_ids: Vec<UserId>,
    pub(crate) shards: super::sharding::ShardConfig,
}

impl ClientBuilder {
    /// Create a new builder with default settings.
    pub fn new() -> Self {
        Self {
            intents: Intents::non_privileged(),
            ..Default::default()
        }
    }

    /// Set the bot token.
    pub fn token(mut self, token: impl Into<String>) -> Self {
        self.token = Some(token.into());
        self
    }

    /// Set the gateway intents.
    pub fn intents(mut self, intents: Intents) -> Self {
        self.intents = intents;
        self
    }

    /// Enable Discord's recommended shard count. False restores manual/default mode.
    pub fn sharding(mut self, enabled: bool) -> Self {
        self.shards.auto = enabled;
        self
    }

    /// Total bot-wide shard count; without an ID this process runs every shard.
    pub fn shard_count(mut self, count: u32) -> Self {
        self.shards.count = Some(count);
        self
    }

    /// Run only this shard in this process; requires `shard_count`.
    pub fn shard_id(mut self, id: u32) -> Self {
        self.shards.id = Some(id);
        self
    }

    /// Add owner user IDs (used by `owner_only` checks).
    pub fn owner_ids(mut self, ids: impl IntoIterator<Item = UserId>) -> Self {
        self.owner_ids.extend(ids);
        self
    }
}

/// Builder for a higher-level [`super::super::ext::commands::Bot`].
///
/// # Example
///
/// ```rust
/// use discord::client::BotBuilder;
/// use discord::prelude::*;
/// #[tokio::main(flavor = "current_thread")]
/// async fn main() -> Result<()> {
///     let bot = BotBuilder::new()
///         .token("replace-with-your-bot-token")
///         .prefix("!")
///         .intents(Intents::GUILDS | Intents::GUILD_MESSAGES | Intents::MESSAGE_CONTENT)
///         .build().await?;
///     assert!(bot.commands().await.is_empty());
///     // Building config does not connect; use bot.run(...) in your application.
///     Ok(())
/// }
/// ```
#[derive(Default)]
pub struct BotBuilder {
    pub(crate) client: ClientBuilder,
    pub(crate) prefix: Option<String>,
    pub(crate) case_insensitive: bool,
}

impl BotBuilder {
    /// Create a new builder with default settings.
    pub fn new() -> Self {
        Self {
            client: ClientBuilder::new(),
            case_insensitive: false,
            ..Default::default()
        }
    }

    /// Set the bot token.
    pub fn token(mut self, token: impl Into<String>) -> Self {
        self.client = self.client.token(token);
        self
    }

    /// Set the gateway intents.
    pub fn intents(mut self, intents: Intents) -> Self {
        self.client = self.client.intents(intents);
        self
    }

    /// Enable automatic sharding; incompatible with explicit count/ID.
    pub fn sharding(mut self, enabled: bool) -> Self {
        self.client = self.client.sharding(enabled);
        self
    }

    /// Set the total number of shards for this bot.
    pub fn shard_count(mut self, count: u32) -> Self {
        self.client = self.client.shard_count(count);
        self
    }

    /// Restrict this process to one shard of the configured total.
    pub fn shard_id(mut self, id: u32) -> Self {
        self.client = self.client.shard_id(id);
        self
    }

    /// Set the command prefix for prefix commands (e.g. `"!"`).
    pub fn prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = Some(prefix.into());
        self
    }

    /// Make prefix command lookup case-insensitive.
    pub fn case_insensitive(mut self) -> Self {
        self.case_insensitive = true;
        self
    }

    /// Add owner user IDs.
    pub fn owner_ids(mut self, ids: impl IntoIterator<Item = UserId>) -> Self {
        self.client = self.client.owner_ids(ids);
        self
    }

    /// Consume the builder and construct a [`super::super::ext::commands::Bot`].
    pub async fn build(self) -> crate::error::Result<crate::ext::commands::Bot> {
        crate::ext::commands::Bot::from_builder(self).await
    }
}
