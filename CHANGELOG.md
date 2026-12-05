# Changelog

Notable changes are grouped here from the implementation and verification history
in FIXES.md (Đợt 1–9). Version 0.1.0 is being prepared; no release date is set.

## [Unreleased]

### Added

- No changes beyond the 0.1.0 preparation described below.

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
