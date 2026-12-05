//! Minimal bot exposing one ping handler as both `!ping` and `/ping`.
//! Set DISCORD_TOKEN and enable Message Content Intent in the Developer Portal.
//! Run with `cargo run -p discord --example basic_bot`.

use discord::prelude::*;

#[hybrid(description = "Reply with Pong")]
async fn ping(ctx: Context) -> Result<()> {
    ctx.send("Pong!").await?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut bot = Bot::new("!");
    bot.add_command(ping()).await?;
    bot.add_slash(ping_slash())?;
    bot.run(env("DISCORD_TOKEN")?).await
}
