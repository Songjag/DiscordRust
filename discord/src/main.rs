//! Ví dụ bot — sử dụng API discord.py-style theo DESIGN.md
//!
//! Chạy: `DISCORD_TOKEN=... [GUILD_ID=...] cargo run -p discord --bin discord_bot`

use discord::prelude::*;

// ─────────────────────────────────────────────────────────────────────────────
// Prefix commands — giống discord.py @bot.command()
// ─────────────────────────────────────────────────────────────────────────────

/// Ping bot
#[command]
async fn ping(ctx: Context) -> Result<()> {
    ctx.send("🏓 Pong!").await
}

/// Say hello to someone
#[command(description = "Say hello to someone")]
async fn hello(ctx: Context, name: String) -> Result<()> {
    ctx.send(format!("👋 Hello, **{name}**!")).await
}

/// Add two numbers
#[command(name = "add", description = "Add two numbers", aliases = ["sum", "+"])]
async fn add_numbers(ctx: Context, a: i64, b: i64) -> Result<()> {
    ctx.send(format!("➕ {a} + {b} = **{}**", a + b)).await
}

// ─────────────────────────────────────────────────────────────────────────────
// Slash commands — giống discord.py @bot.tree.command()
// ─────────────────────────────────────────────────────────────────────────────

/// Ping the bot via slash
#[slash(description = "Ping the bot")]
async fn slash_ping(ctx: Context) -> Result<()> {
    ctx.send("🏓 Pong!").await
}

/// Show your user info
#[slash(description = "Show your user info", guild_only)]
async fn whoami(ctx: Context) -> Result<()> {
    let user = ctx.author();
    ctx.send(format!("👤 **{}** (ID: `{}`)", user.name, user.id))
        .await
}

// ─────────────────────────────────────────────────────────────────────────────
// Cog — giống discord.py commands.Cog
// ─────────────────────────────────────────────────────────────────────────────

#[cog]
#[derive(Clone)]
struct UtilityCog;

#[cog]
impl UtilityCog {
    /// Ping from Utility cog
    #[command(description = "Ping from Utility cog")]
    async fn cog_ping(&self, ctx: Context) -> Result<()> {
        ctx.send("🏓 Pong from UtilityCog!").await
    }

    /// Greeting
    #[command(name = "hi", description = "Greeting", aliases = ["hey"])]
    async fn greet(&self, ctx: Context) -> Result<()> {
        ctx.send(format!("👋 Hey {}!", ctx.author().name)).await
    }
}

#[cog]
#[derive(Clone)]
struct AdminCog;

#[cog]
impl AdminCog {
    /// Echo a message back
    #[command(description = "Echo a message back")]
    async fn echo(&self, ctx: Context) -> Result<()> {
        if ctx.args().is_empty() {
            ctx.reply("❌ Cú pháp: `!echo <message>`").await
        } else {
            ctx.send(ctx.args()).await
        }
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// Setup
// ─────────────────────────────────────────────────────────────────────────────

#[setup]
async fn setup(bot: &mut Bot) -> Result<()> {
    // Prefix commands
    bot.add_command(ping()).await?;
    bot.add_command(hello()).await?;
    bot.add_command(add_numbers()).await?;
    // Slash commands
    bot.add_slash(slash_ping())?;
    bot.add_slash(whoami())?;
    // Cogs
    bot.add_cog(UtilityCog).await?;
    bot.add_cog(AdminCog).await?;
    Ok(())
}

// ─────────────────────────────────────────────────────────────────────────────
// main
// ─────────────────────────────────────────────────────────────────────────────

#[tokio::main]
async fn main() -> Result<()> {
    let mut bot = Bot::new("!");
    // Khi dev: đặt GUILD_ID để slash command hiện ngay trong server test
    // (sync toàn cục có thể mất tới 1 giờ).
    if let Ok(id) = std::env::var("GUILD_ID") {
        let id: u64 = id
            .trim()
            .parse()
            .map_err(|_| Error::other(format!("GUILD_ID không hợp lệ: {id}")))?;
        bot = bot.guild_sync(GuildId::new(id));
    }
    setup(&mut bot).await?;
    println!("🤖 Bot đang chạy... prefix='!'");
    bot.run(env("DISCORD_TOKEN")?).await
}
