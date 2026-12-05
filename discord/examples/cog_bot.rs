//! Organize prefix and slash commands into two independently registered cogs.
//! Set DISCORD_TOKEN and enable Message Content Intent in the Developer Portal.
//! Run with `cargo run -p discord --example cog_bot`.

use discord::prelude::*;

struct Utility;

#[cog]
impl Utility {
    #[command]
    async fn ping(&self, ctx: Context) -> Result<()> {
        ctx.send("Pong from Utility!").await?;
        Ok(())
    }
}

struct Information;

#[cog]
impl Information {
    #[slash(description = "Describe this example bot")]
    async fn about(&self, ctx: Context) -> Result<()> {
        ctx.send("Two cogs, one DiscordRust bot.").await?;
        Ok(())
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let mut bot = Bot::new("!");
    bot.add_cog(Utility).await?;
    bot.add_cog(Information).await?;
    bot.run(env("DISCORD_TOKEN")?).await
}
