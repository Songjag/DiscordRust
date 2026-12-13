//! Context menu commands (right-click on a user or a message).
//!
//! Analogous to `discord.app_commands.ContextMenu`. The handler reads
//! the target via `Context::target_user()` / `Context::target_message()`.

use crate::app_commands::command::SlashCallback;
use crate::model::GuildId;

/// Whether the menu appears on users or on messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ContextMenuKind {
    /// Right-click a user / member.
    User,
    /// Right-click a message.
    Message,
}

impl ContextMenuKind {
    pub(crate) fn command_type(self) -> serenity::model::application::CommandType {
        match self {
            Self::User => serenity::model::application::CommandType::User,
            Self::Message => serenity::model::application::CommandType::Message,
        }
    }
}

/// A registered context menu command.
#[derive(Clone)]
pub struct ContextMenuCommand {
    pub(crate) availability: super::CommandAvailability,
    pub(crate) cog_owner: Option<std::sync::Arc<str>>,
    /// Display name shown in the right-click menu.
    pub name: String,
    /// Localized names by locale, from
    /// `#[context_menu(name_localizations = "...")]`.
    pub name_localizations: Vec<(String, String)>,
    /// User or message menu.
    pub kind: ContextMenuKind,
    /// If set, only registered to this guild.
    pub guild_id: Option<GuildId>,
    /// Per-command error handler (from a cog's `#[on_error]` method).
    pub error_handler: Option<crate::app_commands::command::SlashErrorHandler>,
    /// The command logic.
    pub(crate) callback: SlashCallback,
}

impl ContextMenuCommand {
    /// Create a context menu command from a name, kind and callback.
    pub fn new(name: impl Into<String>, kind: ContextMenuKind, callback: SlashCallback) -> Self {
        Self {
            name: name.into(),
            name_localizations: Vec::new(),
            cog_owner: None,
            availability: super::CommandAvailability::default(),
            kind,
            guild_id: None,
            error_handler: None,
            callback,
        }
    }

    /// Restrict this menu to one guild.
    pub fn guild_id(mut self, id: GuildId) -> Self {
        self.guild_id = Some(id);
        self
    }

    /// Attach a per-command error handler.
    pub fn error_handler(
        mut self,
        handler: crate::app_commands::command::SlashErrorHandler,
    ) -> Self {
        self.error_handler = Some(handler);
        self
    }

    /// Add a localized menu name for one locale (e.g. `"vi"`).
    pub fn name_localized(mut self, locale: impl Into<String>, name: impl Into<String>) -> Self {
        self.name_localizations.push((locale.into(), name.into()));
        self
    }

    pub(crate) fn create_command(&self) -> serenity::builder::CreateCommand {
        let mut command =
            serenity::builder::CreateCommand::new(&self.name).kind(self.kind.command_type());
        for (locale, name) in &self.name_localizations {
            command = command.name_localized(locale, name);
        }
        self.availability.apply(command)
    }

    /// Set global-menu interaction surfaces.
    pub fn contexts(mut self, contexts: Vec<super::InteractionContext>) -> Self {
        self.availability.contexts = Some(contexts);
        self
    }

    /// Set the installation types enabled for this menu.
    pub fn installation_types(mut self, types: Vec<super::InstallationContext>) -> Self {
        self.availability.installations = Some(types);
        self
    }

    /// Run the callback.
    pub async fn invoke(&self, ctx: crate::ext::commands::Context) -> crate::error::Result<()> {
        (self.callback)(ctx).await
    }
}

impl std::fmt::Debug for ContextMenuCommand {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ContextMenuCommand")
            .field("name", &self.name)
            .field("kind", &self.kind)
            .field("guild_id", &self.guild_id)
            .finish_non_exhaustive()
    }
}
