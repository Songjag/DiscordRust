//! DiscordRust test bot — full rewrite (2026-11-23).
//!
//! A single runnable bot exercising the whole framework: prefix/slash/
//! hybrid commands, cogs, groups, context menus, checks, hooks, cooldown,
//! max_concurrency, localization, enum slash params, views/modals, tasks,
//! events, voice + music queue, guild admin and Context helpers.
//!
//! Run: put `DISCORD_TOKEN` (and optionally `GUILD_ID`) in `dcr/test/.env`,
//! then `cargo run` in `dcr/test`.
//! - `GUILD_ID` present → slash commands sync into that guild only
//!   (immediate). The global scope is NOT touched in this mode.
//! - `GUILD_ID` absent → commands sync globally (may take up to 1 hour).
//! - `DEMO_SHARDS=<n>` → run n shards in this process.
//! Enable Message Content + Server Members intents in the Developer Portal.

mod voice_idle;
mod voice_stream;

use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc,
};

use discord::ext::commands::{
    checks::prelude as checks, CommandGroup, Literal, LiteralValues, PartialMessage,
};

struct OutputMode;
impl LiteralValues for OutputMode {
    const VALUES: &'static [&'static str] = &["short", "long"];
}

struct Lookup;
#[cog(group = "lookup")]
impl Lookup {
    #[slash(description = "Grouped cog slash demo")]
    async fn ping(&self, ctx: Context) -> Result<()> {
        ctx.respond("Grouped pong").await
    }

    #[command(name = "lookup-user")]
    async fn user(
        &self,
        ctx: Context,
        user: User,
        mode: Literal<OutputMode>,
        message: PartialMessage,
    ) -> Result<()> {
        ctx.respond(format!(
            "{}: {} — {}/{}",
            mode.as_str(),
            user.id,
            message.channel_id,
            message.message_id
        ))
        .await
    }
}
use discord::gateway::EventContext;
use discord::model::{
    GuildChannel, GuildMemberUpdateEvent, InviteCreateEvent, InviteDeleteEvent, MessageId,
    PartialGuildChannel, Reaction, UnavailableGuild,
};
use discord::prelude::*;

// Compile-only: never invoked at startup; caller supplies a secret URL.
#[allow(dead_code)]
async fn webhook_example(url: &str) -> Result<()> {
    let hook = Webhook::from_url(url)?
        .username("Notifier")
        .avatar_url("https://example.com/avatar.png");
    let message = hook.send("Hello from a webhook").await?;
    hook.edit(message.id, Embed::new().title("Updated")).await?;
    hook.delete(message.id).await?;
    Ok(())
}

// Compile-only local-file queue example. Never opens files at startup.
#[allow(dead_code)]
async fn voice_queue_example(ctx: Context) -> Result<()> {
    let call = ctx.join_voice().await?;
    call.play_file("intro.wav").await?; // immediate replacement, clears old queue
    let position = call.enqueue_file("next.mp3").await?;
    let current = call.now_playing().await;
    let waiting = call.queue().await;
    ctx.send(format!(
        "Position {position}; current {current:?}; waiting {waiting:?}"
    ))
    .await?;
    call.pause().await?;
    let _paused = call.is_paused().await;
    call.set_volume(0.5).await?;
    call.resume().await?;
    call.skip().await?;
    call.clear_queue().await; // keep current, discard waiting
    call.stop().await?; // stop current and discard waiting
    call.leave().await?; // also discards all tracks
    Ok(())
}

// Compile-only: never registered; tests send no Discord requests.
#[allow(dead_code)]
async fn deferred_poll_example(ctx: Context) -> Result<()> {
    ctx.defer().await?;
    let message = ctx
        .send_poll(
            "Lunch?",
            ["Rice", "Noodles"],
            Duration::from_secs(3600),
            false,
        )
        .await?;
    ctx.end_poll(message.id).await?;
    Ok(())
}

// Compile-only: never called or registered, creates no events at startup.
#[allow(dead_code)]
async fn scheduled_events_example(ctx: Context, voice_channel: ChannelId) -> Result<()> {
    let now = Timestamp::now().unix_timestamp();
    let start =
        Timestamp::from_unix_timestamp(now + 3600).map_err(|e| Error::other(e.to_string()))?;
    let end =
        Timestamp::from_unix_timestamp(now + 7200).map_err(|e| Error::other(e.to_string()))?;
    let voice = ctx
        .create_scheduled_event(
            "Voice meetup",
            start,
            ScheduledEventKind::Voice {
                channel_id: voice_channel,
            },
            Some("Demo"),
        )
        .await?;
    let external = ctx
        .create_scheduled_event(
            "Outdoor meetup",
            start,
            ScheduledEventKind::External {
                location: "Park".into(),
                end_time: end,
            },
            None,
        )
        .await?;
    let _events = ctx.list_scheduled_events().await?;
    ctx.delete_scheduled_event(voice.id).await?;
    ctx.delete_scheduled_event(external.id).await
}

// Compile-only moderation example: not a command, never called at startup.
// Real commands must authorize their invoker, separately from the bot's permissions.
#[allow(dead_code)]
async fn moderation_example(ctx: Context, user_id: UserId) -> Result<()> {
    let required = Permissions::MODERATE_MEMBERS
        | Permissions::MANAGE_MESSAGES
        | Permissions::CREATE_PUBLIC_THREADS;
    if !ctx.author_has_permission(required) {
        return Err(Error::other("Invoker lacks moderation permissions"));
    }
    ctx.timeout_member(user_id, Duration::from_secs(60)).await?;
    ctx.remove_timeout(user_id).await?;
    let _deleted = ctx.purge(25).await?;
    let _thread = ctx.create_thread("Discussion").await?;
    Ok(())
}

// Compile-only guild administration example: roles, channels, categories and
// an AutoMod rule, with the full create → move → delete lifecycle.
// Never called at startup; real commands must authorize their invoker.
#[allow(dead_code)]
async fn guild_admin_example(ctx: Context) -> Result<()> {
    // Roles: create, recolor, assign to the caller, move, then clean up.
    let role = ctx
        .create_role(
            RoleOptions::new()
                .name("Demo role")
                .color(Color::GREEN)
                .hoist(true)
                .mentionable(true),
        )
        .await?;
    let role = ctx
        .edit_role(role.id, RoleOptions::new().color(Color::GOLD))
        .await?;
    ctx.add_role(ctx.author().id, role.id).await?;
    ctx.set_role_position(role.id, 1).await?;

    // Category + channel: create the channel inside the category, move it
    // out, then delete both. Deleting a category never deletes its channels.
    let category = ctx
        .create_category("Demo category", ChannelOptions::new())
        .await?;
    let channel = ctx
        .create_text_channel(
            "demo-channel",
            ChannelOptions::new()
                .topic("Created by the guild admin example")
                .category_id(category.id)
                .overwrites(vec![ChannelOverwrite::role(
                    role.id,
                    Permissions::VIEW_CHANNEL,
                    Permissions::SEND_MESSAGES,
                )]),
        )
        .await?;
    ctx.edit_channel(channel.id, EditChannelOptions::new().category(None))
        .await?;
    ctx.delete_category(category.id).await?;
    ctx.delete_channel(channel.id).await?;

    let _voice = ctx
        .create_voice_channel(
            "Demo voice",
            ChannelOptions::new().bitrate(64000).user_limit(10),
        )
        .await?;

    // AutoMod: block a keyword and alert in the current channel, then clean up.
    let rule = ctx
        .create_automod_rule(
            AutoModRuleBuilder::keyword("No spam", vec!["spam".into()])
                .action(AutoModAction::BlockMessage {
                    custom_message: Some("Please do not spam.".into()),
                })
                .action(AutoModAction::SendAlert(ctx.channel_id())),
        )
        .await?;
    let _rules = ctx.list_automod_rules().await?;
    ctx.delete_automod_rule(rule.id).await?;

    ctx.remove_role(ctx.author().id, role.id).await?;
    ctx.delete_role(role.id).await
}

// Compile-only example for the round-2 Context helpers: audit log,
// invites, pins, typing, forum posts, soundboard, bulk ban and prune.
// Never called at startup; real commands must authorize their invoker.
#[allow(dead_code)]
async fn extras_example(
    ctx: Context,
    forum_channel: ChannelId,
    stage_channel: ChannelId,
) -> Result<()> {
    let _entries = ctx.audit_logs(AuditLogQuery::new().limit(10)).await?;
    let invite = ctx
        .create_invite(InviteOptions::new().max_age_seconds(3600).max_uses(1))
        .await?;
    let _ = ctx.delete_invite(&invite.code).await?;
    let _guild_invites = ctx.guild_invites().await?;

    let _pins = ctx.pins().await?;
    ctx.trigger_typing().await?;
    let typing = ctx.start_typing();
    typing.stop();

    let post = ctx
        .create_forum_post(
            forum_channel,
            ForumPostOptions::new("Welcome", "First post in this forum."),
        )
        .await?;
    let _post_id = post.id;

    let stage = ctx
        .create_stage_instance(stage_channel, "Live Q&A", true)
        .await?;
    let _topic = stage.topic;
    ctx.delete_stage_instance(stage_channel).await?;

    let _sounds = ctx.soundboard_sounds().await?;
    let _would_prune = ctx.prune_count(7).await?;
    let _ban = ctx.bulk_ban(&[UserId::new(123)], 0).await?;
    Ok(())
}

#[command]
async fn ask_name(ctx: Context) -> Result<()> {
    let author = ctx.author().id;
    let channel = ctx.channel_id();
    let answer = ctx.state().wait_for_message(
        move |message| message.author.id == author && message.channel_id == channel,
        std::time::Duration::from_secs(60),
    );
    ctx.respond("Bạn tên gì?").await?;
    match answer.await {
        Ok(message) => {
            ctx.respond(format!("Bạn trả lời: {}", message.content))
                .await
        }
        Err(Error::WaitTimeout) => ctx.respond("Hết giờ, bỏ qua nhé").await,
        Err(error) => Err(error),
    }
}

#[command(name = "event-edit", check = checks::guild_only(), description = "Rename/reschedule a voice event and inspect subscribers")]
async fn event_edit(
    ctx: Context,
    id: u64,
    voice_channel: ChannelId,
    #[rest] name: String,
) -> Result<()> {
    if id == 0 {
        return Err(Error::other("event ID must be positive"));
    }
    if !ctx.author_has_permission(Permissions::MANAGE_EVENTS) {
        return Err(Error::other("Invoker needs MANAGE_EVENTS"));
    }
    let id = ScheduledEventId::new(id);
    let start = Timestamp::from_unix_timestamp(Timestamp::now().unix_timestamp() + 3600)
        .map_err(|error| Error::other(error.to_string()))?;
    ctx.edit_scheduled_event(
        id,
        &name,
        start,
        ScheduledEventKind::Voice {
            channel_id: voice_channel,
        },
        None,
    )
    .await?;
    let subscribers = ctx.scheduled_event_subscribers(id, 100, None).await?;
    let total = ctx
        .scheduled_event_subscriber_count(id)
        .await?
        .map(|count| count.to_string())
        .unwrap_or_else(|| "unknown".into());
    ctx.respond(format!(
        "Edited event {id}: next start in one hour; {} subscribers in this page, total {total}.",
        subscribers.len()
    ))
    .await
}

#[command(
    name = "wait-edit",
    description = "Wait up to 30 seconds for an edit of this command message"
)]
async fn wait_edit(ctx: Context) -> Result<()> {
    let id = ctx
        .message()
        .ok_or_else(|| Error::other("prefix message required"))?
        .id;
    let edited = ctx.state().wait_for(
        move |event| matches!(event, discord::model::GatewayEvent::MessageUpdate(update) if update.id == id),
        Duration::from_secs(30),
    );
    ctx.respond("Edit your command message within 30 seconds.")
        .await?;
    match edited.await {
        Ok(discord::model::GatewayEvent::MessageUpdate(update)) => {
            ctx.respond(format!(
                "Edit observed: {}",
                update.content.as_deref().unwrap_or("(content unavailable)")
            ))
            .await
        }
        Err(Error::WaitTimeout) => ctx.respond("No edit before timeout.").await,
        Err(error) => Err(error),
        _ => Ok(()),
    }
}

#[command]
async fn sendfile(ctx: Context) -> Result<()> {
    use std::io::Write;
    static NEXT_FILE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let message_id = ctx
        .message()
        .ok_or_else(|| Error::other("prefix message required"))?
        .id;
    let path = std::env::temp_dir().join(format!(
        "discordrust-demo-{}-{}-{}.txt",
        std::process::id(),
        message_id,
        NEXT_FILE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    struct Cleanup(std::path::PathBuf);
    impl Drop for Cleanup {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
        }
    }
    let cleanup = Cleanup(path);
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&cleanup.0)?;
    file.write_all(b"DiscordRust attachment demo\n")?;
    drop(file);
    ctx.send_file(&cleanup.0).await.map(|_| ())
}

struct DemoFile(std::path::PathBuf);
impl Drop for DemoFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn demo_file(ctx: &Context, label: &str, data: &[u8]) -> Result<DemoFile> {
    use std::io::Write;
    let id = ctx
        .message()
        .ok_or_else(|| Error::other("prefix message required"))?
        .id;
    let path = std::env::temp_dir().join(format!(
        "discordrust-{label}-{}-{id}.txt",
        std::process::id()
    ));
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)?;
    let cleanup = DemoFile(path);
    file.write_all(data)?;
    Ok(cleanup)
}

#[command(
    name = "safe-files",
    description = "Send a small file and show local rejection of a sparse over-limit file"
)]
async fn safe_files(ctx: Context) -> Result<()> {
    let small = demo_file(&ctx, "small", b"Small safe attachment\n")?;
    ctx.send_file(&small.0).await?;
    let large = demo_file(&ctx, "over-limit", b"")?;
    let file = std::fs::OpenOptions::new().write(true).open(&large.0)?;
    file.set_len(ctx.attachment_size_limit() + 1)?;
    drop(file);
    match ctx.send_file(&large.0).await {
        Err(error) => {
            ctx.respond(format!("Expected local rejection: {error}"))
                .await
        }
        Ok(_) => Err(Error::other("over-limit demo unexpectedly sent a message")),
    }
}

#[command(name = "webhook-thread", check = checks::guild_only(), description = "Create/manage a webhook and send a file into a child thread")]
async fn webhook_thread(ctx: Context, thread: ChannelId) -> Result<()> {
    if !ctx.author_has_permission(Permissions::MANAGE_WEBHOOKS) {
        return Err(Error::other(
            "Invoker needs MANAGE_WEBHOOKS in this parent channel",
        ));
    }
    let file = demo_file(&ctx, "webhook", b"Part 15 webhook attachment\n")?;
    let created = ctx.create_webhook(ctx.channel_id(), "Part 15 demo").await?;
    let operation = async {
        let hook = created
            .sender()
            .cloned()
            .ok_or_else(|| Error::other("created webhook has no execution token"))?
            .in_thread(thread);
        let _metadata = ctx.fetch_webhook(created.id).await?;
        ctx.edit_webhook(created.id, WebhookEdit::new().name("Part 15 edited"))
            .await?;
        hook.send_with_files("Part 15 thread upload", [&file.0])
            .await
    }
    .await;
    let cleanup = ctx.delete_webhook(created.id).await;
    let message = operation?;
    cleanup?;
    ctx.respond(format!(
        "Webhook message {} sent to thread {thread}; demo webhook removed.",
        message.id
    ))
    .await
}

#[command]
async fn react(ctx: Context) -> Result<()> {
    ctx.react("✅").await
}

#[command(
    name = "emoji",
    description = "Convert one Unicode emoji and react without custom-emoji lookup"
)]
async fn emoji_demo(ctx: Context, emoji: UnicodeEmoji) -> Result<()> {
    ctx.react(emoji.clone()).await?;
    ctx.respond(format!("Unicode emoji: {emoji}")).await
}

#[command(
    name = "message-lookup",
    description = "Look up a message ID/link in readable guild channels"
)]
async fn message_lookup_demo(ctx: Context, message: Message) -> Result<()> {
    // Show metadata only; production commands must authorize content disclosure.
    ctx.respond(format!(
        "Message {} is in channel {}.",
        message.id, message.channel_id
    ))
    .await
}

#[command(
    name = "user-lookup",
    description = "Look up an exact username/display name in cache or shared guilds, including DMs"
)]
async fn user_lookup_demo(ctx: Context, #[rest] name: String) -> Result<()> {
    use discord::ext::commands::Converter;
    let user = User::convert(&ctx, &name).await?;
    ctx.respond(format!("User {} ({})", user.id, user.name))
        .await
}

#[command(name = "purge-author", check = checks::guild_only(), description = "Inspect at most 100 messages and purge one author's messages")]
async fn purge_author(ctx: Context, author: UserId, limit: usize) -> Result<()> {
    if !ctx.author_has_permission(Permissions::MANAGE_MESSAGES) {
        return Err(Error::other("Invoker needs MANAGE_MESSAGES"));
    }
    if !(1..=100).contains(&limit) {
        return Err(Error::other("demo scan limit must be 1..=100"));
    }
    let count = ctx
        .purge_filtered(limit, &PurgeFilter::new().author(author))
        .await?;
    ctx.respond(format!(
        "Deleted {count} matching messages from the latest {limit}."
    ))
    .await
}

#[command(name = "private-thread", check = checks::guild_only())]
async fn private_thread_demo(ctx: Context, #[rest] name: String) -> Result<()> {
    if !ctx.author_has_permission(Permissions::CREATE_PRIVATE_THREADS) {
        return Err(Error::other("Invoker needs CREATE_PRIVATE_THREADS"));
    }
    let thread = ctx.create_private_thread(name, false).await?;
    ctx.respond(format!(
        "Created private thread {} (bot is its initial member).",
        thread.id
    ))
    .await
}

#[command(name = "forum-post", check = checks::guild_only(), description = "Create a forum post with an optional tag; use in a test guild")]
async fn forum_post_demo(ctx: Context, forum: ChannelId, tag: Option<u64>) -> Result<()> {
    // Restrict this demo's cross-channel operation to server administrators.
    if !ctx.author_has_permission(Permissions::ADMINISTRATOR) {
        return Err(Error::other("This demo requires a guild administrator"));
    }
    let channel = forum
        .to_channel(ctx.http().serenity())
        .await
        .map_err(discord::error::ApiError)?;
    if !matches!(channel, discord::model::Channel::Guild(ref channel) if Some(channel.guild_id) == ctx.guild_id())
    {
        return Err(Error::other("forum must belong to this guild"));
    }
    let mut options = ForumPostOptions::new(
        "Part 15 forum demo",
        "A post created with the existing forum API.",
    );
    if let Some(tag) = tag {
        if tag == 0 {
            return Err(Error::other("tag ID must be positive"));
        }
        options = options.add_tag(ForumTagId::new(tag));
    }
    let post = ctx.create_forum_post(forum, options).await?;
    ctx.respond(format!("Created forum post {}.", post.id))
        .await
}

#[command]
async fn setgame(ctx: Context) -> Result<()> {
    let name = ctx.args().trim();
    if name.is_empty() {
        return ctx.respond("Usage: !setgame <name>").await;
    }
    ctx.set_activity(Activity::playing(name))?;
    ctx.respond("Activity updated.").await
}

fn parse_guild_id(raw: Option<String>) -> Result<Option<GuildId>> {
    match raw {
        None => Ok(None),
        Some(value) => value
            .trim()
            .parse::<std::num::NonZeroU64>()
            .map(|id| Some(GuildId::new(id.get())))
            .map_err(|_| Error::other("GUILD_ID must be a nonzero numeric Discord guild ID")),
    }
}

fn parse_demo_shards(
    value: std::result::Result<String, std::env::VarError>,
) -> Result<Option<u32>> {
    match value {
        Ok(raw) => raw
            .trim()
            .parse::<std::num::NonZeroU32>()
            .map(|count| Some(count.get()))
            .map_err(|_| Error::other("DEMO_SHARDS must be an integer in 1..=4294967295")),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(err) => Err(Error::other(format!("Invalid DEMO_SHARDS: {err}"))),
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    // Load .env if present; DISCORD_TOKEN may also be exported by the shell.
    dotenvy::dotenv().ok();
    let token = env("DISCORD_TOKEN")?;
    let guild_id = parse_guild_id(std::env::var("GUILD_ID").ok())?;
    match guild_id {
        Some(guild) => {
            eprintln!("Sync scope: guild {guild} (immediate). Global commands untouched.")
        }
        None => eprintln!("Sync scope: GLOBAL (may take up to 1 hour to appear)."),
    }

    let mut bot = Bot::new("!")
        .activity(Activity::listening("!help"))
        .status(Status::Online)
        .prefixes(["!", "?"])
        .mention_prefix(true)
        .intents(
            Intents::GUILDS
                | Intents::GUILD_MEMBERS
                | Intents::GUILD_INVITES
                | Intents::GUILD_MESSAGES
                | Intents::DIRECT_MESSAGES
                | Intents::GUILD_MESSAGE_REACTIONS
                | Intents::MESSAGE_CONTENT,
        )
        .voice(true)
        .bot_check(human_only)
        .before_invoke(before_invoke)
        .after_invoke(after_invoke)
        .on_error(on_error)
        .event_handler(on_ready());
    if let Some(guild_id) = guild_id {
        bot = bot.guild_sync(guild_id);
    }
    if matches!(std::env::var("DEMO_CLEAR_COMMANDS").as_deref(), Ok("1")) {
        eprintln!("DEMO_CLEAR_COMMANDS=1: clear configured scopes before syncing.");
        bot = bot.clear_commands_before_sync(true);
    }
    if matches!(std::env::var("DEMO_DISABLE_HELP").as_deref(), Ok("1")) {
        eprintln!("DEMO_DISABLE_HELP=1: automatic help is disabled.");
        bot = bot.help_command(None);
    }
    if let Some(count) = parse_demo_shards(std::env::var("DEMO_SHARDS"))? {
        eprintln!("Demo sharding: this process will run {count} shards.");
        bot = bot.shard_count(count);
    }

    setup(&mut bot).await?;
    bot.run(token).await
}

#[cfg(test)]
mod main_tests {
    use super::*;

    #[test]
    fn guild_id_absent_means_global_sync() {
        assert_eq!(parse_guild_id(None).unwrap(), None);
    }

    #[test]
    fn guild_id_parses_and_rejects_garbage() {
        assert_eq!(
            parse_guild_id(Some("1566174300845908110".to_string())).unwrap(),
            Some(GuildId::new(1566174300845908110))
        );
        assert!(parse_guild_id(Some("abc".to_string())).is_err());
        assert!(parse_guild_id(Some("0".to_string())).is_err());
    }

    #[test]
    fn demo_shards_parsing() {
        assert_eq!(parse_demo_shards(Ok("2".to_string())).unwrap(), Some(2));
        assert_eq!(
            parse_demo_shards(Err(std::env::VarError::NotPresent)).unwrap(),
            None
        );
        assert!(parse_demo_shards(Ok("0".to_string())).is_err());
    }
}

#[slash(description = "Lặp lại tin nhắn")]
async fn echo(
    ctx: Context,
    #[param(describe = "Nội dung cần lặp lại", rename = "message")] text: String,
    #[param(describe = "Số lần lặp lại (mặc định 1)", min = 1, max = 5)] times: Option<i64>,
    #[param(describe = "Tệp đính kèm")] file: Option<Attachment>,
    #[param(choices = [("Plain text", "plain"), ("Uppercase", "upper")])] format: Option<String>,
    #[param(min = -2.5, max = 2.5)]
    #[autocomplete = suggest_ratio]
    ratio: Option<f64>,
) -> Result<()> {
    let text = if format.as_deref() == Some("upper") {
        text.to_uppercase()
    } else {
        text
    };
    let mut output = vec![text; times.unwrap_or(1) as usize].join("\n");
    if let Some(file) = file {
        output.push_str(&format!(
            "\n{} ({} bytes): {}",
            file.filename, file.size, file.url
        ));
    }
    if let Some(ratio) = ratio {
        output.push_str(&format!("\nRatio: {ratio}"));
    }
    ctx.send(output).await?;
    Ok(())
}

async fn suggest_ratio(_ctx: Context, partial: String) -> Vec<(String, f64)> {
    [-1.25_f64, 0.5, 1.75, 2.5]
        .into_iter()
        .map(|value| (value.to_string(), value))
        .filter(|(label, _)| label.starts_with(&partial))
        .collect()
}

#[slash(name = "ping", description = "Reply from a slash group")]
async fn demo_ping(ctx: Context) -> Result<()> {
    ctx.send("Pong từ group!").await?;
    Ok(())
}

// Localization demo: command/option names and descriptions in other
// locales via plain attributes — no translator class to register.
#[slash(
    name = "hello",
    description = "Say hello",
    name_localizations = "vi=xin-chao",
    description_localizations = "vi=Nói lời chào; en-GB=Say hello"
)]
async fn hello(
    ctx: Context,
    #[param(describe = "Who to greet", description_localizations = "vi=Người được chào", choices = ["world", "team"])]
    who: String,
) -> Result<()> {
    ctx.send(format!("Hello, {who}!")).await?;
    Ok(())
}

/// A custom enum slash type: a plain enum + `FromStr`, with the
/// choices listed in the attribute. No derive needed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fruit {
    Apple,
    Banana,
}

impl std::str::FromStr for Fruit {
    type Err = String;

    fn from_str(input: &str) -> std::result::Result<Self, Self::Err> {
        match input {
            "apple" => Ok(Self::Apple),
            "banana" => Ok(Self::Banana),
            other => Err(format!("unknown fruit: {other}")),
        }
    }
}

#[slash(description = "Pick a fruit (custom enum type via attribute choices)")]
async fn choose_fruit(
    ctx: Context,
    #[param(describe = "The fruit", choices = [("Apple", "apple"), ("Banana", "banana")], choice_localizations = "vi:Apple=Táo; vi:Banana=Chuối")]
    fruit: Fruit,
) -> Result<()> {
    ctx.send(format!("You picked {fruit:?}.")).await?;
    Ok(())
}

// max_concurrency demos: `!slow` allows one run per user and fails
// fast; `/heavy` allows one run globally and queues the rest.
#[command(name = "slow", max_concurrency = 1)]
async fn slow(ctx: Context) -> Result<()> {
    ctx.send("Working…").await?;
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    ctx.send("Done.").await?;
    Ok(())
}

#[slash(
    name = "heavy",
    description = "Heavy demo (one at a time, queued)",
    max_concurrency = 1,
    per = "global",
    wait = true
)]
async fn heavy(ctx: Context) -> Result<()> {
    ctx.respond("Working…").await?;
    tokio::time::sleep(std::time::Duration::from_secs(3)).await;
    ctx.send("Done.").await?;
    Ok(())
}

// Compile-only example: a dynamic (callable) prefix — guild 123 uses
// "?", everywhere else "!" or "~". The resolver may capture its own
// per-guild storage; an empty result disables prefix commands for
// that message. Mention prefixes still apply when enabled.
#[allow(dead_code)]
fn dynamic_prefix_example() -> Bot {
    Bot::new("!").dynamic_prefix(|message| async move {
        if message.guild_id.map(|guild| guild.get()) == Some(123) {
            vec!["?".to_string()]
        } else {
            vec!["!".to_string(), "~".to_string()]
        }
    })
}

async fn pick_fruit(_ctx: Context, partial: String) -> Vec<(String, String)> {
    ["apple", "banana", "cherry", "mango", "orange", "pear"]
        .into_iter()
        .filter(|fruit| fruit.starts_with(&partial.to_lowercase()))
        .map(|fruit| (fruit.to_owned(), fruit.to_owned()))
        .collect()
}

#[slash(description = "Pick a fruit with autocomplete")]
async fn pick(ctx: Context, #[autocomplete = pick_fruit] fruit: String) -> Result<()> {
    ctx.send(format!("You picked {fruit}.")).await?;
    Ok(())
}

#[context_menu(name = "User info", kind = user)]
async fn user_info(ctx: Context) -> Result<()> {
    let user = ctx
        .target_user()
        .ok_or_else(|| Error::other("Missing user target"))?;
    ctx.respond(format!("{} ({})", user.name, user.id)).await
}

#[context_menu(name = "Message info", kind = message)]
async fn message_info(ctx: Context) -> Result<()> {
    let message = ctx
        .target_message()
        .ok_or_else(|| Error::other("Missing message target"))?;
    ctx.respond(format!("Message ID: {}", message.id)).await
}

async fn before_background(_state: Arc<BotState>) -> Result<()> {
    Ok(())
}
async fn after_background(_state: Arc<BotState>) -> Result<()> {
    Ok(())
}
async fn background_error(_state: Arc<BotState>, error: Error) {
    eprintln!("Demo task: {error}");
}

#[r#loop(time = "07:00")]
async fn daily_demo(_state: Arc<BotState>) -> Result<()> {
    Ok(())
}

static FIXED_TIME_DEMO: std::sync::Mutex<Option<TaskLoop>> = std::sync::Mutex::new(None);

#[r#loop(times = ["07:00", "18:00", "07:00"], timezone = "Asia/Ho_Chi_Minh")]
async fn fixed_time_demo(_state: Arc<BotState>) -> Result<()> {
    eprintln!(
        "Part 14 fixed-time task fired at {:?}",
        std::time::SystemTime::now()
    );
    Ok(())
}

#[command(
    name = "task-times",
    description = "Inspect/start/stop the fixed-time task demo"
)]
async fn task_times(ctx: Context) -> Result<()> {
    let task = FIXED_TIME_DEMO
        .lock()
        .map_err(|_| Error::other("fixed-time demo lock unavailable"))?
        .clone()
        .ok_or_else(|| Error::other("fixed-time demo not registered"))?;
    match ctx.args().trim() {
        "start" => {
            task.start().await;
        }
        "stop" => {
            task.stop().await;
        }
        "" | "status" => {}
        _ => {
            return ctx
                .respond("Usage: `!task-times [status|start|stop]`")
                .await
        }
    }
    let next = task
        .next_scheduled_time(std::time::SystemTime::now())?
        .ok_or_else(|| Error::other("expected a fixed-time schedule"))?
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|_| Error::other("expected a future date"))?
        .as_secs();
    ctx.respond(format!(
        "07:00 + 18:00 Asia/Ho_Chi_Minh (duplicate 07:00 runs once); running={}, attempts={}; next wall time <t:{next}:F>. Callback logs to the console.",
        task.is_running(), task.count()
    )).await
}

#[command(
    name = "utils-demo",
    description = "Show lookup, text escaping and timestamp helpers"
)]
async fn utils_demo(ctx: Context) -> Result<()> {
    use discord::utils::{self, TimestampStyle};
    let items = [("alpha", 10), ("beta", 20), ("beta", 30)];
    let found = utils::get(&items, |item| item.0, "beta")
        .ok_or_else(|| Error::other("demo lookup failed"))?;
    let input = if ctx.args().trim().is_empty() {
        "**nested _markdown_** @everyone <@1>"
    } else {
        ctx.args()
    };
    let escaped = utils::escape_markdown(&utils::escape_mentions(input));
    let boundary = utils::time_snowflake(utils::utcnow(), false)?;
    let created = utils::format_dt(
        utils::snowflake_time(boundary),
        Some(TimestampStyle::Relative),
    );
    ctx.respond(format!(
        "First beta value: {}\nEscaped text: {escaped}\nSynthetic snowflake lower boundary: {boundary}; time: {created}",
        found.1
    )).await
}

#[command(
    name = "dynamic-demo",
    description = "Send a button with a personalized dynamic custom ID"
)]
async fn dynamic_demo(ctx: Context) -> Result<()> {
    use discord::ui::components_v2::{ActionRow, ComponentsV2, TextDisplay};
    use discord::ui::Button;
    let custom_id = format!("part14:{}:1", ctx.author().id);
    let layout = ComponentsV2::new()
        .component(TextDisplay::new(
            "Only the command author can use this dynamic button.",
        ))
        .component(ActionRow::new().button(Button::new(custom_id).label("Show count 1")));
    ctx.send_components_v2(layout).await?;
    Ok(())
}

#[command(
    name = "components-v2",
    description = "Show Components V2 layout and display blocks"
)]
async fn components_v2(ctx: Context) -> Result<()> {
    use discord::ui::components_v2::{
        ActionRow, ComponentsV2, Container, FileDisplay, MediaGallery, MediaGalleryItem, Section,
        Separator, TextDisplay, Thumbnail,
    };
    use discord::ui::Button;
    let custom_id = format!("part14:{}:2", ctx.author().id);
    let layout = ComponentsV2::new()
        .component(
            Container::new()
                .accent_color(Color::GREEN)
                .component(TextDisplay::new("# Part 14 Components V2"))
                .component(
                    Section::new(Thumbnail::new(
                        "https://cdn.discordapp.com/embed/avatars/0.png",
                    ))
                    .text("A section combines text and a thumbnail accessory."),
                )
                .component(Separator::new())
                .component(
                    MediaGallery::new().item(
                        MediaGalleryItem::new("https://cdn.discordapp.com/embed/avatars/1.png")
                            .description("Discord avatar displayed in the media gallery"),
                    ),
                )
                .component(ActionRow::new().button(Button::new(custom_id).label("Show count 2"))),
        )
        .component(FileDisplay::new("part14.txt"))
        .attachment(
            b"DiscordRust Part 14 Components V2 attachment demo\n".to_vec(),
            "part14.txt",
        );
    ctx.send_components_v2(layout).await?;
    Ok(())
}

#[r#loop(seconds = 60, before_loop = before_background, after_loop = after_background, error = background_error)]
async fn demo_background_task(_state: Arc<BotState>) -> Result<()> {
    Ok(())
}

#[command(
    name = "shard-stats",
    description = "Show local heartbeat latencies and startup session limits"
)]
async fn shard_stats(ctx: Context) -> Result<()> {
    let serving = match ctx.shard_id() {
        Some(shard_id) => {
            let shard = ShardLatency {
                shard_id,
                latency: ctx.latency().await,
            };
            format!("Serving {shard}")
        }
        None => "No gateway shard for this context.".into(),
    };
    let shards = ctx.state().latencies().await;
    let average = ctx
        .state()
        .latency()
        .await
        .map(|value| format!("{:.3} ms", value.as_secs_f64() * 1000.0))
        .unwrap_or_else(|| "no heartbeat data".into());
    let mut lines = vec![
        serving,
        format!("Average of measured local shards: {average}"),
    ];
    if shards.is_empty() {
        lines.push("No local shard runners.".into());
    }
    lines.extend(shards.into_iter().map(|shard| shard.to_string()));
    match ctx.state().session_start_limit().await {
        Some(limit) => {
            let reset = limit
                .reset_at
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|time| format!("<t:{}:F>", time.as_secs()))
                .unwrap_or_else(|| "unknown reset time".into());
            lines.push(format!("Session starts (startup snapshot): {}/{} remaining; reset {reset}; max concurrency {}.",
                limit.remaining, limit.total, limit.max_concurrency));
        }
        None => lines
            .push("Session start limit: unavailable (no successful startup observation).".into()),
    }
    // Keep the full list readable even on a bot with many local shards.
    let mut page = String::new();
    for line in lines {
        if page.len() + line.len() + 1 > 1800 {
            ctx.send(std::mem::take(&mut page)).await?;
        }
        page.push_str(&line);
        page.push('\n');
    }
    if !page.is_empty() {
        ctx.send(page).await?;
    }
    Ok(())
}

#[command(name = "stream-demo", check = checks::guild_only(), description = "Queue a generated three-second audio stream")]
async fn stream_demo(ctx: Context) -> Result<()> {
    let call = ctx.join_voice().await?;
    let source = discord::voice::AudioSource::reader("440 Hz generated WAV", voice_stream::tone());
    let position = call.enqueue_source(source).await?;
    ctx.respond(format!("Generated stream position {position} (0 = started). Use !queue, !pause, !resume, !skip or !stop as usual.")).await
}

#[command(name = "receive-demo", check = checks::guild_only(), description = "Toggle per-speaker decoded audio logging")]
async fn receive_demo(ctx: Context) -> Result<()> {
    match ctx.args().trim() {
        "on" => {
            let call = ctx.join_voice().await?;
            // A bounded worker keeps logging outside Songbird's event task.
            let (tx, mut frames) = tokio::sync::mpsc::channel::<discord::voice::VoiceFrame>(64);
            tokio::spawn(async move {
                let mut counts = std::collections::HashMap::<u32, usize>::new();
                while let Some(frame) = frames.recv().await {
                    let count = counts.entry(frame.ssrc).or_default();
                    if *count % 50 == 0 {
                        eprintln!("[voice receive] guild={} speaker={:?} ssrc={} samples={} rate={} channels={}",
                            frame.guild_id, frame.user_id, frame.ssrc, frame.samples.len(), frame.sample_rate, frame.channels);
                    }
                    *count = count.wrapping_add(1);
                }
            });
            call.set_audio_receive(move |frame| {
                // Drop excess telemetry when the worker cannot keep up.
                let _ = tx.try_send(frame);
            })
            .await?;
            ctx.respond("Audio receive enabled; per-speaker telemetry is logged to the console. Use !receive-demo off to disable.").await
        }
        "off" => {
            ctx.voice_call()?.disable_audio_receive().await?;
            ctx.respond("Audio receive disabled; playback continues.")
                .await
        }
        "" | "status" => {
            let receiving = ctx.voice_call()?.is_receiving_audio().await;
            ctx.respond(format!("Audio receive registered: {receiving}"))
                .await
        }
        _ => ctx.respond("Usage: !receive-demo [on|off|status]").await,
    }
}

// ── Ported from the previous dcr/test: music queue, guild-admin roles,
#[command(
    name = "pages",
    description = "Reusable paginator with timeout and owner-only navigation"
)]
async fn pages(ctx: Context) -> Result<()> {
    let lines = (1..=55).map(|n| format!("Page demo line {n}: preserved in input order"));
    let paginator = Paginator::from_lines(lines, 500)?
        .for_user(ctx.author_id())
        .with_timeout(Duration::from_secs(60));
    ctx.send_paginator(paginator).await?;
    Ok(())
}

#[slash(name = "context-surfaces", description = "Installation and interaction contexts", contexts = ["guild", "bot_dm", "private_channel"], installation_types = ["guild", "user"])]
async fn context_surfaces(ctx: Context) -> Result<()> {
    ctx.respond("This command supports guild, bot DM and user-installed private contexts.")
        .await
}

// ── poll, and the slash panel/modal/private/defer demos ─────────────────

#[command(check = checks::guild_only(), description = "Play an audio file from this machine")]
async fn play(ctx: Context) -> Result<()> {
    let path = ctx.args().trim().to_string();
    if path.is_empty() {
        return ctx.respond("Usage: `!play <path to an audio file>`").await;
    }
    // Join first; subsequent calls share the existing guild queue.
    let call = ctx.join_voice().await?;
    let position = call.enqueue_file(&path).await?;
    ctx.send(if position == 0 {
        format!("Playing `{path}` (file opens/decodes in the background).")
    } else {
        format!("Queued `{path}` at position {position}.")
    })
    .await?;
    Ok(())
}

#[command(check = checks::guild_only(), description = "Show the current and waiting tracks")]
async fn queue(ctx: Context) -> Result<()> {
    let call = ctx.voice_call()?;
    let label = |source: &discord::voice::VoiceSource| -> String {
        let text = match source {
            discord::voice::VoiceSource::File(path) => path.display().to_string(),
            discord::voice::VoiceSource::Stream(label) => format!("stream: {label}"),
        };
        text.chars().take(150).collect()
    };
    let current = call.now_playing_source().await;
    let waiting = call.queue_sources().await;
    let mut lines = vec![match current {
        Some(path) => format!("Now playing: `{}`", label(&path)),
        None => "Nothing playing.".to_owned(),
    }];
    if waiting.is_empty() {
        lines.push("No waiting tracks.".to_owned());
    }
    lines.extend(
        waiting
            .iter()
            .enumerate()
            .map(|(index, path)| format!("{}. `{}`", index + 1, label(path))),
    );
    for page in lines.chunks(10) {
        ctx.send(page.join("\n")).await?;
    }
    Ok(())
}

#[command(check = checks::guild_only(), description = "Skip the current track")]
async fn skip(ctx: Context) -> Result<()> {
    ctx.voice_call()?.skip().await?;
    ctx.respond("Skip requested. Use `!queue` to see what is playing.")
        .await
}

#[command(check = checks::guild_only(), description = "Pause current playback")]
async fn pause(ctx: Context) -> Result<()> {
    ctx.voice_call()?.pause().await?;
    ctx.respond("Pause requested for the current track, if any.")
        .await
}

#[command(check = checks::guild_only(), description = "Resume current playback")]
async fn resume(ctx: Context) -> Result<()> {
    ctx.voice_call()?.resume().await?;
    ctx.respond("Resume requested for the current track, if any.")
        .await
}

#[command(check = checks::guild_only(), description = "Stop playback and clear the queue")]
async fn stop(ctx: Context) -> Result<()> {
    ctx.voice_call()?.stop().await?;
    ctx.respond("Playback stopped and queue cleared.").await
}

#[command(check = checks::guild_only(), description = "Create a demo role and assign it to you")]
async fn mkrole(ctx: Context) -> Result<()> {
    let name = ctx.args().trim();
    if name.is_empty() {
        return ctx.respond("Usage: `!mkrole <role name>`").await;
    }
    let role = ctx
        .create_role(
            RoleOptions::new()
                .name(name)
                .color(Color::GREEN)
                .hoist(true),
        )
        .await?;
    ctx.add_role(ctx.author().id, role.id).await?;
    ctx.respond(format!(
        "Created role **{}** and assigned it to you. Remove it with `!rmrole {}`.",
        role.name, role.name
    ))
    .await
}

#[command(check = checks::guild_only(), description = "Remove a demo role from you and delete it")]
async fn rmrole(ctx: Context) -> Result<()> {
    let name = ctx.args().trim();
    if name.is_empty() {
        return ctx.respond("Usage: `!rmrole <role name>`").await;
    }
    let guild_id = ctx.guild_id().ok_or_else(|| Error::other("guild only"))?;
    let role_id = ctx.cache().guild(guild_id).and_then(|guild| {
        guild
            .roles
            .values()
            .find(|role| role.name == name)
            .map(|role| role.id)
    });
    let Some(role_id) = role_id else {
        return ctx
            .respond(format!("No role named `{name}` in this server."))
            .await;
    };
    ctx.remove_role(ctx.author().id, role_id).await?;
    ctx.delete_role(role_id).await?;
    ctx.respond(format!("Removed and deleted role **{name}**."))
        .await
}

#[command(
    name = "parity-embed",
    description = "Display the embed used in the payload parity fixture"
)]
async fn parity_embed_demo(ctx: Context) -> Result<()> {
    ctx.send(
        Embed::new()
            .title("Status")
            .description("Ready")
            .color(Color::from(0x123456))
            .field("mode", "Rust", true)
            .footer("Fixture"),
    )
    .await?;
    Ok(())
}

#[command(description = "Create a sample poll")]
async fn poll(ctx: Context) -> Result<()> {
    ctx.send_poll(
        "Trưa nay ăn gì?",
        ["Phở", "Cơm tấm", "Bún bò"],
        std::time::Duration::from_secs(60 * 60),
        false,
    )
    .await?;
    Ok(())
}

#[command(
    name = "poll-results",
    description = "Read poll results and a voter page; optional true ends a bot-owned poll"
)]
async fn poll_results_demo(ctx: Context, id: u64, end: Option<bool>) -> Result<()> {
    if id == 0 {
        return Err(Error::other("message ID must be positive"));
    }
    let id = MessageId::new(id);
    if end.unwrap_or(false) {
        if !ctx.author_has_permission(Permissions::MANAGE_MESSAGES) {
            return Err(Error::other(
                "Ending the demo poll requires MANAGE_MESSAGES",
            ));
        }
        ctx.end_poll(id).await?;
    }
    let snapshot = ctx.poll_results(id).await?;
    let mut output = format!("Poll results (finalized: {:?}):\n", snapshot.is_finalized);
    for answer in &snapshot.answers {
        let votes = answer
            .votes
            .map(|count| count.to_string())
            .unwrap_or_else(|| "unknown".into());
        output.push_str(&format!(
            "{}: {} — {votes} votes\n",
            answer.id,
            answer.text.as_deref().unwrap_or("(emoji answer)")
        ));
    }
    if let Some(answer) = snapshot.answers.first() {
        let voters = ctx.poll_voters(id, answer.id, 10, None).await?;
        output.push_str(&format!(
            "First answer voter page: {} users (up to 10).",
            voters.len()
        ));
    }
    ctx.respond(output).await
}

#[slash(name = "panel", description = "Open the button and select-menu demo")]
async fn slash_panel(ctx: Context) -> Result<()> {
    ctx.send_view(
        "Counter: **0** — keep clicking to increment.",
        Panel::default(),
    )
    .await?;
    Ok(())
}

#[slash(name = "modal", description = "Open the feedback modal")]
async fn slash_modal(ctx: Context) -> Result<()> {
    ctx.open_modal::<TestFeedback>().await
}

#[slash(name = "private", description = "Send an ephemeral response")]
async fn slash_private(ctx: Context) -> Result<()> {
    ctx.send_ephemeral("This response is visible only to you.")
        .await?;
    Ok(())
}

#[slash(name = "defer", description = "Demonstrate defer and follow-up")]
async fn slash_defer(ctx: Context) -> Result<()> {
    ctx.defer().await?;
    tokio::time::sleep(std::time::Duration::from_secs(1)).await;
    ctx.send_ephemeral("Follow-up sent after deferring the interaction.")
        .await?;
    Ok(())
}

#[derive(Default)]
struct Panel {
    count: u64,
}

#[view(timeout = 120)]
impl Panel {
    #[button(label = "Increment counter", style = primary)]
    async fn increment(&mut self, ctx: Context) -> Result<()> {
        self.count += 1;
        ctx.edit(
            format!("Counter: **{}** — keep clicking to increment.", self.count),
            self,
        )
        .await
    }

    #[button(label = "Open feedback modal", style = secondary)]
    async fn feedback(&mut self, ctx: Context) -> Result<()> {
        ctx.open_modal::<TestFeedback>().await
    }

    #[select(
        placeholder = "Choose a color",
        options = [("Blue", "blue"), ("Green", "green"), ("Purple", "purple")]
    )]
    async fn color(&mut self, ctx: Context, values: Vec<String>) -> Result<()> {
        let value = values
            .first()
            .map(String::as_str)
            .unwrap_or("(no selection)");
        ctx.respond(format!("You selected **{value}**.")).await
    }
}

#[modal(title = "Send feedback")]
struct TestFeedback {
    #[input(label = "Your name", style = short, max = 60, required)]
    name: String,
    #[input(label = "TestFeedback", style = paragraph, max = 1000, required)]
    feedback: String,
}

#[modal]
impl TestFeedback {
    async fn on_submit(self, ctx: Context) -> Result<()> {
        ctx.respond(format!(
            "Thanks, **{}**. Your feedback: {}",
            self.name, self.feedback
        ))
        .await
    }
}

async fn setup(bot: &mut Bot) -> Result<()> {
    let mut translator = discord::app_commands::Translator::new();
    translator.insert("vi", "context-surfaces.name", "noi-dung-lenh")?;
    translator.insert(
        "vi",
        "context-surfaces.description",
        "Demo bản dịch động khi đồng bộ",
    )?;
    bot.set_translator(translator);

    let task = demo_background_task()?;
    task.change_interval(std::time::Duration::from_secs(90))?;
    bot.add_task(task)?;
    bot.add_task(daily_demo()?)?;
    let fixed = fixed_time_demo()?;
    bot.add_task(fixed.clone())?;
    *FIXED_TIME_DEMO
        .lock()
        .map_err(|_| Error::other("fixed-time demo lock unavailable"))? = Some(fixed);
    bot.add_context_menu(user_info())?;
    bot.add_context_menu(message_info())?;
    bot.add_dynamic_item(discord::ui::DynamicItem::new(
        r"^part14:(?<user>[0-9]+):(?<count>[0-9]+)$",
        |ctx: Context, captures: discord::ui::DynamicMatch| async move {
            let owner = captures
                .name("user")
                .and_then(|value| value.parse::<u64>().ok())
                .ok_or_else(|| Error::other("invalid dynamic button owner"))?;
            if owner != ctx.author().id.get() {
                return ctx
                    .respond("This button belongs to the command author.")
                    .await;
            }
            let count = captures
                .name("count")
                .ok_or_else(|| Error::other("missing dynamic button count"))?;
            ctx.respond(format!(
                "Dynamic count: {count}; custom_id={}",
                captures.custom_id()
            ))
            .await
        },
    )?)
    .await;
    for command in [
        ping(),
        myip(),
        add(),
        say(),
        format_line(),
        number_list(),
        display(),
        info(),
        daily(),
        task_times(),
        utils_demo(),
        dynamic_demo(),
        components_v2(),
        stream_demo(),
        receive_demo(),
        shard_stats(),
        pages(),
        wait_edit(),
        event_edit(),
        webhook_thread(),
        purge_author(),
        private_thread_demo(),
        forum_post_demo(),
        ask(),
        panel(),
        join(),
        leave(),
        dm_ping(),
        owner_ping(),
        setgame(),
        ask_name(),
        slow(),
        sendfile(),
        safe_files(),
        react(),
        emoji_demo(),
        message_lookup_demo(),
        user_lookup_demo(),
        play(),
        queue(),
        skip(),
        pause(),
        resume(),
        stop(),
        mkrole(),
        rmrole(),
        poll(),
        poll_results_demo(),
        parity_embed_demo(),
    ] {
        bot.add_command(command).await?;
    }
    for command in [
        context_surfaces(),
        daily_slash(),
        report(),
        feedback(),
        echo(),
        pick(),
        hello(),
        choose_fruit(),
        heavy(),
        slash_panel(),
        slash_modal(),
        slash_private(),
        slash_defer(),
    ] {
        bot.add_slash(command)?;
    }

    let mut demo = discord::app_commands::SlashCommandGroup::new("demo", "Slash group demo")
        .name_localized("vi", "nhom-demo")
        .description_localized("vi", "Nhóm lệnh demo");
    demo.add_command(demo_ping())?;
    let mut subgroup = discord::app_commands::SlashCommandGroup::new("nested", "Nested group demo");
    subgroup.add_command(demo_ping())?;
    demo.add_group(subgroup)?;
    bot.add_slash_group(demo)?;

    let mut tools = CommandGroup::new("tools");
    tools.add_command(ids());
    tools.add_command(convert_values());
    tools.add_command(entities());
    bot.add_group(tools).await?;
    bot.add_cog(Moderation::default()).await?;
    bot.add_cog(Lookup).await?;
    if std::env::var("DEMO_UNLOAD_MODERATION").as_deref() == Ok("1") {
        bot.remove_cog("Moderation").await?;
    }
    bot.add_persistent_view::<HelpPanel>().await;

    bot.add_listener(voice_idle::on_voice_state_update());
    bot.add_listener(on_message());
    bot.add_listener(on_auto_moderation_action_execution());
    bot.add_listener(on_typing_start());
    bot.add_listener(on_presence_update());
    bot.add_listener(on_poll_vote_add());
    bot.add_listener(on_message_edit());
    bot.add_listener(on_message_delete());
    bot.add_listener(on_reaction_add());
    bot.add_listener(on_reaction_remove());
    bot.add_listener(on_guild_join());
    bot.add_listener(on_guild_remove());
    bot.add_listener(on_member_update());
    bot.add_listener(on_thread_create());
    bot.add_listener(on_guild_role_create());
    bot.add_listener(on_invite_create());
    bot.add_default_help().await?;
    // Inspect after setup; metadata snapshots are safe to capture for Ready.
    let commands = bot.commands().await;
    let cogs = bot.cogs();
    assert!(bot.get_prefix_command("lookup-user").await.is_some());
    assert!(bot.get_slash_command("lookup ping").is_some());
    assert!(bot.get_cog("Lookup").is_some());
    bot.add_listener(ReadyInspection { commands, cogs });
    Ok(())
}

struct ReadyInspection {
    commands: Vec<discord::ext::commands::CommandInfo>,
    cogs: Vec<discord::ext::commands::CogInfo>,
}

#[async_trait]
impl discord::gateway::EventHandler for ReadyInspection {
    async fn ready(&self, _ctx: EventContext, _ready: discord::model::Ready) {
        for command in &self.commands {
            eprintln!(
                "{:?}: {} — {}",
                command.kind,
                command.name,
                command.description.as_deref().unwrap_or("")
            );
        }
        for cog in &self.cogs {
            eprintln!("Cog: {}", cog.name);
        }
    }
}

// Checks, hooks và handler của bot.
#[check]
async fn human_only(ctx: Context) -> Result<()> {
    if ctx.author().bot {
        return Err(Error::Check(discord::error::CheckError::Custom {
            reason: "Chỉ người dùng mới được gọi lệnh".into(),
        }));
    }
    Ok(())
}

async fn before_invoke(ctx: Context) -> Result<()> {
    eprintln!(
        "Bắt đầu {} (tác giả {})",
        ctx.command_name(),
        ctx.author_id()
    );
    Ok(())
}

async fn after_invoke(ctx: Context, result: Result<()>) -> Result<()> {
    eprintln!(
        "Kết thúc {} (thành công: {})",
        ctx.command_name(),
        result.is_ok()
    );
    Ok(())
}

#[on_error]
async fn on_error(ctx: Context, err: Error) -> Result<()> {
    match err {
        Error::Cooldown(cooldown) => {
            ctx.respond(format!(
                "Thử lại sau {:.1} giây.",
                cooldown.retry_after.as_secs_f64()
            ))
            .await
        }
        // Trả lỗi lại để framework dùng thông báo mặc định.
        other => Err(other),
    }
}

// Lệnh prefix và nhóm lệnh; các tham số có kiểu được tự chuyển đổi.
/// Kiểm tra bot còn sống không, kèm độ trễ mạng.
#[command]
async fn ping(ctx: Context) -> Result<()> {
    // Discord API round trip, measured on a typing-indicator call.
    let started = std::time::Instant::now();
    let discord = match ctx.trigger_typing().await {
        Ok(()) => format!("`{} ms`", started.elapsed().as_millis()),
        Err(_) => "không đo được".to_owned(),
    };
    // External internet round trip (the public-IP lookup doubles as
    // the probe).
    let started = std::time::Instant::now();
    let internet = match public_ip().await {
        Some(_) => format!("`{} ms`", started.elapsed().as_millis()),
        None => "không đo được".to_owned(),
    };
    ctx.send(format!(
        "🏓 **Pong!**\n• Discord API: {discord}\n• Internet: {internet}"
    ))
    .await?;
    Ok(())
}

/// IP của máy đang chạy bot: `!myip`.
#[command]
async fn myip(ctx: Context) -> Result<()> {
    let public = public_ip().await;
    let local = local_ip();
    let public_line = match &public {
        Some(ip) => format!("• Công khai: `{ip}`"),
        None => "• Công khai: không lấy được (mạng hoặc API tra cứu lỗi)".to_owned(),
    };
    let local_line = match &local {
        Some(ip) => format!("• Nội bộ (LAN): `{ip}`"),
        None => "• Nội bộ (LAN): không xác định được".to_owned(),
    };
    ctx.send(format!("🌐 **IP của bot**\n{public_line}\n{local_line}"))
        .await?;
    Ok(())
}

/// Public IP of the machine running the bot, looked up over plain
/// HTTP with only std networking (the bot carries no HTTP-client
/// dependency), off the async runtime via `spawn_blocking`.
async fn public_ip() -> Option<String> {
    tokio::task::spawn_blocking(fetch_public_ip)
        .await
        .ok()
        .flatten()
}

fn fetch_public_ip() -> Option<String> {
    use std::io::{Read, Write};
    use std::net::{TcpStream, ToSocketAddrs};
    let addr = ("api.ipify.org", 80).to_socket_addrs().ok()?.next()?;
    let mut stream = TcpStream::connect_timeout(&addr, std::time::Duration::from_secs(5)).ok()?;
    stream
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .ok()?;
    stream
        .set_write_timeout(Some(std::time::Duration::from_secs(5)))
        .ok()?;
    stream
        .write_all(b"GET / HTTP/1.0\r\nHost: api.ipify.org\r\n\r\n")
        .ok()?;
    let mut response = String::new();
    stream.read_to_string(&mut response).ok()?;
    let body = response.split("\r\n\r\n").nth(1)?.trim();
    // Sanity check: the body must really be an IP address.
    body.parse::<std::net::IpAddr>()
        .ok()
        .map(|_| body.to_owned())
}

/// LAN address of this machine (the interface used for outbound
/// traffic), found with the UDP-connect trick — no packet is sent.
fn local_ip() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("8.8.8.8:80").ok()?;
    Some(socket.local_addr().ok()?.ip().to_string())
}

/// Cộng hai số nguyên: `!add 2 3`.
#[command(error = add_error)]
async fn add(ctx: Context, a: i64, b: i64) -> Result<()> {
    let sum = a
        .checked_add(b)
        .ok_or_else(|| Error::other("Tổng vượt giới hạn i64"))?;
    ctx.reply(format!("{a} + {b} = **{sum}**")).await?;
    Ok(())
}

async fn add_error(ctx: Context, err: Error) -> Result<()> {
    match err {
        Error::Conversion(_) => {
            ctx.respond("Cách dùng: `!add <số nguyên> <số nguyên>`")
                .await
        }
        other => Err(other),
    }
}

/// Lặp lại tin nhắn, kể cả khoảng trắng.
#[command(alias = "repeat")]
async fn say(ctx: Context) -> Result<()> {
    ctx.send(ctx.args()).await?;
    Ok(())
}

#[derive(Flags)]
struct LineFlags {
    text: String,
    loud: bool,
}

/// `!format-line 2 --text="xin chào" --loud`.
#[command]
async fn format_line(ctx: Context, times: usize, #[flags] flags: LineFlags) -> Result<()> {
    let text = if flags.loud {
        flags.text.to_uppercase()
    } else {
        flags.text
    };
    let lines = vec![text; times.clamp(1, 5)].join("\n");
    ctx.send(lines).await?;
    Ok(())
}

/// `!number-list 2 3 ghi  chú`: đọc số tới token đầu tiên không phải số.
#[command]
async fn number_list(ctx: Context, numbers: Vec<i64>, #[rest] note: String) -> Result<()> {
    ctx.send(format!("{numbers:?}: {note}")).await?;
    Ok(())
}

#[derive(Choices)]
enum DisplayMode {
    Plain,
    #[choice(rename = "upper")]
    Uppercase,
}

/// `!display upper 2`; `!display Plain` mặc định số lần là 1; `!display Plain abc` báo lỗi.
#[command]
async fn display(ctx: Context, mode: DisplayMode, times: Option<usize>) -> Result<()> {
    let text = match mode {
        DisplayMode::Plain => "hello",
        DisplayMode::Uppercase => "HELLO",
    };
    ctx.send(vec![text; times.unwrap_or(1).clamp(1, 5)].join("\n"))
        .await?;
    Ok(())
}

/// `!tools ids @user #kênh @role true` (mention hoặc ID).
#[command]
async fn ids(
    ctx: Context,
    user: UserId,
    channel: ChannelId,
    role: RoleId,
    active: bool,
) -> Result<()> {
    ctx.send(format!(
        "User: `{user}`; channel: `{channel}`; role: `{role}`; active: `{active}`"
    ))
    .await?;
    Ok(())
}

/// `!tools convert-values #FF0000 1h30m <:wave:123> MESSAGE_ID`.
#[command(name = "convert-values")]
async fn convert_values(
    ctx: Context,
    color: Color,
    duration: Duration,
    emoji: Emoji,
    message: Message,
) -> Result<()> {
    ctx.send(
        Embed::new()
            .title("Converted values")
            .color(color)
            .description(format!(
                "{} seconds; emoji {}; message {}",
                duration.as_secs(),
                emoji.name,
                message.id
            )),
    )
    .await?;
    Ok(())
}

/// `!tools entities "Display Name" general Moderators` (or mentions/IDs).
#[command]
async fn entities(ctx: Context, member: Member, channel: Channel, role: Role) -> Result<()> {
    ctx.send(format!(
        "Member {}; channel {}; role {}",
        member.user.id,
        channel.id(),
        role.id
    ))
    .await?;
    Ok(())
}

#[command(check = checks::dm_only())]
async fn dm_ping(ctx: Context) -> Result<()> {
    ctx.send("Pong (DM)!").await?;
    Ok(())
}

#[command(check = checks::owner_only(), hidden)]
async fn owner_ping(ctx: Context) -> Result<()> {
    ctx.send("Pong (chủ bot)!").await?;
    Ok(())
}

/// Hiển thị thông tin bot dưới dạng embed.
#[command]
async fn info(ctx: Context) -> Result<()> {
    let embed = Embed::new()
        .title("Thông tin bot")
        .description("Bot mẫu viết bằng discord.rs")
        .color(Color::BLURPLE)
        .field("Framework", "discord.rs", true)
        .field("Ngôn ngữ", "Rust", true)
        .footer("Prefix, slash, UI và voice")
        .now();
    ctx.send(embed).await?;
    Ok(())
}

// Cooldown trên slash và trên cả hai cách gọi hybrid.
/// Nhận thưởng mẫu mỗi ngày bằng `!daily` hoặc `/daily`.
#[hybrid(cooldown = "1/day, per = user")]
async fn daily(ctx: Context) -> Result<()> {
    ctx.send("Bạn nhận được 100 xu mẫu!").await?;
    Ok(())
}

/// Xem trạng thái bot; lệnh có cooldown và handler lỗi riêng.
#[slash(cooldown = "1/5, per = user", error = report_error)]
async fn report(ctx: Context) -> Result<()> {
    ctx.respond("Bot đang hoạt động.").await
}

async fn report_error(ctx: Context, err: Error) -> Result<()> {
    match err {
        Error::Cooldown(cooldown) => {
            ctx.respond(format!(
                "Chờ {:.1} giây để xem lại trạng thái.",
                cooldown.retry_after.as_secs_f64()
            ))
            .await
        }
        other => Err(other),
    }
}

// Cog có state, checks, hooks, handler lỗi và event listeners riêng.
#[derive(Default)]
struct Moderation {
    completed: AtomicUsize,
}

#[check]
async fn admin(ctx: &Context) -> bool {
    ctx.author_has_permission(Permissions::ADMINISTRATOR)
}

#[cog]
impl Moderation {
    async fn on_unload(&self) {
        eprintln!("Moderation cog unloaded");
    }

    async fn cog_check(&self, ctx: &Context) -> Result<()> {
        if !ctx.is_guild() {
            return Err(Error::Check(discord::error::CheckError::Custom {
                reason: "Lệnh kiểm duyệt chỉ dùng trong server".into(),
            }));
        }
        Ok(())
    }

    async fn cog_before_invoke(&self, ctx: &Context) -> Result<()> {
        eprintln!("Moderation: bắt đầu {}", ctx.command_name());
        Ok(())
    }

    async fn cog_after_invoke(&self, _ctx: &Context, result: Result<()>) -> Result<()> {
        if result.is_ok() {
            self.completed.fetch_add(1, Ordering::Relaxed);
        }
        Ok(())
    }

    async fn cog_error(&self, ctx: &Context, err: Error) -> Result<()> {
        match err {
            Error::Check(_) => {
                ctx.respond("Lệnh kiểm duyệt yêu cầu server và quyền phù hợp.")
                    .await
            }
            other => Err(other),
        }
    }

    /// Xem trước thao tác mute: `!mute @user 10m` (không chỉnh sửa thành viên).
    #[command(check = admin, error = Self::mute_error)]
    async fn mute(&self, ctx: Context, user: Member, time: Duration) -> Result<()> {
        ctx.send(format!(
            "Mô phỏng: mute thành viên `{}` trong {time:?}.",
            user.user.id
        ))
        .await?;
        Ok(())
    }

    async fn mute_error(&self, ctx: Context, err: Error) -> Result<()> {
        match err {
            Error::Conversion(_) => ctx.respond("Cách dùng: `!mute @user 10m`").await,
            // Ví dụ: lỗi check đi tiếp tới cog_error.
            other => Err(other),
        }
    }

    /// Xem trước thao tác kick (không đuổi thành viên).
    #[command(check = checks::has_permission(Permissions::KICK_MEMBERS))]
    async fn kick(&self, ctx: Context, user: Member) -> Result<()> {
        ctx.send(format!("Mô phỏng: kick thành viên `{}`.", user.user.id))
            .await?;
        Ok(())
    }

    /// Số lượt lệnh thành công được cog ghi nhận trước lần gọi này.
    #[hybrid(name = "moderation-stats", check = checks::guild_only())]
    async fn moderation_stats(&self, ctx: Context) -> Result<()> {
        let completed = self.completed.load(Ordering::Relaxed);
        ctx.respond(format!("Moderation đã xử lý {completed} lệnh thành công."))
            .await
    }

    #[listener]
    async fn on_member_join(&self, _ctx: EventContext, member: Member) {
        eprintln!("Thành viên mới: {}", member.user.id);
    }

    #[listener]
    async fn on_member_remove(&self, _ctx: EventContext, guild: GuildId, user: User) {
        eprintln!("Thành viên {} rời server {guild}", user.id);
    }

    #[listener]
    async fn on_voice_state_update(
        &self,
        _ctx: EventContext,
        old: Option<discord::model::VoiceState>,
        new: discord::model::VoiceState,
    ) {
        let previous = old.and_then(|state| state.channel_id);
        if previous != new.channel_id {
            eprintln!(
                "Voice: {} {previous:?} -> {:?}",
                new.user_id, new.channel_id
            );
        }
    }

    #[listener]
    async fn on_thread_delete(
        &self,
        _ctx: EventContext,
        thread: PartialGuildChannel,
        _cached: Option<GuildChannel>,
    ) {
        eprintln!("Đã xóa luồng {}", thread.id);
    }

    #[listener]
    async fn on_guild_role_delete(
        &self,
        _ctx: EventContext,
        guild: GuildId,
        role: RoleId,
        _cached: Option<Role>,
    ) {
        eprintln!("Đã xóa role {role} khỏi server {guild}");
    }

    #[listener]
    async fn on_invite_delete(&self, _ctx: EventContext, invite: InviteDeleteEvent) {
        eprintln!("Đã xóa lời mời trong kênh {}", invite.channel_id);
    }
}

// Các gateway event độc lập. Dạng đầy đủ vẫn nhận sự kiện khi cache chưa có dữ liệu cũ.
#[event]
async fn on_ready(_ctx: EventContext, ready: discord::model::Ready) {
    eprintln!("Đã đăng nhập: {}", ready.user.name);
}

#[event]
async fn on_typing_start(_ctx: EventContext, event: discord::model::TypingStartEvent) {
    eprintln!(
        "User {} is typing in channel {}",
        event.user_id, event.channel_id
    );
}

#[event]
async fn on_presence_update(_ctx: EventContext, new_data: discord::model::Presence) {
    eprintln!("Presence changed for user {}", new_data.user.id);
}

#[event]
async fn on_poll_vote_add(_ctx: EventContext, event: discord::model::MessagePollVoteAddEvent) {
    eprintln!("Poll vote added by user {}", event.user_id);
}

#[event]
async fn on_auto_moderation_action_execution(
    _ctx: EventContext,
    execution: AutoModActionExecution,
) {
    eprintln!(
        "AutoMod executed rule {} on user {}",
        execution.rule_id, execution.user_id
    );
}

#[event]
async fn on_message(_ctx: EventContext, message: Message) {
    if !message.author.bot && message.content == "debug:event" {
        eprintln!("Đã nhận tin nhắn thử nghiệm {}", message.id);
    }
}

#[event]
async fn on_message_edit(_ctx: EventContext, _old: Option<Message>, new: Message) {
    eprintln!("Đã sửa tin nhắn {}", new.id);
}

#[event]
async fn on_message_delete(_ctx: EventContext, channel: ChannelId, message: MessageId) {
    eprintln!("Đã xóa tin nhắn {message} trong kênh {channel}");
}

#[event]
async fn on_reaction_add(_ctx: EventContext, reaction: Reaction) {
    eprintln!("Thêm reaction vào tin nhắn {}", reaction.message_id);
}

#[event]
async fn on_reaction_remove(_ctx: EventContext, reaction: Reaction) {
    eprintln!("Gỡ reaction khỏi tin nhắn {}", reaction.message_id);
}

#[event]
async fn on_guild_join(_ctx: EventContext, guild: Guild, is_new: Option<bool>) {
    if is_new == Some(true) {
        eprintln!("Bot vừa vào server {}", guild.id);
    }
}

#[event]
async fn on_guild_remove(_ctx: EventContext, guild: UnavailableGuild, _cached: Option<Guild>) {
    if !guild.unavailable {
        eprintln!("Bot rời server {}", guild.id);
    }
}

#[event]
async fn on_member_update(
    _ctx: EventContext,
    _old: Option<Member>,
    _new: Option<Member>,
    event: GuildMemberUpdateEvent,
) {
    eprintln!(
        "Thành viên {} được cập nhật trong server {}",
        event.user.id, event.guild_id
    );
}

#[event]
async fn on_thread_create(_ctx: EventContext, thread: GuildChannel) {
    eprintln!("Đã tạo luồng {}", thread.id);
}

#[event]
async fn on_guild_role_create(_ctx: EventContext, role: Role) {
    eprintln!("Đã tạo role {}", role.id);
}

#[event]
async fn on_invite_create(_ctx: EventContext, invite: InviteCreateEvent) {
    eprintln!("Đã tạo lời mời trong kênh {}", invite.channel_id);
}

// View được gửi theo value; ViewHandle giữ state và cho phép chờ kết quả.
struct Confirm {
    requester: UserId,
    value: Option<bool>,
}

#[view(timeout = 60)]
impl Confirm {
    #[button(label = "Xác nhận", style = success)]
    async fn yes(&mut self, ctx: Context) -> Result<()> {
        self.finish(ctx, true).await
    }

    #[button(label = "Huỷ", style = danger)]
    async fn no(&mut self, ctx: Context) -> Result<()> {
        self.finish(ctx, false).await
    }

    async fn finish(&mut self, ctx: Context, value: bool) -> Result<()> {
        if ctx.author_id() != self.requester {
            return ctx.respond("Chỉ người hỏi mới được chọn.").await;
        }
        ctx.respond("Đã nhận lựa chọn.").await?;
        self.value = Some(value);
        ctx.stop_view();
        Ok(())
    }
}

/// Gửi view có hai nút rồi đợi người gọi chọn hoặc hết hạn.
#[command]
async fn ask(ctx: Context) -> Result<()> {
    let view = Confirm {
        requester: ctx.author_id(),
        value: None,
    };
    let handle = ctx.send_view("Bạn có chắc không?", view).await?;
    handle.wait().await;
    let value = handle.lock().await.value;
    ctx.send(match value {
        Some(true) => "Đã xác nhận.",
        Some(false) => "Đã huỷ.",
        None => "Câu hỏi đã hết hạn.",
    })
    .await?;
    Ok(())
}

#[derive(Default)]
struct HelpPanel;

#[view(persistent)]
impl HelpPanel {
    #[select(placeholder = "Chọn chủ đề", options = [("Voice", "voice"), ("Góp ý", "feedback")])]
    async fn topic(&mut self, ctx: Context, values: Vec<String>) -> Result<()> {
        ctx.respond(match values.first().map(String::as_str) {
            Some("voice") => "Vào kênh thoại rồi dùng `!join`; dùng `!leave` để bot rời.",
            Some("feedback") => "Dùng `/feedback` để mở biểu mẫu.",
            _ => "Không tìm thấy chủ đề.",
        })
        .await
    }
}

/// Gửi một bảng hướng dẫn còn hoạt động sau khi bot khởi động lại.
#[command]
async fn panel(ctx: Context) -> Result<()> {
    ctx.send_view("Bảng hướng dẫn", HelpPanel).await?;
    Ok(())
}

#[modal(title = "Góp ý")]
struct Feedback {
    #[input(label = "Nội dung", style = paragraph, max = 1000, required)]
    body: String,
}

#[modal]
impl Feedback {
    async fn on_submit(self, ctx: Context) -> Result<()> {
        ctx.respond(format!(
            "Đã nhận góp ý ({} ký tự). Bot mẫu không lưu nội dung.",
            self.body.chars().count()
        ))
        .await
    }
}

/// Mở biểu mẫu góp ý bằng slash command.
#[slash]
async fn feedback(ctx: Context) -> Result<()> {
    ctx.open_modal::<Feedback>().await
}

// Voice (opt-in): Context dùng guild hiện tại và voice state của tác giả.
/// Vào kênh thoại của người gọi.
#[command(check = checks::guild_only())]
async fn join(ctx: Context) -> Result<()> {
    let Some(channel) = ctx.author_voice_channel().await else {
        return ctx
            .respond("Bạn cần vào kênh thoại trước khi dùng `!join`.")
            .await;
    };
    ctx.join_voice().await?;
    ctx.send(format!("Đã vào kênh thoại <#{channel}>.")).await?;
    Ok(())
}

/// Rời kênh thoại trong server hiện tại.
#[command(check = checks::guild_only())]
async fn leave(ctx: Context) -> Result<()> {
    ctx.leave_voice().await?;
    ctx.send("Đã rời kênh thoại.").await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use discord::ext::commands::Command;

    #[hybrid(
        check = checks::guild_only(),
        app_check = discord::app_commands::checks::prelude::guild_only()
    )]
    async fn checked_hybrid(_ctx: Context) -> Result<()> {
        Ok(())
    }

    #[slash(check = checks::guild_only())]
    async fn checked_slash(_ctx: Context) -> Result<()> {
        Ok(())
    }

    async fn suggest_count(_ctx: Context, partial: String) -> Result<Vec<(String, i64)>> {
        Ok((1..=5)
            .filter(|value| value.to_string().starts_with(&partial))
            .map(|value| (format!("Count {value}"), value))
            .collect())
    }

    #[hybrid]
    async fn typed_hybrid(
        _ctx: Context,
        #[param(rename = "value", min = -5, max = 5)]
        #[autocomplete = suggest_count]
        number: i64,
        flag: Option<bool>,
    ) -> Result<()> {
        let _ = (number, flag);
        Ok(())
    }

    #[slash]
    async fn typed_entities(
        _ctx: Context,
        user: User,
        member: Member,
        channel: Channel,
        role: Role,
        partial: discord::model::PartialChannel,
        number: f64,
    ) -> Result<()> {
        let _ = (user, member, channel, role, partial, number);
        Ok(())
    }

    struct TypedCog;
    #[cog]
    impl TypedCog {
        #[slash]
        async fn cog_echo(
            &self,
            _ctx: Context,
            #[param(rename = "message", describe = "Message")]
            #[autocomplete = pick_fruit]
            text: String,
        ) -> Result<()> {
            let _ = text;
            Ok(())
        }
        #[hybrid]
        async fn cog_count(
            &self,
            _ctx: Context,
            #[param(min = 1, max = 5)]
            #[autocomplete = suggest_count]
            times: Option<i64>,
        ) -> Result<()> {
            let _ = times;
            Ok(())
        }
    }

    #[tokio::test]
    async fn typed_signatures_work_in_all_macro_paths() {
        use discord::app_commands::SlashOptionKind as Kind;
        let echo = echo();
        assert_eq!(echo.options.len(), 5);
        assert_eq!(echo.options[2].kind, Kind::Attachment);
        assert!(!echo.options[2].required);
        assert_eq!(echo.options[3].kind, Kind::String);
        assert_eq!(echo.options[4].kind, Kind::Number);
        assert!(echo.options[4].autocomplete.is_some());
        assert_eq!(echo.options[0].name, "message");
        assert_eq!(echo.options[0].description, "Nội dung cần lặp lại");
        assert!(echo.options[0].required);
        assert!(!echo.options[1].required);
        assert_eq!(
            (echo.options[1].min, echo.options[1].max),
            (Some(1.0), Some(5.0))
        );
        assert_eq!(typed_hybrid().name, "typed-hybrid");
        let hybrid = typed_hybrid_slash();
        assert_eq!(hybrid.options[0].name, "value");
        assert!(hybrid.options[0].autocomplete.is_some());
        assert!(pick().options[0].autocomplete.is_some());
        assert_eq!(hybrid.options[0].min, Some(-5.0));
        assert_eq!(hybrid.options[1].kind, Kind::Boolean);
        let entities = typed_entities();
        assert_eq!(
            entities.options.iter().map(|p| p.kind).collect::<Vec<_>>(),
            [
                Kind::User,
                Kind::User,
                Kind::Channel,
                Kind::Role,
                Kind::Channel,
                Kind::Number
            ]
        );
        let mut bot = Bot::new("!");
        bot.add_cog(TypedCog).await.unwrap();
        assert!(bot.get_command("cog-count").await.is_some());
        let tree = bot.app_commands_mut();
        assert_eq!(
            tree.get_command("cog-echo").unwrap().options[0].name,
            "message"
        );
        assert!(!tree.get_command("cog-count").unwrap().options[0].required);
        assert_eq!(
            tree.get_command("cog-count").unwrap().options[0].max,
            Some(5.0)
        );
        assert!(tree.get_command("cog-count").unwrap().options[0]
            .autocomplete
            .is_some());
        assert!(tree.get_command("cog-echo").unwrap().options[0]
            .autocomplete
            .is_some());
    }

    #[tokio::test]
    async fn grouped_cog_groups_prefix_and_removes_owned_group() {
        let mut bot = Bot::new("!");
        bot.add_cog(Lookup).await.unwrap();
        assert!(bot.get_command("lookup-user").await.is_none());
        let prefix = bot.get_group("lookup").await.unwrap();
        assert!(prefix.get_command("lookup-user").is_some());
        assert!(prefix
            .get_command("lookup-user")
            .unwrap()
            .description
            .is_some());
        assert!(bot.app_commands_mut().get_command("ping").is_none());
        assert!(bot
            .app_commands_mut()
            .get_group("lookup")
            .unwrap()
            .get_command("ping")
            .is_some());
        assert!(bot.add_cog(Lookup).await.is_err());
        bot.remove_cog("Lookup").await.unwrap();
        assert!(bot.get_group("lookup").await.is_none());
        assert!(bot.app_commands_mut().get_group("lookup").is_none());

        let flat = || Command::builder("lookup", Arc::new(|_| Box::pin(async { Ok(()) }))).build();
        let mut conflict = Bot::new("!");
        conflict.add_command(flat()).await.unwrap();
        assert!(conflict.add_cog(Lookup).await.is_err());
        assert!(conflict.get_command("lookup").await.is_some());
        assert!(conflict.get_group("lookup").await.is_none());
        assert!(conflict.app_commands_mut().get_group("lookup").is_none());

        let mut reverse = Bot::new("!");
        reverse.add_cog(Lookup).await.unwrap();
        assert!(reverse.add_command(flat()).await.is_err());
        assert!(reverse.get_group("lookup").await.is_some());
    }

    struct SharedHybridCog;
    #[cog(group = "shared")]
    impl SharedHybridCog {
        #[hybrid(cooldown = "1/day, per = user")]
        async fn limited(&self, _ctx: Context) -> Result<()> {
            Ok(())
        }
    }

    #[tokio::test]
    async fn hybrid_cooldowns_share_per_bot_in_both_registration_orders() {
        let mut bot = Bot::new("!");
        bot.add_command(daily()).await.unwrap();
        bot.add_slash(daily_slash()).unwrap();
        let prefix = bot.get_command("daily").await.unwrap().cooldown.unwrap();
        let slash = bot
            .app_commands_mut()
            .get_command("daily")
            .unwrap()
            .cooldown
            .clone()
            .unwrap();
        assert!(Arc::ptr_eq(&prefix, &slash));
        let channel = ChannelId::new(20);
        assert!(prefix.check(UserId::new(10), channel, None).await.is_ok());
        assert!(matches!(
            slash.check(UserId::new(10), channel, None).await,
            Err(Error::Cooldown(_))
        ));
        assert!(slash.check(UserId::new(11), channel, None).await.is_ok());

        let mut other = Bot::new("!");
        other.add_slash(daily_slash()).unwrap();
        other.add_command(daily()).await.unwrap();
        let second = other.get_command("daily").await.unwrap().cooldown.unwrap();
        assert!(!Arc::ptr_eq(&prefix, &second));
        assert!(Arc::ptr_eq(
            &second,
            other
                .app_commands_mut()
                .get_command("daily")
                .unwrap()
                .cooldown
                .as_ref()
                .unwrap()
        ));
        assert!(second.check(UserId::new(10), channel, None).await.is_ok());

        bot.add_cog(SharedHybridCog).await.unwrap();
        let cog_prefix = bot.get_command("limited").await.unwrap().cooldown.unwrap();
        let cog_slash = bot
            .app_commands_mut()
            .get_group("shared")
            .unwrap()
            .get_command("limited")
            .unwrap()
            .cooldown
            .clone()
            .unwrap();
        assert!(Arc::ptr_eq(&cog_prefix, &cog_slash));
        assert!(cog_prefix
            .check(UserId::new(10), channel, None)
            .await
            .is_ok());
        assert!(matches!(
            cog_slash.check(UserId::new(10), channel, None).await,
            Err(Error::Cooldown(_))
        ));
    }

    #[test]
    fn checks_are_preserved_in_real_macro_constructors() {
        assert_eq!(checked_hybrid().checks.len(), 1);
        assert_eq!(checked_hybrid_slash().checks.len(), 2);
        assert_eq!(checked_slash().checks.len(), 1);
    }

    #[tokio::test]
    async fn inspection_covers_all_kinds_aliases_scopes_and_detached_snapshots() {
        use discord::ext::commands::CommandKind;
        let mut bot = Bot::new("!");
        setup(&mut bot).await.unwrap();
        assert_eq!(bot.get_prefix_command("REPEAT").await.unwrap().name, "say");
        assert_eq!(
            bot.get_prefix_command("tools ids").await.unwrap().name,
            "tools ids"
        );
        assert_eq!(
            bot.get_slash_command("demo ping").unwrap().name,
            "demo ping"
        );
        assert!(bot.get_prefix_command("missing").await.is_none());
        assert!(bot.get_slash_command("missing").is_none());
        assert!(bot.get_cog("missing").is_none());
        let before = bot.commands().await;
        for kind in [
            CommandKind::Prefix,
            CommandKind::PrefixGroup,
            CommandKind::Slash,
            CommandKind::SlashGroup,
            CommandKind::UserContextMenu,
            CommandKind::MessageContextMenu,
        ] {
            assert!(before.iter().any(|info| info.kind == kind), "{kind:?}");
        }
        assert_eq!(
            before
                .iter()
                .filter(|info| info.name == "say" && info.kind == CommandKind::Prefix)
                .count(),
            1
        );
        let mut snapshot = bot.get_prefix_command("say").await.unwrap();
        snapshot.name = "edited snapshot".into();
        assert_eq!(bot.get_prefix_command("say").await.unwrap().name, "say");
        assert!(bot.cogs().iter().any(|cog| cog.name == "Lookup"));
        bot.remove_cog("Lookup").await.unwrap();
        assert!(bot.get_cog("Lookup").is_none());
        assert!(bot.get_slash_command("lookup ping").is_none());
        assert!(before.iter().any(|info| info.name == "lookup ping"));

        let guild = GuildId::new(123);
        let mut scoped = demo_ping();
        scoped.name = "demo".into(); // guild leaf shadows the global group
        scoped.guild_id = Some(guild);
        bot.add_slash(scoped).unwrap();
        assert_eq!(
            bot.get_guild_slash_command(guild, "demo").unwrap().guild_id,
            Some(guild)
        );
        assert!(bot.get_guild_slash_command(guild, "demo ping").is_none());
        assert!(bot.get_slash_command("demo ping").is_some());
        assert!(bot
            .commands()
            .await
            .iter()
            .any(|info| info.name == "demo" && info.guild_id == Some(guild)));
    }

    #[tokio::test]
    async fn setup_registers_demo_commands() {
        let mut bot = Bot::new("!");
        setup(&mut bot).await.unwrap();

        assert!(bot.get_command("join").await.is_some());
        assert!(bot.get_command("leave").await.is_some());
        for command in [
            "format-line",
            "number-list",
            "display",
            "task-times",
            "utils-demo",
            "dynamic-demo",
            "components-v2",
            "stream-demo",
            "receive-demo",
            "shard-stats",
        ] {
            assert!(bot.get_command(command).await.is_some());
        }
        assert!(bot
            .get_command("add")
            .await
            .unwrap()
            .error_handler
            .is_some());
        assert!(bot.get_command("daily").await.unwrap().cooldown.is_some());
        let mute = bot.get_command("mute").await.unwrap();
        assert!(mute.cog_check.is_some());
        assert!(mute.cog_before_invoke.is_some());
        assert!(mute.cog_after_invoke.is_some());
        assert!(mute.cog_error.is_some());
        assert!(mute.error_handler.is_some());
        assert!(bot
            .get_group("tools")
            .await
            .unwrap()
            .get_command("ids")
            .is_some());

        let tools = bot.get_group("tools").await.unwrap();
        assert!(tools.get_command("convert-values").is_some());
        assert!(tools.get_command("entities").is_some());

        let hybrid = bot.get_command("moderation-stats").await.unwrap();
        assert_eq!(hybrid.checks.len(), 1);
        assert!(hybrid.cog_check.is_some());
        assert!(hybrid.cog_before_invoke.is_some());
        assert!(hybrid.cog_after_invoke.is_some());
        assert!(hybrid.cog_error.is_some());

        let tree = bot.app_commands_mut();
        assert!(tree
            .get_group("demo")
            .unwrap()
            .get_command("ping")
            .is_some());
        assert!(tree.get_command("daily").unwrap().cooldown.is_some());
        let report = tree.get_command("report").unwrap();
        assert!(report.cooldown.is_some());
        assert!(report.error_handler.is_some());
        let hybrid_slash = tree.get_command("moderation-stats").unwrap();
        assert_eq!(hybrid_slash.checks.len(), 1);
        assert!(hybrid_slash.cog_check.is_some());
        assert!(hybrid_slash.cog_before_invoke.is_some());
        assert!(hybrid_slash.cog_after_invoke.is_some());
        assert!(hybrid_slash.cog_error.is_some());
    }
}
