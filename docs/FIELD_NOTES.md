# Field notes

Field notes are facts about named things (a host, a service, a repo) that
you have approved. Your agent reads them so it stops rediscovering the same
things, and it can propose new ones. It can never write one: you approve
every fact.

Design: Amendment A27, `docs/amendments/2026-12-02-field-notes.md`.
This feature is a preview.

## What to put in notes

A note has a **target** (a name such as `docker-vm`), a **kind** (`host`,
`service`, `repo`, `api`, `device` or `other`), and facts, each a **key** and
a **value**: `address = 192.0.2.10`. Names use lowercase letters, digits,
`.`, `_` and `-`, up to 64 characters. A value is one line of at most 512
characters.

Good facts: addresses, ports, which user to log in as, where a config
lives. Don't store a credential. A value that holds a stored secret is
refused. Store a handle instead, such as `{{secret:proxmox_token}}`; see
`docs/SECRETS.md`. The agent can propose a handle too: `field_notes.propose`
receives `{{secret:NAME}}` as written, never the value.

    aivyx-pa notes add docker-vm --kind host --description "build host" --ttl-days 30
    aivyx-pa notes set docker-vm address 192.0.2.10
    aivyx-pa notes show docker-vm
    aivyx-pa notes list
    aivyx-pa notes rm docker-vm address
    aivyx-pa notes rm docker-vm

`rm <target>` (a whole target) asks first; `--yes` skips that. `rm <target> <key>` removes the one fact without asking.

## What the agent does

- `field_notes.read` returns the approved facts for one target.
- `field_notes.propose` queues a fact for you. The agent is told only
  "queued", "refreshed" or "refused". It never sees the queue.

It sees a short index of target names and keys in its prompt.

## The queue

    aivyx-pa notes queue
    aivyx-pa notes approve <id>
    aivyx-pa notes approve <id> --value <edited value>
    aivyx-pa notes reject <id>

Each proposal shows the target, key, value, the agent's reason, and whether
it is **cited**.

- **Cited**: the value appears in a recent tool output of that session (the
  last 50 outputs, each up to 64 KiB, after secret scrubbing) as a
  standalone word, not inside a longer word or number.
  Output that is essentially text a model wrote never counts: the
  field-notes tools' own, memory (`memory.*`, `graph.*`), past turns
  (`turn.history`), the agent's workspace, learned skills, reflections,
  roles, team and specialist replies, federation peers' replies, generated
  SVG (`vision.generate_svg`), and the agent's own loop notes, board
  comments, tasks, reminders, schedules, missions, webhooks, file watches,
  budget entries and health checks (`health.check.recent_changes`, which
  reports observed changes, still counts). A value the agent stored and read back is not evidence for it.
- **Uncited**: it doesn't. The agent may have guessed.
- **Flags**: the value or reason looks like a prompt injection, or the
  tool output the value was cited from did ("cited output: … looked like a
  prompt injection") — a value can be planted for the agent to pick up.
- An `evidence` that isn't a tool name is dropped; the proposal still
  queues.

Cited does not mean true, and uncited does not mean false. A cited value can
come from output an attacker wrote, such as a web page or a file. Read the
value and judge it yourself.

If the agent proposes a fact's current value again and it is cited, the
fact's check date is refreshed without asking you. This is best effort: the
agent could still echo a value through a tool it controls (a shell `echo`,
a file it wrote). Model-written output is excluded as above, and every
refresh is in the audit log as `field_note_proposed` with
`outcome = "refreshed"`. A value cited only from output that looked like a
prompt injection never refreshes; it queues flagged for you instead.

If the agent proposes a new value for a fact that already has a proposal
waiting, the new one replaces it with a **new id**, so you always approve
what you saw. Approving or rejecting the old id says "proposal N is not in
the queue (it doesn't exist, was replaced by a newer proposal for the same
fact, or was already reviewed)" (the CLI exits non-zero; Studio reloads the
queue).

### Conflicts

If the fact changed, or was removed, after the proposal was queued,
`approve` is refused. Look at the current value first. If you still want the
proposal, run `approve <id> --force` (the CLI asks `[y/N]`; `--yes` answers
for you; declining, or no terminal to ask, leaves it queued and exits
non-zero). Studio shows "Approve anyway".

## Expiry

A fact expires after 90 days, or after the target's own `--ttl-days`
(1 to 3650 days; anything else is refused). An
expired fact is still shown to the agent, marked STALE, so it knows to
check it.

    aivyx-pa notes expiry docker-vm address --days 365
    aivyx-pa notes expiry docker-vm address --never

## Studio

Open **Field notes** in the Studio sidebar. It has the same actions: the
queue with cited and flag marks, facts and targets, expiry, and import and
export. The import preview shows the facts it adds and changes, and each
new target with its kind, description and TTL, before you apply it.

## Export and import (aivyx-coder)

    aivyx-pa notes export --target docker-vm > notes.toml
    aivyx-pa notes import notes.toml

The same file format moves notes to and from aivyx-coder. Import shows the
added facts, the changed facts and the new targets, then asks (`--yes`
skips; declining imports nothing and exits non-zero). It never changes an existing target's kind, description or TTL.
Imported facts keep the check and expiry dates they were exported with.

## Where it works

Main chat, the autonomous loop, standing agents and board work run by pa
itself, and voice. These are the sessions wired for secrets.

The local REPL (`aivyx-pa` with no arguments) has both tools but no index
and no citations: the agent can read notes there, and anything it proposes
queues uncited.

Not available:

- federation peers: no index, and both tools refuse;
- spawned aivyx-coder workers: pa starts them with
  `AIVYX_CODER_NO_FIELD_NOTES=1`, so they load no notes;
- channel sessions not wired for secrets (Telegram, Discord, Matrix,
  Signal, Proton, Slack) and remote adapters.
  Their scopes are Trusted-only, so a semi-trusted channel can't use the
  tools.

Team specialists get the tools only if their role's tool allowlist names
`field_notes.read` or `field_notes.propose`.

**Who can approve.** "Only the operator approves" holds while nothing the
model drives can reach the daemon socket, which is the operator boundary.
That is the Linux default: the confined shell can't open a Unix socket. It
does not hold on macOS (the shell is unconfined), with `[sandbox]
allow_unix_sockets = true`, with `[studio] insecure_no_auth = true`, or
through an MCP stdio server or a `[[tool_process]]` without a sandbox
wrapper that can run commands (both run unconfined). pa also sets
`AIVYX_CODER_NO_FIELD_NOTES=1` in every process it starts for the model,
the loop gate included (a guard against a naive `aivyx-coder notes
approve`, not a boundary; an operator sandbox wrapper that clears the
environment, such as `bwrap --clearenv`, drops it). An operator token for operator-only IPC operations is
planned; see `docs/THREAT_MODEL.md` §5.11.

## Audit

`field_note_proposed`, `field_note_read`, `field_note_approved`,
`field_note_rejected` and `field_note_changed` carry the target and key,
never a value. A name that isn't valid is recorded as `<invalid>`.
`field_note_proposed` also records the outcome (queued, refreshed or
refused) and the cited and flagged marks the queued proposal carries.

If writing the audit event fails after one of your notes operations
succeeded, the operation stands and the failure is only logged to stderr,
the same as for secrets.

Storage is the encrypted `KeyDomain::FieldNotes` domain. A corrupt store is
an error; it is never replaced by an empty one.
