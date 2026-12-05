//! Shared shard configuration and read-only process inspection.

use crate::{
    error::{ApiError, Error, Result},
    model::GuildId,
};

/// The shard runners currently instantiated in this process.
///
/// IDs are sorted. This is a point-in-time snapshot, not a readiness guarantee:
/// a runner may still be connecting or reconnecting. Other cluster processes
/// are deliberately not included.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ShardInfo {
    /// The shard IDs currently running in this process.
    pub shard_ids: Vec<u32>,
}

impl ShardInfo {
    /// Number of shard runners in this process, not the bot-wide shard total.
    pub fn shard_count(&self) -> usize {
        self.shard_ids.len()
    }
}

/// Return the Discord shard responsible for a guild.
///
/// Returns an error for a zero shard total, instead of dividing by zero.
pub fn shard_for_guild(guild_id: GuildId, total_shards: u32) -> Result<u32> {
    if total_shards == 0 {
        return Err(Error::other("shard_count must be at least 1"));
    }
    Ok(((guild_id.get() >> 22) % u64::from(total_shards)) as u32)
}

/// Sharding configuration for the bot.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct ShardConfig {
    /// Enable automatic sharding based on guild count.
    pub auto: bool,
    /// Total number of shards for the bot.
    pub count: Option<u32>,
    /// Specific shard ID for this process.
    pub id: Option<u32>,
}

/// How the bot should start sharding.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ShardStart {
    /// Run a single shard.
    Single,
    /// Let Discord determine the appropriate shard count.
    Auto,
    /// Run all shards (useful for testing).
    All(u32),
    /// Run a specific shard among the total.
    One { id: u32, total: u32 },
}

impl ShardConfig {
    /// Validate the sharding configuration and determine the start mode.
    pub fn validate(self) -> Result<ShardStart> {
        if self.count == Some(0) {
            return Err(Error::other("shard_count must be at least 1"));
        }
        if self.auto && (self.count.is_some() || self.id.is_some()) {
            return Err(Error::other(
                "sharding(true) cannot be combined with shard_count or shard_id",
            ));
        }
        match (self.auto, self.count, self.id) {
            (true, None, None) => Ok(ShardStart::Auto),
            (false, None, None) => Ok(ShardStart::Single),
            (false, Some(total), None) => Ok(ShardStart::All(total)),
            (false, Some(total), Some(id)) if id < total => Ok(ShardStart::One { id, total }),
            (false, Some(_), Some(_)) => {
                Err(Error::other("shard_id must be less than shard_count"))
            }
            (false, None, Some(_)) => Err(Error::other("shard_id requires shard_count")),
            _ => Err(Error::other("Invalid shard configuration")),
        }
    }
}

impl ShardStart {
    /// Start the shard(s) using the given Serenity client.
    pub async fn run(
        self,
        client: &mut serenity::Client,
        telemetry: &super::telemetry::GatewayTelemetry,
    ) -> Result<()> {
        // Observe actual gateway data once per run, before any IDENTIFY. Auto
        // sharding reuses this response instead of fetching /gateway/bot twice.
        let recommended = match client.http.get_bot_gateway().await {
            Ok(info) => {
                telemetry
                    .record_session(&info.session_start_limit, std::time::SystemTime::now())
                    .await;
                Some(info.shards)
            }
            Err(error) if self == Self::Auto => return Err(ApiError(error).into()),
            Err(error) => {
                eprintln!("[gateway] startup session limits unavailable: {error}");
                None
            }
        };
        let result = match self {
            Self::Single => client.start().await,
            Self::Auto => {
                let total = recommended
                    .filter(|total| *total > 0)
                    .ok_or_else(|| Error::other("gateway returned no recommended shards"))?;
                client.start_shards(total).await
            }
            Self::All(total) => client.start_shards(total).await,
            Self::One { id, total } => client.start_shard(id, total).await,
        };
        result.map_err(ApiError).map_err(Into::into)
    }
}

/// Inspect the shards currently running in a Serenity client.
pub(crate) async fn inspect(manager: &serenity::gateway::ShardManager) -> ShardInfo {
    let mut shard_ids: Vec<_> = manager
        .shards_instantiated()
        .await
        .into_iter()
        .map(|id| id.0)
        .collect();
    shard_ids.sort_unstable();
    ShardInfo { shard_ids }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_every_start_mode() -> Result<()> {
        assert_eq!(ShardConfig::default().validate()?, ShardStart::Single);
        assert_eq!(
            ShardConfig {
                auto: true,
                ..Default::default()
            }
            .validate()?,
            ShardStart::Auto
        );
        assert_eq!(
            ShardConfig {
                count: Some(8),
                ..Default::default()
            }
            .validate()?,
            ShardStart::All(8)
        );
        assert_eq!(
            ShardConfig {
                count: Some(8),
                id: Some(3),
                auto: false
            }
            .validate()?,
            ShardStart::One { id: 3, total: 8 }
        );
        Ok(())
    }

    #[test]
    fn rejects_invalid_and_ambiguous_configuration() {
        for config in [
            ShardConfig {
                count: Some(0),
                ..Default::default()
            },
            ShardConfig {
                id: Some(0),
                ..Default::default()
            },
            ShardConfig {
                count: Some(2),
                id: Some(2),
                auto: false,
            },
            ShardConfig {
                count: Some(2),
                id: Some(3),
                auto: false,
            },
            ShardConfig {
                auto: true,
                count: Some(2),
                id: None,
            },
            ShardConfig {
                auto: true,
                count: Some(2),
                id: Some(1),
            },
            ShardConfig {
                auto: true,
                count: None,
                id: Some(0),
            },
        ] {
            assert!(config.validate().is_err(), "{config:?}");
        }
    }

    #[tokio::test]
    async fn public_builders_reject_invalid_configuration_before_network() -> Result<()> {
        use crate::{
            client::{BotBuilder, Client, ClientBuilder},
            ext::commands::Bot,
        };
        for bot in [
            Bot::new("!").shard_count(0),
            Bot::new("!").shard_id(0),
            Bot::new("!").shard_count(2).shard_id(2),
            Bot::new("!").shard_count(2).sharding(true),
            Bot::new("!").sharding(true).shard_id(1),
        ] {
            let error = bot
                .run("not-a-token")
                .await
                .err()
                .ok_or_else(|| Error::other("invalid config accepted"))?;
            assert!(error.to_string().contains("shard"));
        }
        assert!(BotBuilder::new()
            .sharding(true)
            .shard_count(2)
            .build()
            .await
            .is_err());
        let bot = BotBuilder::new()
            .sharding(true)
            .sharding(false)
            .shard_count(2)
            .shard_id(1)
            .build()
            .await?;
        assert_eq!(bot.shard_info().await.shard_count(), 0);
        let handler = crate::gateway::EventHandlers(vec![]);
        let error = Client::build(ClientBuilder::new().sharding(true).shard_id(0), handler)
            .await
            .err()
            .ok_or_else(|| Error::other("invalid client config accepted"))?;
        assert!(error.to_string().contains("shard"));
        Ok(())
    }

    #[test]
    fn guild_routing_boundaries() -> Result<()> {
        assert!(shard_for_guild(GuildId::new(1), 0).is_err());
        assert_eq!(shard_for_guild(GuildId::new(u64::MAX), 1)?, 0);
        assert_eq!(shard_for_guild(GuildId::new((1 << 22) - 1), 8)?, 0);
        assert_eq!(shard_for_guild(GuildId::new(1 << 22), 8)?, 1);
        assert_eq!(shard_for_guild(GuildId::new(8 << 22), 8)?, 0);
        assert_eq!(
            shard_for_guild(GuildId::new(u64::MAX), u32::MAX)?,
            (((u64::MAX >> 22) % u64::from(u32::MAX)) as u32)
        );
        Ok(())
    }
}
