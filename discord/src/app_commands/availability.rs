//! Application-command installation and interaction surfaces.
pub use serenity::model::application::{InstallationContext, InteractionContext};

use crate::error::{Error, Result};

#[derive(Clone, Debug, Default)]
pub(crate) struct CommandAvailability {
    pub(crate) contexts: Option<Vec<InteractionContext>>,
    pub(crate) installations: Option<Vec<InstallationContext>>,
}

impl CommandAvailability {
    pub(crate) fn validate(&self) -> Result<()> {
        if self.contexts.as_ref().is_some_and(Vec::is_empty)
            || self.installations.as_ref().is_some_and(Vec::is_empty)
        {
            return Err(Error::other(
                "command contexts/installation types must not be empty",
            ));
        }
        if self
            .contexts
            .as_ref()
            .is_some_and(|c| c.contains(&InteractionContext::PrivateChannel))
            && self
                .installations
                .as_ref()
                .is_some_and(|i| !i.contains(&InstallationContext::User))
        {
            return Err(Error::other(
                "private-channel commands require user installation",
            ));
        }
        Ok(())
    }

    pub(crate) fn apply(
        &self,
        mut builder: serenity::builder::CreateCommand,
    ) -> serenity::builder::CreateCommand {
        if let Some(contexts) = &self.contexts {
            builder = builder.contexts(contexts.clone());
        }
        if let Some(types) = &self.installations {
            builder = builder.integration_types(types.clone());
        }
        builder
    }
}
