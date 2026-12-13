//! Argument parsing and type conversion.
//!
//! The [`Converter`] trait maps raw string arguments into typed Rust values.
//! Built-in implementations cover common types; users implement the trait
//! (or just `FromStr`) for their own types.

use std::future::Future;
use std::pin::Pin;

use crate::error::{ConversionError, Result};
use crate::ext::commands::context::Context;

/// A type that can be parsed from a single string argument.
pub trait Converter: Sized + Send {
    /// Parse `input` and produce `Self`, or an error.
    fn convert(ctx: &Context, input: &str) -> Pin<Box<dyn Future<Output = Result<Self>> + Send>>;
}

// ── Built-in implementations ──────────────────────────────────────────────────

macro_rules! impl_converter_parse {
    ($t:ty, $name:literal) => {
        impl Converter for $t {
            fn convert(
                _ctx: &Context,
                input: &str,
            ) -> Pin<Box<dyn Future<Output = Result<Self>> + Send>> {
                let owned = input.to_owned();
                Box::pin(async move {
                    owned.parse::<$t>().map_err(|e| {
                        crate::error::Error::Conversion(ConversionError::ParseFailed {
                            input: owned.clone(),
                            target_type: $name,
                            reason: e.to_string(),
                        })
                    })
                })
            }
        }
    };
}

impl_converter_parse!(i64, "i64");
impl_converter_parse!(u64, "u64");
impl_converter_parse!(i32, "i32");
impl_converter_parse!(u32, "u32");
impl_converter_parse!(f64, "f64");
impl_converter_parse!(f32, "f32");
impl_converter_parse!(usize, "usize");

impl Converter for String {
    fn convert(_ctx: &Context, input: &str) -> Pin<Box<dyn Future<Output = Result<Self>> + Send>> {
        let s = input.to_owned();
        Box::pin(async move { Ok(s) })
    }
}

impl Converter for bool {
    fn convert(_ctx: &Context, input: &str) -> Pin<Box<dyn Future<Output = Result<Self>> + Send>> {
        let owned = input.to_owned();
        Box::pin(async move {
            match owned.to_ascii_lowercase().as_str() {
                "true" | "yes" | "1" | "on" => Ok(true),
                "false" | "no" | "0" | "off" => Ok(false),
                _ => Err(crate::error::Error::Conversion(
                    ConversionError::ParseFailed {
                        input: owned,
                        target_type: "bool",
                        reason: "expected true/false/yes/no/1/0".into(),
                    },
                )),
            }
        })
    }
}

use crate::model::{
    Channel, ChannelId, Color, Emoji, EmojiId, GuildId, Member, Message, MessageId, Role, RoleId,
    UserId,
};
use std::time::Duration;

fn failed(input: &str, target_type: &'static str, reason: &str) -> crate::error::Error {
    ConversionError::ParseFailed {
        input: input.into(),
        target_type,
        reason: reason.into(),
    }
    .into()
}

fn positive_id(input: &str) -> Option<u64> {
    if input.is_empty() || !input.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    input.parse::<u64>().ok().filter(|id| *id != 0)
}

/// None is a name; malformed ID/mention syntax is an error, never a name fallback.
fn entity_id(input: &str, prefixes: &[&str], kind: &'static str) -> Result<Option<u64>> {
    if let Some(id) = positive_id(input) {
        return Ok(Some(id));
    }
    for prefix in prefixes {
        if let Some(raw) = input.strip_prefix(prefix).and_then(|s| s.strip_suffix('>')) {
            return positive_id(raw)
                .map(Some)
                .ok_or_else(|| failed(input, kind, "invalid mention ID"));
        }
    }
    if input.is_empty()
        || input.starts_with('<')
        || input.ends_with('>')
        || input.bytes().all(|b| b.is_ascii_digit())
    {
        return Err(failed(input, kind, "invalid ID or mention"));
    }
    Ok(None)
}

fn unique<T>(
    mut values: impl Iterator<Item = T>,
    input: &str,
    kind: &'static str,
) -> Result<Option<T>> {
    let first = values.next();
    if values.next().is_some() {
        return Err(failed(input, kind, "ambiguous name; use an ID or mention"));
    }
    Ok(first)
}

fn required<T>(value: Option<T>, input: &str, kind: &'static str) -> Result<T> {
    value.ok_or_else(|| {
        ConversionError::EntityNotFound {
            entity_type: kind,
            input: input.into(),
        }
        .into()
    })
}

macro_rules! id_converter {
    ($ty:ty, $kind:literal, $prefixes:expr) => {
        impl Converter for $ty {
            fn convert(
                _ctx: &Context,
                input: &str,
            ) -> Pin<Box<dyn Future<Output = Result<Self>> + Send>> {
                let result = entity_id(input, $prefixes, $kind)
                    .and_then(|id| required(id, input, $kind))
                    .map(<$ty>::new);
                Box::pin(async move { result })
            }
        }
    };
}
id_converter!(UserId, "UserId", &["<@!", "<@"]);
id_converter!(ChannelId, "ChannelId", &["<#"]);
id_converter!(RoleId, "RoleId", &["<@&"]);

fn parse_color(input: &str) -> Result<Color> {
    let value = if let Some(hex) = input.strip_prefix('#').or_else(|| input.strip_prefix("0x")) {
        if hex.len() != 6 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(failed(
                input,
                "Color",
                "expected exactly six hexadecimal digits",
            ));
        }
        u32::from_str_radix(hex, 16).ok()
    } else if !input.is_empty() && input.bytes().all(|b| b.is_ascii_digit()) {
        input.parse::<u32>().ok()
    } else {
        None
    };
    value
        .filter(|v| *v <= 0xFFFFFF)
        .map(Color::from)
        .ok_or_else(|| {
            failed(
                input,
                "Color",
                "expected #RRGGBB, 0xRRGGBB or integer 0..16777215",
            )
        })
}

impl Converter for Color {
    fn convert(_ctx: &Context, input: &str) -> Pin<Box<dyn Future<Output = Result<Self>> + Send>> {
        let result = parse_color(input);
        Box::pin(async move { result })
    }
}

fn parse_duration(input: &str) -> Result<Duration> {
    let mut rest = input.trim();
    let invalid = || {
        failed(
            input,
            "Duration",
            "expected whole-number duration units s/m/h/d (compound allowed), within u64 seconds",
        )
    };
    if rest.is_empty() {
        return Err(invalid());
    }
    let mut total = 0u64;
    let mut parts = 0;
    while !rest.is_empty() {
        let n_end = rest
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(rest.len());
        if n_end == 0 {
            return Err(invalid());
        }
        let n = rest[..n_end].parse::<u64>().map_err(|_| invalid())?;
        rest = &rest[n_end..];
        let u_end = rest
            .find(|c: char| !c.is_ascii_alphabetic())
            .unwrap_or(rest.len());
        let unit = rest[..u_end].to_ascii_lowercase();
        let factor = match unit.as_str() {
            "" if parts == 0 => 1,
            "s" | "sec" | "secs" | "seconds" => 1,
            "m" | "min" | "mins" | "minutes" => 60,
            "h" | "hour" | "hours" => 3600,
            "d" | "day" | "days" => 86400,
            _ => return Err(invalid()),
        };
        total = n
            .checked_mul(factor)
            .and_then(|s| total.checked_add(s))
            .ok_or_else(invalid)?;
        rest = &rest[u_end..];
        parts += 1;
    }
    Ok(Duration::from_secs(total))
}

impl Converter for Duration {
    fn convert(_ctx: &Context, input: &str) -> Pin<Box<dyn Future<Output = Result<Self>> + Send>> {
        let result = parse_duration(input);
        Box::pin(async move { result })
    }
}

fn emoji_id(input: &str) -> Result<EmojiId> {
    let raw = if let Some(mention) = input
        .strip_prefix("<:")
        .or_else(|| input.strip_prefix("<a:"))
    {
        let (name, id) = mention
            .strip_suffix('>')
            .and_then(|s| s.split_once(':'))
            .ok_or_else(|| failed(input, "Emoji", "invalid custom emoji mention"))?;
        if name.is_empty() || !name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_') {
            return Err(failed(input, "Emoji", "invalid emoji name"));
        }
        id
    } else {
        input
    };
    positive_id(raw).map(EmojiId::new).ok_or_else(|| {
        failed(
            input,
            "Emoji",
            "expected custom emoji mention or positive ID",
        )
    })
}

impl Converter for Emoji {
    fn convert(ctx: &Context, input: &str) -> Pin<Box<dyn Future<Output = Result<Self>> + Send>> {
        let id = emoji_id(input);
        let guild = ctx.guild_id();
        let http = ctx.http.clone();
        let cached = guild
            .and_then(|g| ctx.cache.guild(g))
            .and_then(|g| id.as_ref().ok().and_then(|id| g.emojis.get(id).cloned()));
        let input = input.to_owned();
        Box::pin(async move {
            let id = id?;
            let guild = guild.ok_or_else(|| failed(&input, "Emoji", "guild context required"))?;
            if let Some(emoji) = cached {
                return Ok(emoji);
            }
            http.get_emoji(guild, id)
                .await
                .map_err(crate::error::ApiError)
                .map_err(Into::into)
        })
    }
}

/// One Unicode emoji sequence, including flags, skin tones and ZWJ sequences.
/// Validated against the `emojis` crate's Unicode data, without HTTP. Custom
/// guild emoji mentions and shortcodes belong to other converters.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct UnicodeEmoji(String);

impl UnicodeEmoji {
    /// Validate one raw Unicode emoji, preserving its original spelling.
    /// Minimally qualified variants are accepted; surrounding text is rejected.
    pub fn parse(input: &str) -> Result<Self> {
        emojis::get(input)
            .ok_or_else(|| failed(input, "UnicodeEmoji", "expected one raw Unicode emoji"))?;
        Ok(Self(input.into()))
    }

    /// The original Unicode sequence, suitable for a reaction or message.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for UnicodeEmoji {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

impl std::str::FromStr for UnicodeEmoji {
    type Err = crate::error::Error;
    fn from_str(input: &str) -> Result<Self> {
        Self::parse(input)
    }
}

impl From<UnicodeEmoji> for crate::model::ReactionType {
    fn from(emoji: UnicodeEmoji) -> Self {
        Self::Unicode(emoji.0)
    }
}

impl Converter for UnicodeEmoji {
    fn convert(_ctx: &Context, input: &str) -> Pin<Box<dyn Future<Output = Result<Self>> + Send>> {
        Box::pin(std::future::ready(Self::parse(input)))
    }
}

// A link must belong to the invocation's guild (or @me in a DM).
fn message_reference(
    input: &str,
    guild: Option<GuildId>,
) -> Result<(Option<ChannelId>, MessageId)> {
    if let Some(id) = positive_id(input) {
        return Ok((None, MessageId::new(id)));
    }
    let invalid = || {
        failed(
            input,
            "Message",
            "expected positive ID or matching-context HTTPS Discord message link",
        )
    };
    let rest = input.strip_prefix("https://").ok_or_else(invalid)?;
    let (host, path) = rest.split_once('/').ok_or_else(invalid)?;
    if !matches!(
        host,
        "discord.com" | "discordapp.com" | "canary.discord.com" | "ptb.discord.com"
    ) {
        return Err(invalid());
    }
    let parts: Vec<_> = path.split('/').collect();
    if parts.len() != 4 || parts[0] != "channels" {
        return Err(invalid());
    }
    match guild {
        Some(g) if positive_id(parts[1]) == Some(g.get()) => {}
        None if parts[1] == "@me" => {}
        _ => return Err(invalid()),
    }
    let channel = positive_id(parts[2])
        .map(ChannelId::new)
        .ok_or_else(invalid)?;
    let message = positive_id(parts[3])
        .map(MessageId::new)
        .ok_or_else(invalid)?;
    Ok((Some(channel), message))
}

fn user_matches(user: &serenity::model::user::User, name: &str) -> bool {
    user.name == name || user.global_name.as_deref() == Some(name)
}

fn merge_user(
    found: &mut Option<crate::model::User>,
    user: crate::model::User,
    input: &str,
) -> Result<()> {
    if found.as_ref().is_some_and(|old| old.id != user.id) {
        return Err(failed(
            input,
            "User",
            "ambiguous name; use an ID or mention",
        ));
    }
    *found = Some(user);
    Ok(())
}

fn http_status(error: &serenity::Error) -> Option<u16> {
    match error {
        serenity::Error::Http(serenity::http::HttpError::UnsuccessfulRequest(response)) => {
            Some(response.status_code.as_u16())
        }
        _ => None,
    }
}

/// Names resolve from the global cache first, then member pages in the current
/// guild, or shared cached guilds in DMs. REST member listing needs GUILD_MEMBERS.
/// This can cost one request per 1000 members per guild; there is no global search.
impl Converter for serenity::model::user::User {
    fn convert(ctx: &Context, input: &str) -> Pin<Box<dyn Future<Output = Result<Self>> + Send>> {
        let id = entity_id(input, &["<@!", "<@"], "User");
        let http = ctx.http.clone();
        let mut cached = None;
        let mut cache_result = Ok(());
        for user in ctx.cache.users().iter().filter(|user| {
            id.as_ref()
                .ok()
                .copied()
                .flatten()
                .map_or_else(|| user_matches(user, input), |id| user.id.get() == id)
        }) {
            if let Err(error) = merge_user(&mut cached, user.value().clone(), input) {
                cache_result = Err(error);
                break;
            }
        }
        let in_dm = ctx.guild_id().is_none();
        let mut guilds = ctx
            .guild_id()
            .map_or_else(|| ctx.cache.guilds(), |guild| vec![guild]);
        guilds.sort();
        let input = input.to_owned();
        Box::pin(async move {
            let id = id?;
            cache_result?;
            if let Some(user) = cached {
                return Ok(user);
            }
            if let Some(id) = id {
                return http
                    .get_user(UserId::new(id))
                    .await
                    .map_err(crate::error::ApiError)
                    .map_err(Into::into);
            }
            let mut found = None;
            let mut unavailable = false;
            for guild in guilds {
                let mut after = None;
                loop {
                    let page = match http.get_guild_members(guild, Some(1000), after).await {
                        Ok(page) => page,
                        Err(error) if in_dm && matches!(http_status(&error), Some(403 | 404)) => {
                            unavailable = true;
                            break;
                        }
                        Err(error) => return Err(crate::error::ApiError(error).into()),
                    };
                    for user in page
                        .iter()
                        .map(|member| &member.user)
                        .filter(|user| user_matches(user, &input))
                    {
                        merge_user(&mut found, user.clone(), &input)?;
                    }
                    if page.len() < 1000 {
                        break;
                    }
                    let next = page.iter().map(|member| member.user.id.get()).max();
                    if next <= after {
                        return Err(failed(&input, "User", "member pagination did not advance"));
                    }
                    after = next;
                }
            }
            if unavailable {
                return Err(failed(&input, "User", "shared-guild member lookup is unavailable; enable GUILD_MEMBERS or use an ID/mention (no global username search)"));
            }
            found.ok_or_else(|| failed(&input, "User", "name not found in cache or shared/current guilds; use an ID/mention (no global username search)"))
        })
    }
}

/// A message reference with no message content or existence check.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PartialMessage {
    /// Channel containing the referenced message.
    pub channel_id: ChannelId,
    /// ID of the referenced message; its existence has not been checked.
    pub message_id: MessageId,
}

fn partial_message(
    input: &str,
    channel_id: ChannelId,
    guild: Option<GuildId>,
) -> Result<PartialMessage> {
    let (linked, message_id) = message_reference(input, guild).map_err(|_| {
        failed(
            input,
            "PartialMessage",
            "expected a positive ID or matching-context Discord message link",
        )
    })?;
    Ok(PartialMessage {
        channel_id: linked.unwrap_or(channel_id),
        message_id,
    })
}

impl Converter for PartialMessage {
    fn convert(ctx: &Context, input: &str) -> Pin<Box<dyn Future<Output = Result<Self>> + Send>> {
        Box::pin(std::future::ready(partial_message(
            input,
            ctx.channel_id(),
            ctx.guild_id(),
        )))
    }
}

/// Declare the exact, case-sensitive values accepted by `Literal<Self>`.
pub trait LiteralValues {
    /// Exact strings accepted by this literal argument's converter.
    const VALUES: &'static [&'static str];
}

/// A prefix argument constrained to the values declared by `T`.
pub struct Literal<T> {
    value: &'static str,
    marker: std::marker::PhantomData<T>,
}

impl<T: LiteralValues> Literal<T> {
    /// Return the accepted static string without allocating.
    pub fn as_str(&self) -> &'static str {
        self.value
    }

    fn parse(input: &str) -> Result<Self> {
        let value = T::VALUES
            .iter()
            .copied()
            .find(|value| *value == input)
            .ok_or_else(|| {
                failed(
                    input,
                    "Literal",
                    &format!("expected one of: {}", T::VALUES.join(", ")),
                )
            })?;
        Ok(Self {
            value,
            marker: std::marker::PhantomData,
        })
    }
}

impl<T: LiteralValues + Send + 'static> Converter for Literal<T> {
    fn convert(_ctx: &Context, input: &str) -> Pin<Box<dyn Future<Output = Result<Self>> + Send>> {
        Box::pin(std::future::ready(Self::parse(input)))
    }
}

fn readable_message_channel(
    guild: &crate::model::Guild,
    channel: &crate::model::GuildChannel,
    bot: UserId,
) -> bool {
    use crate::model::Permissions;
    use serenity::model::channel::ChannelType;
    let Some(member) = guild.members.get(&bot) else {
        return false;
    };
    if !channel.is_text_based() {
        return false;
    }
    let is_thread = matches!(
        channel.kind,
        ChannelType::PublicThread | ChannelType::PrivateThread | ChannelType::NewsThread
    );
    let parent = if is_thread {
        let Some(parent) = channel.parent_id.and_then(|id| guild.channels.get(&id)) else {
            return false;
        };
        parent
    } else {
        channel
    };
    let permissions = guild.user_permissions_in(parent, member);
    let mut required = Permissions::VIEW_CHANNEL | Permissions::READ_MESSAGE_HISTORY;
    if matches!(channel.kind, ChannelType::Voice | ChannelType::Stage) {
        required |= Permissions::CONNECT;
    }
    permissions.contains(required)
        && (channel.kind != ChannelType::PrivateThread
            || permissions.contains(Permissions::MANAGE_THREADS)
            || channel.member.is_some()
            || channel.owner_id == Some(bot))
}

/// A bare ID tries the current channel, then cached readable guild channels and
/// known accessible threads, one GET per channel (linear cost). A link targets
/// its channel directly and must match this guild, or @me in DMs. Guild scanning
/// requires cached bot membership/roles; unknown permissions are never guessed.
/// No archived-thread discovery or cross-guild/global scan is performed. Discord
/// enforces access again; commands must authorize their invoker before exposing content.
impl Converter for Message {
    fn convert(ctx: &Context, input: &str) -> Pin<Box<dyn Future<Output = Result<Self>> + Send>> {
        let reference = message_reference(input, ctx.guild_id());
        let current = ctx.channel_id();
        let guild_id = ctx.guild_id();
        let http = ctx.http.clone();
        let cache = ctx.cache.clone();
        let input = input.to_owned();
        Box::pin(async move {
            let (linked, id) = reference?;
            let channel_id = linked.unwrap_or(current);
            if channel_id != current {
                let channel = http
                    .get_channel(channel_id)
                    .await
                    .map_err(crate::error::ApiError)?;
                match channel {
                    Channel::Guild(channel) if Some(channel.guild_id) == guild_id => {
                        let readable = cache.guild(channel.guild_id).is_some_and(|guild| {
                            readable_message_channel(&guild, &channel, cache.current_user().id)
                        });
                        if !readable {
                            return Err(failed(&input, "Message", "linked channel is not known to be readable by the bot; check VIEW_CHANNEL, READ_MESSAGE_HISTORY and cached membership"));
                        }
                    }
                    Channel::Private(_) if guild_id.is_none() => {}
                    _ => {
                        return Err(failed(
                            &input,
                            "Message",
                            "linked channel does not belong to this context",
                        ))
                    }
                }
            }
            match http.get_message(channel_id, id).await {
                Ok(message) => return Ok(message),
                Err(error)
                    if linked.is_none()
                        && guild_id.is_some()
                        && http_status(&error) == Some(404) => {}
                Err(error) => return Err(crate::error::ApiError(error).into()),
            }
            let candidates = guild_id.and_then(|id| cache.guild(id)).and_then(|guild| {
                let bot = cache.current_user().id;
                guild.members.contains_key(&bot).then(|| {
                    let mut ids: Vec<_> = guild.channels.values().chain(guild.threads.iter())
                        .filter(|channel| channel.id != current && readable_message_channel(&guild, channel, bot))
                        .map(|channel| channel.id).collect();
                    ids.sort();
                    ids.dedup();
                    ids
                })
            }).ok_or_else(|| failed(&input, "Message", "guild scan requires cached guild and bot membership to verify read permissions; use a message link"))?;
            for channel in candidates {
                match http.get_message(channel, id).await {
                    Ok(message) => return Ok(message),
                    Err(error) if http_status(&error) == Some(404) => continue,
                    Err(error) if http_status(&error) == Some(403) => return Err(failed(&input, "Message", "bot read permission changed during lookup; refresh the cache or use a readable message link")),
                    Err(error) => return Err(crate::error::ApiError(error).into()),
                }
            }
            Err(failed(&input, "Message", "message not found in cached readable channels; use a link for an uncached/archived channel"))
        })
    }
}

fn member_matches(member: &Member, name: &str) -> bool {
    member.nick.as_deref().unwrap_or_else(|| {
        member
            .user
            .global_name
            .as_deref()
            .unwrap_or(&member.user.name)
    }) == name
}

impl Converter for Member {
    fn convert(ctx: &Context, input: &str) -> Pin<Box<dyn Future<Output = Result<Self>> + Send>> {
        let id = entity_id(input, &["<@!", "<@"], "Member");
        let guild = ctx.guild_id();
        let http = ctx.http.clone();
        let cached = guild
            .and_then(|g| ctx.cache.guild(g))
            .map(|g| {
                if let Ok(Some(id)) = &id {
                    Ok(g.members.get(&UserId::new(*id)).cloned())
                } else {
                    unique(
                        g.members
                            .values()
                            .filter(|m| member_matches(m, input))
                            .cloned(),
                        input,
                        "Member",
                    )
                }
            })
            .transpose();
        let input = input.to_owned();
        Box::pin(async move {
            let id = id?;
            let guild = guild.ok_or_else(|| failed(&input, "Member", "guild context required"))?;
            if let Some(member) = cached?.flatten() {
                return Ok(member);
            }
            if let Some(id) = id {
                return http
                    .get_member(guild, UserId::new(id))
                    .await
                    .map_err(crate::error::ApiError)
                    .map_err(Into::into);
            }
            // Exhaust all pages: a limited search could hide a duplicate name.
            let mut after = None;
            let mut found = None;
            loop {
                let page = http
                    .get_guild_members(guild, Some(1000), after)
                    .await
                    .map_err(crate::error::ApiError)?;
                let matched = unique(
                    page.iter().filter(|m| member_matches(m, &input)).cloned(),
                    &input,
                    "Member",
                )?;
                found = unique(found.into_iter().chain(matched), &input, "Member")?;
                if page.len() < 1000 {
                    break;
                }
                let next = page.iter().map(|m| m.user.id.get()).max();
                if next <= after {
                    return Err(failed(
                        &input,
                        "Member",
                        "member pagination did not advance",
                    ));
                }
                after = next;
            }
            required(found, &input, "Member")
        })
    }
}

impl Converter for Channel {
    fn convert(ctx: &Context, input: &str) -> Pin<Box<dyn Future<Output = Result<Self>> + Send>> {
        let id = entity_id(input, &["<#"], "Channel");
        let guild = ctx.guild_id();
        let http = ctx.http.clone();
        let cached = guild
            .and_then(|g| ctx.cache.guild(g))
            .map(|g| {
                if let Ok(Some(id)) = &id {
                    Ok(g.channels.get(&ChannelId::new(*id)).cloned())
                } else {
                    unique(
                        g.channels.values().filter(|c| c.name == input).cloned(),
                        input,
                        "Channel",
                    )
                }
            })
            .transpose();
        let input = input.to_owned();
        Box::pin(async move {
            let id = id?;
            let guild = guild.ok_or_else(|| failed(&input, "Channel", "guild context required"))?;
            if let Some(channel) = cached?.flatten() {
                return Ok(Channel::Guild(channel));
            }
            if let Some(id) = id {
                let channel = http
                    .get_channel(ChannelId::new(id))
                    .await
                    .map_err(crate::error::ApiError)?;
                return match channel {
                    Channel::Guild(c) if c.guild_id == guild => Ok(Channel::Guild(c)),
                    _ => Err(failed(&input, "Channel", "channel is not in this guild")),
                };
            }
            let channels = http
                .get_channels(guild)
                .await
                .map_err(crate::error::ApiError)?;
            required(
                unique(
                    channels.into_iter().filter(|c| c.name == input),
                    &input,
                    "Channel",
                )?,
                &input,
                "Channel",
            )
            .map(Channel::Guild)
        })
    }
}

impl Converter for Role {
    fn convert(ctx: &Context, input: &str) -> Pin<Box<dyn Future<Output = Result<Self>> + Send>> {
        let id = entity_id(input, &["<@&"], "Role");
        let guild = ctx.guild_id();
        let http = ctx.http.clone();
        let cached = guild
            .and_then(|g| ctx.cache.guild(g))
            .map(|g| {
                if let Ok(Some(id)) = &id {
                    Ok(g.roles.get(&RoleId::new(*id)).cloned())
                } else {
                    unique(
                        g.roles.values().filter(|r| r.name == input).cloned(),
                        input,
                        "Role",
                    )
                }
            })
            .transpose();
        let input = input.to_owned();
        Box::pin(async move {
            let id = id?;
            let guild = guild.ok_or_else(|| failed(&input, "Role", "guild context required"))?;
            if let Some(role) = cached?.flatten() {
                return Ok(role);
            }
            let roles = http
                .get_guild_roles(guild)
                .await
                .map_err(crate::error::ApiError)?;
            required(
                unique(
                    roles.into_iter().filter(|r| match id {
                        Some(id) => r.id.get() == id,
                        None => r.name == input,
                    }),
                    &input,
                    "Role",
                )?,
                &input,
                "Role",
            )
        })
    }
}

// ── Tokenizer ────────────────────────────────────────────────────────────────

struct Token {
    value: String,
    start: usize,
    end: usize,
}

fn tokens(input: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut value = String::new();
    let mut start = None;
    let mut quoted = false;
    for (pos, ch) in input.char_indices() {
        if !quoted && ch.is_whitespace() {
            if let Some(start) = start.take() {
                tokens.push(Token {
                    value: std::mem::take(&mut value),
                    start,
                    end: pos,
                });
            }
        } else {
            start.get_or_insert(pos);
            if ch == '"' {
                quoted = !quoted;
            } else {
                value.push(ch);
            }
        }
    }
    if let Some(start) = start {
        tokens.push(Token {
            value,
            start,
            end: input.len(),
        });
    }
    tokens
}

/// Split arguments into tokens, treating double-quoted text as one argument.
pub fn tokenize(input: &str) -> Vec<String> {
    tokens(input).into_iter().map(|token| token.value).collect()
}

/// Get the raw tail after skipping `token_idx` tokens and their separating whitespace.
pub fn rest_after(args: &str, token_idx: usize) -> String {
    PrefixArguments::new(args).tail(token_idx).to_owned()
}

/// Token cursor used by generated prefix commands.
#[doc(hidden)]
pub struct PrefixArguments<'a> {
    input: &'a str,
    tokens: Vec<Token>,
    index: usize,
}

impl<'a> PrefixArguments<'a> {
    pub fn new(input: &'a str) -> Self {
        Self {
            input,
            tokens: tokens(input),
            index: 0,
        }
    }

    fn tail(&self, index: usize) -> &'a str {
        let start = if index == 0 {
            0
        } else {
            self.tokens
                .get(index - 1)
                .map_or(self.input.len(), |token| token.end)
        };
        self.input[start..].trim_start()
    }

    pub fn rest(&self) -> &'a str {
        self.tail(self.index)
    }

    pub async fn optional<T: Converter>(&mut self, ctx: &Context) -> Result<Option<T>> {
        let Some(token) = self.tokens.get(self.index) else {
            return Ok(None);
        };
        let value = T::convert(ctx, &token.value).await?;
        self.index += 1;
        Ok(Some(value))
    }

    pub async fn required<T: Converter>(&mut self, ctx: &Context, name: &'static str) -> Result<T> {
        self.optional(ctx)
            .await?
            .ok_or_else(|| ConversionError::MissingArgument { target_type: name }.into())
    }

    pub async fn greedy<T: Converter>(&mut self, ctx: &Context) -> Vec<T> {
        let mut values = Vec::new();
        while let Ok(Some(value)) = self.optional(ctx).await {
            values.push(value);
        }
        values
    }
}

/// Conversion of a raw prefix-command tail into a set of named flags.
pub trait FlagArguments: Sized + Send {
    /// Parse the remaining named flags, rejecting unknown, duplicate, or invalid values.
    fn parse_flags(
        ctx: &Context,
        input: &str,
    ) -> Pin<Box<dyn Future<Output = Result<Self>> + Send>>;
}

/// Read flag syntax before converting individual fields.
#[doc(hidden)]
pub fn parse_flag_values(
    input: &str,
    fields: &[(&str, bool)],
) -> Result<std::collections::HashMap<String, String>> {
    let error = |input: &str, reason: String| ConversionError::ParseFailed {
        input: input.into(),
        target_type: "flags",
        reason,
    };
    let mut values = std::collections::HashMap::new();
    let mut tokens = tokens(input).into_iter().peekable();
    while let Some(token) = tokens.next() {
        let raw = &input[token.start..token.end];
        if !raw.starts_with("--") {
            return Err(error(raw, "expected a named flag (--name)".into()).into());
        }
        let flag = &raw[2..];
        let (name, inline) = flag
            .split_once('=')
            .map_or((flag, None), |(name, value)| (name, Some(value)));
        let Some((_, switch)) = fields.iter().find(|(field, _)| *field == name) else {
            return Err(error(raw, format!("unknown flag --{name}")).into());
        };
        if values.contains_key(name) {
            return Err(error(raw, format!("duplicate flag --{name}")).into());
        }
        let value = if let Some(value) = inline {
            if value.is_empty() {
                return Err(error(raw, format!("missing value for --{name}")).into());
            }
            // The tokenizer only removes quotes; the equals sign is still present.
            token
                .value
                .split_once('=')
                .expect("inline flag delimiter")
                .1
                .to_owned()
        } else if tokens
            .peek()
            .is_some_and(|next| !input[next.start..].starts_with("--"))
        {
            tokens.next().expect("peeked a flag value").value
        } else if *switch {
            "true".into()
        } else {
            return Err(error(raw, format!("missing value for --{name}")).into());
        };
        values.insert(name.into(), value);
    }
    Ok(values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::GuildChannel;

    #[test]
    fn unicode_emoji_sequences_and_original_spelling() {
        for input in ["😀", "👍🏽", "🇻🇳", "👨‍👩‍👧‍👦", "1️⃣", "❤️", "❤", "🏳️‍🌈"]
        {
            let emoji = UnicodeEmoji::parse(input).unwrap();
            assert_eq!(emoji.as_str(), input);
            assert_eq!(emoji.to_string(), input);
            assert_eq!(
                crate::model::ReactionType::from(emoji),
                crate::model::ReactionType::Unicode(input.into())
            );
        }
    }

    #[test]
    fn unicode_emoji_rejects_custom_shortcodes_text_and_multiple_sequences() {
        for input in [
            "",
            "hello",
            "1",
            ":smile:",
            "<:smile:123>",
            "<a:wave:123>",
            "😀😀",
            " 😀",
            "😀 ",
            "\u{200d}",
            "\u{fe0f}",
        ] {
            assert!(UnicodeEmoji::parse(input).is_err(), "{input:?}");
        }
    }

    #[test]
    fn shared_guild_user_matches_deduplicate_by_id() {
        let mut first = crate::model::User::default();
        first.id = UserId::new(7);
        first.name = "same".into();
        let mut found = None;
        merge_user(&mut found, first.clone(), "same").unwrap();
        merge_user(&mut found, first.clone(), "same").unwrap();
        first.id = UserId::new(8);
        assert!(merge_user(&mut found, first, "same").is_err());
    }

    fn readable_guild() -> (crate::model::Guild, GuildChannel, UserId) {
        let mut guild = crate::model::Guild::default();
        guild.id = GuildId::new(42);
        guild.owner_id = UserId::new(99);
        let bot = UserId::new(7);
        let mut member = Member::default();
        member.user.id = bot;
        guild.members.insert(bot, member);
        let mut role = Role::default();
        role.id = RoleId::new(42);
        role.permissions = crate::model::Permissions::VIEW_CHANNEL
            | crate::model::Permissions::READ_MESSAGE_HISTORY;
        guild.roles.insert(role.id, role);
        let mut channel = GuildChannel::default();
        channel.guild_id = guild.id;
        channel.id = ChannelId::new(100);
        channel.kind = serenity::model::channel::ChannelType::Text;
        (guild, channel, bot)
    }

    #[test]
    fn message_scan_excludes_denied_channels_and_unknown_members() {
        use serenity::model::channel::{PermissionOverwrite, PermissionOverwriteType};
        let (mut guild, mut channel, bot) = readable_guild();
        assert!(readable_message_channel(&guild, &channel, bot));
        channel.permission_overwrites.push(PermissionOverwrite {
            allow: crate::model::Permissions::empty(),
            deny: crate::model::Permissions::READ_MESSAGE_HISTORY,
            kind: PermissionOverwriteType::Member(bot),
        });
        assert!(!readable_message_channel(&guild, &channel, bot));
        guild.members.clear();
        channel.permission_overwrites.clear();
        assert!(!readable_message_channel(&guild, &channel, bot));
    }

    #[test]
    fn message_scan_requires_thread_parent_and_private_membership() {
        use serenity::model::channel::ChannelType;
        let (mut guild, parent, bot) = readable_guild();
        let mut thread = parent.clone();
        thread.id = ChannelId::new(200);
        thread.kind = ChannelType::PublicThread;
        thread.parent_id = Some(parent.id);
        assert!(!readable_message_channel(&guild, &thread, bot));
        guild.channels.insert(parent.id, parent);
        assert!(readable_message_channel(&guild, &thread, bot));
        thread.kind = ChannelType::PrivateThread;
        assert!(!readable_message_channel(&guild, &thread, bot));
        thread.owner_id = Some(bot);
        assert!(readable_message_channel(&guild, &thread, bot));
    }

    #[test]
    fn voice_message_lookup_also_requires_connect() {
        let (mut guild, mut channel, bot) = readable_guild();
        channel.kind = serenity::model::channel::ChannelType::Voice;
        assert!(!readable_message_channel(&guild, &channel, bot));
        guild.roles.get_mut(&RoleId::new(42)).unwrap().permissions |=
            crate::model::Permissions::CONNECT;
        assert!(readable_message_channel(&guild, &channel, bot));
        channel.kind = serenity::model::channel::ChannelType::Category;
        assert!(!readable_message_channel(&guild, &channel, bot));
    }

    #[test]
    fn user_names_ids_missing_and_ambiguous() {
        let mut user = serenity::model::user::User::default();
        user.name = "account".into();
        user.global_name = Some("Display".into());
        assert!(user_matches(&user, "account"));
        assert!(user_matches(&user, "Display"));
        assert!(!user_matches(&user, "display"));
        for input in ["123", "<@123>", "<@!123>"] {
            assert_eq!(entity_id(input, &["<@!", "<@"], "User").unwrap(), Some(123));
        }
        for input in ["0", "<@0>", "<@&123>", "<@123", ""] {
            assert!(entity_id(input, &["<@!", "<@"], "User").is_err());
        }
        assert!(required::<serenity::model::user::User>(None, "missing", "User").is_err());
        assert!(unique([user.clone(), user].into_iter(), "Display", "User").is_err());
    }

    #[test]
    fn literal_values_are_exact() {
        struct Mode;
        impl LiteralValues for Mode {
            const VALUES: &'static [&'static str] = &["short", "long"];
        }
        assert_eq!(Literal::<Mode>::parse("short").unwrap().as_str(), "short");
        for input in ["", "SHORT", "unknown", " short"] {
            assert!(Literal::<Mode>::parse(input).is_err());
        }
    }

    #[test]
    fn partial_message_does_not_need_http() {
        let channel = ChannelId::new(34);
        let guild = Some(GuildId::new(12));
        assert_eq!(
            partial_message("56", channel, guild).unwrap(),
            PartialMessage {
                channel_id: channel,
                message_id: MessageId::new(56)
            }
        );
        assert_eq!(
            partial_message("https://discord.com/channels/12/99/56", channel, guild)
                .unwrap()
                .channel_id,
            ChannelId::new(99)
        );
        for input in ["0", "bad", "https://discord.com/channels/13/99/56"] {
            assert!(partial_message(input, channel, guild).is_err());
        }
    }

    #[test]
    fn color_formats_and_bounds() {
        for input in ["#FF00aa", "0xFF00aa", "16711850"] {
            assert_eq!(parse_color(input).unwrap(), Color::from(0xFF00AA));
        }
        assert_eq!(parse_color("0").unwrap(), Color::BLACK);
        assert_eq!(parse_color("16777215").unwrap(), Color::WHITE);
        for input in [
            "",
            "#fff",
            "0x1234567",
            "#GG0000",
            "16777216",
            "4294967296",
            "-1",
            "+1",
            "red",
        ] {
            assert!(parse_color(input).is_err(), "{input}");
        }
    }

    #[test]
    fn duration_units_compound_aliases_and_overflow() {
        for (input, seconds) in [
            ("10s", 10),
            ("5m", 300),
            ("2h", 7200),
            ("1d", 86400),
            ("1h30m", 5400),
            ("1d2h3m4s", 93784),
            (" 30 ", 30),
            ("0s", 0),
            ("2MINUTES", 120),
            ("1hour30mins", 5400),
        ] {
            assert_eq!(parse_duration(input).unwrap().as_secs(), seconds);
        }
        for alias in [
            "s", "sec", "secs", "seconds", "m", "min", "mins", "minutes", "h", "hour", "hours",
            "d", "day", "days",
        ] {
            assert!(parse_duration(&format!("1{alias}")).is_ok());
        }
        assert_eq!(
            parse_duration("18446744073709551615s").unwrap().as_secs(),
            u64::MAX
        );
        for input in [
            "",
            "s",
            "-1s",
            "1.5h",
            "1w",
            "1h30",
            "1h 30m",
            "1h+1m",
            "18446744073709551616s",
            "18446744073709551615m",
            "18446744073709551615s1s",
            "1é",
        ] {
            assert!(parse_duration(input).is_err(), "{input}");
        }
    }

    #[test]
    fn emoji_mentions_and_ids() {
        for input in ["123", "<:hello_2:123>", "<a:wave:123>"] {
            assert_eq!(emoji_id(input).unwrap().get(), 123);
        }
        for input in [
            "",
            "0",
            "18446744073709551616",
            "<:wave:0>",
            "<:wave:123",
            "<a::123>",
            "<:x:123:4>",
            "<b:x:123>",
            "<:bad-name:123>",
            "😀",
            "<@123>",
        ] {
            assert!(emoji_id(input).is_err(), "{input}");
        }
    }

    #[test]
    fn message_ids_links_origin_and_context() {
        let guild = Some(GuildId::new(12));
        assert_eq!(
            message_reference("789", guild).unwrap(),
            (None, MessageId::new(789))
        );
        for host in [
            "discord.com",
            "discordapp.com",
            "canary.discord.com",
            "ptb.discord.com",
        ] {
            assert_eq!(
                message_reference(&format!("https://{host}/channels/12/34/56"), guild).unwrap(),
                (Some(ChannelId::new(34)), MessageId::new(56))
            );
        }
        assert!(message_reference("https://discord.com/channels/@me/34/56", None).is_ok());
        for input in [
            "0",
            "18446744073709551616",
            "http://discord.com/channels/12/34/56",
            "https://evil.test/channels/12/34/56",
            "https://discord.com.evil.test/channels/12/34/56",
            "https://discord.com@evil.test/channels/12/34/56",
            "https://discord.com:443/channels/12/34/56",
            "https://discord.com/channels/13/34/56",
            "https://discord.com/channels/@me/34/56",
            "https://discord.com/channels/12/0/56",
            "https://discord.com/channels/12/34/0",
            "https://discord.com/channels/12/34/56?x=1",
            "https://discord.com/channels/12/34/56#x",
            "https://discord.com/channels/12/34/56/extra",
        ] {
            assert!(message_reference(input, guild).is_err(), "{input}");
        }
        assert!(message_reference("https://discord.com/channels/12/34/56", None).is_err());
    }

    #[test]
    fn member_mentions_names_and_ambiguity() {
        for input in ["123", "<@123>", "<@!123>"] {
            assert_eq!(
                entity_id(input, &["<@!", "<@"], "Member").unwrap(),
                Some(123)
            );
        }
        for input in [
            "",
            "0",
            "<@0>",
            "<@123",
            "<@&123>",
            "<@123>>",
            "18446744073709551616",
        ] {
            assert!(entity_id(input, &["<@!", "<@"], "Member").is_err());
        }
        assert_eq!(
            entity_id("Display Name", &["<@!", "<@"], "Member").unwrap(),
            None
        );
        let mut member = Member::default();
        member.user.name = "username".into();
        assert!(member_matches(&member, "username"));
        member.user.global_name = Some("Global".into());
        assert!(member_matches(&member, "Global"));
        member.nick = Some("Display Name".into());
        assert!(member_matches(&member, "Display Name"));
        let members = [member.clone(), member];
        let matches = || members.iter().filter(|m| member_matches(m, "Display Name"));
        assert!(unique(matches().take(1), "Display Name", "Member")
            .unwrap()
            .is_some());
        assert!(unique(matches(), "Display Name", "Member")
            .unwrap_err()
            .to_string()
            .contains("ambiguous"));
        assert!(unique(
            members.iter().filter(|m| member_matches(m, "missing")),
            "missing",
            "Member"
        )
        .unwrap()
        .is_none());
        // A duplicate in separate REST pages must also fail.
        assert!(unique(
            Some(&members[0]).into_iter().chain(Some(&members[1])),
            "Display Name",
            "Member"
        )
        .is_err());
    }

    #[test]
    fn channel_mentions_names_and_ambiguity() {
        for input in ["123", "<#123>"] {
            assert_eq!(entity_id(input, &["<#"], "Channel").unwrap(), Some(123));
        }
        for input in [
            "",
            "0",
            "<#0>",
            "<#123",
            "<@123>",
            "<#123>>",
            "18446744073709551616",
        ] {
            assert!(entity_id(input, &["<#"], "Channel").is_err());
        }
        assert_eq!(entity_id("general", &["<#"], "Channel").unwrap(), None);
        let mut channel = GuildChannel::default();
        channel.name = "general".into();
        let channels = [channel.clone(), channel];
        let matches = || channels.iter().filter(|c| c.name == "general");
        assert!(unique(matches().take(1), "general", "Channel")
            .unwrap()
            .is_some());
        assert!(unique(matches(), "general", "Channel")
            .unwrap_err()
            .to_string()
            .contains("ambiguous"));
        assert!(unique(
            channels.iter().filter(|c| c.name == "missing"),
            "missing",
            "Channel"
        )
        .unwrap()
        .is_none());
    }

    #[test]
    fn role_mentions_names_and_ambiguity() {
        for input in ["123", "<@&123>"] {
            assert_eq!(entity_id(input, &["<@&"], "Role").unwrap(), Some(123));
        }
        for input in [
            "",
            "0",
            "<@&0>",
            "<@&123",
            "<@123>",
            "<@&123>>",
            "18446744073709551616",
        ] {
            assert!(entity_id(input, &["<@&"], "Role").is_err());
        }
        assert_eq!(entity_id("Moderators", &["<@&"], "Role").unwrap(), None);
        let mut role = Role::default();
        role.name = "Moderators".into();
        let roles = [role.clone(), role];
        let matches = || roles.iter().filter(|r| r.name == "Moderators");
        assert!(unique(matches().take(1), "Moderators", "Role")
            .unwrap()
            .is_some());
        assert!(unique(matches(), "Moderators", "Role")
            .unwrap_err()
            .to_string()
            .contains("ambiguous"));
        assert!(unique(
            roles.iter().filter(|r| r.name == "missing"),
            "missing",
            "Role"
        )
        .unwrap()
        .is_none());
    }
}
