# Terminal and command line

Everything the Studio does, you can also do from a terminal — and a few
things (setup, the background service, scripting) start there. This page is
the everyday tour; every command and flag is in the
[command-line reference](https://github.com/Aivyx-Agent/aivyx-pa/blob/main/docs/manual/reference/01-cli.md).
`aivyx-pa --help` lists them too, and `aivyx-pa <command> --help` explains
one.

## Three ways to chat from a terminal

**Plain chat** — just run:

```sh
aivyx-pa
```

Type a message and press Enter; the reply streams in as it's written.
Press **Ctrl-C** to stop a reply, and **Ctrl-D** to leave. When the
assistant wants to do something irreversible it shows what and why, and
asks `Approve? [y/N]` — type `y` to let it, anything else to refuse. This
is also the one to use when piping text in from another program.

**The terminal UI** — a full-screen app that shows your conversation, what
waits for you and what is next, all on one line:

```sh
aivyx-pa tui
```

Everything is a *strip*, and the red line means *now*. Below it are the
replies and the steps they took, the newest first, with what was done since
you were last here further down. Above it is what comes next: reminders,
routines and queued messages. Yellow strips rest on the line because they
wait for you: a step it wants to take, a mission at a gate, a parked step or
a change it proposes to itself. The open strip shows its page, with every
argument of the step you are asked about and, beside it, why it wants to.

| Key | What it does |
|---|---|
| Enter | Send (Alt+Enter starts a new line); a message sent during a reply waits its turn |
| ↑ / ↓, PgUp / PgDn | Scroll the open strip, then open the next one |
| Ctrl+↑ / ↓ | Open the strip above or below at once |
| Tab | Pick up the next strip that waits for you, or complete a `/command` |
| `y` / `n` | On a strip you picked up: sign it, or send it back |
| `d` | Send it back and say why; the assistant is told |
| `a` | Show the end of a long one |
| Esc | Back to the reply; take back a queued message; stop the reply |
| Ctrl-C | Stop the reply, or quit when there is none |
| Ctrl-Q | Quit (the assistant keeps running) |

When the reply itself waits for your answer, its strip takes the keyboard
right away: `y` signs it, and `n`, Enter and Esc all send it back. It
answers itself "no" after ten minutes. Anything else that waits needs Tab
first, so nothing you type for the conversation can sign it.

It also has commands of its own: `/mission <goal>` gives a job to the team,
`/done` and `/snooze` tick off the open reminder or put it off for an hour,
`/record` shows what was done from the audit trail, `/tools` lists the
tools, and `/help` lists all of it.

`--theme light` suits a light terminal, and `--theme terminal` keeps your
terminal's own background. `NO_COLOR` is respected.

**One task from a script** — no conversation, just the answer:

```sh
aivyx-pa --headless "Summarise today's calendar"
echo "Tidy the notes folder" | aivyx-pa --headless
```

Nobody is there to approve anything, so a headless task refuses
irreversible steps instead of waiting. It needs the background assistant
already running (`aivyx-pa daemon run`, or the installed service). The exit
code tells a script what happened: `0` done, `3` refused at an approval (or
it needed consent for a less-trusted server), `1` anything else. Good for cron jobs and shell
scripts.

All three talk to the same background assistant, so a conversation in one
shares memory with the others. If it isn't running yet, `aivyx-pa` and
`aivyx-pa tui` start it for you (when your passphrase is stored).

## Commands inside a chat

These work in plain chat, the terminal UI, the Studio and the chat apps:

| Command | What it does |
|---|---|
| `/models` | Which models routing can choose from |
| `/models why` | Why it chose the model it did |
| `/model <name>` / `/model auto` | Pin this conversation to a model, or let routing choose again |
| `/allow-shared` | Let this conversation use a server you labelled less trusted (see [Models and routing](12-models-and-routing.md)) |

## The commands you'll use most

| Command | What it does |
|---|---|
| `aivyx-pa init` | First-time setup, or change the local model or server |
| `aivyx-pa doctor` | Check everything and say what to fix |
| `aivyx-pa studio` | Print the Studio sign-in link |
| `aivyx-pa daemon status` / `stop` / `run` | Check, stop or start the background assistant |
| `aivyx-pa daemon install` | Run it as a background service that starts at login |
| `aivyx-pa access show` / `set <level>` | See or change how far it can reach |
| `aivyx-pa autonomy show` / `set <level>` | See or change how much it does on its own |
| `aivyx-pa memory` | Browse, search and tidy its memory |
| `aivyx-pa learning` | What it has learned recently |
| `aivyx-pa skills` / `persona` / `profile` | Its skills, character and your Profile |
| `aivyx-pa team` | Run and manage team missions |
| `aivyx-pa loop` | Stock and run the autonomous backlog |
| `aivyx-pa cost` | What your model use has cost |
| `aivyx-pa connect` | Connect Gmail, Calendar, Drive or Contacts |
| `aivyx-pa instances` | List, create or remove separate assistants |

## Roles and instances on the command line

- `--role <name>` starts a conversation as one of your
  [roles](https://github.com/Aivyx-Agent/aivyx-pa/blob/main/docs/manual/reference/02-configuration.md);
  `aivyx-pa --print-role` shows what the active role can do.
- `--instance <name>` talks to one of your
  [named instances](16-named-instances.md) instead of the default
  assistant. It works with every command.

## Keeping it running

`aivyx-pa daemon install` sets up a background service — a systemd user
service on Linux, a launch agent on macOS — so your assistant starts when
you log in, runs routines on time and keeps the Studio available. On Linux,
read its log with `journalctl --user -u aivyx-pa-daemon -f`.
`aivyx-pa daemon uninstall` removes it again.
