# Payload contracts (Part 15)

Each `*.input.json` sits next to its independently specified `*.expected.json`.
Four in-crate `parity_fixture_*` tests build real framework requests from the
inputs and compare complete JSON values, with no normalization or tolerance.
Object key order is irrelevant; array order, values, optional fields and defaults
are compared exactly. Expected files are not generated from the Rust test output.

These synthetic cases pin the behavior checked in the earlier payload tests
and Serenity 0.12.5's builders against Discord's documented request structures:

- [Slash commands](https://docs.discord.com/developers/interactions/application-commands):
  nested subcommand group, required string choice, global contexts/install types.
- [Embeds](https://docs.discord.com/developers/resources/message#embed-object):
  rich type, color, ordered fields and footer; `!parity-embed` mirrors this input.
- [Polls](https://docs.discord.com/developers/resources/poll): whole-hour duration,
  question, answers and multiselect; uses the same builder as `Context::send_poll`.
- [Webhooks](https://docs.discord.com/developers/resources/webhook#execute-webhook):
  thread query outside the body, file metadata/data outside JSON, token exclusion.

The fixtures also pin existing serializer defaults (for example null poll
layout/emoji fields and empty command option arrays); they do not assert that
Python and Rust emit byte-identical JSON. The webhook envelope exposes the
pre-execution attachment placeholder; Serenity assigns multipart indices during
execution. The related request-builder test covers that boundary.

No discord.py process, Discord HTTP request, real credential or real-user capture
is used. This is a payload contract suite, not full behavioral parity or evidence
of live Discord acceptance. The separate `../poll-results.json` response fixture
covers nonsequential answer IDs, omitted zero counts, and emoji-only media.
