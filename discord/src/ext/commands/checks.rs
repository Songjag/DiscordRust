//! Command checks (guards / predicates).
//!
//! A check is an async predicate that runs before a command executes.
//! If it returns an error, the command is aborted.

use std::sync::Arc;

use async_trait::async_trait;

use crate::error::{CheckError, Error, Result};
use crate::ext::commands::context::Context;
use crate::model::Permissions;

/// A predicate that runs before a command.
#[async_trait]
pub trait Check: Send + Sync + 'static {
    /// Run the check. Return `Ok(())` to allow, or an error to block.
    async fn run(&self, ctx: &Context) -> Result<()>;
}

/// A type-erased, cheaply-cloneable check.
pub type BoxedCheck = Arc<dyn Check>;

/// Adapt an owned-context async function into a command check.
pub struct FunctionCheck<F>(pub F);

#[async_trait]
impl<F, Fut> Check for FunctionCheck<F>
where
    F: Fn(Context) -> Fut + Send + Sync + 'static,
    Fut: std::future::Future<Output = Result<()>> + Send,
{
    async fn run(&self, ctx: &Context) -> Result<()> {
        (self.0)(ctx.clone()).await
    }
}

// ── Built-in checks ───────────────────────────────────────────────────────────

/// Only bot owners may use this command.
pub struct OwnerOnly;

#[async_trait]
impl Check for OwnerOnly {
    async fn run(&self, ctx: &Context) -> Result<()> {
        let user_id = ctx.author().id;
        if ctx.state().is_owner(user_id).await {
            Ok(())
        } else {
            Err(Error::Check(CheckError::OwnerOnly))
        }
    }
}

/// Command must be used inside a guild.
pub struct GuildOnly;

#[async_trait]
impl Check for GuildOnly {
    async fn run(&self, ctx: &Context) -> Result<()> {
        if ctx.guild_id().is_some() {
            Ok(())
        } else {
            Err(Error::Check(CheckError::Custom {
                reason: "this command can only be used in a server".into(),
            }))
        }
    }
}

/// Command must be used in a DM.
pub struct DmOnly;

#[async_trait]
impl Check for DmOnly {
    async fn run(&self, ctx: &Context) -> Result<()> {
        if ctx.guild_id().is_none() {
            Ok(())
        } else {
            Err(Error::Check(CheckError::Custom {
                reason: "this command can only be used in DMs".into(),
            }))
        }
    }
}

/// Invoker must have the given permission in the channel.
pub struct HasPermission(pub Permissions);

#[async_trait]
impl Check for HasPermission {
    async fn run(&self, ctx: &Context) -> Result<()> {
        if ctx.author_has_permission(self.0) {
            Ok(())
        } else {
            Err(Error::Check(CheckError::MissingPermission {
                permission: format!("{:?}", self.0),
            }))
        }
    }
}

/// Convenience constructors that return [`BoxedCheck`].
pub mod prelude {
    use super::*;

    /// Create a check that permits only configured bot owners.
    pub fn owner_only() -> BoxedCheck {
        Arc::new(OwnerOnly)
    }

    /// Create a check that requires a guild invocation.
    pub fn guild_only() -> BoxedCheck {
        Arc::new(GuildOnly)
    }

    /// Create a check that requires a direct-message invocation.
    pub fn dm_only() -> BoxedCheck {
        Arc::new(DmOnly)
    }

    /// Create a check that requires the caller's given channel permissions.
    pub fn has_permission(permissions: Permissions) -> BoxedCheck {
        Arc::new(HasPermission(permissions))
    }
}
