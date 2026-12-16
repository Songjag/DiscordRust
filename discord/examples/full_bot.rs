//! Bot mẫu: lệnh prefix, slash và hybrid; checks, hooks, cooldown, xử lý lỗi,
//! listener trong cog, UI và voice.
//!
//! `DISCORD_TOKEN=... cargo run -p discord --example full_bot`
//! Đặt `DISCORD_GUILD_ID` để đồng bộ slash command riêng vào server thử nghiệm.
//! Bật Message Content Intent và Server Members Intent trong Developer Portal.
//! Các sự kiện invite cần quyền Manage Channels; voice cần quyền Connect.
//!
//! Thử `!help`, `?ping`, `@Bot ping`, `!add 2 3`, `!tools ids @user #kênh @role true`,
//! `!format-line 2 --text "xin chào" --loud`, `!number-list 2 3 ghi  chú`,
//! `!display upper 2`, `!ask`, `!panel`, `/feedback`, `/report`, `!daily` hoặc `/daily`.
//! `!moderation-stats` và `/moderation-stats` dùng chung state và hooks của cog.
//! Gọi `!daily` rồi `/daily` với cùng user để thấy cooldown dùng chung.
//! Vào một kênh thoại rồi gõ `!join` và `!leave` trong server để thử voice.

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

#[command]
async fn react(ctx: Context) -> Result<()> {
    ctx.react("✅").await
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

/// Components V2 layout as the slash response itself (Section 14), hidden
/// from members without Manage Guild in the picker (Section 17; runtime
/// checks are still the author's job).
#[slash(
    description = "Components V2 layout demo",
    default_member_permissions = "MANAGE_GUILD"
)]
async fn panel_v2(ctx: Context) -> Result<()> {
    use discord::ui::components_v2::{ComponentsV2, Container, TextDisplay};
    let layout =
        ComponentsV2::new().component(Container::new().accent_color(Color::GREEN).component(
            TextDisplay::new("# Panel\nSent as the interaction response."),
        ));
    ctx.respond_components_v2(layout).await
}

#[tokio::main]
async fn main() -> Result<()> {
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

    // Default remains one shard; all modes below are compiled even without a token.
    bot = match std::env::var("DISCORD_SHARD_MODE").as_deref() {
        Err(std::env::VarError::NotPresent) | Ok("single") => bot,
        Ok("auto") => bot.sharding(true),
        Ok("all") => bot.shard_count(8),
        Ok("cluster") => bot.shard_count(8).shard_id(3),
        _ => {
            return Err(Error::other(
                "DISCORD_SHARD_MODE must be single, auto, all or cluster",
            ))
        }
    };

    if let Ok(guild_id) = std::env::var("DISCORD_GUILD_ID") {
        let guild_id = guild_id
            .parse::<std::num::NonZeroU64>()
            .map_err(|_| Error::other("DISCORD_GUILD_ID phải là ID của server thử nghiệm"))?;
        bot = bot.guild_sync(GuildId::new(guild_id.get()));
    }

    setup(&mut bot).await?;
    bot.run(env("DISCORD_TOKEN")?).await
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
    #[param(describe = "The fruit", choices = [("Apple", "apple"), ("Banana", "banana")])]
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

#[r#loop(seconds = 60, before_loop = before_background, after_loop = after_background, error = background_error)]
async fn demo_background_task(_state: Arc<BotState>) -> Result<()> {
    Ok(())
}

/// Unified response builder demo: content + embed + view in one call.
#[hybrid(description = "Unified response builder demo")]
async fn response_demo(ctx: Context) -> Result<()> {
    ctx.response()
        .content("Pick a topic:")
        .embed(Embed::new().title("Help").description("Choose below."))
        .view(HelpPanel)
        .send()
        .await?;
    Ok(())
}

async fn setup(bot: &mut Bot) -> Result<()> {
    let task = demo_background_task()?;
    task.change_interval(std::time::Duration::from_secs(90))?;
    bot.add_task(task)?;
    bot.add_task(daily_demo()?)?;
    bot.add_context_menu(user_info())?;
    bot.add_context_menu(message_info())?;
    for command in [
        ping(),
        add(),
        say(),
        format_line(),
        number_list(),
        display(),
        info(),
        daily(),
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
        react(),
        response_demo(),
    ] {
        bot.add_command(command).await?;
    }
    for command in [
        daily_slash(),
        report(),
        feedback(),
        echo(),
        pick(),
        hello(),
        choose_fruit(),
        heavy(),
        panel_v2(),
        response_demo_slash(),
    ] {
        bot.add_slash(command)?;
    }

    let mut demo = discord::app_commands::SlashCommandGroup::new("demo", "Slash group demo")
        .name_localized("vi", "nhom-demo")
        .description_localized("vi", "Nhóm lệnh demo");
    demo.add_command(demo_ping())?;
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
    assert!(bot.get_prefix_command("lookup lookup-user").await.is_some());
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
/// Kiểm tra bot còn sống không.
#[command]
async fn ping(ctx: Context) -> Result<()> {
    ctx.send("Pong!").await?;
    Ok(())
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
        let cog_prefix = bot
            .get_command("shared limited")
            .await
            .unwrap()
            .cooldown
            .unwrap();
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
        for command in ["format-line", "number-list", "display"] {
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

#[cfg(all(test, feature = "testing"))]
mod mock_context_examples {
    use super::*;
    use discord::testing::{MockContext, RecordedKind};

    #[tokio::test]
    async fn grouped_cog_ping_records_ephemeral_reply() {
        let mock = MockContext::builder().interaction(true).build();
        Lookup.ping(mock.context()).await.unwrap();
        let sent = mock.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].kind, RecordedKind::Ephemeral);
        assert_eq!(sent[0].content.as_deref(), Some("Grouped pong"));
    }

    #[tokio::test]
    async fn panel_v2_records_components_v2_response() {
        let mock = MockContext::builder().interaction(true).build();
        __panel_v2_slash_inner(mock.context()).await.unwrap();
        let sent = mock.sent();
        assert_eq!(sent.len(), 1);
        assert_eq!(sent[0].kind, RecordedKind::ComponentsV2);
    }
}
