//! Core client module.
//!
//! This module exposes the low-level [`Client`] and the supporting
//! [`BotState`] and builder types.

pub mod builder;
pub mod core;
pub(crate) mod sharding;
pub mod state;
pub use sharding::{shard_for_guild, ShardInfo};

pub use builder::{BotBuilder, ClientBuilder};
pub use core::Client;
pub use state::BotState;

mod waiters;
