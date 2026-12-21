# Playbooks

A playbook is a task your agent has done once, frozen into a fixed list of
tool calls, each with a check. Run it again and the same calls run in the
same order, without the model working the task out again. You approve the
whole plan once; every step still goes through the normal tool path.

Design: Amendment A28, `docs/amendments/2026-12-21-playbooks.md`. The file
format comes from the shared `aivyx-playbooks` crate (aivyx-blocks), which
aivyx-coder uses too. This feature is a preview.

## Where playbooks live

One file per playbook, `<name>.toml`, in your instance's playbook
directory:

- default instance: `~/.aivyx-pa/playbooks/`
- named instance: `~/.aivyx-pa/instances/<name>/playbooks/`

The name is the file name without `.toml`: lowercase letters, digits, `.`,
`_` and `-`, up to 64 characters. Files are read each time they are used,
so an edit takes effect at once. Only you write them: the agent's file
tools and its confined shell can't write to this directory.

## The format

```toml
name = "write-and-read"                 # must match the file name
description = "Write a line to notes/frozen.txt and read it back"
unattended = false                       # may a schedule run it, with every step pre-approved?

[[param]]
name = "line"
pattern = "[a-z ]{1,40}"                 # optional; must match the whole value

[[step]]
tool = "fs.write"
check = { output_contains = "frozen.txt" }

[step.input]
content = "{{param:line}}"
path = "notes/frozen.txt"

[[step]]
tool = "shell.exec"
check = { exit = 0, output_contains = "live check" }
on_fail = "stop"                         # the default; or "continue"
retries = 0                              # at most 10
retry_delay_secs = 0

[step.input]
cmd = "cat notes/frozen.txt"
```

**Placeholders** in input strings:

| Placeholder | Filled from |
|---|---|
| `{{param:p}}` | a `[[param]]` given when the run starts |
| `{{note:T.key}}` | a field note (`docs/FIELD_NOTES.md`); `T` is a target name or a param whose value names one |
| `{{var:v}}` | a value an earlier step captured |
| `{{secret:NAME}}` | a secret handle (`docs/SECRETS.md`), resolved only when the step runs, under that tool's binding |

A param, field note or captured value that contains `{{` is refused, so a
value can't bring in a secret handle you weren't shown. Placeholders are
filled in inputs only, never in checks: a check's text is matched as
written.

**Checks.** Every step needs one. Give any of `exit`, `output_contains`,
`output_matches` (a regular expression) and `json = { path = "a.0.b",
equals = … }`; all must hold. `check = "none"` says you chose not to check.
A tool call that fails fails its step, whatever the check. For
`shell.exec`, `exit` is the command's exit code and the text checks read
what the command printed on standard output (not standard error); for other
tools they read the tool's output as text.

**Captures.** `capture = { id = "regex:([0-9a-f]{12})" }` (the first group,
or the whole match) or `capture = { id = "json:0.Id" }` keeps a value for
later steps as `{{var:id}}`. A captured value must be one line of at most
256 characters, and the secret scrubber must leave it unchanged; otherwise
the step fails.

**Limits.** A file is at most 64 KB and has 1 to 50 steps; `retries` is at
most 10, and `retries × retry_delay_secs` at most 600 seconds per step. A
playbook can't start another playbook, and has no branches or loops.

## Make one by freezing a session

The daemon remembers the last 50 tool calls of each conversation, in
memory, until it restarts (32 conversations). Freeze a stretch of them into
a draft:

    aivyx-pa playbook freeze --session <id> --last 2 --out write-and-read
    aivyx-pa playbook freeze --session <id> --from 3 --to 7 --out deploy-kuma

Calls are numbered from 1, oldest first. The session id: `aivyx-pa
--headless` prints it on standard error (`aivyx-pa --headless: session
<id>`), and the Studio's **Sessions** page lists the open ones. Calls are
kept as the model wrote them, so a secret handle stays a handle, and any
stored secret's value the model typed out is turned into its handle in the
draft (if the secret store can't be read, the freeze is refused). Calls that
failed, a federation peer's calls, and `playbook.run` and its steps are
not kept.

The draft is saved in the playbook directory (never over an existing
file; readable only by you), is never `unattended`, and every step has `check = "TODO"`, which
never passes. Open it, write a real check for each step, turn fixed values
into params, and check it:

    aivyx-pa playbook check write-and-read

You can also write a playbook by hand.

## Run one

**From the terminal** (no model involved, no question asked: asking is the
approval):

    aivyx-pa playbook list
    aivyx-pa playbook show write-and-read
    aivyx-pa playbook run write-and-read "line=playbook live check"

The report lists each step, its input (secret handles, never values), and
whether its check passed. A missing or bad param stops the run before any
step. A run that doesn't succeed exits non-zero. Ctrl-C stops it before its
next step.

**From the Studio:** the **Playbooks** page lists your playbooks with
anything that stops one from running, shows a file, and runs one from a
form with a field per param. The last report stays on the page. Closing the
tab, or losing the connection, cancels the run between steps.

**By asking the agent:** it can list playbooks (`playbook.list`) and ask to
run one (`playbook.run`). You see one approval whose text is the whole
plan: every step's tool, input and check. Approve it and the steps run; the
agent gets the report. If the plan changes while you decide (the file, a
param, or a field note it uses changed), nothing runs and the agent has to
ask again. An approval left waiting when pa restarts never runs.

**On a schedule:**

```toml
[[schedule]]
name = "nightly-probe"
cron = "0 0 2 * * *"
playbook = "probe-nas"
params = { host = "nas01" }
```

A schedule runs a playbook only if the file says `unattended = true`. If
it doesn't, the run is refused and audited as `refused: not unattended`;
the schedule's notify targets get a fixed notice pointing at `aivyx-pa
playbook check <name>`.

**What `unattended = true` means.** A scheduled run asks nobody: every
step runs as if you had approved it. Steps skip `manual` areas' prompts,
`confirm_destructive` (overwriting or deleting files, destructive shell
commands), and the approval
for integration writes such as `email.send`; nothing is parked for review
in a `supervised` area. A step whose tool would still ask fails instead
(and the run stops, unless that step says `on_fail = "continue"`). The
capability check, role tool list, rate limits, secret bindings, the
tool's own guards, checkpoints and the audit log still apply. So set
`unattended = true` only on a playbook whose every step you would approve,
unseen, every time the schedule fires. The exceptions in "What the one
approval covers" below are never skipped: on a schedule, such a step fails.

## What the one approval covers

Each step runs as an ordinary tool call: the capability check, the role's
tool list, rate limits, secret substitution and output scrubbing,
checkpoints and the audit log all apply. A step whose tool the agent may
not use fails. The approval stands in for the prompts the steps would
otherwise raise (overwriting a file under `confirm_destructive`, sending
through an integration, manual areas), because you approved those calls
when you approved the plan. So read the plan before approving it.

Three kinds of step are not covered, because the plan you read couldn't
show what they will do. Such a step asks you on its own, showing its input
as it will run and why:

- **A network, outbound or command step after an injection warning.** If
  an earlier step's output in this run was flagged by the injection scan
  (Picket), or the agent called the playbook in the same batch as a tool
  whose output was flagged, the run is tainted (the flagged step's report
  line, or a note at the end of the report, says so). A run called in
  such a batch keeps its taint however you approve it: at once, later from
  the review list (a parked approval), or by replying "yes" on a channel
  that can't ask; its approval prompt says so. If the same run (same
  playbook and params) is asked for again before that approval is used, a
  routine firing again say, the new ask stays tainted too and says so (it
  errs on the safe side). Any later step
  that reaches the network, sends something out or runs a command asks
  first: `net.*` and `web.*` tools, integration sends and writes (email,
  messages, Drive, Notion, Obsidian, n8n, contacts, calendar, another pa
  instance), `channel.send`, `notify.*`, MCP tools, kitchen orders, any
  tool aimed at a URL or host, and `shell.exec` / `shell.spawn`. With
  `[agent] injection_scan_enabled = false`, or for a tool listed in
  `injection_scan_exempt`, the scan records nothing, so no taint is
  recorded and this rule never applies.
- **A command with a captured value that isn't a plain word.** If a
  `shell.exec` or `shell.spawn` step's input uses `{{var:…}}`, every
  captured value in it must be a plain word: letters, digits and
  `. _ @ : + / = , -` only, not starting with `-`. `notes.txt` or
  `user@host:/srv` runs as approved; `$(curl …)`, `a;b`, a value with a
  space or `-rf` asks first.
- **A captured value going somewhere that runs code later.** If a step's
  input uses `{{var:…}}` and it writes (any tool that isn't read-only)
  to a shell rc file, autostart, systemd, cron (including
  `/var/spool/cron/crontabs`), git hooks, a repository's `.git/config`,
  `authorized_keys` or pa's own config, it asks first, even if `[access]`
  allows writing there.

Everything else stays covered: a network or command step in an untainted
run (with plain-word captured values), a captured value written anywhere
else, a persistence path written literally in the file (the plan showed
it). Approve and the step runs (its retries too); decline, and it fails at
once (no retries) and the run stops unless that step says `on_fail =
"continue"`. Such a step is never parked for later review, even in a
`supervised` area: it is asked now or not at all. If no one can be asked
(a channel that can't ask, a run from the terminal or the Studio with no
prompt, a schedule), the step fails with a line saying it needed your
approval and why.

**Write, then run.** The rules above look at each step on its own. A
playbook that writes a captured value into a file (a script, a config)
and later runs a command naming that file runs the captured content as
code without asking: the write is an ordinary write, and the command's
input is the literal path the plan showed. `aivyx-pa playbook check`
warns about this, and about a capture taken with a loose regex (`\S+`,
`.+`, `.*`, `[^;]+` and the like) that feeds a command step. Warnings
never stop a run. Keep capture regexes tight, matching exactly the shape
you expect (`regex:version=([0-9]+\.[0-9]+)`, not `regex:version=(\S+)`):
even a value that passes the plain-word rule can be a whole command name
or another host.

A run pauses the chat turn's 120-second limit. It is bounded instead by
the playbook's own limits (50 steps, 600 seconds of retry waits per step),
each tool's own timeout, and `/cancel`, which stops it before its next
step. Its steps don't count toward the turn's 32 steps.

The report the agent gets (failed steps' output, the last 2 KB, and
captured values) is scrubbed of secrets and treated as untrusted content,
like a web page.

## Where playbooks work

The agent can run playbooks in the main chat (Studio, `aivyx-pa` with the
daemon, `--headless`), the autonomous loop, standing agents and board work
run by pa itself, voice, and after a role switch. Not available: team
specialists, the local terminal chat without the daemon, chat-app
sessions (Telegram, Discord, Matrix, Signal, Proton, Slack), aivyx-coder
workers, and federation peers.

## Audit

| Event | When |
|---|---|
| `playbook_run_started` | a run starts (name, run id, number of steps) |
| `playbook_step` | each step (run id, step, tool, check `passed`, `failed` or `none`, attempts) |
| `playbook_run_finished` | the run ends (`succeeded`, `failed at step N`, `cancelled at step N`) |
| `playbook_run` | you or a schedule started it (`by` `operator` or `schedule`, outcome; a run that couldn't start is `refused: couldn't start`) |

No event holds an input, an output or a value. Each step is also audited
as an ordinary tool call.

    aivyx-pa audit export --event-type playbook_run

## Known limits

- Freezing needs the session id; the daemon's record is lost when it
  restarts.
- Checks see the output after secrets are scrubbed.
- A cancel during a step's retry wait takes effect after that wait (up to
  the step's `retry_delay_secs`); no tool starts after the cancel.
- The step and finish events are written when the run ends, so a crash
  during a run leaves only the start event and the steps' tool-call events.
- A run you start from the terminal or the Studio needs no approval:
  anything that can reach the daemon socket counts as you
  (`docs/THREAT_MODEL.md` §5.11).
