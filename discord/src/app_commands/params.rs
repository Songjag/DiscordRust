//! Typed slash arguments and their registration metadata.
use serenity::builder::CreateCommandOption;
use serenity::model::application::{
    CommandData, CommandDataOptionValue as Value, CommandOptionType,
};

use crate::error::{ConversionError, Error, Result};
use crate::ext::commands::Context;
use crate::model::{Attachment, Channel, GuildId, Member, PartialChannel, Role, User};

/// Supported Discord option kinds (Member and User both register as User).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SlashOptionKind {
    /// Text supplied by the user.
    String,
    /// An integer supplied by the user.
    Integer,
    /// A floating-point number supplied by the user.
    Number,
    /// A true-or-false value.
    Boolean,
    /// A selected user, also used for member arguments.
    User,
    /// A selected channel.
    Channel,
    /// A selected guild role.
    Role,
    /// An uploaded attachment resolved from the interaction payload.
    Attachment,
}

#[derive(Clone, Debug)]
enum StaticChoice {
    /// (label, value, localized labels by locale)
    String(String, String, Vec<(String, String)>),
    Integer(String, i32, Vec<(String, String)>),
    Number(String, f64, Vec<(String, String)>),
}

/// A parameter generated from a `#[slash]` signature.
#[derive(Clone, Debug)]
pub struct SlashParameter {
    /// Option name registered with Discord, including any parameter rename.
    pub name: String,
    /// Description shown beside the option in Discord.
    pub description: String,
    /// Discord option kind inferred from the Rust argument type.
    pub kind: SlashOptionKind,
    /// Whether Discord requires the option to be supplied.
    pub required: bool,
    /// Inclusive numeric minimum or minimum string length, according to the option kind.
    pub min: Option<f64>,
    /// Inclusive numeric maximum or maximum string length, according to the option kind.
    pub max: Option<f64>,
    /// Optional provider for suggestions while the user types.
    pub autocomplete: Option<super::autocomplete::AutocompleteProvider>,
    /// Localized names by locale (e.g. `("vi", "ten")`), from
    /// `#[param(name_localizations = "...")]`.
    pub name_localizations: Vec<(String, String)>,
    /// Localized descriptions by locale, from
    /// `#[param(description_localizations = "...")]`.
    pub description_localizations: Vec<(String, String)>,
    choices: Vec<StaticChoice>,
    validator: fn(&Context, &str) -> Result<()>,
}

impl SlashParameter {
    /// Describe a supported Rust argument type.
    pub fn new<T: SlashArgument>(name: impl Into<String>, description: impl Into<String>) -> Self {
        Self {
            name: name.into(),
            description: description.into(),
            kind: T::KIND,
            required: T::REQUIRED,
            min: None,
            max: None,
            autocomplete: None,
            name_localizations: Vec::new(),
            description_localizations: Vec::new(),
            choices: Vec::new(),
            validator: |ctx, name| T::extract(ctx, name).map(|_| ()),
        }
    }

    /// Add a localized name for one locale (e.g. `"vi"`).
    pub fn name_localized(mut self, locale: impl Into<String>, name: impl Into<String>) -> Self {
        self.name_localizations.push((locale.into(), name.into()));
        self
    }

    /// Add a localized description for one locale (e.g. `"vi"`).
    pub fn description_localized(
        mut self,
        locale: impl Into<String>,
        description: impl Into<String>,
    ) -> Self {
        self.description_localizations
            .push((locale.into(), description.into()));
        self
    }
    /// Set the inclusive numeric minimum or minimum Unicode string length.
    pub fn min(mut self, value: f64) -> Self {
        self.min = Some(value);
        self
    }
    /// Set the inclusive numeric maximum or maximum Unicode string length.
    pub fn max(mut self, value: f64) -> Self {
        self.max = Some(value);
        self
    }

    /// Add a static String choice (normally validated by `#[param(choices = ...)]`).
    pub fn string_choice(mut self, label: impl Into<String>, value: impl Into<String>) -> Self {
        self.choices
            .push(StaticChoice::String(label.into(), value.into(), Vec::new()));
        self
    }

    /// Static integer choices are restricted to i32 by Serenity's registration builder.
    /// The slash argument itself and integer autocomplete still support i64.
    pub fn int_choice(mut self, label: impl Into<String>, value: i32) -> Self {
        self.choices
            .push(StaticChoice::Integer(label.into(), value, Vec::new()));
        self
    }

    /// Add a static Number choice (normally validated by `#[param(choices = ...)]`).
    pub fn number_choice(mut self, label: impl Into<String>, value: f64) -> Self {
        self.choices
            .push(StaticChoice::Number(label.into(), value, Vec::new()));
        self
    }

    /// Attach a localized label to an already-added choice, matched by
    /// its default-locale label (normally macro-generated from
    /// `#[param(choice_localizations = "...")]`, which validates the
    /// label). An unmatched label is ignored.
    pub fn choice_localized(
        mut self,
        label: impl Into<String>,
        locale: impl Into<String>,
        name: impl Into<String>,
    ) -> Self {
        let label = label.into();
        for choice in &mut self.choices {
            let (existing, locales) = match choice {
                StaticChoice::String(existing, _, locales)
                | StaticChoice::Integer(existing, _, locales)
                | StaticChoice::Number(existing, _, locales) => (existing, locales),
            };
            if *existing == label {
                locales.push((locale.into(), name.into()));
                break;
            }
        }
        self
    }

    /// Attach a String/Integer/Number autocomplete provider (normally macro-generated).
    pub fn autocomplete(mut self, callback: super::autocomplete::AutocompleteCallback) -> Self {
        self.autocomplete = Some(super::autocomplete::AutocompleteProvider(callback));
        self
    }

    pub(crate) fn discord_kind(&self) -> CommandOptionType {
        match self.kind {
            SlashOptionKind::String => CommandOptionType::String,
            SlashOptionKind::Integer => CommandOptionType::Integer,
            SlashOptionKind::Number => CommandOptionType::Number,
            SlashOptionKind::Boolean => CommandOptionType::Boolean,
            SlashOptionKind::User => CommandOptionType::User,
            SlashOptionKind::Channel => CommandOptionType::Channel,
            SlashOptionKind::Role => CommandOptionType::Role,
            SlashOptionKind::Attachment => CommandOptionType::Attachment,
        }
    }

    pub(crate) fn translate(&mut self, catalog: &super::Translator, path: &str) {
        catalog.fill(&format!("{path}.name"), &mut self.name_localizations);
        catalog.fill(
            &format!("{path}.description"),
            &mut self.description_localizations,
        );
        for choice in &mut self.choices {
            let (label, locales) = match choice {
                StaticChoice::String(label, _, locales)
                | StaticChoice::Integer(label, _, locales)
                | StaticChoice::Number(label, _, locales) => (label, locales),
            };
            catalog.fill(&format!("{path}.choices.{label}.name"), locales);
        }
    }

    pub(crate) fn create_option(&self) -> CreateCommandOption {
        let mut option =
            CreateCommandOption::new(self.discord_kind(), &self.name, &self.description)
                .required(self.required)
                .set_autocomplete(self.autocomplete.is_some());
        for (locale, name) in &self.name_localizations {
            option = option.name_localized(locale, name);
        }
        for (locale, description) in &self.description_localizations {
            option = option.description_localized(locale, description);
        }
        if self.kind == SlashOptionKind::String {
            if let Some(min) = self.min {
                option = option.min_length(min as u16);
            }
            if let Some(max) = self.max {
                option = option.max_length(max as u16);
            }
        } else {
            // Serenity's integer setters take u64; number setters also support negative bounds.
            if let Some(min) = self.min {
                option = option.min_number_value(min);
            }
            if let Some(max) = self.max {
                option = option.max_number_value(max);
            }
        }
        for choice in &self.choices {
            option = match choice {
                StaticChoice::String(label, value, locales) if locales.is_empty() => {
                    option.add_string_choice(label, value)
                }
                StaticChoice::String(label, value, locales) => {
                    option.add_string_choice_localized(label, value, locales.iter().cloned())
                }
                StaticChoice::Integer(label, value, locales) if locales.is_empty() => {
                    option.add_int_choice(label, *value)
                }
                StaticChoice::Integer(label, value, locales) => {
                    option.add_int_choice_localized(label, *value, locales.iter().cloned())
                }
                StaticChoice::Number(label, value, locales) if locales.is_empty() => {
                    option.add_number_choice(label, *value)
                }
                StaticChoice::Number(label, value, locales) => {
                    option.add_number_choice_localized(label, *value, locales.iter().cloned())
                }
            };
        }
        option
    }

    pub(crate) fn validate(&self, ctx: &Context) -> Result<()> {
        (self.validator)(ctx, &self.name)?;
        let data = &ctx
            .command_interaction()
            .ok_or_else(|| invalid(&self.name, "not a slash interaction"))?
            .data;
        self.validate_bounds(data)
    }

    fn validate_bounds(&self, data: &CommandData) -> Result<()> {
        let Some(value) = lookup(data, &self.name)? else {
            return Ok(());
        };
        if !self.choices.is_empty()
            && !self.choices.iter().any(|choice| match (choice, value) {
                (StaticChoice::String(_, expected, ..), Value::String(actual)) => {
                    expected == actual
                }
                (StaticChoice::Integer(_, expected, ..), Value::Integer(actual)) => {
                    i64::from(*expected) == *actual
                }
                (StaticChoice::Number(_, expected, ..), Value::Number(actual)) => {
                    expected == actual
                }
                _ => false,
            })
        {
            return Err(invalid(&self.name, "value is not a registered choice"));
        }
        let number = match value {
            Value::String(text) => Some(text.chars().count() as f64),
            Value::Integer(value) => Some(*value as f64),
            Value::Number(value) => Some(*value),
            _ => None,
        };
        if let Some(value) = number {
            if !value.is_finite()
                || self.min.is_some_and(|min| value < min)
                || self.max.is_some_and(|max| value > max)
            {
                return Err(invalid(
                    &self.name,
                    "value is outside the allowed min/max range",
                ));
            }
        }
        Ok(())
    }
}

fn invalid(name: &str, reason: &str) -> Error {
    ConversionError::ParseFailed {
        input: name.into(),
        target_type: "slash argument",
        reason: reason.into(),
    }
    .into()
}
fn lookup<'a>(data: &'a CommandData, name: &str) -> Result<Option<&'a Value>> {
    let mut matches = data.options.iter().filter(|option| option.name == name);
    let first = matches.next().map(|option| &option.value);
    if matches.next().is_some() {
        return Err(invalid(name, "duplicate option"));
    }
    Ok(first)
}
fn required<'a>(data: &'a CommandData, name: &str) -> Result<&'a Value> {
    lookup(data, name)?.ok_or_else(|| invalid(name, "missing required option"))
}

/// Types accepted in slash signatures. Extraction uses only the interaction payload.
pub trait SlashArgument: Sized {
    /// Discord option kind used to register this argument type.
    const KIND: SlashOptionKind;
    /// Whether the argument is required; optional argument implementations set this to false.
    const REQUIRED: bool = true;
    /// Extract a named argument from the interaction, returning an error for invalid or missing data.
    fn extract(ctx: &Context, name: &str) -> Result<Self>;
}

// Private payload-level trait makes parsing independently testable without a gateway/HTTP client.
trait FromPayload: Sized {
    fn parse(data: &CommandData, guild: Option<GuildId>, name: &str) -> Result<Self>;
}
macro_rules! argument {
    ($ty:ty, $kind:ident) => {
        impl SlashArgument for $ty {
            const KIND: SlashOptionKind = SlashOptionKind::$kind;
            fn extract(ctx: &Context, name: &str) -> Result<Self> {
                let interaction = ctx
                    .command_interaction()
                    .ok_or_else(|| invalid(name, "not a slash interaction"))?;
                Self::parse(&interaction.data, interaction.guild_id, name)
            }
        }
    };
}
macro_rules! scalar {
    ($ty:ty, $variant:ident, $kind:ident) => {
        argument!($ty, $kind);
        impl FromPayload for $ty {
            fn parse(data: &CommandData, _: Option<GuildId>, name: &str) -> Result<Self> {
                match required(data, name)? {
                    Value::$variant(value) => Ok(value.clone()),
                    _ => Err(invalid(name, concat!("expected ", stringify!($kind)))),
                }
            }
        }
    };
}
scalar!(String, String, String);
scalar!(i64, Integer, Integer);
scalar!(f64, Number, Number);
scalar!(bool, Boolean, Boolean);
argument!(User, User);
argument!(Member, User);
argument!(PartialChannel, Channel);
impl SlashArgument for Channel {
    const KIND: SlashOptionKind = SlashOptionKind::Channel;
    fn extract(ctx: &Context, name: &str) -> Result<Self> {
        let interaction = ctx
            .command_interaction()
            .ok_or_else(|| invalid(name, "not a slash interaction"))?;
        let partial = PartialChannel::parse(&interaction.data, interaction.guild_id, name)?;
        let guild = interaction.guild_id.and_then(|id| ctx.cache.guild(id));
        let cached = guild
            .as_ref()
            .and_then(|guild| guild.channels.get(&partial.id));
        channel_from_resolved(partial, cached, name)
    }
}
argument!(Role, Role);
argument!(Attachment, Attachment);

impl FromPayload for Attachment {
    fn parse(data: &CommandData, _: Option<GuildId>, name: &str) -> Result<Self> {
        let Value::Attachment(id) = required(data, name)? else {
            return Err(invalid(name, "expected Attachment"));
        };
        data.resolved
            .attachments
            .get(id)
            .cloned()
            .ok_or_else(|| invalid(name, "Attachment missing from resolved data"))
    }
}

fn channel_from_resolved(
    partial: PartialChannel,
    cached: Option<&crate::model::GuildChannel>,
    name: &str,
) -> Result<Channel> {
    let mut channel = cached.cloned().ok_or_else(|| {
        invalid(
            name,
            "full Channel unavailable in guild cache; use PartialChannel for payload-only data",
        )
    })?;
    if let Some(name) = partial.name {
        channel.name = name;
    }
    channel.kind = partial.kind;
    channel.permissions = partial.permissions;
    if let Some(parent) = partial.parent_id {
        channel.parent_id = Some(parent);
    }
    if let Some(metadata) = partial.thread_metadata {
        channel.thread_metadata = Some(metadata);
    }
    Ok(Channel::Guild(channel))
}

fn extract_optional<T>(
    data: &CommandData,
    name: &str,
    extract: impl FnOnce() -> Result<T>,
) -> Result<Option<T>> {
    if lookup(data, name)?.is_none() {
        Ok(None)
    } else {
        extract().map(Some)
    }
}

impl<T: SlashArgument> SlashArgument for Option<T> {
    const KIND: SlashOptionKind = T::KIND;
    const REQUIRED: bool = false;
    fn extract(ctx: &Context, name: &str) -> Result<Self> {
        let interaction = ctx
            .command_interaction()
            .ok_or_else(|| invalid(name, "not a slash interaction"))?;
        extract_optional(&interaction.data, name, || T::extract(ctx, name))
    }
}
impl FromPayload for User {
    fn parse(data: &CommandData, _: Option<GuildId>, name: &str) -> Result<Self> {
        let Value::User(id) = required(data, name)? else {
            return Err(invalid(name, "expected User"));
        };
        data.resolved
            .users
            .get(id)
            .cloned()
            .ok_or_else(|| invalid(name, "User missing from resolved data"))
    }
}
impl FromPayload for Member {
    fn parse(data: &CommandData, guild: Option<GuildId>, name: &str) -> Result<Self> {
        let user = User::parse(data, guild, name)?;
        let mut partial = data
            .resolved
            .members
            .get(&user.id)
            .cloned()
            .ok_or_else(|| invalid(name, "Member missing from resolved data"))?;
        partial.user = Some(user);
        partial.guild_id = Some(guild.ok_or_else(|| invalid(name, "Member requires a guild"))?);
        Ok(Member::from(partial))
    }
}
impl FromPayload for PartialChannel {
    fn parse(data: &CommandData, _: Option<GuildId>, name: &str) -> Result<Self> {
        let Value::Channel(id) = required(data, name)? else {
            return Err(invalid(name, "expected Channel"));
        };
        data.resolved
            .channels
            .get(id)
            .cloned()
            .ok_or_else(|| invalid(name, "Channel missing from resolved data"))
    }
}
impl FromPayload for Role {
    fn parse(data: &CommandData, _: Option<GuildId>, name: &str) -> Result<Self> {
        let Value::Role(id) = required(data, name)? else {
            return Err(invalid(name, "expected Role"));
        };
        data.resolved
            .roles
            .get(id)
            .cloned()
            .ok_or_else(|| invalid(name, "Role missing from resolved data"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serenity::json::{from_value, json, to_value};

    fn payload(options: serenity::json::Value) -> CommandData {
        from_value(json!({"id":"1", "name":"echo", "type":1, "options":options})).unwrap()
    }

    #[test]
    fn attachments_resolve_only_from_payload_and_preserve_optional_errors() {
        let mut data: CommandData = from_value(json!({
            "id":"1", "name":"upload", "type":1,
            "options":[{"name":"file", "type":11, "value":"42"}],
            "resolved":{"attachments":{"42":{
                "id":"42", "filename":"résumé.txt", "url":"https://example.com/file",
                "proxy_url":"https://example.com/proxy", "size":123, "content_type":"text/plain"
            }}}
        }))
        .unwrap();
        let attachment = Attachment::parse(&data, None, "file").unwrap();
        assert_eq!(attachment.id.get(), 42);
        assert_eq!(attachment.filename, "résumé.txt");
        assert_eq!(attachment.url, "https://example.com/file");
        assert_eq!(attachment.size, 123);
        assert_eq!(attachment.content_type.as_deref(), Some("text/plain"));
        assert!(
            extract_optional(&data, "file", || Attachment::parse(&data, None, "file"))
                .unwrap()
                .is_some()
        );
        data.resolved
            .attachments
            .values_mut()
            .next()
            .unwrap()
            .content_type = None;
        assert!(Attachment::parse(&data, None, "file")
            .unwrap()
            .content_type
            .is_none());
        data.resolved.attachments.clear();
        assert!(Attachment::parse(&data, None, "file")
            .unwrap_err()
            .to_string()
            .contains("resolved"));
        assert!(
            extract_optional(&data, "file", || Attachment::parse(&data, None, "file")).is_err()
        );
        data.options.clear();
        assert!(Attachment::parse(&data, None, "file").is_err());
        assert!(
            extract_optional(&data, "file", || Attachment::parse(&data, None, "file"))
                .unwrap()
                .is_none()
        );
        let wrong = payload(json!([{"name":"file", "type":3, "value":"42"}]));
        assert!(Attachment::parse(&wrong, None, "file").is_err());
        let duplicate = payload(json!([
            {"name":"file", "type":11, "value":"42"},
            {"name":"file", "type":11, "value":"42"}
        ]));
        assert!(Attachment::parse(&duplicate, None, "file").is_err());
        let wire =
            to_value(SlashParameter::new::<Option<Attachment>>("file", "Upload").create_option())
                .unwrap();
        assert_eq!(wire["type"], 11);
        assert_eq!(wire["required"], false);
    }

    #[test]
    fn static_choices_keep_wire_types_and_reject_unregistered_values() {
        let text = SlashParameter::new::<String>("text", "Text")
            .string_choice("Nhãn", "a")
            .string_choice("b", "b");
        let integer = SlashParameter::new::<i64>("count", "Count")
            .int_choice("Min", i32::MIN)
            .int_choice("Max", i32::MAX);
        let number = SlashParameter::new::<f64>("ratio", "Ratio").number_choice("Quarter", -1.25);
        let command = crate::app_commands::SlashCommand::builder(
            "demo",
            "Demo",
            std::sync::Arc::new(|_| Box::pin(async { Ok(()) })),
        )
        .option(text.clone())
        .option(integer.clone())
        .option(number.clone())
        .option(SlashParameter::new::<Option<Attachment>>("file", "File"))
        .option(
            SlashParameter::new::<Option<f64>>("ratio-auto", "Ratio autocomplete").autocomplete(
                std::sync::Arc::new(|_, _| Box::pin(async { Ok(Vec::new()) })),
            ),
        )
        .build();
        let wire = to_value(command.create_command()).unwrap();
        let options = wire["options"].as_array().unwrap();
        assert_eq!(
            options[0]["choices"],
            json!([{"name":"Nhãn", "value":"a"}, {"name":"b", "value":"b"}])
        );
        assert_eq!(
            options[1]["choices"][0]["value"].as_i64(),
            Some(i64::from(i32::MIN))
        );
        assert_eq!(
            options[1]["choices"][1]["value"].as_i64(),
            Some(i64::from(i32::MAX))
        );
        assert_eq!(options[2]["choices"][0]["value"], -1.25);
        assert_eq!(options[3]["type"], 11);
        assert_eq!(options[4]["type"], 10);
        assert_eq!(options[4]["autocomplete"], true);
        for (parameter, valid, invalid) in [
            (
                text,
                json!({"name":"text", "type":3, "value":"a"}),
                json!({"name":"text", "type":3, "value":"c"}),
            ),
            (
                integer,
                json!({"name":"count", "type":4, "value":2147483647}),
                json!({"name":"count", "type":4, "value":2147483648_i64}),
            ),
            (
                number,
                json!({"name":"ratio", "type":10, "value":-1.25}),
                json!({"name":"ratio", "type":10, "value":-1.5}),
            ),
        ] {
            assert!(parameter.validate_bounds(&payload(json!([valid]))).is_ok());
            assert!(parameter
                .validate_bounds(&payload(json!([invalid])))
                .is_err());
        }
    }

    #[test]
    fn localizations_reach_the_wire() {
        let parameter = SlashParameter::new::<String>("greet", "Greet")
            .name_localized("vi", "chao")
            .description_localized("vi", "Chào hỏi");
        let wire = to_value(parameter.create_option()).unwrap();
        assert_eq!(wire["name_localizations"]["vi"], "chao");
        assert_eq!(wire["description_localizations"]["vi"], "Chào hỏi");
        let command = crate::app_commands::SlashCommand::builder(
            "hello",
            "Hello",
            std::sync::Arc::new(|_| Box::pin(async { Ok(()) })),
        )
        .name_localized("vi", "xin-chao")
        .description_localized("vi", "Chào hỏi")
        .option(parameter)
        .build();
        let wire = to_value(command.create_command()).unwrap();
        assert_eq!(wire["name_localizations"]["vi"], "xin-chao");
        assert_eq!(wire["description_localizations"]["vi"], "Chào hỏi");
        assert_eq!(wire["options"][0]["name_localizations"]["vi"], "chao");
    }

    #[test]
    fn routed_group_child_arguments_use_the_same_typed_payload_parser() {
        use crate::app_commands::{CommandTree, SlashCommand, SlashCommandGroup};
        let child = SlashCommand::builder(
            "echo",
            "Echo",
            std::sync::Arc::new(|_| Box::pin(async { Ok(()) })),
        )
        .option(SlashParameter::new::<String>("message", "Text"))
        .option(
            SlashParameter::new::<Option<i64>>("times", "Count")
                .min(1.0)
                .max(5.0),
        )
        .build();
        let mut group = SlashCommandGroup::new("demo", "Demo");
        group.add_command(child).unwrap();
        let mut tree = CommandTree::new();
        tree.add_group(group).unwrap();
        let mut data: CommandData = from_value(json!({"id":"1", "name":"demo", "type":1, "options":[
            {"name":"echo", "type":1, "options":[{"name":"message", "type":3, "value":"hello"}, {"name":"times", "type":4, "value":3}]}
        ]})).unwrap();
        let child = tree.route(None, &mut data).unwrap();
        assert_eq!(String::parse(&data, None, "message").unwrap(), "hello");
        assert_eq!(
            extract_optional(&data, "times", || i64::parse(&data, None, "times")).unwrap(),
            Some(3)
        );
        assert!(child.options[1].validate_bounds(&data).is_ok());
        data.options[1].value = Value::Integer(6);
        assert!(child.options[1].validate_bounds(&data).is_err());
        data.options[1].value = Value::String("not an integer".into());
        assert!(extract_optional(&data, "times", || i64::parse(&data, None, "times")).is_err());
    }

    #[test]
    fn builds_registration_metadata_and_required_order() {
        let command = crate::app_commands::SlashCommand::builder(
            "echo",
            "Echo",
            std::sync::Arc::new(|_| Box::pin(async { Ok(()) })),
        )
        .option(
            SlashParameter::new::<Option<i64>>("times", "Count")
                .min(-5.0)
                .max(5.0),
        )
        .option(
            SlashParameter::new::<String>("message", "Text")
                .min(1.0)
                .max(20.0),
        )
        .option(
            SlashParameter::new::<f64>("ratio", "Ratio")
                .min(-1.5)
                .max(2.5),
        )
        .option(SlashParameter::new::<bool>("enabled", "Enabled"))
        .option(SlashParameter::new::<User>("user", "User"))
        .option(SlashParameter::new::<Member>("member", "Member"))
        .option(SlashParameter::new::<Channel>("channel", "Channel"))
        .option(SlashParameter::new::<Role>("role", "Role"))
        .build();
        let definition = to_value(command.create_command()).unwrap();
        let options = definition["options"].as_array().unwrap();
        assert_eq!(
            options
                .iter()
                .map(|o| o["type"].as_u64().unwrap())
                .collect::<Vec<_>>(),
            [3, 10, 5, 6, 6, 7, 8, 4]
        );
        assert_eq!(options[0]["name"], "message");
        assert_eq!(options[0]["description"], "Text");
        assert_eq!(options[0]["required"], true);
        assert_eq!(options[0]["min_length"], 1);
        assert_eq!(options[0]["max_length"], 20);
        assert_eq!(options[1]["min_value"], -1.5);
        assert_eq!(options[1]["max_value"], 2.5);
        assert_eq!(options[7]["required"], false);
        assert_eq!(options[7]["min_value"], -5.0);
        assert_eq!(options[7]["max_value"], 5.0);
        // Sorting wire options does not change callback/signature order.
        assert_eq!(command.options[0].name, "times");
    }

    #[test]
    fn parses_scalar_payloads_by_name_not_position() {
        let data = payload(json!([
            {"name":"times", "type":4, "value":3},
            {"name":"message", "type":3, "value":"héllo"},
            {"name":"ratio", "type":10, "value":1.25},
            {"name":"enabled", "type":5, "value":true}
        ]));
        assert_eq!(String::parse(&data, None, "message").unwrap(), "héllo");
        assert_eq!(i64::parse(&data, None, "times").unwrap(), 3);
        assert_eq!(f64::parse(&data, None, "ratio").unwrap(), 1.25);
        assert!(bool::parse(&data, None, "enabled").unwrap());
        assert!(i64::parse(&data, None, "message").is_err());
        assert!(String::parse(&data, None, "absent")
            .unwrap_err()
            .to_string()
            .contains("absent"));
        assert_eq!(
            extract_optional(&data, "absent", || i64::parse(&data, None, "absent")).unwrap(),
            None
        );
        assert_eq!(
            extract_optional(&data, "times", || i64::parse(&data, None, "times")).unwrap(),
            Some(3)
        );
        assert!(extract_optional(&data, "message", || i64::parse(&data, None, "message")).is_err());
    }

    #[test]
    fn rejects_duplicate_options_and_out_of_range_values() {
        let data = payload(json!([
            {"name":"times", "type":4, "value":0},
            {"name":"message", "type":3, "value":"é🙂"}
        ]));
        let count = SlashParameter::new::<Option<i64>>("times", "Count")
            .min(1.0)
            .max(5.0);
        assert!(count.validate_bounds(&data).is_err());
        assert!(SlashParameter::new::<String>("message", "Text")
            .min(2.0)
            .max(2.0)
            .validate_bounds(&data)
            .is_ok());
        assert!(SlashParameter::new::<String>("message", "Text")
            .max(1.0)
            .validate_bounds(&data)
            .is_err());
        let duplicate = payload(json!([
            {"name":"times", "type":4, "value":1},
            {"name":"times", "type":4, "value":2}
        ]));
        assert!(i64::parse(&duplicate, None, "times").is_err());
        for value in [1, 5] {
            let data = payload(json!([{"name":"times", "type":4, "value":value}]));
            assert!(count.validate_bounds(&data).is_ok());
        }
    }

    #[test]
    fn resolves_selected_entities_without_rest() {
        let data: CommandData = from_value(json!({
            "id":"1", "name":"entities", "type":1,
            "options":[{"name":"user", "type":6, "value":"10"}, {"name":"channel", "type":7, "value":"20"}, {"name":"role", "type":8, "value":"30"}],
            "resolved": {
                "users":{"10":{"id":"10", "username":"selected", "discriminator":"0", "avatar":null}},
                "members":{"10":{"nick":"Chosen", "roles":["30"], "joined_at":null, "permissions":"8"}},
                "channels":{"20":{"id":"20", "name":"general", "type":0, "permissions":"8"}},
                "roles":{"30":{"id":"30", "name":"Admin", "color":0, "colors":{"primary_color":0}, "hoist":false, "position":1, "permissions":"8", "managed":false, "mentionable":true}}
            }
        })).unwrap();
        assert_eq!(User::parse(&data, None, "user").unwrap().name, "selected");
        let member = Member::parse(&data, Some(GuildId::new(99)), "user").unwrap();
        assert_eq!(member.user.id.get(), 10);
        assert_eq!(member.guild_id.get(), 99);
        assert_eq!(member.nick.as_deref(), Some("Chosen"));
        assert_eq!(member.roles[0].get(), 30);
        assert_eq!(member.permissions.unwrap().bits(), 8);
        assert!(Member::parse(&data, None, "user").is_err());
        let partial = PartialChannel::parse(&data, None, "channel").unwrap();
        assert_eq!(partial.id.get(), 20);
        assert!(channel_from_resolved(partial.clone(), None, "channel")
            .unwrap_err()
            .to_string()
            .contains("cache"));
        let mut cached = crate::model::GuildChannel::default();
        cached.id = partial.id;
        cached.guild_id = GuildId::new(99);
        cached.topic = Some("Cached full detail".into());
        let Channel::Guild(full) =
            channel_from_resolved(partial, Some(&cached), "channel").unwrap()
        else {
            panic!("expected guild channel")
        };
        assert_eq!(full.name, "general");
        assert_eq!(full.topic.as_deref(), Some("Cached full detail"));
        assert_eq!(full.permissions.unwrap().bits(), 8);
        assert_eq!(Role::parse(&data, None, "role").unwrap().name, "Admin");
        let mut unresolved = data.clone();
        unresolved.resolved = Default::default();
        assert!(User::parse(&unresolved, None, "user").is_err());
        assert!(Member::parse(&unresolved, Some(GuildId::new(99)), "user").is_err());
        assert!(PartialChannel::parse(&unresolved, None, "channel").is_err());
        assert!(Role::parse(&unresolved, None, "role").is_err());
        assert!(Role::parse(&data, None, "user").is_err());
    }
}
