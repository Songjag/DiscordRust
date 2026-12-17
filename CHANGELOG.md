# Changelog

Notable changes are grouped here from the implementation and verification history
in FIXES.md (Đợt 1–13). Version 0.1.0 is being prepared; no release date is set.
The 0.1.0 entry below summarises Parts 1–16: the discord.py-style command/cog
framework, interactions and Components V2, events, voice, guild administration,
sharding and telemetry, Part 15 parity completion, and Part 16 polish
(grouped-prefix parity, V2 interaction responses with a unified response
builder, English-default framework messages with did-you-mean suggestions,
`default_member_permissions`, a `testing`-feature mock context, and graceful
shutdown). License texts and crates.io publication remain maintainer decisions.

## [Unreleased]

### Added

- Part 16: grouped cogs group the prefix side too (`!prefix show` next to
  `/prefix show`), bare groups list sub-commands, and flat/group name
  collisions are registration errors.
- Part 16: `Context::respond_components_v2` (initial response, edit after
  acknowledgement, prefix fallback) and `Context::edit_response`; plus the
  unified `ctx.response()` builder (content, repeatable embeds, boxed view,
  Components V2, ephemeral, files) with explicit V2 exclusivity errors.
  `ResponseBuilder::view` accepts a Components V2 layout too
  (`IntoView`, mirroring discord.py's `LayoutView`); `view` and
  `components_v2` share one slot, last call wins.
- Part 16: `FrameworkMessages` with English defaults and a Vietnamese
  preset, configurable via `Bot::messages(...)`; unknown prefix commands
  suggest the closest visible name.
- Part 16: `default_member_permissions = "MANAGE_GUILD"` attribute option on
  `#[slash]`, `#[hybrid]` and cog methods, validated at compile time.
- Part 16: `discord::testing::MockContext` behind the off-by-default
  `testing` feature, recording outbound calls for offline handler tests.
- Part 16: graceful shutdown on Ctrl-C/SIGTERM — refuse new invocations,
  close shards/waiters/tasks, run cog `on_unload` hooks; second signal
  forces exit.

- Part 15: four paired payload contract fixtures, ten repaired offline doctests
  (no ignored examples), a matching embed demo, and reconciled parity documentation.
- Part 15: poll result snapshots with unknown/finalized tallies and paginated
  answer voters, including a fixture and `!poll-results` demo.
- Part 15: Unicode emoji prefix converter, permission-aware guild message-ID
  lookup and shared-guild user-name lookup from DMs, with demos.
- Part 15: local Context attachment-size checks using interaction/guild limits,
  bounded buffered reads, and a small/over-limit file demo.
- Part 15: combined author/content/time purge filters with bounded history scans,
  private threads, and demos/tests for the existing tagged forum-post API.
- Part 15: webhook thread/file sending and bot-authenticated create/fetch/edit/
  delete helpers with redacted metadata and `!webhook-thread` demo.
- Part 15: validated voice/external scheduled-event editing, paged subscriber
  lists and optional server counts; `!event-edit` demo.
- Part 15: dynamic Translator maps/JSON catalogs applied at sync to commands,
  nested groups, options, choices and menus, with static priority and missing-key fallback.

- Part 15: nested slash subcommand groups with preserved leaf invocation pipeline;
  installation and interaction context attributes/builders with correct global-only sync.

- Part 15: general typed gateway waiters with synchronous filters, timeout,
  cancellation and shutdown cleanup; `!wait-edit` demo.
- Part 15: reusable Unicode-safe text paginator, owner-restricted navigation and
  view timeout cleanup; default help now uses buttons; `!pages` demo.

- Part 14: fixed-time task lists with IANA time zones (`times`/`timezone`),
  explicit DST handling, schedule previews, and the `!task-times` demo.
- Part 14: `discord::utils` lookup, markdown/mention escaping, snowflake/time
  conversion, timestamp formatting and UTC delay helpers, with `!utils-demo`.
- Part 14: regex-based dynamic component handlers with owned captures and
  deterministic registration priority; Components V2 layout/display builders,
  file attachments and public channel sending; `!dynamic-demo`/`!components-v2`.
- Part 14: owned reader audio sources sharing the guarded file FIFO, source
  inspection, decoded per-speaker PCM receive with SSRC/user mapping and explicit
  unknown identity, and `!stream-demo`/`!receive-demo` commands.
- Part 14: optional per-shard heartbeat measurements and measured-shard average,
  read-only startup session-limit snapshots on Bot/Client/BotState, and the
  `!shard-stats` demo; auto sharding reuses the startup gateway response.

## [0.1.0]

### Added

- Prefix, slash and hybrid commands, typed argument conversion, checks, cooldowns,
  invocation hooks, error handlers, default help and command groups.
- Stateful cogs, lifecycle hooks, cog listeners, grouped slash cogs and detached
  command/cog inspection snapshots.
- Typed slash options, attachments, static choices, custom enum choices,
  localization of commands/options/choices, user and message context menus, and
  String/Integer/Number autocomplete.
- Views, buttons, selects, persistent view registration and modal forms with
  submission routing, timeout cleanup and view handles.
- 78 gateway events plus a raw-event hook, gateway presence controls, event
  waiters, configurable sharding and shard inspection.
- Repeating and daily UTC tasks with lifecycle hooks, retry predicates,
  interval changes, progress inspection, cancellation and shutdown cleanup.
- Token-based webhook helpers, embeds, file uploads, reactions and polls.
- Guild moderation, role/channel/category administration, AutoMod, scheduled
  events, audit logs, invites, pins, typing, stages, soundboard, forum posts,
  bulk bans and prune helpers.
- Songbird voice integration, local audio playback, a per-guild FIFO queue,
  skip/stop/leave, pause/resume and volume controls.
- Minimal basic, cog and music bot examples alongside the full bot and command
  cleanup examples; bilingual usage guides and compiling API examples.
- Complete public API documentation, release metadata, stable-toolchain CI and
  an explicitly recorded minimum Rust version.

### Changed

- Part 16: framework-owned strings and lifecycle/sync logs default to
  English; the previous Vietnamese wording is available as
  `FrameworkMessages::vietnamese()`.
- Command and interaction helpers share the framework's `Context`, error types
  and model/option builders, with documented Serenity and Songbird escape hatches.
- Command-tree synchronization plans guild/global replacements together and
  exposes explicit synchronization and cleanup methods.
- Prefix parsers preserve the raw remainder, support greedy arguments and named
  flags, and report invalid supplied optional arguments instead of discarding them.
- Hybrid commands registered through a bot share cooldown and concurrency state.
- The public API is frozen for 0.1.0 preparation; subsequent changes before the
  release are limited to bug fixes. Crate versions remain 0.1.0.
- Workspace Rust code is formatted consistently, and README/usage examples match
  the current API. Live acceptance and license-text confirmation remain separate
  maintainer steps recorded in FIXES.md.

### Fixed

- Lockfiles use the available pin-project-lite patch instead of a yanked version,
  preserving the framework, Serenity and Songbird versions.
- Attribute token re-lexing keeps command names and metadata intact across
  procedural macro expansion, including hybrid and cog command paths.
- Slash payload validation preserves resolved entities, enforces types/bounds/
  choices, rejects duplicate or unknown options, and routes grouped commands
  without losing hooks, checks or error handling.
- Autocomplete preserves integer and fractional values, filters invalid and
  duplicate choices, and handles malformed payloads and failed providers.
- Cog unload removes only cog-owned registrations after successful cleanup;
  registration failures retain the existing cog state.
- Concurrency permits are enforced by dispatchers and direct invocation, rejected
  calls do not consume cooldowns, queued slash calls can defer, and idle buckets
  are removed.
- Voice End/Error callbacks advance the queue once and cannot discard newer
  tracks after skip, replacement, stop or leave.
- Interaction response state is shared and serialized across context clones;
  a poll immediately after defer completes the original response correctly.
- View stop/wait signaling avoids lost wakeups, and component/modal cleanup
  preserves ownership and submission identity.
- Validation catches malformed entity references, invalid URLs and numeric
  overflow locally; webhook debug/error output redacts credentials.
- Failed command synchronization can retry at a later Ready event; task startup
  is idempotent across Ready events and shards.
- Missing public documentation and stale guide statements are corrected, including
  the duplicate token-free verification heading in each usage guide.
