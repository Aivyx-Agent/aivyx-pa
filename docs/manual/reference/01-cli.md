# Command-line reference

Every `aivyx-pa` command, its forms and flags. Run `aivyx-pa --help` for the
summary list, or `aivyx-pa <command> --help` for one command.

Running `aivyx-pa` with no command opens a chat session. It connects to the
running daemon (starting one in the background if needed) unless you pass
`--no-daemon`.

## Global flags

These work with any command.

| Flag | What it does |
|---|---|
| `--instance <name>` | Use a named instance — a separate agent with its own config, store and Studio. Same as setting `AIVYX_PA_INSTANCE`; the flag wins. Without it you get the `default` instance. See [Named instances](../../guide/16-named-instances.md). |
| `--verify-only` | Verify the audit chain and exit (forensic check; no session). On a store from before this release it also records the store's schema versions; it does not write the instance layout file or the audit chain header. |
| `--channel <kind>` | Run the session on a channel instead of the terminal: `local`, `telegram`, `discord`, `slack`, `matrix`, `proton`, `signal` or `voice`. `voice` needs a build with the `channel-voice` feature, which release binaries don't have. |
| `--role <name>` | Use a named role (from `[[role]]` in your config) for this session. |
| `--print-role <name>` | Print a role's full capability envelope and exit. A debugging aid, not covered by the 1.x compatibility promise. |
| `--no-daemon` | Chat in-process: don't connect to a running daemon or start one. |
| `--provider <kind>` | Override the configured model provider for this run: `ollama`, `llamacpp`, `jan`, `lemonade`, `broker`, `mistralrs` or `openai` (an OpenAI-compatible server on your machine or network; needs `[openai] base_url`). `mistralrs` needs a build with the `provider-mistral-rs` feature, which release binaries don't have. |
| `--mcp <name:command[:arg1,arg2,…]>` | Attach a stdio MCP server for this session. `--mcp-server` is the old spelling: it still works, with a warning (in aivyx-coder, `--mcp-server` means the opposite: run coder as a server). |
| `--mcp-sse <name:url>` | Attach an SSE MCP server for this session. |
| `--version`, `-V` | Print the version and exit. |
| `--help`, `-h` | Print help (also `aivyx-pa help`, or `<command> --help`). |

A `--` ends option parsing: everything after it is passed through unchanged.

## Front ends

### `aivyx-pa tui`

A full-screen terminal interface for chatting with your agent.

```
aivyx-pa tui [--role <name>] [--theme <dark|light|terminal>]
```

`--role` picks a role for the session. `--theme` picks the colours: `dark`
(the default), `light`, or `terminal`, which keeps the terminal's own
background. `NO_COLOR` turns colour off. The TUI talks to the daemon like every
other front end. See [Terminal and CLI](../../guide/14-terminal-and-cli.md).

### `aivyx-pa --headless`

Run one task without an interactive session — useful in scripts and cron.

```
aivyx-pa --headless "<task>"
aivyx-pa --headless            # reads tasks from standard input, one session
```

The task runs over the daemon, which must already be running (headless never
starts one); the result is printed and the command exits. Actions that need
your approval are refused rather than waiting for an answer nobody can give.
Exit codes: `0` completed, `3` refused at an approval gate or stopped for
consent to use a less-trusted server, `1` anything else.
Standard error starts with `aivyx-pa --headless: session <id>`, the
conversation's id, which `aivyx-pa playbook freeze --session` takes.

## Setup and the daemon

### `aivyx-pa instances`

Several fully separate agents for one OS user.

```
aivyx-pa instances list
aivyx-pa instances create <name>
aivyx-pa instances remove <name>
```

- `list` — every instance, whether its daemon is running, its Studio port and
  its config path.
- `create <name>` — refuses `default` and existing names, picks the lowest
  free Studio port from 7844, runs the setup wizard for the new instance and
  records the port in its config.
- `remove <name>` — refuses the `default` instance, a running instance and one
  with an installed service; lists exactly what it will delete and asks you to
  type the name back.

Names are 1–32 characters of `a-z`, `0-9` and `-`. See
[Named instances](../../guide/16-named-instances.md).

### `aivyx-pa daemon`

The background process every front end talks to.

```
aivyx-pa daemon run [--studio] [--studio-port <N>]
aivyx-pa daemon status
aivyx-pa daemon stop
aivyx-pa daemon install [--studio] [--no-start]
aivyx-pa daemon uninstall
```

- `run` — run the daemon in this terminal. `--studio` serves the Studio
  (default port 7843, or `[studio] port`); `--studio-port` overrides
  the port. `--web-ui` and `--web-ui-port` are the old spellings: they still
  work, with a warning.
- `status` — whether it's running, its protocol version, socket and PID (and
  the instance, for a named one), then `locked: yes` or `locked: no`. When it
  is locked, a `cards: N` line says how many cards can unlock it. See
  [`aivyx-pa unlock`](#aivyx-pa-unlock).
- `stop` — ask the running daemon to shut down cleanly.
- `install` — register a background service that survives logout and reboot
  (a systemd user unit on Linux, a launchd agent on macOS) and start it;
  `--no-start` installs without starting. Each named instance gets its own
  service (`aivyx-pa-daemon-<name>`).
- `uninstall` — stop and remove that service.

### `aivyx-pa card`

Unlock PA with a YubiKey (or another OpenPGP card with a decryption key)
instead of a saved passphrase. Each command works on one instance; add
`--instance <name>` for a named one.

```
aivyx-pa card add [--card <serial>] [--label <name>]
aivyx-pa card list
aivyx-pa card remove <serial>
```

- `add` — enroll a card. With PA running and unlocked, it asks for the
  card's PIN and a touch (the running daemon already holds the key). With
  no daemon running, it first asks for your passphrase, to prove the store
  is yours. With a locked daemon it refuses: unlock it first
  (`aivyx-pa unlock --passphrase`). If the card has no decryption key it
  offers to make one, which needs the card's admin PIN; a key PA can't use
  (not X25519) stops it before that. With several cards plugged in,
  `--card <serial>` picks one; `--label` names it (shown by `list`). It
  then offers to remove the saved passphrase (keyring or `daemon.env`), so
  nothing on the disk can unlock PA without the card. A passphrase in
  `AIVYX_PA_PASSPHRASE` or `[storage] passphrase` keeps the service starting
  unlocked; `add` says so and how to remove it, but doesn't edit it.
- `list` — each enrolled card, its label, when it was added, and whether it
  is plugged in now.
- `remove <serial>` — forget a card. If it is your last card and no
  passphrase is saved, PA asks you to type `I know my passphrase` first,
  because after that only the passphrase can unlock PA.

The enrolled cards are kept in `card-unlock.toml` in the instance's config
folder. Card operations are done by a helper program, `aivyx-pa-card`, which
needs the system's `pcscd` smart-card service. Install the helper with
`aivyx-pa tool-programs install`. See
[Unlock with a YubiKey](../../guide/17-security-and-privacy.md#unlock-with-a-yubikey).

### `aivyx-pa unlock`

Open a locked daemon. It needs the daemon to be running (`aivyx-pa daemon
status` shows `locked: yes`).

```
aivyx-pa unlock [--card <serial>] [--passphrase]
```

By default it asks for the card's PIN and a touch. `--card <serial>` picks
one card when several are enrolled and plugged in. `--passphrase` asks for
your passphrase instead, which is the way in when the card is lost or
missing. A wrong PIN shows how many tries are left, and stops to ask before
the last one. If the card isn't touched in about 15 seconds, PA stays
locked. After 5 failed unlocks in a row, further unlocks are refused for
30 seconds. A successful unlock is the first entry in that session's audit
log (`StoreUnlocked`, with the method: `card <serial>` or `passphrase`).

### `aivyx-pa lock`

Close an unlocked daemon: it stops its services and drops every key from
memory, then re-executes itself in place (the same process id, a fresh
process image) and comes back locked. Unlock it again with
`aivyx-pa unlock`. It needs a running daemon and at least one enrolled
card, and it is refused while a passphrase is saved anywhere (the keyring,
`daemon.env` or `aivyx-pa.toml`) or set in the environment, because the
daemon would just unlock itself again; the refusal says which one. These
checks run when you ask, so a passphrase saved since the daemon started
counts. Unlocking, locking and enrolling are CLI-only: Studio refuses them.

### `aivyx-pa init`

The first-run setup wizard: finds your model, writes `aivyx-pa.toml`, sets up
the encrypted store and saves your passphrase.

```
aivyx-pa init [--template <name>] [--list-templates]
```

`--template` pre-fills the wizard from a named template (bundled, or yours in
`~/.local/share/aivyx-pa/templates/`); `--list-templates` lists them.

It offers only models that run on your own machine or network: Ollama,
llama.cpp, Jan, Lemonade, aivyx-broker (and mistral.rs, when built in), or
another OpenAI-compatible server, for which it asks the URL and an optional
key. A URL you type must be local — this machine, a private network address,
or a name that resolves only to those — or init says why and asks again. For
recall by meaning it asks for a local embedding server, or you skip it.

### `aivyx-pa doctor`

Check your setup and say what's wrong: config, store, passphrase, model
connection, the Studio, installed integrations and packs. Its "Config"
section lists the config warnings — unknown keys, deprecated spellings,
conflicting settings — the same list printed when pa starts. They are
warnings: they do not fail the doctor.

Its "Local-only" row checks every model URL in the config (`[openai]`,
`[broker]`, `[embedding]` and each `[routing.endpoints.*]` `base_url`): ✓
when all are local, otherwise one line per URL that isn't, with the reason.
The doctor still runs when a URL isn't local (pa itself refuses to start);
it skips the model checks until the URL is fixed. A stored Anthropic key
(`[anthropic] api_key`, or `AIVYX_PA_ANTHROPIC_API_KEY`) gets a note that it
is unused; the doctor never deletes it.

```
aivyx-pa doctor
```

### `aivyx-pa studio`

Print the Studio sign-in link for your browser.

```
aivyx-pa studio
aivyx-pa studio --token        # print only the sign-in token
```

### `aivyx-pa keyring`

Manage the passphrase saved in your OS keyring (Secret Service, Keychain or
Credential Manager).

```
aivyx-pa keyring set|clear|status
```

`keyring set` saves your PA's passphrase, so you aren't asked for it. A
passphrase that doesn't open your PA's store is refused (this can't be checked
while PA runs). On a machine without a keyring (servers, WSL, minimal desktops),
it offers to keep the passphrase in an owner-only `daemon.env` file instead, which `aivyx-pa` and its daemon read (see
[Files and paths](04-files-and-paths.md)).

### `aivyx-pa access`

How far the agent can reach on your files and machine.

```
aivyx-pa access show
aivyx-pa access set <sandbox|workspace|home|full|custom> [--root <dir>] [--yes]
```

| Level | Reaches | Can also |
|---|---|---|
| `sandbox` *(default)* | `~/aivyx-pa-sandbox` | read and write files there |
| `workspace` | a directory you choose (`--root`) | run shell commands and delete files there |
| `home` | your home directory | files and shell commands across your home |
| `full` | the whole filesystem | everything (with a warning) |
| `custom` | the root(s) you set (`--root`) | what you configure |

Anything beyond `sandbox` asks you to confirm unless `--yes`. The agent can
never change its own access. See [Access and settings](../../guide/08-access-and-settings.md).

### `aivyx-pa autonomy`

How much the agent may do without asking.

```
aivyx-pa autonomy show
aivyx-pa autonomy set <manual|assisted|supervised|autonomous|unleashed> [--yes]
```

| Level | In short |
|---|---|
| `manual` | asks before every change it makes (not before reading); the autonomous loop is off |
| `assisted` *(default)* | irreversible steps ask you first; the loop is off |
| `supervised` | the loop may work its backlog on its own; irreversible steps still ask |
| `autonomous` | as `supervised`, and routines the agent creates start without your approval |
| `unleashed` | for an isolated machine: as `autonomous`, and delete/overwrite confirmation is off (an explicit `[access] confirm_destructive` still wins) |

Batching approvals for review at `supervised` is designed but not built yet.
Unattended runs (routines, the loop) never wait for an answer: an
irreversible step there is refused. Per-area exceptions live in
`[[autonomy.override]]` (an area is the first word of a capability, such
as `fs`, `shell` or `email`); `autonomy show` lists each override, what it
changes, and the valid area names.

`autonomous` and `unleashed` ask you to confirm unless `--yes`. The agent can
never raise its own level. See [Autonomy and routines](../../guide/15-autonomy-and-routines.md)
and `docs/AUTONOMY.md`.

## Your agent

### `aivyx-pa role`

Apply a role change the agent proposed and you approved.

```
aivyx-pa role import <proposal-id> [--yes] [--force]
```

### `aivyx-pa persona`

The personality your agent grows through use — every change is yours to
approve or undo.

```
aivyx-pa persona show
aivyx-pa persona list [--auto-only | --manual-only]
aivyx-pa persona revert <delta-id>
aivyx-pa persona proposals list
aivyx-pa persona proposals show <proposal-id>
aivyx-pa persona proposals approve <proposal-id>
aivyx-pa persona proposals reject <proposal-id> [--reason <text>]
aivyx-pa persona conflicts
aivyx-pa persona resolve <id> --remove <a|b>
aivyx-pa persona dismiss <id>
```

- `show` / `list` — the current persona and the changes that built it.
- `revert` — undo one change.
- `proposals …` — review, approve or reject changes the agent suggests.
- `conflicts`, `resolve`, `dismiss` — handle two persona entries that
  contradict each other.

See [Skills and persona](../../guide/06-skills-and-persona.md).

### `aivyx-pa profile`

The identity you declare for your agent (who it's for, how it should work).
The agent can never write it.

```
aivyx-pa profile show
aivyx-pa profile edit
aivyx-pa profile apply-hint <proposal-id> [--yes]
```

`edit` opens it in your editor; `apply-hint` applies a suggested refinement
you've approved.

### `aivyx-pa skills`

Teach your agent a procedure by hand.

```
aivyx-pa skills teach <name> <trigger> <procedure>
aivyx-pa skills update <name> [--trigger <t>] [--procedure <p>]
aivyx-pa skills forget <name>
```

### `aivyx-pa team`

Multi-agent missions: a lead agent splits a goal and hands parts to
specialists (the "Nonagon" team).

```
aivyx-pa team roster [--config <path>]
aivyx-pa team init [--pack <default|path>] [--out <path>] [--force]
aivyx-pa team run "<mission>" [--config <path>]
aivyx-pa team start "<goal>" [--config <path>]
aivyx-pa team start --plan <file.json> [--config <path>]
aivyx-pa team list
aivyx-pa team status [<mission-id>]
aivyx-pa team approve|reject <mission-id> <step>
aivyx-pa team abort|pause|resume <mission-id>
```

- `roster` — the team and each member's role.
- `init` — write a team config to customise (from the default team or a pack),
  to the file the daemon reads unless you name another with `--out`.
- `run` — run a mission in the foreground; `start` — hand it to the daemon
  (from a goal, or a prepared plan file).
- Without `--config`, `roster`, `run` and `start` use the installed team —
  the one the daemon runs: `[team] roster_path`, else `team.toml` beside
  `aivyx-pa.toml`, else the default team.
- `list`, `status` — running and finished missions.
- `approve`/`reject` — answer a step waiting for you; `abort`/`pause`/`resume`
  — control a mission.

See [Teams](../../guide/07-teams.md) and `docs/NONAGON.md`.

### `aivyx-pa loop`

The autonomous loop: a backlog of tasks the agent works through on its own,
within your autonomy level.

```
aivyx-pa loop add <title> [<body>] [--body <text>] [--priority <N>]
aivyx-pa loop list
aivyx-pa loop start [--max-iterations <N>]
aivyx-pa loop status
aivyx-pa loop stop
aivyx-pa loop skip <story-id>
aivyx-pa loop log [--limit <N>]
```

See [Autonomy and routines](../../guide/15-autonomy-and-routines.md).

### `aivyx-pa review`

Steps that unattended runs (routines, webhooks, file watches, the loop, team
missions) parked for your approval, because their area is at the
`supervised` autonomy level.

```
aivyx-pa review [list]
aivyx-pa review approve <id> [--yes]
aivyx-pa review deny <id>
```

`list` shows what's waiting and what was resolved recently. `approve` shows
the step and what it touches now, asks `[y/N]` (skip with `--yes`), then runs
the exact call once; `deny` drops it. Unreviewed steps lapse after
`[autonomy] review_expiry_days` (default 7). The Studio shows
the same steps as yellow strips on the Line. See
[Autonomy and routines](../../guide/15-autonomy-and-routines.md#reviewing-parked-steps).

### `aivyx-pa secret`

Secret handles: store a credential once, and let tools use it as
`{{secret:NAME}}` without the model ever seeing the value. Each secret is
bound to the tools (and optionally hosts, URL prefixes or paths) allowed to
use it. The value is read from a hidden prompt, or the first line of stdin;
it is never an argument and never printed. Needs a running daemon.

```
aivyx-pa secret set <name> --tools <t>[,<t>...] [--host <h>]...
    [--url-prefix <u>]... [--path <p>]...
aivyx-pa secret list
aivyx-pa secret bind <name> --tools <t>[,<t>...] [--host <h>]...
    [--url-prefix <u>]... [--path <p>]...
aivyx-pa secret remove <name>
aivyx-pa secret import --from-env-file <file> --tools <t>[,<t>...]
    [--host <h>]... [--url-prefix <u>]... [--path <p>]...
```

A value must be at least 6 characters. `import` turns each `KEY=value` line
into a secret named `key` (lowercased) and stops at the first bad line,
importing nothing; it then offers to delete the file, on a terminal only.
`list` shows names, bindings and last use, never values.

### `aivyx-pa notes`

Field notes (preview): facts about named targets that you approve. The
agent can read them and propose new ones; only you approve, reject, set,
remove, expire, import or export. Needs a running daemon.

```
aivyx-pa notes list
aivyx-pa notes show <target>
aivyx-pa notes add <target> --kind <host|service|repo|api|device|other>
    [--description <text>] [--ttl-days <1-3650>]
aivyx-pa notes set <target> <key> <value>
aivyx-pa notes rm <target> [<key>] [--yes]
aivyx-pa notes expiry <target> <key> (--days <N> | --never)
aivyx-pa notes queue
aivyx-pa notes approve <id> [--value <v>] [--force] [--yes]
    (--force or --yes: approve through a conflict, a fact changed since)
aivyx-pa notes reject <id>
aivyx-pa notes export [--target <t>]...
aivyx-pa notes import <file> [--yes]
```

`queue` shows each proposal with whether it is cited (its value appeared in
a recent tool output) and any injection flags; neither proves a value true.
If the fact changed after the proposal was queued, `approve` shows the
current value and asks; `--force` and `--yes` both approve through the
conflict without asking. A declined prompt
leaves the proposal queued and exits non-zero. `export` prints TOML to
stdout; `import` previews the added facts, changed facts and new targets,
asks before applying them (`--yes` skips the question; declining exits
non-zero), and never changes an existing target's metadata. Values containing a stored
secret are refused: use a `{{secret:NAME}}` handle. See
[Field notes](../../guide/21-field-notes.md).

### `aivyx-pa playbook`

Playbooks: fixed, checked sequences of tool calls kept as
`<name>.toml` in your instance's playbooks directory. `show` reads the
file; `list`, `check` and `run` need a running daemon (`check` without one
checks everything but tool names).

```
aivyx-pa playbook list
aivyx-pa playbook show <name>
aivyx-pa playbook check <name>
aivyx-pa playbook run <name> [<param>=<value>...]
aivyx-pa playbook freeze --session <id> (--last <n> | --from <i> --to <j>) --out <name>
```

A run you start here is its own approval: nothing is asked, every step
still goes through the normal tool path (capabilities, audit, secrets), and
the report is printed. A missing or bad param stops the run before any
step; a run that doesn't succeed exits non-zero. Ctrl-C stops the run
before its next step.

`freeze` drafts a new playbook `<name>` from tool calls a session made
(the daemon keeps the last 50 per session, in memory, until it restarts;
calls are numbered from 1, oldest first). `--headless` prints a session's
id; the Studio's Sessions page lists open ones. Secret handles stay handles,
every check is `TODO`, and an existing playbook is never overwritten.
See [Playbooks](../../guide/23-playbooks.md) and `docs/PLAYBOOKS.md`.

### `aivyx-pa board`

The work board (preview): goals hold projects, projects hold tasks. You
assign a task to a role or the team, start it, then approve or send back
what comes back. Needs a running daemon.

```
aivyx-pa board list [--project <id>] [--state todo|running|review|done|cancelled]
aivyx-pa board show <task>
aivyx-pa board goal add "<title>" [--description "<text>"]
aivyx-pa board goal list
aivyx-pa board project add <goal> "<title>" [--description "<text>"]
aivyx-pa board project list [--goal <id>]
aivyx-pa board task add (--project <id> | --parent <task>) "<title>"
    [--description "<text>"] [--owner role:<name>|team|agent:<name>|coder:<name>]
    [--no-review]
aivyx-pa board agent list
aivyx-pa board agent add <name> --works-as role:<name>|team|coder:<name>
    [--title "<t>"]
    [--reports-to <agent>] [--heartbeat "<cron>"] [--wake-on-assign]
aivyx-pa board agent edit <name> [--name <new>] [--title "<t>"]
    [--reports-to <agent>|--no-reports-to]
    [--works-as role:<name>|team|coder:<name>]
    [--heartbeat "<cron>"|--no-heartbeat]
    [--wake-on-assign|--no-wake-on-assign]
aivyx-pa board agent pause|resume|remove|wake <name>
aivyx-pa board workspace list
aivyx-pa board workspace add <name> <path>
aivyx-pa board workspace remove <name>
aivyx-pa board assign <task> role:<name>|team|agent:<name>|coder:<name>|none
aivyx-pa board start <task>
aivyx-pa board approve <task>
aivyx-pa board send-back <task> "<why>"
aivyx-pa board cancel <task>
aivyx-pa board comment <task> "<text>"
```

`list` groups tasks under `<goal> / <project>`; `show` prints a task and its
thread (comments, state changes and run results). A task needs `--no-review`
to go straight to done when its run succeeds; otherwise it waits in review for
`approve` or `send-back`.

A workspace is a folder `aivyx-coder` may work in. `workspace add` takes a
name (letters, digits, `-`, `_`) and a path; a relative path is made absolute
against the current directory, and the daemon canonicalizes it and refuses `/`,
your home folder itself, and pa's own data and config folders. `workspace list`
prints one line per workspace: `<name>  <path>  <busy|idle>  open <n>`. A
workspace can't be removed while an open task is owned by it or an agent works
as it. `coder:<name>` is accepted wherever `role:`, `team` and `agent:` are
(`assign`, `task add --owner`, `agent add|edit --works-as`): a task owned that
way is worked by `aivyx-coder --auto` in the workspace.

A standing agent is a named worker on the board: it works as a role or as the
team, may report to another agent, and picks up the To-do tasks assigned to it
(`assign <task> agent:<name>`) when it wakes. It wakes on its `--heartbeat`
cron pattern, shortly after an assignment when `--wake-on-assign` is set, or on
`agent wake`. `agent list` prints the org chart: agents with no boss at the
left, each agent's reports indented beneath, with the heartbeat, last wake
and the number of open tasks. `--reports-to` and `agent:<name>` take names.
`agent edit --name` renames an agent. A paused agent never wakes; an agent that
owns an open task can't be removed. `agent wake` only requests the wake (the
daemon runs it in the background) and prints "wake requested".

### `aivyx-pa memory`

What your agent remembers.

```
aivyx-pa memory list
aivyx-pa memory show <topic> [--limit <N>]
aivyx-pa memory search <query> [--semantic] [--limit <N>]
aivyx-pa memory evict <topic> [--yes]
aivyx-pa memory wiki [topic]
aivyx-pa memory graph [entity]
aivyx-pa memory conflicts
aivyx-pa memory resolve <topic> --archive <seq>
aivyx-pa memory dismiss <id>
```

- `list`, `show`, `search` — browse and search (`--semantic` uses vector search,
  available with the `smart` memory profile).
- `evict` — forget a whole topic.
- `wiki`, `graph` — the knowledge pages and entity graph the agent builds
  (`smart` profile).
- `conflicts`, `resolve`, `dismiss` — memories that contradict each other.

See [Memory](../../guide/05-memory.md).

### `aivyx-pa learning`

What the agent has learned recently.

```
aivyx-pa learning [--window <secs>]
```

### `aivyx-pa workspace`

The agent's own notebook directory (journal, ideas, plans).

```
aivyx-pa workspace path
aivyx-pa workspace ls [path]
aivyx-pa workspace cat <path>
```

## Tools and integrations

### `aivyx-pa tools`

Recent tool-call activity.

```
aivyx-pa tools [--window <secs>]
```

### `aivyx-pa tool`

Scaffold a new out-of-process tool (any language) to extend the agent.

```
aivyx-pa tool init <path> [--force]
```

See [Tool processes](../developer/04-tool-processes.md).

### `aivyx-pa mcp`

MCP servers attached to your agent.

```
aivyx-pa mcp status
aivyx-pa mcp recipes [name]
```

`status` shows each server's state; `recipes` prints ready-made config for
common MCP servers.

### `aivyx-pa mcp-server`

Run one of the MCP servers bundled inside `aivyx-pa` (stdio). Normally you
reference it from config with `bundled = true` rather than running it by hand.

```
aivyx-pa mcp-server web-search
```

### `aivyx-pa connect`

Guided sign-in for the productivity integrations (Gmail, Calendar, Drive,
Contacts and others).

```
aivyx-pa connect              # list services and whether each is connected
aivyx-pa connect <service>    # walk through connecting one
```

See [Chat apps and accounts](../../guide/13-chat-apps-and-accounts.md).

### `aivyx-pa connect matrix`

Logs the assistant in to your Matrix homeserver once, using the `[matrix]`
section of your config, and creates the assistant's own cross-signing
identity. It asks for the assistant's password and doesn't keep it. Running it again creates a new device: the old encrypted store is moved
aside to `store.old-<timestamp>` (not deleted) and you must verify the new
device again. A failed login leaves the existing setup untouched. Stop
`aivyx-pa --channel matrix` first (it refuses while that runs: one process at
a time opens the Matrix store), and start it again afterwards so it uses the
new device. The daemon doesn't need restarting.

```
aivyx-pa connect matrix
```

### `aivyx-pa matrix`

Verifies the assistant's Matrix device after `aivyx-pa connect matrix`. It
waits for you to start verification from your Matrix app (joining the DM
your app opens for it, if any), shows the emoji,
and confirms only if you say they match. On success the assistant has signed
your Matrix identity, so every device you've cross-signed is trusted. Your
Matrix account needs cross-signing (Element and most clients set it up by
default). Stop `aivyx-pa --channel matrix` first: it refuses to run while
that process holds the Matrix store.

```
aivyx-pa matrix verify
```

Then run the channel with `aivyx-pa --channel matrix`.

### `aivyx-pa connect proton`

Connects to Proton Mail Bridge using the `[proton]` section of your config:
shows and pins Bridge's IMAP and SMTP certificates, asks for the username and
password Bridge shows you (not your Proton password), checks they work, and
saves them to the instance's `tool-processes/proton/credentials.toml`
(readable only by you). Needs no passphrase and no daemon. Run it again after
reinstalling Bridge or changing `imap_addr` / `smtp_addr`.

```
aivyx-pa connect proton
```

Then run the channel with `aivyx-pa --channel proton`.

### `aivyx-pa connect signal`

Checks that your signal-cli daemon answers on the instance's socket
(`tool-processes/signal/signal-cli.sock`) using the `[signal]` section of your
config, and saves `send_to` for the `signal.send` tool. If signal-cli isn't
reachable it prints the command to start it. Needs no passphrase and no
daemon. Run it again after changing `send_to`.

```
aivyx-pa connect signal
```

### `aivyx-pa signal`

Verifies safety numbers. For each `allowed_senders` and `send_to` number it
shows the safety number signal-cli has; compare it with that phone (the chat
with the assistant → View safety number) and type `yes` to mark it verified.
A number signal-cli has no key for yet is skipped with a hint, and one it
can't look up is reported and skipped; only signal-cli being unreachable stops
it.

```
aivyx-pa signal verify
```

Then run the channel with `aivyx-pa --channel signal`.

### `aivyx-pa tool-programs`

The tool programs a `[[tool_process]]` entry runs: `aivyx-gmail`,
`aivyx-calendar`, `aivyx-drive`, `aivyx-contacts`, `aivyx-notion`,
`aivyx-obsidian`, `aivyx-n8n` and `aivyx-toolkit`, plus `aivyx-pa-card`
(the YubiKey-unlock helper).

```
aivyx-pa tool-programs [list]
aivyx-pa tool-programs install [--dir <folder>]
```

`list` shows where each one is (beside `aivyx-pa`, or on `PATH`).
`install` downloads the tool programs for this version and platform from
the release, checks them against the published SHA-256 and puts them beside
`aivyx-pa` (or in `--dir`). The `.deb` and the Docker image include them
already, except `aivyx-pa-card`, which only `install` brings. `aivyx-pa
connect gmail` offers to run it when the program is missing.

### `aivyx-pa pack`

Vertical packs: signed bundles that turn an assistant into a domain
specialist.

```
aivyx-pa pack keygen <keyfile>
aivyx-pa pack build <staging-dir> --key <keyfile> --out <file>
aivyx-pa pack inspect <bundle-file> [--allow-untrusted]
aivyx-pa pack check <pack-dir>
aivyx-pa [--instance <name>] pack install <bundle-file>
```

There are two kinds of pack:

- **Config packs** carry configuration only — a starter config, a team,
  skills, routines. Installing one creates a **new assistant** (a
  [named instance](../../guide/16-named-instances.md)) named after the pack,
  or after `--instance <name>`; an existing instance is never changed. It
  runs the usual setup, pre-filled from the pack, then says what to connect
  (`aivyx-pa --instance <name> connect gmail`, …). A pack can't set autonomy
  above `supervised`, and can't set how far the assistant reaches, whether
  its Studio is exposed, which programs it runs or where its requests go —
  those stay yours.
- **Tool packs** (such as Kitchen) add tool processes and a team to your
  current assistant.

`inspect` verifies the signature and shows the contents before you install
— for a config pack, its routines and autonomy and whether it passes its
checks; `--allow-untrusted` inspects a pack signed by a key you haven't
trusted yet. `check` runs those checks on a pack's folder, for pack
authors. `instances list` shows which pack each assistant came from.
See [Vertical packs](../developer/05-vertical-packs.md).

### `aivyx-pa notify`

Notification delivery history.

```
aivyx-pa notify history [--target <name>] [--limit <N>]
```

## Inspection

### `aivyx-pa audit`

Export the tamper-evident audit log.

```
aivyx-pa audit export [--from <seq>] [--limit <N>] [--event-type <type>]
```

`--event-type` keeps one kind of event: `tool_call`, `scope_denied`,
`turn_started`, `turn_ended`, `memory_access`, `auto_notify_dispatched`,
`skill_auto_proposal`, `skill_invocation`, `store_unlocked`,
`federation_crossing` or `board_changed` (the older CamelCase names,
such as `ToolCall`, still work).

To verify the chain instead, run `aivyx-pa --verify-only`.

### `aivyx-pa cost`

How much you have used your models — turns and tokens per model — read
from the audit log. Local models cost nothing, so there is no dollar column
unless you set a `[pricing.<model>]` rate.

```
aivyx-pa cost [--today]
```

### `aivyx-pa routing`

Model routing: which model handled what, and why.

```
aivyx-pa routing status
aivyx-pa routing explain [--limit <N>]
aivyx-pa routing allow-shared <session-id>
```

`allow-shared` (old name `allow-cloud`, still accepted until 3.0) gives consent for one conversation to escalate to an endpoint
you labelled `locality = "shared"` — a server you marked less trusted, such
as one other people use. It is not a way to reach a cloud provider: aivyx is
local-only, and a model URL that isn't local is refused. See [Models and routing](../../guide/12-models-and-routing.md).

### `aivyx-pa identity`

Export or import your agent's federation identity (its signing key).

```
aivyx-pa identity export <path>
aivyx-pa identity import <path> [--force]
```

### `aivyx-pa federation`

Federation between your own PA instances, such as a laptop and a desktop
(preview: not covered by the 1.x compatibility promise yet). Step by step:
[`docs/FEDERATION_SETUP.md`](https://github.com/Aivyx-Agent/aivyx-pa/blob/main/docs/FEDERATION_SETUP.md).

```
aivyx-pa federation card
aivyx-pa federation peer add <id> <card> --address <host:port>
    [--verbs chat,task,search] [--scopes <scope,...>]
    [--ceiling manual|assisted] [--task-timeout-secs <N>]
aivyx-pa federation peer list
aivyx-pa federation peer remove <id>
aivyx-pa federation ping <peer>
aivyx-pa federation send <peer> <chat|task|search> <text>
```

- `card` prints this instance's peer card (`aivyx-peer-v1:…`) to paste
  on the other machine. The first run asks for the instance's federation
  id (or set `[federation] id` first when there is no terminal) and
  creates the keys. That first run refuses while a daemon holds the store:
  stop the daemon first. Once the keys exist, `card` works while the
  daemon runs.
- `peer add` checks the card and writes a `[[federation.peers]]` entry.
  It is also the grant: the default agent may send to every configured
  peer. `--verbs` is what the peer may ask this instance for (default
  `chat`). `--scopes` is the most a peer's task may use; a task needs at
  least one. `--ceiling` is `manual` (default) or `assisted`.
  `--task-timeout-secs` defaults to 900. Restart the daemon after
  `peer add` or `peer remove`.
- `ping` checks the link step by step (connect, handshake, key matches
  the card, the peer knows this instance) and writes nothing to the audit
  log. It works while the daemon runs.
- `send` sends one request and prints the reply. It refuses while a
  daemon runs on this instance; then use the federation tools from a
  session (Studio, terminal chat or a chat app) instead.

Bind the federation identity to a YubiKey so the key never leaves the
hardware. Only in a build with the `yubikey` feature (release binaries
don't have it; `aivyx-pa --help` lists the command only in such a
build), and it needs `pcscd`. Not covered by the 1.x compatibility
promise.

```
aivyx-pa federation yubikey-init <instance-id> <key-binding-path> [--card <serial>] [--overwrite-existing-key]
```

`--card` picks the card when more than one is plugged in;
`--overwrite-existing-key` replaces a key already on the card's signature
slot (you'll be asked to type the card's serial to confirm).

### `aivyx-pa tool-relevance`

Debugging aid: dump the keyword scores used to suggest tools. A developer
command: not covered by the 1.x compatibility promise.

```
aivyx-pa tool-relevance dump [--keyword-key <key>]
```
