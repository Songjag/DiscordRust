//! # discord
//!
//! A Discord bot framework for Rust inspired by the architecture and developer
//! experience of [`discord.py`](https://github.com/rapptz/discord.py).
//!
//! ## Design goals
//!
//! - Familiar to `discord.py` developers: same module names, same concepts.
//! - Idiomatic Rust: no fighting the borrow checker, no unnecessary `unsafe`.
//! - Built on [`serenity`](https://docs.rs/serenity) under the hood, but
//!   serenity types are not exposed in every public API.
//! - Async-first, `Send + Sync` throughout.
//! - Modular: use only the parts you need.
//!
//! ## Quick start
//!
//! ```no_run
//! use discord::prelude::*;
//!
//! #[command]
//! async fn ping(ctx: Context) -> Result<()> {
//!     ctx.send("pong").await?;
//!     Ok(())
//! }
//!
//! #[tokio::main]
//! async fn main() -> Result<()> {
//!     let bot = Bot::new("!")
//!         .intents(Intents::GUILDS | Intents::GUILD_MESSAGES | Intents::MESSAGE_CONTENT);
//!
//!     bot.add_command(ping()).await?;
//!     bot.run(std::env::var("DISCORD_TOKEN").expect("DISCORD_TOKEN not set")).await?;
//!     Ok(())
//! }
//! ```
//!
//! ## Module map vs discord.py
//!
//! | discord.py                    | this crate                          |
//! |-------------------------------|-------------------------------------|
//! | `discord.Client`              | [`client::Client`]                  |
//! | `commands.Bot`                | [`ext::commands::Bot`]              |
//! | `commands.Command`            | [`ext::commands::Command`]          |
//! | `commands.Context`            | [`ext::commands::Context`]          |
//! | `commands.Cog`                | [`ext::commands::Cog`]              |
//! | `commands.Group`              | [`ext::commands::CommandGroup`]     |
//! | `commands.Converter`          | [`ext::commands::Converter`]        |
//! | `commands.Check`              | [`ext::commands::Check`]            |
//! | `commands.Cooldown`           | [`ext::commands::Cooldown`]         |
//! | `app_commands.CommandTree`    | [`app_commands::CommandTree`]       |
//! | `app_commands.Command`        | [`app_commands::SlashCommand`]      |
//! | `app_commands.Group`          | [`app_commands::SlashCommandGroup`] |
//! | `discord.Interaction`         | [`interaction::AppCommandInteraction`] |
//! | `discord.ui.View`             | [`ui::View`]                        |
//! | `discord.ui.Button`           | [`ui::Button`]                      |
//! | `discord.ui.Select`           | [`ui::Select`]                      |
//! | `discord.ui.Modal`            | [`ui::Modal`]                       |
//!
#![warn(missing_docs)]

#[cfg(test)]
extern crate self as discord;

pub mod app_commands;
pub mod cache;
pub mod client;
pub mod error;
pub mod ext;
pub mod gateway;
pub mod http;
pub mod interaction;
pub mod model;
pub mod prelude;
#[cfg(feature = "testing")]
pub mod testing;
pub mod ui;
pub mod utils;
pub mod voice;
pub mod webhook;

/// Low-level escape hatches for advanced integrations.
pub use {serenity, songbird};

/// Read an environment variable, returning a clear error if missing.
///
/// ```rust
/// use discord::env;
/// // This reads the process environment; it does not load configuration files.
/// let _mode = env("APP_MODE").unwrap_or_else(|_| "development".to_owned());
/// ```
pub fn env(name: &str) -> crate::error::Result<String> {
    std::env::var(name)
        .map_err(|_| crate::error::Error::other(format!("environment variable '{name}' not set")))
}
