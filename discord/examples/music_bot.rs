//! Basic Songbird voice bot: `!join`, `!play`, and `!leave`.
//! Set DISCORD_TOKEN and DISCORD_AUDIO_FILE to an operator-selected local audio file.
//! Enable Message Content Intent and grant the bot Connect and Speak permissions.
//! Join a voice channel, then run `cargo run -p discord --example music_bot`.

use discord::prelude::*;

#[command]
async fn join(ctx: Context) -> Result<()> {
    ctx.join_voice().await?;
    ctx.send("Joined your voice channel.").await?;
    Ok(())
}

#[command]
async fn play(ctx: Context) -> Result<()> {
    let path = env("DISCORD_AUDIO_FILE")?;
    let call = ctx.join_voice().await?;
    call.play_file(path).await?;
    ctx.send("Playback requested.").await?;
    Ok(())
}

#[command]
async fn leave(ctx: Context) -> Result<()> {
    ctx.leave_voice().await?;
    ctx.send("Left voice and cleared playback.").await?;
    Ok(())
}

#[tokio::main]
async fn main() -> Result<()> {
    let bot = Bot::new("!").voice(true);
    bot.add_command(join()).await?;
    bot.add_command(play()).await?;
    bot.add_command(leave()).await?;
    bot.run(env("DISCORD_TOKEN")?).await
}
