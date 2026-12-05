# Amendment A27 — Field Notes

**Date:** 2026-12-02
**Phase:** Field notes (preview; aivyx-pa 2.3.0; spec `2026-12-01-field-notes-design.md` in
`aivyx-ecosystem`; crate `aivyx-fieldnotes` v0.1.4, own repo).
**Amends:** **D1** (the turn loop contract): every successful tool output
that a model did not essentially write itself, after secret scrubbing, is
recorded into a per-session citation log, and two
tools read and propose notes. **D7** (encrypted storage): one new key
domain, `KeyDomain::FieldNotes`.
**Leaves unchanged:** D2–D6, the outcome types, and the other amendments.
Adds five audit events. The capability taxonomy grows 103 -> 105 (see the
A27 line in `2026-04-17-capability-taxonomy-growth.md`).

---

## Why

An agent working on a machine, service or repo keeps rediscovering the
same facts (an address, a port, which user owns what). Field notes are
facts about named targets that the **operator** has approved. The model can
read them and can propose a new one. It can never write one.

## D1: tools and the approval rule

- `field_notes.read` (scope `field_notes.read`, Trusted, read-only) returns
  the approved facts for one target.
- `field_notes.propose` (scope `field_notes.propose`, Trusted) queues a
  proposal. The reply says only queued, refreshed or refused. No tool builds
  any operation except `Op::Propose`.
- Approve, reject, set, remove, set expiry, edit targets, import and export
  are operator-only: CLI `aivyx-pa notes ...`, the daemon IPC, Studio.
- Pending proposals are never shown to the model.
- Approving a proposal whose fact changed or was removed after it was queued
  is refused as a conflict. The operator reviews the current value and then
  forces it (`approve --force`, or "Approve anyway" in Studio).

## D1: the citation log

After scrubbing (D1, A26), each **successful** tool output is recorded in a
per-session log: the last 50 outputs, each at most 64 KiB, and at most 32
sessions held. Failed calls are not recorded (an error can echo model
input), nor are the outputs of tools whose output is essentially text a
model wrote (`output_is_model_authored` in `aivyx-core/src/agent.rs`): the
`field_notes.*` tools themselves (a fact read back is not evidence for it),
`memory.*`, `graph.*`, `turn.history`, `workspace.*`, `skills.*`,
`reflection.*`, `role.*`, `team.*` and the team tools (`delegate_task`,
`query_agent`, `send_message`, `read_message`, `decompose_task`,
`synthesize_results`, `verify_output`), `federation.*`,
`vision.generate_svg` (SVG a model wrote), and the stores of items the
model supplied: `loop.*`, `board.*`, `task.*`, `remind.*`, `schedule.*`,
`mission.*`, `webhook.*`, `file_watch.*`, `budget.*` and
`health.check.{add,list,remove}` (`health.check.recent_changes` reports
observed changes and stays citable). A test checks every entry still
names a real tool. Citing those
would let the model store a value, read it back and propose it as cited. A
proposal is **cited** when its value appears in a recent output as
a standalone token: not inside a longer word or number, and with the parts
around `{{secret:NAME}}` handles in order.

Cited does not mean true, and uncited does not mean false. A cited value
can come from attacker-controlled output (a web page, a file). Each recorded
output is scanned for prompt-injection markers, and a proposal cited from
one is flagged (aivyx-fieldnotes 0.1.3). Injection flags are hints. The
operator decides.

A cited re-proposal of a fact's current value refreshes its check date
without approval. This is best effort, not proof the value was re-observed:
the model can still echo a value through a tool it controls (`shell.exec`
running `echo`, `fs.read` of a file it wrote). Model-authored outputs are
excluded as above, and every refresh is audited as `FieldNoteProposed` with
`outcome = "refreshed"`. A citation from output that tripped the injection
scan never refreshes; the proposal queues flagged instead (crate 0.1.4).

A new proposal for a target and key that already has one pending replaces
it under a **new** id, so an approval always binds to what the operator
saw. Approving or rejecting the old id is refused: the operator surfaces say
"proposal N is not in the queue (it doesn't exist, was replaced by a newer
proposal for the same fact, or was already reviewed)", one shared text in
`aivyx-ipc` (the CLI exits non-zero, Studio reloads the queue).

## Expiry

A fact expires after 90 days (`DEFAULT_TTL_DAYS`) or its target's own TTL,
which must be 1 to 3650 days (`MAX_TTL_DAYS`; `Refusal::BadTtl` on a target
upsert and on import of a new target). A stored TTL outside that range is
clamped, and the operator surfaces show the clamped value.
Expired facts are still shown to the model, marked STALE. The operator sets
a fact's expiry with `aivyx-pa notes expiry` (`--days N` or `--never`).

## Secrets

A value, description, target name, key or evidence tool name that the
scrubber would change (it holds a stored secret value) is refused and never
echoed. Store a `{{secret:NAME}}` handle instead.

**Amends A26 dispatch for one tool.** `Tool::keeps_secret_handles()`
(default `false`) lets a tool receive handles unresolved: no binding check,
no substitution, no `SecretUsed`. Only `field_notes.propose` returns `true`:
it stores a handle as written and never sends its input anywhere a value
would be needed. An evidence name that isn't valid is dropped, not refused.

## Limits

Names (targets, keys, evidence): `[a-z0-9][a-z0-9._-]{0,63}`. Value: one
line, at most 512 characters. Reason and description: at most 200
characters. At most 50 pending proposals.

## D7: storage

New key domain `KeyDomain::FieldNotes`. Encrypted storage domains go from
30 to 31. The change is additive. A corrupt store is an error; it is never
replaced by an empty one.

## Surfaces

- IPC: `NotesList`, `NotesOp`, `NotesImportPreview`, `NotesExport`.
  Operator-only (`docs/DAEMON_IPC.md`).
- CLI: `aivyx-pa notes list|show|add|set|rm|expiry|queue|approve|reject|export|import`.
- Studio: a Field notes page.
- System prompt: a field-notes index (target names and keys, never pending
  proposals), added once per turn, never for peers.
- Export/import moves notes to and from aivyx-coder. Import never changes
  an existing target's metadata; imported facts keep their exported check
  and expiry dates.

## Audit events

| Event | When |
|---|---|
| `FieldNoteProposed` | the model proposed (target, key, `outcome` queued, refreshed or refused, `cited`, `flagged` as the queued proposal carries them) |
| `FieldNoteRead` | the model read a target (target) |
| `FieldNoteApproved` | the operator approved (target, key, edited) |
| `FieldNoteRejected` | the operator rejected (target, key) |
| `FieldNoteChanged` | the operator changed the store (op, target, key) |

No event holds a value. A name that is not valid is audited as `<invalid>`.
If appending the audit event fails after an operator's notes operation
succeeded, the operation stands and the failure is only logged to stderr,
as for secrets (A26).

## Who can approve

"Only the operator approves" holds while nothing the model drives can reach
the daemon socket (the operator boundary): the Linux default, where the
confined shell can't open an `AF_UNIX` socket. It does not hold on macOS
(unconfined shell), with `[sandbox] allow_unix_sockets = true`, with
`[studio] insecure_no_auth = true`, or through an MCP stdio server or a
`[[tool_process]]` without a sandbox wrapper that can run commands (both
run unconfined). pa sets `AIVYX_CODER_NO_FIELD_NOTES=1` in every process it
starts for the model (`shell.exec`, `git.*`, the loop gate, tool
processes, MCP stdio servers, aivyx-coder workers), a guard, not a
boundary; an operator sandbox wrapper that clears the environment
(`bwrap --clearenv`) drops it. An operator token for operator-only IPC operations
is planned (`docs/THREAT_MODEL.md` §5.11).

## Where field notes work

The same sessions that are wired for secrets: main chat, the autonomous
loop, standing agents and board work run by pa itself, and voice.

The local REPL gets both tools from the shared tool list but no index and
no citation log: it can read notes, and its proposals queue uncited.

Not available: federation peers (refused, and no index), spawned
aivyx-coder workers (pa sets `AIVYX_CODER_NO_FIELD_NOTES=1` in the worker's
environment, which a caller's extra environment cannot override), and
channel sessions not wired for secrets (Telegram, Discord, Matrix, Signal,
Proton and Slack, and remote adapters). Their scopes are Trusted-only, so a semi-trusted
channel cannot use the tools. Team specialists get the tools only when
their role's tool allowlist names them.
