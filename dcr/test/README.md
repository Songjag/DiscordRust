# DiscordRust test bot

A small runnable bot in `dcr/test` that exercises the framework end to end.
Everything goes through DiscordRust itself — prefix and slash commands with
real callbacks, a stateful view, a modal form, and voice via Songbird. There
is no raw Serenity interaction handling and no direct Serenity dependency.

## What it demonstrates

- Prefix commands: `!ping`, `!embed`, `!help`, `!ask`, `!sendfile`, `!react`,
  `!poll`, and `!setgame <name>`.
- Voice: `!join`, `!leave`, `!play <file>`, `!queue`, `!skip`, `!pause`,
  `!resume`, and `!stop`. Join a voice channel first. Run this demo only in a
  private test server with trusted testers: `!play` takes a path on the bot's
  host, not on the Discord user's device.
- Slash commands, written directly with `#[slash]` (no wrapper macros) and
  answered by their own callbacks:
  - `/ping` — normal response.
  - `/embed` — rich embed response.
  - `/panel` — a framework view: counter button that edits the message in
    place, a button that opens the feedback modal, and a color select menu
    that answers ephemerally. The counter lives in the view's own state.
  - `/modal` — opens the feedback modal directly.
  - `/private` — ephemeral initial response.
  - `/defer` — deferred response followed by an ephemeral follow-up.
- The feedback modal (`name` + `feedback` fields) is shared between `/modal`
  and the panel button; its submit handler replies with an ephemeral summary.

## Run it

```bash
cd dcr/test
# Create .env with DISCORD_TOKEN (and optionally GUILD_ID), or export them.
cargo run
```

`DISCORD_TOKEN` is required. Never commit a real token. `GUILD_ID` must be a
numeric guild ID; when present, the framework replaces that guild's
application command list on ready, so changes appear instantly. Without it,
the global command list is replaced, which Discord may cache for up to an
hour.

The manifest uses a local path:

```toml
discord = { path = "../../discord" }
```

When copying this directory elsewhere, preserve that relative layout or
update the path; the copied tree also needs the sibling `discord_macros`
crate, because `discord` depends on it.

## Discord setup

Create a bot application in the Discord Developer Portal and invite it with
scopes:

- `bot`
- `applications.commands`

The bot needs permission to send messages, embed links, and — for `!join` —
Connect to voice channels. The gateway intents used are `GUILDS`,
`GUILD_MESSAGES`, and `MESSAGE_CONTENT` (voice states are added automatically
by `.voice(true)`). Enable the **Message Content Intent** under the bot's
privileged gateway intents, because prefix commands need message content.

## Manual checklist

1. Start with `GUILD_ID` set and wait for the "Logged in as ..." ready log.
2. Run `!ping`, `!embed`, and `!help` in a guild channel.
3. Run `/ping` and `/embed` and confirm their replies — the commands must
   appear under exactly these names (not `/slash-ping` etc.).
4. Run `/panel`. Click **Increment counter** more than once; the message
   should update in place. Choose a color; the answer should be ephemeral.
5. Click **Open feedback modal**, submit both fields, and check the
   ephemeral summary.
6. Run `/modal` to open the same modal directly from a slash command.
7. Run `/private` and confirm only the invoker can see it.
8. Run `/defer` and observe the follow-up after a short delay.
9. Join a voice channel, run `!join`, and confirm the bot appears in the
   channel; run `!leave` and confirm it disconnects. Running `!join` while
   not in a voice channel should produce a friendly error message.
10. Remove `GUILD_ID` only after the guild-scoped version works; global sync
    is eventually consistent.

## Connection test commands

These probes are intentionally small; each successful response isolates one
part of the connection. They do not perform a stress test.

Default startup keeps **10 top-level application commands**. Prefix probes
are always registered. To enable `/conninfo`, `/restcheck`, `/once`, `/add`
and **Message info** from the previous diagnostic demo, start with:

```bash
DEMO_DIAGNOSTICS=1 cargo run --locked
```

This opt-in registers 15 application commands in total. Use it for the full
manual sequence below; it is not necessary for sharding tests.

### Sharding test

```bash
# From dcr/test; existing token/guild environment is loaded by the bot.
DEMO_SHARDS=2 cargo run --locked
```

`DEMO_SHARDS` must be a positive u32; unset means the original single-shard
startup. Check framework Ready logs for shard 0 and shard 1 and only one
successful command-sync operation per scope/process. Readiness can be staggered
because Discord limits IDENTIFY; wait for both. Verify `!ping`, `/ping`, presence,
`!join` and `!play <trusted-file>`, then Ctrl+C to shut down the process's shards.
A test guild belongs to only one shard; seeing two Ready logs does not prove
commands/voice work on both. Use `shard_for_guild` and test guilds routed to each
shard when available. See [USAGE](../../USAGE.md#sharding-và-cluster-theo-shard)
and the sharding checklist in [FIXES](../../FIXES.md) for cluster limitations.
No live tests are claimed by the local checks.

| Command | Expected result / what it checks |
| --- | --- |
| `!conninfo` / `/conninfo` | Dispatch path, guild/channel/user IDs. Compare both forms in the same channel. Slash reply is ephemeral; prefix reply is public. |
| `!restcheck` / `/restcheck` | Read-only `GET /users/@me`, bot ID, elapsed HTTP time, and an 8-second timeout. Slash defers first. This is **not** WebSocket heartbeat latency. Uses the framework's HTTP escape hatch because that GET is not wrapped yet. |
| `!reply` | A Discord reply referencing the invoking message. |
| `!once` then `/once` | The same user is rejected by the shared 10-second cooldown. Wait 10 seconds, then retry. Other users have their own bucket. |
| `/add a:7 b:-2` | Returns `7 + -2 = 5`; checks typed integer options, including negative values. Each option is bounded to -1000..1000. |
| `/echo message:hello times:2` | Two lines; optionally attach a file to test attachment option extraction. |
| `/demo ping` | Slash subcommand dispatch. |
| `/pick fruit:ap` | Autocomplete suggests `apple`; choose it and submit. |
| User → Apps → **User info** | User context-menu target extraction. |
| Message → Apps → **Message info** | Ephemeral message ID and attachment count, without copying the message content. |

### Suggested live test sequence

1. Set `GUILD_ID` to a **dedicated test guild**, then `cargo run --locked`.
   Confirm both the login log and a successful application-command sync log.
   A ready/login log alone does not prove sync succeeded.
2. Run `!conninfo`, `/conninfo`, `!restcheck`, `/restcheck`, and `!reply`.
   Repeat them manually after leaving the bot running for several minutes.
3. Try `/add`, `/echo`, `/demo ping`, `/pick`, and both Apps menu actions.
4. Check the shared cooldown with `!once` → `/once`, then retry after 10 seconds.
5. Exercise `/panel`, `/modal`, `/private`, `/defer`, `!sendfile`, `!react`,
   `!poll`, and `!ask` (reply in the same channel within 60 seconds).
6. Exercise voice join/leave, then playback controls with a known local audio
   file. Do not use `!stop` unless clearing the test queue is intended.
7. Stop with Ctrl+C and restart; confirm commands still work. This verifies
   startup again, **not** automatic reconnection after a network outage.

If prefix fails but slash works, check Message Content Intent and channel
permissions. If slash is absent, check the sync log, guild ID and invite scopes.
If REST fails, inspect terminal logs and network access; the bot may be unable
to deliver the failure report if Discord message sending fails too.

### Offline checks (no token or Discord connection needed)

```bash
cargo check --locked --offline --tests
cargo test --locked --offline
cargo clippy --locked --offline --all-targets -- -D warnings
```

These need dependencies already cached (omit `--offline` on the first setup).
The registration test builds the actual bot and checks the diagnostic prefix,
slash, and message-menu registrations without logging in. Passing local tests
is not a guarantee of live gateway/REST/voice stability.

## Current limitations

- Typed slash options, autocomplete, slash groups and context menus are
  demonstrated here, but still require manual testing against Discord.
- The panel view is in-memory; its counter resets when the bot restarts or
  the view times out (120 seconds).
- Voice playback uses files on the host. Actual decoding, voice permissions,
  network behavior and idle disconnect need live verification.
- Sync uses `set_commands`, which replaces all commands in the selected
  scope. Do not run this demo against a scope containing commands you want
  to keep.
- Compile checks make no real Discord connection; running the bot requires
  a token and a configured bot application.
