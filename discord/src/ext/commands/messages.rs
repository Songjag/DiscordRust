//! Framework-owned user-facing strings.
//!
//! Every string the framework itself sends (default help, default error
//! replies, unknown-command suggestions, group listings) comes from a
//! [`FrameworkMessages`] value. The defaults are English; supply your own
//! via `Bot::messages(...)` to localize a bot without forking the framework,
//! for example with [`FrameworkMessages::vietnamese`].
//!
//! Templates may contain `{placeholder}` markers documented on each field;
//! unknown placeholders are left untouched.

/// User-facing strings owned by the framework.
///
/// Construct with struct-update syntax to override only some strings:
///
/// ```rust
/// use discord::ext::commands::FrameworkMessages;
///
/// let messages = FrameworkMessages {
///     help_title: "**My commands**".to_owned(),
///     ..FrameworkMessages::default()
/// };
/// assert_eq!(messages.help_title, "**My commands**");
/// ```
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FrameworkMessages {
    /// Heading line of the default help command.
    pub help_title: String,
    /// Footer line appended after the default help listing; empty hides it.
    pub help_footer: String,
    /// Description registered for the default `help` command.
    pub help_description: String,
    /// Header of a bare command-group listing.
    /// Placeholders: `{prefix}`, `{group}`.
    pub group_subcommands: String,
    /// Reply when a prefix command is unknown but a close match exists.
    /// Placeholders: `{prefix}`, `{command}` (the attempted name),
    /// `{suggestion}` (the closest registered name).
    pub unknown_command: String,
    /// Default reply when the bot lacks a Discord permission.
    /// Placeholders: `{permission}`.
    pub bot_missing_permission: String,
    /// Default reply when a check rejects the invoker.
    pub check_failed: String,
    /// Default reply while a command is on cooldown.
    /// Placeholders: `{seconds}` (one decimal place).
    pub cooldown: String,
    /// Default reply for an argument that fails to parse.
    /// Placeholders: `{input}`, `{target_type}`, `{reason}`.
    pub invalid_argument: String,
    /// Default reply for a missing required argument.
    /// Placeholders: `{target_type}`, `{command}`.
    pub missing_argument: String,
    /// Default reply when a converter cannot find an entity.
    /// Placeholders: `{entity_type}`, `{input}`.
    pub entity_not_found: String,
    /// Default reply for any other command error. The real error is logged.
    pub generic_error: String,
}

impl Default for FrameworkMessages {
    fn default() -> Self {
        Self {
            help_title: "**Commands**".to_owned(),
            help_footer: String::new(),
            help_description: "List available commands".to_owned(),
            group_subcommands: "Subcommands for `{prefix}{group}`:".to_owned(),
            unknown_command:
                "Unknown command `{prefix}{command}`. Did you mean `{prefix}{suggestion}`?"
                    .to_owned(),
            bot_missing_permission: "❌ The bot is missing permission: {permission}.".to_owned(),
            check_failed: "❌ You cannot use this command.".to_owned(),
            cooldown: "⏳ Wait **{seconds}s** before using this command again.".to_owned(),
            invalid_argument: "❌ Invalid value `{input}` (expected `{target_type}`): {reason}"
                .to_owned(),
            missing_argument: "❌ Missing argument `{target_type}` for command `{command}`."
                .to_owned(),
            entity_not_found: "❌ Could not find {entity_type} `{input}`.".to_owned(),
            generic_error: "💥 Something went wrong!".to_owned(),
        }
    }
}

impl FrameworkMessages {
    /// The Vietnamese strings the framework shipped before English became
    /// the default, kept for bots that already rely on them.
    pub fn vietnamese() -> Self {
        Self {
            help_title: "**Commands**".to_owned(),
            help_footer: String::new(),
            help_description: "List available commands".to_owned(),
            group_subcommands: "Subcommands for `{prefix}{group}`:".to_owned(),
            unknown_command:
                "Lệnh `{prefix}{command}` không tồn tại. Ý bạn là `{prefix}{suggestion}`?"
                    .to_owned(),
            bot_missing_permission: "❌ Bot không đủ quyền: {permission}.".to_owned(),
            check_failed: "❌ Bạn không dùng được lệnh này.".to_owned(),
            cooldown: "⏳ Chờ **{seconds}s** nữa rồi dùng lại lệnh này.".to_owned(),
            invalid_argument: "❌ Giá trị `{input}` không hợp lệ (cần `{target_type}`): {reason}"
                .to_owned(),
            missing_argument: "❌ Thiếu tham số `{target_type}` cho lệnh `{command}`.".to_owned(),
            entity_not_found: "❌ Không tìm thấy {entity_type} `{input}`.".to_owned(),
            generic_error: "💥 Có lỗi xảy ra!".to_owned(),
        }
    }

    pub(crate) fn render(template: &str, pairs: &[(&str, &str)]) -> String {
        let mut out = template.to_owned();
        for (key, value) in pairs {
            out = out.replace(&format!("{{{key}}}"), value);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::FrameworkMessages;

    #[test]
    fn defaults_are_english_and_templates_render() {
        let messages = FrameworkMessages::default();
        assert_eq!(
            FrameworkMessages::render(
                &messages.unknown_command,
                &[("prefix", "!"), ("command", "pign"), ("suggestion", "ping")]
            ),
            "Unknown command `!pign`. Did you mean `!ping`?"
        );
        assert!(messages.cooldown.contains("{seconds}"));
    }

    #[test]
    fn vietnamese_preset_keeps_legacy_wording() {
        let messages = FrameworkMessages::vietnamese();
        assert_eq!(
            FrameworkMessages::render(&messages.bot_missing_permission, &[("permission", "X")]),
            "❌ Bot không đủ quyền: X."
        );
    }
}
