# Playbooks (preview)

A **playbook** is a task your assistant has done once, saved as a fixed
list of steps, each with a check. Running it again repeats the same steps
in the same order, without the assistant working the task out again. A
run stops at the first step whose check fails and tells you which one.

Playbooks are a preview: they may change in a later version. They need the
assistant running in the background (the daemon), which is how the Studio
runs anyway.

## Make one

The easiest way is to let the assistant do the task once, then freeze
that conversation's steps into a draft from the terminal:

    aivyx-pa playbook freeze --session <id> --last 2 --out write-and-read

The draft lands in your playbook folder (`~/.aivyx-pa/playbooks/`). Every
step's check says `TODO`, and a draft can't run until you replace each one
with a real check, for example `check = { exit = 0, output_contains = "ok" }`,
or `check = "none"` if you really don't want one. Turn values that change
between runs into params. Then:

    aivyx-pa playbook check write-and-read

The session id is printed by `aivyx-pa --headless`, and the Studio's
**Sessions** page lists open conversations. The assistant remembers only
the last 50 steps of each conversation, and forgets them when it restarts.

## Run one

Open **Playbooks** in the Studio, under **Team**. Each playbook shows its
description and anything that stops it from running. **Show its file** shows
what it will do; fill in its params and choose **Run it**. The report says
which steps passed. One run at a time; closing the tab stops the run
before its next step.

From the terminal:

    aivyx-pa playbook list
    aivyx-pa playbook run write-and-read "line=hello"

A run you start yourself asks nothing more: starting it is your approval.

## When the assistant runs one

The assistant can list your playbooks and ask to run one. You get one
approval showing the whole plan: every step, what it sends, and how it is
checked. Read it: approving it also approves the steps' own prompts (such
as overwriting a file). Each step still needs the assistant's normal
permissions, and secrets stay [secret handles](22-secret-handles.md). If
the playbook changes while you decide, nothing runs and the assistant has
to ask again.

Playbooks can use [field notes](21-field-notes.md) (`{{note:nas01.address}}`)
so one playbook works for several machines.

## On a schedule

A routine can run a playbook instead of a prompt, with no model involved:

    [[schedule]]
    name = "nightly-probe"
    cron = "0 0 2 * * *"
    playbook = "probe-nas"
    params = { host = "nas01" }

It runs only if the playbook says `unattended = true`; otherwise it is
refused and you are told to check it. A frozen draft is never unattended.
A scheduled run asks nobody: every step runs as if you had approved it
(no `manual` or `confirm_destructive` prompt, no approval for sending
email, nothing parked for review), so set `unattended = true` only on a
playbook whose every step you'd approve unseen.

## Learn more

See `docs/PLAYBOOKS.md` for the full file format, checks, captures and
limits, and the [command-line reference](../manual/reference/01-cli.md#aivyx-pa-playbook).
Playbooks work in the main chat, the autonomous loop, standing agents,
board work, voice and after a role switch; not for team specialists,
chat-app sessions, aivyx-coder workers or federation peers.
