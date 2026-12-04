//! Maintenance tool: delete application commands without opening a
//! gateway connection. Destructive — nothing runs unless you invoke
//! this example explicitly.
//!
//! `DISCORD_TOKEN` must be set in the environment.
//!
//! ```text
//! cargo run --example clear_commands -- global          # global scope only
//! cargo run --example clear_commands -- guild <GUILD_ID> # one guild only
//! cargo run --example clear_commands -- all              # global + GUILD_ID env guild
//! ```
//!
//! Guilds the bot merely sits in are never touched.

use discord::app_commands::{CommandScope, CommandTree};
use discord::http::Http;
use discord::prelude::*;

fn parse_guild(raw: &str) -> Result<GuildId> {
    raw.trim()
        .parse::<std::num::NonZeroU64>()
        .map(|id| GuildId::new(id.get()))
        .map_err(|_| Error::other("guild id must be a nonzero numeric Discord guild ID"))
}

#[tokio::main]
async fn main() -> Result<()> {
    let token = std::env::var("DISCORD_TOKEN")
        .map_err(|_| Error::other("DISCORD_TOKEN must be set in the environment"))?;
    let http = Http::from_token(&token);
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("global") => {
            CommandTree::clear_commands(&http, CommandScope::Global).await?;
            println!("Cleared the global scope.");
        }
        Some("guild") => {
            let guild = parse_guild(args.get(1).map_or("", String::as_str))?;
            CommandTree::clear_commands(&http, CommandScope::Guild(guild)).await?;
            println!("Cleared guild {guild}.");
        }
        Some("all") => {
            let guild_sync = match std::env::var("GUILD_ID") {
                Ok(raw) => Some(parse_guild(&raw)?),
                Err(_) => None,
            };
            let cleared = CommandTree::clear_all(&http, guild_sync).await?;
            println!("Cleared scopes: {cleared:?}");
        }
        _ => {
            eprintln!(
                "usage: clear_commands <global|guild <GUILD_ID>|all> \
                 (DISCORD_TOKEN must be set; `all` also reads GUILD_ID)"
            );
            std::process::exit(2);
        }
    }
    Ok(())
}
