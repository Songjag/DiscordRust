# DiscordRust

<div align="center">

<img src="https://capsule-render.vercel.app/api?type=waving&color=7C3AED&height=180&section=header&text=DiscordRust&fontSize=58&fontColor=ffffff&animation=fadeIn&desc=A%20Discord%20bot%20framework%20for%20Rust,%20with%20discord.py%27s%20ergonomics&descSize=16&descAlignY=62" alt="DiscordRust" />

**Write Discord bots in Rust the way you write them in discord.py — short, readable, attribute-driven.**

![Version](https://img.shields.io/badge/version-0.1.0--pre-7C3AED)
![Rust](https://img.shields.io/badge/Rust-1.89%2B%20(edition%202021)-000000?logo=rust&logoColor=white)
![serenity](https://img.shields.io/badge/serenity-0.12.5-5865F2)
![Tests](https://img.shields.io/badge/tests-263%20passing-57F287)
![License](https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue)

[Features](#-features) · [Installation](#-installation) · [Quick start](#-quick-start) · [Project structure](#-project-structure) · [Documentation](#-documentation)

</div>

---

## ✨ About

**DiscordRust** is a Discord bot framework for Rust built on top of [serenity](https://github.com/serenity-rs/serenity), designed around one idea: **the brevity of discord.py, with the safety of Rust.**

No builder soup, no boilerplate registration code. You declare commands with attributes, the framework wires everything up — parsing, checks, cooldowns, syncing — and your handler just does its job:

```rust
use discord::prelude::*;

#[command]
async fn ping(ctx: Context) -> Result<()> {
    ctx.send("Pong!").await?;
    Ok(())
}
```

The public API uses framework-owned types (`Embed`, `Color`, option builders) instead of raw serenity builders, so day-to-day bot code never has to fight the underlying library.

> **Status:** pre-release. v0.1.0 is in preparation — the public API is frozen for v0.1.0; only bug fixes are planned before release. Not on crates.io yet; see [Installation](#-installation) for how to use it today.

## 🚀 Features

**Commands**
- Prefix, slash and **hybrid** commands from a single attribute: `#[command]`, `#[slash]`, `#[hybrid]`
- Cogs, command groups and subcommands, context menus (user & message)
- Checks, `before_invoke` / `after_invoke` hooks, global bot checks, centralized `on_error`
- Cooldowns and **max-concurrency** limits with discord.py semantics (per user / guild / channel / global, `wait` support, shared between both halves of a hybrid command)
- Dynamic prefixes, mention prefix, per-guild prefixes
- Nested slash groups, dynamic localization (Translator), paginator with paged help, general event waiters
- `default_member_permissions` picker visibility, did-you-mean suggestions for unknown commands

**Interactions & UI**
- Buttons, select menus, views and modals with a stateful, discord.py-like API
- Components V2 layouts as interaction responses, plus a unified `ctx.response()` builder (content / embeds / view / V2 / ephemeral / files)
- Full localization: command names, descriptions and even **choice names** per locale
- Typed slash parameters, including enum parameters via `#[param(choices = [...])]`

**Events**
- 78 gateway events plus a raw-event hook, exposed as async handlers

**Voice**
- Join/leave, playback with a music queue, powered by songbird with DAVE support

**Guild management**
- Roles, channels, categories and **AutoMod** rules (create / edit / delete)
- Context helpers: audit logs, invites, pins, typing indicators, stage channels, soundboard, forum posts, bulk ban, prune

**Scaling & sync**
- Sharding: automatic or fixed shard counts, per-guild shard routing
- Slash command sync control: guild or global scope, clear-then-sync, plus APIs to clear stale registrations
- Per-shard latency (`ctx.latency()`, `ctx.shard_id()`), graceful Ctrl-C/SIGTERM shutdown with cog `on_unload` hooks
- English-default framework messages (configurable, Vietnamese preset included) and an offline `MockContext` behind the `testing` feature

## 📦 Installation

DiscordRust is **not on crates.io yet** (minimum Rust version: **1.89**). Use it straight from GitHub:

```toml
[dependencies]
discord = { git = "https://github.com/Songjag/DiscordRust" }
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
dotenvy = "0.15"
```

Or from a local copy — the two library folders must stay **side by side with their original names** (`discord` next to `discord_macros`), because the library references the macro crate by relative path:

```toml
[dependencies]
discord = { path = "path/to/discord" }
```

> **Why two crates?** Rust requires procedural macros to live in their own crate. `discord_macros` is an internal detail: `discord` depends on it and re-exports the macros, so **you only ever depend on `discord`**.

## ⚡ Quick start

```rust
use discord::prelude::*;

#[tokio::main]
async fn main() -> Result<()> {
    dotenvy::dotenv().ok();
    let token = std::env::var("DISCORD_TOKEN").expect("Missing DISCORD_TOKEN");

    let bot = Bot::new("!").intents(
        Intents::GUILDS
            | Intents::GUILD_MESSAGES
            | Intents::DIRECT_MESSAGES
            | Intents::MESSAGE_CONTENT,
    );
    bot.add_command(ping()).await?;
    bot.run(token).await
}

#[command]
async fn ping(ctx: Context) -> Result<()> {
    let started = std::time::Instant::now();
    ctx.trigger_typing().await?;
    let ms = started.elapsed().as_millis();

    let embed = Embed::new()
        .title("Ping")
        .description(format!("`{ms} ms`"))
        .color(if ms < 1000 { Color::GREEN } else { Color::RED })
        .footer("Ping server")
        .now();
    ctx.send(embed).await?;
    Ok(())
}
```

Put your token in a `.env` file (`DISCORD_TOKEN=...`), enable the **Message Content Intent** in the Discord Developer Portal, and `cargo run`. Type `!ping` in your server — done.

More complete examples live in the repo:

| Example | What it shows |
| --- | --- |
| [`discord/examples/basic_bot.rs`](discord/examples/basic_bot.rs) | Minimal prefix and slash ping bot |
| [`discord/examples/cog_bot.rs`](discord/examples/cog_bot.rs) | Two cogs organizing prefix and slash commands |
| [`discord/examples/music_bot.rs`](discord/examples/music_bot.rs) | Join, play an operator-selected local audio file, and leave |
| [`discord/examples/full_bot.rs`](discord/examples/full_bot.rs) | A full-featured bot in one file |
| [`discord/examples/clear_commands.rs`](discord/examples/clear_commands.rs) | Clearing stale slash commands without starting the gateway |
| [`dcr/test/`](dcr/test/) | The comprehensive test bot exercising the whole framework |

## 🗂 Project structure

```
DiscordRust/
├── discord/                 # The library — the only crate users depend on
│   ├── src/
│   │   ├── app_commands/    # Slash commands & interaction handling
│   │   ├── client/          # The Bot builder and dispatchers
│   │   ├── ext/commands/    # Prefix commands, cogs, checks, cooldowns,
│   │   │                    # max-concurrency, context helpers
│   │   ├── gateway/         # Event forwarding (78 gateway events plus a raw-event hook)
│   │   ├── http/            # HTTP client wrapper
│   │   ├── interaction/     # Interaction plumbing
│   │   ├── model/           # Framework-owned types: Embed, Color, …
│   │   ├── ui/              # Views, buttons, select menus, modals
│   │   ├── voice.rs         # Voice & music (songbird)
│   │   └── prelude.rs       # Everything a bot needs, one glob import away
│   └── examples/            # basic_bot, cog_bot, music_bot, full_bot, clear_commands
├── discord_macros/          # Proc macros: #[command], #[slash],
│                            # #[hybrid], #[cog], #[param], …
├── dcr/test/                # Demo / test bot (detached workspace)
├── docs/                    # Design notes & documentation site sources
└── USAGE.md                 # The full user guide
```

## 📖 Documentation

- **[USAGE.md](USAGE.md)** — a practical guide to commands, checks, interactions, voice, and local verification.
- **Examples** — see the table above for the full bot example.

## 🛣 Status & roadmap

- ✅ Core command system (prefix / slash / hybrid), cogs, checks, cooldowns, max-concurrency
- ✅ UI components, modals, localization, events, voice, guild admin, sharding
- 🔄 **v0.1.0 release readiness** — Parts 15–16 landed (parity + polish); remaining: live acceptance, license-text confirmation, crates.io decision
- 📌 After v0.1.0: new features driven by real issues from users

## 🤝 Contributing

Issues and pull requests are welcome. If you plan a larger change, open an issue first so we can agree on the design — the project values a small, coherent API over feature count.

## 🙏 Credits

Built on the shoulders of:

- [serenity](https://github.com/serenity-rs/serenity) — the Discord API library underneath
- [songbird](https://github.com/serenity-rs/songbird) — voice support
- [discord.py](https://github.com/Rapptz/discord.py) — the ergonomics that inspired this framework

## 📄 License

The package metadata currently declares either of

- Apache License, Version 2.0
- MIT license

at your option. License texts are pending maintainer confirmation before publication.

---

<div align="center">

<img src="https://capsule-render.vercel.app/api?type=waving&color=7C3AED&height=110&section=footer" alt="" />

Made with 🦀 by [Songjag](https://github.com/Songjag)

</div>
