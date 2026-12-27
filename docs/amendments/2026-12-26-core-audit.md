# Amendment A29 — Stop, Failed Output and Approved Calls

**Date:** 2026-12-26
**Phase:** Core audit fixes (after aivyx-pa 2.6.0).
**Amends:** **D1** (the turn loop contract): what Stop does to calls that have
not started, how a failed call's text reaches the model, and which calls a
rate limit counts. The rate gate's interface. **D5** (trust tiers): what an
`Untrusted` turn is told and may leave behind.
**Leaves unchanged:** the rest of D2–D7, every capability check and its order, the audit
event set, the outcome types, and the rest of the amendments.

---

## Why

An audit of the core (2026-12-26) found that a stopped turn still ran the
file changes waiting in its batch, and that a tool server could put
instructions in an error message without passing the checks its normal output
passes.

## Stop

- A call that has not started when the turn is stopped, or its deadline
  passes, never starts. The model's record says it was not run. It leaves no
  `ToolCall` audit entry, because nothing was done.
- After a stop nobody is asked for approval, and the refusal is forgotten: the
  operator's next message can't approve what they just stopped.
- A running command (`shell.exec`, `git.*`) gets SIGTERM and, 1.5 seconds
  later, SIGKILL, so git can remove its lock files. `git.*` has a limit of ten
  minutes per command, hooks included.

## Triggers in the config file

A `[[schedule]]`, `[[webhook]]` or `[[file_watch]]` entry used to be read once:
later edits and its removal did nothing. The store now keeps what the entry last
said. At start, the fields that changed in the file since then are taken over,
and a trigger whose entry is gone is removed (not when there is no config file
at all). Changes made in the Studio stay until the same field changes in the
file. For a record from an older version nobody can tell where a difference came
from, so it stays and the log says so.

## Pictures in documents

The Studio's page is served with a Content-Security-Policy that lets pictures,
fonts, styles and media come from the Studio only, and allows no frames. A
picture in a document is shown as its address and description, as in replies.
Until now the browser fetched it, which carried data past the egress rules.

## Failed output

The error text of a tool whose output is untrusted is scanned (Picket) and
marked as data (Bulwark), like its normal output. A hit ends the turn for
review. People see the tool's own words without the marking.

## Senders the operator didn't vouch for

An `Untrusted` turn gets no recalled memory, secret names, field notes or
persona refinement, and nothing in it is saved to memory or taught to the
persona. Unless it came from a webhook, whose answer goes to the operator, it
also runs on a fixed prompt without the operator's profile. Until now only the
tools were withheld (D5).

## Approvals and limits

- A call that waited for approval counts once against the rate limits, not
  again when it runs. Steps of a playbook still count one by one.
- Per-turn limits belong to the turn. `RateGate::admit_tool_call` takes the
  turn's id and `begin_turn` is gone: with turns running side by side, one
  starting used to clear the counts of the others.
- If an approved call's output trips Picket, a playbook approved after it in
  the same batch starts tainted (A28).

## What a tool program is told

A tool process starts with an empty environment plus `PATH`, `HOME`, the
instance, the proxy settings and now `TZ`. Two of PA's own programs get more,
and no other program does:

- `aivyx-toolkit` gets the `[access]` egress rules (`EgressPolicy::to_env`), as
  the bundled MCP server does. Its health checks follow them for the page, for
  what its name resolves to and for each redirect.
- The `[applications]` program gets the address of the display. It runs without
  a sandbox and acts only through `app.*` calls, as before.

## The desktop app

- One runs per user, found by a socket in the runtime directory that only knows
  "show yourself". A second start raises the first one's window.
- Whether a Studio is this machine's own, which decides if it gets the local token
  and if the app may start a daemon, comes from the parsed host.
- Only the app's own pages may ask it to open setup or try again. The Studio is a
  web page and can't.

## Voice

The loop is one task that hears typed lines in every phase. The microphone, the
speaker and the terminal are passed in, so all of it is tested without them.
`run_voice_loop` replaces `run_push_to_talk_loop`. A gated action is approved with
the next message, as in the chat apps.

## Settings files with secrets

- An error about a TOML file gives the line, the column, the key and TOML's message
  (`aivyx_instance::toml_problem`), never the line itself or a value of the wrong
  type.
- A tool program closes its settings file to other users when it reads it
  (`aivyx_instance::close_to_others`). It never adds a permission.

## Federation

One chunk may stay unread for 30 seconds; then the link is given up. Both key
files are written through `aivyx_federation::key_file::write_new`: whole or not at
all, never over an existing one. The replay guard still forgets at a restart. That
is accepted: a request travels inside the encrypted link, so only the peer that
made it could send it again.
