# Amendment A28 — Playbooks

**Date:** 2026-12-21
**Phase:** Playbooks (preview; aivyx-pa 2.5.0; spec `2026-12-03-playbooks-design.md` in
`aivyx-ecosystem`; crate `aivyx-playbooks` from aivyx-blocks v1.2.3, v1.2.4 since 2.5.1).
**Amends:** **D1** (the turn loop contract): an approved `playbook.run`
runs a fixed list of tool calls, each through `run_tool_call` with
operator approval, under **one** approval for the whole run; the run
pauses the turn deadline. Adds four audit events. Amends the A26 dispatch
rule for one more tool (`keeps_secret_handles`).
**Leaves unchanged:** D2–D7 (no new storage domain: playbooks are plain
files), the outcome types, and the other amendments. The capability
taxonomy grows 105 -> 107 (see the A28 line in
`2026-04-17-capability-taxonomy-growth.md`).

---

## Why

A task the agent has done once (write a config, restart a service, check
it came back) normally has to be reasoned through by the model again next
time, and a small local model can get it wrong the second time. A
**playbook** is that task frozen: ordered tool calls, each with a check,
params for what changes between runs, and values passed from step to step
through validated captures. It runs without the model.

## The library

Playbooks are `<name>.toml` files in the instance's playbook directory
(`InstancePaths::playbooks_dir`: `~/.aivyx-pa/playbooks/` for the default
instance, `~/.aivyx-pa/instances/<name>/playbooks/` for a named one). The
directory is read on every call, so a hand edit takes effect at once. The
file format, placeholders (`{{param:…}}`, `{{note:T.key}}`, `{{var:…}}`,
`{{secret:…}}`), checks, captures and limits are the crate's (see
`docs/PLAYBOOKS.md`).

Only the operator writes there. The agent's file tools refuse the
directory (it is on the Ward/Portcullis write list), and confined
`shell.exec` and `git.*` can't write it (Landlock deny list); a test pins
both. An agent that could write a playbook could set `unattended = true`
for a schedule to run, or change a plan between the operator's look and
the run.

## D1: the two tools

- `playbook.list` (scope `playbook.list`, Trusted, read-only) lists the
  playbooks, their params and what stops each one from running.
- `playbook.run` (scope `playbook.run`, Trusted) runs one by name with
  string params.

Both bases are Trusted-only and unqualified; both opt into the backcompat
floor (a read of the operator's own files; a run that always asks first).

## D1: one approval per run

The agent plans `playbook.run` itself (`ConcreteAgent::playbook_call`,
`crates/aivyx-core/src/agent/playbook.rs`); the tool's own `execute` is
reached only where no runner is attached, and refuses.

1. **Unapproved**, the call is a `RequiresEscalation` whose reason is the
   plan text: every step's tool, input (with `{{secret:…}}` handles and
   `{{var:…}}` placeholders, never a secret value; the text is scrubbed)
   and check. The generic "needs approval" reasons (manual areas,
   `confirm_every_action`) are suppressed for this tool, so an approval
   always shows the steps.
2. **Approved** (in-line, parked, or by the operator's reply on a channel
   that can't ask), the agent plans again and requires the plan text to
   be the one shown, by hash, recorded per call digest (the last 64).
   A plan that changed (the file, a param or a field note changed while
   the operator decided) is refused: nothing runs. With no record of what
   was shown (the daemon restarted, or the record was evicted) the run is
   refused too, and the operator asks again. A parked approval never
   survives a restart.
3. Each step then runs through `run_tool_call` with `operator_approved`
   set: the schema check, role allowlist, capability check against the
   agent's effective (tier-capped) capabilities, rate gate, secret
   substitution and scrubbing, checkpoint, Picket/Bulwark and audit of any
   other call all still apply. The one approval stands in only for the
   per-step prompts (`confirm_destructive`, the integration-write gate,
   manual areas, `confirm_every_action`): the operator approved those
   calls when approving the plan. A capability the agent lacks still fails
   its step.
4. **What the one approval doesn't cover** (security fix, user decision
   2026-12-21). A captured value (`{{var:…}}`) is substituted at run
   time, so the plan text never showed it, and a step can read injected
   content mid-run. So a step is *not* pre-approved, and asks on its own,
   when either:
   - **(a) the run is injection-tainted and the step is outbound or runs
     a command.** An earlier step's output in this run tripped Picket
     (`run_tool_call`'s injection reason, no longer dropped: the run is
     marked tainted and that step's report line says its output was
     flagged), or a tool output in the same batch as the `playbook.run`
     call did (the turn loop computes this over the batch's results before
     asking about the `playbook.run`, and passes it through
     `seek_approval` → `run_tool_call` → `playbook_call` → `run_plan` in
     the call env, so the run starts tainted; its report says so). The
     taint is also kept in the call's shown-plan record (`ShownPlans`,
     marked after the batch for each `playbook.run` that stopped to ask),
     the choke point every approval path takes: an approval given later
     (parked and resolved through `ResolveParkedStep`, or the operator's
     reply on a channel that can't ask) still starts the run tainted, and
     the plan's ask (so a parked entry and the refusal) carries a note
     saying so. The taint is sticky per call digest: a later ask for the
     same call (a routine firing again, the model repeating it) replaces
     the record but keeps its taint, and its ask says so, so a clean
     re-ask can't untaint an approval still pending (it fails safe: the
     re-asked run starts tainted too). The taint lasts exactly as long as
     a record for the call exists: spent by the approval that takes it,
     lost on a restart or eviction (and the approval then fails closed,
     as before, unless the same call has been asked again since: that
     newer ask's record, and its taint or lack of one, then applies; the
     run is exactly what approving the newer ask would run). A Picket hit ends the turn escalated after its batch, so
     no earlier batch of the turn can carry one, and pa keeps no
     session-level injection flag. Outbound means the step's required scope base is in
     the `net.*` or `web.*` area (Rampart's network tools), or an
     integration send or write
     (`aivyx_capability::is_withheld_integration_base`), or one of
     `channel.send`, `notify.send`, `notify.dispatch`, `mcp.call`,
     `kitchen.order.send`, or its `secret_target` is a URL or host. A
     command is `shell.exec`, `shell.spawn` or a `secret_target` command
     (user decision 2026-12-21: a command can reach the network too). With
     `injection_scan_enabled = false`, or for a tool in
     `injection_scan_exempt`, Picket records nothing, so this rule never
     applies to that output.
   - **(b) the step runs a command with a captured value that isn't a
     plain word** (user decision 2026-12-21). The values substituted into
     a capture-fed command step are recovered by aligning its input with
     its planned template (each placeholder takes the shortest value, as
     in matching); every one must match `^[A-Za-z0-9._@:+/=,-]+$` and not
     start with `-`, or the step asks. A command step the plan can't place
     asks (its values can't be recovered).
   - **(c) the step's planned input holds a capture and it writes where
     code runs later.** Its base is not read-only
     (`aivyx_capability::is_read_only_base`) and a string in its
     substituted input, or its `secret_target` path, names a Portcullis
     persistence target (`sensitive_paths::persistence_target_in`: shell
     rc files, autostart, systemd, cron including
     `/var/spool/cron/crontabs`, git hooks and a repository's
     `.git/config` (`core.hooksPath`, `core.fsmonitor`),
     `authorized_keys`, pa's own config), always on, whatever `[access]`
     allows.

   Everything else stays pre-approved: a network or command step in an
   untainted run whose captures (if any) are plain words, a capture-fed
   write elsewhere, a literal persistence path the plan showed. The runner
   gives the executor only the substituted input, so the executor finds
   the planned step by matching it against the plan's templates from the
   last step run (a step it can't place counts as capture-fed, and its
   decision is cached by tool and input). The ask goes through the
   channel like any other (`ApprovalRequested`/`ApprovalResolved`
   audited), showing the step's substituted input and why, and it is
   never parked: the request carries `no_park`, which `ParkingChannel`
   honours by handing it to its inner channel (user decision 2026-12-21:
   a parked step could later run through `ResolveParkedStep` outside its
   run). Approved, the step runs with `operator_approved` (one answer
   covers its retries). A Picket hit on a call the executor can't place
   is noted at run level, not on a guessed step's line. Declined, timed out, or with no one to ask (a
   channel that can't, a `supervised` area's unattended run, an operator
   run over IPC with no approver), the step fails at once (no retries,
   no retry waits) with a report line saying it needed approval and why,
   and the run stops per its `on_fail`. A schedule run never asks: the
   step fails. Never silently allowed.

   **Warnings** (user decision 2026-12-21). The rules judge each step on
   its own, so a playbook that writes a captured value into a file and
   later runs a command naming that file (write, then run) runs the
   captured content without a prompt. `aivyx_core::playbook_warnings`,
   printed by `aivyx-pa playbook check`, warns about that (a step with a
   `path` and a `{{var:…}}` in another field, then a `shell.exec` /
   `shell.spawn` step whose input names the path or its file name) and
   about a capture regex that takes "anything" (an unescaped `.` outside
   a class, `\S` or a negated class repeated by `+`, `*` or `{`) feeding
   a command step.
   Warnings never block a run (they are not `playbook_problems`).

A step that names `playbook.run` is refused (no nesting); a step refuses
to start once the turn is cancelled. A federation peer is refused both
tools (`PLAYBOOK_PEER_REFUSAL`). The run's report (which step failed,
output tails of at most 2 KB, captures) is scrubbed, then treated as
untrusted output: scanned (Picket) and fenced (Bulwark) like a web page.

**A26 dispatch.** `playbook.run` returns `true` from
`keeps_secret_handles()`, like `field_notes.propose` (A27): its params
reach the plan unresolved, and the plan refuses any substituted value
(param, field note, capture) that contains `{{`, so a value can never
bring in a handle the approval didn't show. Handles written in the file
itself are shown in the plan and resolved per step at dispatch, under the
step tool's own binding.

## D1: bounds

**The turn deadline pauses during a run** (user decision 2026-12-21; the
A19 precedent of `federation.task`): `playbook.run` returns `true` from
`pauses_turn_deadline()`. The run is bounded instead by the playbook's
own limits (at most 50 steps; `retries` ≤ 10 and `retries ×
retry_delay_secs` ≤ 600 s per step), each tool's own timeout, and
cancellation (`/cancel`, the connection closing, daemon shutdown), which
stops it before its next step. A cancel during a step's retry wait ends
it within 250 ms (aivyx-blocks v1.2.4, since 2.5.1); no tool starts
after the cancel, and a cancel while a step still has retries left is
reported as `cancelled at step N` ("cancelled during step N"). A step
declined for want of approval stops its retries through the runner's
cancel check; pa reads that stop as the step failing (never as a
cancel), and with `on_fail = "continue"` runs the rest of the plan with
the values captured so far. A run's steps are not planner steps: they
don't count toward `MAX_STEPS_PER_TURN`, and the repeated-call and
small-cycle breakers don't see them.

## Who gets the tools

`playbook.run` runs where the agent has a playbook runner
(`with_playbooks`): the daemon agent (Studio and CLI chat, `--headless`,
the autonomous loop, standing agents and board work run by pa itself),
voice, and **role-switch agents** (user decision 2026-12-21: a role
switch is the same operator conversation, so they keep the tools).
**Team specialists** have no runner and are refused ("playbooks can't run
here"), as are other agents built without one (the local REPL, chat-app
adapter sessions). Federation peers are refused by name.

## Operator runs and schedules

- **CLI / IPC.** `aivyx-pa playbook run <name> [k=v…]`, IPC `PlaybookRun`,
  and the Studio's Playbooks page run through `Agent::run_playbook`, the
  same plan, step loop, scrubbing and report as an approved
  `playbook.run`. Asking is the approval: no prompt. An IPC run runs off
  its connection (one per connection, else `playbook_run_busy`) and is
  cancelled when the connection closes or the daemon shuts down.
- **Schedules.** `[[schedule]] playbook = "<name>"`, `params = {…}` runs
  the playbook with no model, and only if it says `unattended = true`.
  The agent checks that on the copy it plans from, so an edit after the
  scheduler looked can't run an attended playbook. A refusal is audited
  (`refused: not unattended` or `refused: couldn't start`); the schedule's
  notify targets and log get a fixed notice pointing at
  `aivyx-pa playbook check <name>`, never the raw reason.
- **What `unattended = true` pre-approves.** A schedule run, like every
  operator run, gives each step `operator_approved`, so no step asks: the
  `manual`-area gate, the integration-write gate (`email.send` and other
  withheld outbound bases, under `confirm_destructive`) and a channel's
  every-change gate don't fire, and a confirm-first tool gets
  `confirmed: true` (so `confirm_destructive`'s prompts in `fs`, `git`
  and `shell.exec`, for an overwrite, a delete or a destructive command,
  don't fire either). Nothing parks for review: a
  `supervised` area parks a call only when it asks, a step's own A28 ask
  is never parked, and otherwise a step never asks
  (one whose tool still answers `RequiresEscalation` fails, and the run
  stops unless the step says `on_fail = "continue"`). What still applies
  to each step is the ordinary per-call path: schema, role allowlist,
  capability check, rate gate, secret bindings, the tool's own guards
  (sandbox, Ward/Portcullis), checkpoint and audit. Setting
  `unattended = true` is therefore approving every step for every future
  scheduled run, with the params the schedule gives.

## Freeze

The daemon agent records, per session and in memory only (lost on
restart), the last 50 completed tool calls (32 sessions, inputs up to 64
KiB) as the model wrote them: before the loop's own keys and before
secret resolution, so a handle stays a handle. A peer's calls,
`playbook.run` and its steps are not recorded. `aivyx-pa playbook freeze
--session <id> (--last N | --from I --to J) --out <name>` (IPC
`PlaybookFreeze`) drafts a playbook from them. Every draft step has
`check = "TODO"`, which never validates, and a draft is never
`unattended`: it can't run until the operator writes each check. Before
drafting, the daemon scrubs every recorded input with a scrubber over the
operator's secret store (`aivyx_fieldnotes::scrubber_from`), so a value
the model typed literally becomes its `{{secret:NAME}}` handle; if the
store can't be read, the freeze is refused (fail closed). The CLI never
overwrites an existing file and creates the draft with mode 0600.

## Audit events

| Event | When |
|---|---|
| `PlaybookRunStarted` | a run starts (turn id, name, run id, step count) |
| `PlaybookStep` | per step (run id, n, tool, check `passed`, `failed` or `none`, attempts) |
| `PlaybookRunFinished` | the run ends (run id, outcome `succeeded`, `failed at step N`, `cancelled at step N`) |
| `PlaybookRun` | an operator or schedule run (name, run id, outcome, `by` `operator` or `schedule`) |

No event holds an input, output or value. Every step also records the
normal tool-call events, as any call does. Since 2.5.1 each
`PlaybookStep` is written as its step finishes (the runner's
`step_finished`, after the step's last attempt and before the next step),
so a crash during a run leaves `PlaybookRunStarted` and the events of
every step that finished; `PlaybookRunFinished` is written after the
run ends.

## Who can start a run without asking

A run from the CLI, IPC or Studio has no prompt: reaching the daemon
socket is the approval. That holds while nothing the model drives can
open the socket (`docs/THREAT_MODEL.md` §5.11): Linux with the default
`[sandbox]`, not macOS, `allow_unix_sockets = true`, `insecure_no_auth =
true`, or an unconfined MCP stdio server or tool process. A run still
can't do more than the agent's capabilities allow.

## Surfaces

- Tools: `playbook.list`, `playbook.run` (`docs/TOOLS.md`).
- CLI: `aivyx-pa playbook list|show|check|run|freeze`.
- IPC: `PlaybookList`, `PlaybookShow`, `PlaybookRun`, `PlaybookFreeze`,
  operator-only (`docs/DAEMON_IPC.md`).
- Config: `[[schedule]] playbook`, `params`.
- Studio: a Playbooks page (list with problems, the file, a run form, the
  last report).
