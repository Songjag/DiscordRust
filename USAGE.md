# DiscordRust — User Guide

This guide describes the currently implemented API. Examples are based on
`discord/examples/full_bot.rs`; they have not necessarily been verified live
against Discord.

## 1. Initialize a bot

```rust
use discord::prelude::*;

#[command]
async fn ping(ctx: Context) -> Result<()> {
    ctx.send("Pong!").await?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut bot = Bot::new("!")
        .prefixes(["!", "?"])
        .mention_prefix(true);
    bot.add_command(ping()).await?;
    bot.run(std::env::var("DISCORD_TOKEN")?).await
}
```

The command macro generates a constructor: `ping()` returns a `Command`; it
does not register itself. Prefix commands require the privileged
`MESSAGE_CONTENT` intent. Enable it in the Discord Developer Portal as well as
in the bot's intents.

If no command or group named `help` is registered, `run(token)` installs the
default prefix help command. Slash commands sync globally unless a guild sync
target is configured. For a development guild, configure `guild_sync(id)`.

## 2. Prefix commands and argument conversion

```rust
#[command(aliases = ["sum", "+"])]
async fn add(ctx: Context, a: i64, b: i64) -> Result<()> {
    let sum = a.checked_add(b)
        .ok_or_else(|| Error::other("Sum is too large"))?;
    ctx.reply(format!("{sum}")).await?;
    Ok(())
}
```

Register it with `bot.add_command(add()).await?`. Common converters include
strings, numbers, booleans, IDs and mentions, members, channels, roles, colors,
durations, custom emoji, and messages. `Option<T>` is `None` only when the
argument is absent; invalid supplied values produce conversion errors.

- `#[rest] text: String` captures the remaining input and must be last.
- `Vec<T>` greedily converts tokens until the first invalid one.
- `#[derive(Flags)]` supports named command flags.
- `#[derive(Choices)]` converts a unit enum for prefix commands.
- `#[param(choices = [...])]` configures static choices for slash parameters.

Entity-by-name conversion can be ambiguous. Prefer IDs or mentions for exact
identification. Member lookup may use REST and requires suitable intents and
permissions; entity converters are not supported in DMs.

## 3. Slash and hybrid commands

```rust
#[slash(description = "Show bot status")]
async fn status(ctx: Context) -> Result<()> {
    ctx.respond("Bot is online.").await
}

#[hybrid(cooldown = "1/day, per = user")]
async fn daily(ctx: Context) -> Result<()> {
    ctx.send("Daily reward").await?;
    Ok(())
}
```

Register slash commands with `bot.add_slash(status())?`. A hybrid macro
generates a prefix command and a slash command; register both with the Bot's
`add_command` and `add_slash` APIs to share cooldown state. Typed slash
parameters support common scalar and resolved Discord entity types. Optional
parameters use `Option<T>`; wrong-typed or unresolved values are errors.

Use `#[param(describe = "...", rename = "...", min = ..., max = ...)]` for
option metadata, and `#[autocomplete = provider]` for dynamic suggestions.
Autocomplete providers should return quickly enough for Discord's response
deadline and should check permissions themselves if suggestions contain
restricted data.

## 4. Groups, checks, cooldowns, hooks, and cogs

Prefix groups are registered explicitly with `CommandGroup`; slash groups use
`SlashCommandGroup` and contain slash subcommands. The current slash group
implementation supports one group level.

Built-in prefix checks include `owner_only()`, `guild_only()`, `dm_only()`,
and `has_permission(...)`. Cooldowns support user, channel, guild, and global
buckets. Checks and before hooks run before a cooldown is consumed; a callback
error does not refund a consumed use.

Bot-level hooks can be installed with `bot_check`, `before_invoke`,
`after_invoke`, and `on_error`. Cogs can group commands, checks, hooks, and
listeners around shared state. Register a cog with `bot.add_cog(...)`.

## 5. Events and interactions

Gateway event handlers receive `EventContext`, not the command `Context`.
Register the main handler with `event_handler(...)` and additional handlers
with `add_listener(...)`. The framework forwards typed events and also offers
a raw-event hook.

Views provide buttons and select menus; modals are opened from a slash command
or an eligible component interaction. Persistent views need to be registered
on every startup and persist their component identifiers, not arbitrary Rust
state. Context menus can target users or messages.

For interactions, `respond` sends the initial response (ephemerally where
supported), `defer` acknowledges work before a later response, and
`defer_update` acknowledges a component update.

## 6. Voice and background tasks

Voice is opt-in: configure the bot with `.voice(true)`. The framework then
initializes Songbird and enables the voice-state intent. Join the invoking
user's voice channel with `ctx.join_voice().await?`; voice operations require
the gateway to be ready and appropriate bot permissions.

Background tasks can be declared with `#[r#loop(seconds = 60)]`,
`#[r#loop(minutes = 5)]`, or `#[r#loop(hours = 1)]` and registered using
`bot.add_task(...)`. Loops start after the gateway becomes ready. `stop()`
waits for the active callback to finish; `cancel()` cancels the waiting
callback. Task failures and lifecycle hooks can be handled through the
attributes described in the implementation.

## 7. Syncing and clearing application commands

`CommandTree` provides explicit sync and clear operations. Clearing is never
performed automatically; use `CommandTree::sync_all(...)`,
`CommandTree::clear_commands(...)`, or `CommandTree::clear_all(...)` from a
maintenance command or tool.

## 8. Verify locally

From the workspace root:

```sh
cargo check --all-targets
cargo test
cargo test --all-targets
cargo clippy --all-targets -- -D warnings
```

These checks do not prove that Discord accepts a payload or that a live bot has
the necessary intents and permissions. Keep tokens in environment variables
or a local `.env` file; never commit them.

For an additional example, see
[`discord/examples/full_bot.rs`](discord/examples/full_bot.rs).
