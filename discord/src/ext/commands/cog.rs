//! Cog (modular command/listener bundle) trait and registry.
//!
//! A [`Cog`] is a struct that bundles related commands, event listeners, and
//! optional shared state into a logical unit. Inspired by `discord.py`'s Cog.

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use crate::error::Result;
use crate::ext::commands::context::Context;

/// A loadable module that registers commands, listeners, and state into the bot.
///
/// Analogous to `discord.ext.commands.Cog`.
///
/// ```no_run
/// use discord::prelude::*;
///
/// struct Utility;
/// #[cog]
/// impl Utility {
///     #[command]
///     async fn ping(&self, ctx: Context) -> Result<()> {
///         ctx.send("Pong from Utility!").await?;
///         Ok(())
///     }
/// }
///
/// # async fn example() -> Result<()> {
/// let mut bot = Bot::new("!");
/// bot.add_cog(Utility).await?;
/// # Ok(())
/// # }
/// ```
#[async_trait::async_trait]
pub trait Cog: Send + Sync + 'static {
    /// The cog's unique name (used by the registry).
    fn name(&self) -> &str;

    /// Called when the cog is added to the bot.
    ///
    /// Register commands and listeners here.
    /// The cog is shared (`Arc`) by all of its commands, so it does not need
    /// to implement `Clone`.
    fn register<'a>(
        self: Arc<Self>,
        bot: &'a mut super::bot::Bot,
    ) -> Pin<Box<dyn Future<Output = Result<()>> + Send + 'a>>;

    /// Called just before the cog is unloaded.
    ///
    /// Clean up any resources or background tasks here.
    fn on_unload(&self) -> Pin<Box<dyn Future<Output = Result<()>> + Send + '_>> {
        Box::pin(async { Ok(()) })
    }

    /// A check that runs before every command in this cog.
    ///
    /// Return `Ok(())` to allow, or an error to block.
    /// Default: allows all.
    async fn cog_check(&self, _ctx: &Context) -> Result<()> {
        Ok(())
    }

    /// Called before every command in this cog.
    ///
    /// Default: no-op.
    async fn cog_before_invoke(&self, _ctx: &Context) -> Result<()> {
        Ok(())
    }

    /// Called after every command in this cog (even if it errored).
    ///
    /// Default: no-op.
    async fn cog_after_invoke(&self, _ctx: &Context, _result: Result<()>) -> Result<()> {
        Ok(())
    }

    /// Error handler for this cog.
    ///
    /// Called when a command in this cog errors and no per-command error
    /// handler is defined. Return `Ok(())` if handled, or an error to
    /// propagate to the global handler.
    ///
    /// Default: propagates to global handler.
    async fn cog_error(&self, _ctx: &Context, _err: crate::error::Error) -> Result<()> {
        Err(crate::error::Error::other("no cog error handler"))
    }
}
