# Access and settings

The **Settings** screen is where you control what matters most for safety:
how far your assistant can reach and how much it does on its own. Every
setting is a strip that says in words how it is set now. Open it to change
it. Nothing changes until you press **Save**, and what you picked stays there
until you save it or press **Put it back**.

## Access levels

Access controls which parts of your machine the assistant's tools can touch.
Set it with the **Reach** strip on Settings or with `aivyx-pa access set`. The
Studio's words for each level are in brackets:

- **Sandbox** *(the default; "Its own folder only")* — one dedicated folder, `~/aivyx-pa-sandbox`.
  The assistant reads and writes files only there. Safest.
- **Workspace** ("One folder you choose") — a folder you choose, such as a project. Files and shell
  commands work inside it.
- **Home** ("Your home directory") — your whole home directory: documents, projects, downloads.
- **Full** ("The whole machine") — the whole filesystem, system files included.
- **Custom** — the folder or folders you set in the config file.

Changing the level takes effect after a restart, and anything beyond the
sandbox asks you to confirm first — you can't widen access by accident, and
the assistant can never widen its own.

Some files stay off-limits at every level: your SSH keys, cloud
credentials, `.env` files, and Aivyx PA's own encrypted store. See
[Security and privacy](17-security-and-privacy.md).

> **The confirmation safety net.** Whatever the access level, deleting or
> overwriting a file, deleting memories or schedules, sending email or web
> data, typing or clicking in your apps, using a tool of an MCP server you
> added, or dispatching an order **stops and asks you first** — an *Approval needed* card in the Studio, `Approve? [y/N]`
> in the terminal, and in chat apps you reply "yes". The assistant can never
> approve on your behalf. Access sets the boundary of what's reachable; the
> confirmation protects the consequential actions inside it.

## Autonomy

Autonomy is how much your assistant does on its own. Set it with the **Alone**
strip on Settings or with `aivyx-pa autonomy set`:

| Level | What changes |
|---|---|
| **Manual**<br>"Asks before every change" | Every change it makes — saving a note, writing a file, running a command — asks first. Looking things up doesn't. |
| **Assisted** *(default)*<br>"Asks before what can't be undone" | Only irreversible steps ask. |
| **Supervised**<br>"May work through its backlog alone" | As assisted, and it may work through its backlog on its own (the [autonomous loop](15-autonomy-and-routines.md)); a step an unattended run would have to refuse is parked for your review instead. |
| **Autonomous**<br>"Works on its own" | As supervised, and routines it creates start without waiting for your approval. |
| **Unleashed**<br>"Deletes and overwrites without asking" | For a dedicated, isolated machine only: as autonomous, and deletes and overwrites stop asking — unless you've set `confirm_destructive` under `[access]` yourself. |

Two things hold at every level:

- **Unattended runs never wait for an answer.** A routine, the loop or a team
  mission that reaches an irreversible step never takes it on its own: it
  refuses it, or — at *supervised* — parks it for you to approve later.
- **Only you can raise it.** The assistant can never change its own
  autonomy or access.

You can also set a different level for one area — say, manual for email
but unleashed for files — in the config file; see
[Autonomy and routines](15-autonomy-and-routines.md), which also covers
[reviewing parked steps](15-autonomy-and-routines.md#reviewing-parked-steps).

## Budgets

Aivyx PA is local-only, so models cost nothing and there are no dollar caps
(a money cap in the config is refused). `aivyx-pa cost`
shows turns and tokens per model, recorded on the same audited trail as
everything else. To bound long autonomous jobs, use token or run caps in the
config (a team mission's `per_mission_tokens`, the loop's `max_run_tokens`).

## Also on this screen

- **Repeats** — whether a reply that keeps repeating the same few steps is
  stopped.
- **Model** — the model and provider in use.
- **Recall** — whether it looks for memories that fit what you say, by their
  words or by their meaning.
- **Meaning** — the model that finds memories by what they mean, if any.
- **Messages** — whether the assistant may write to you first (rarely, and only
  for a concrete reason, such as a reminder that's due), and through what.

Settings are read when the daemon starts, so after saving, restart it. The
Studio says so at the top of the page until you have:
`aivyx-pa daemon stop && aivyx-pa daemon run`, or **Restart daemon** in the
desktop app's tray menu. To
change the model or server, run `aivyx-pa init` again.

## Everything is audited

Changing a setting, like every other action, is written to your assistant's
tamper-evident log. You can review the history of what changed and when.
