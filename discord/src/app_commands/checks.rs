//! Checks for application commands.
//!
//! Application command checks operate on the unified [`Context`].

use async_trait::async_trait;
use std::sync::Arc;

use crate::error::{CheckError, Error, Result};
use crate::ext::commands::context::Context;
use crate::model::Permissions;

/// A predicate that runs before an application command.
#[async_trait]
pub trait AppCheck: Send + Sync + 'static {
    /// Allow invocation with `Ok(())`, or return an error to block the command.
    async fn run(&self, ctx: &Context) -> Result<()>;
}

/// Type-erased check.
pub type BoxedAppCheck = Arc<dyn AppCheck>;

// ── Built-in checks ───────────────────────────────────────────────────────────

/// Only bot owners may use this command.
pub struct OwnerOnly;

#[async_trait]
impl AppCheck for OwnerOnly {
    async fn run(&self, ctx: &Context) -> Result<()> {
        if ctx.state().is_owner(ctx.author().id).await {
            Ok(())
        } else {
            Err(Error::Check(CheckError::OwnerOnly))
        }
    }
}

/// Command must be run inside a guild.
pub struct GuildOnly;

#[async_trait]
impl AppCheck for GuildOnly {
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

/// Invoker must have the given permission.
pub struct HasPermission(pub Permissions);

#[async_trait]
impl AppCheck for HasPermission {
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

/// Convenience constructors.
pub mod prelude {
    use super::*;

    /// Create an application-command check allowing only configured bot owners.
    pub fn owner_only() -> BoxedAppCheck {
        Arc::new(OwnerOnly)
    }

    /// Create an application-command check requiring a guild invocation.
    pub fn guild_only() -> BoxedAppCheck {
        Arc::new(GuildOnly)
    }

    /// Create an application-command check requiring the caller's channel permissions.
    pub fn has_permission(perms: Permissions) -> BoxedAppCheck {
        Arc::new(HasPermission(perms))
    }
}
