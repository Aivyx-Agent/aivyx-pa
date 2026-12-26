# The Studio screens at a glance

Every screen belongs to one of five places, named at the top right:
**Line**, **Memory**, **Team**, **Record** and **Settings**. Under the title is
the row of screens in the place you're in. A yellow number beside a name says
how many things there wait for you. **Search** (or **Ctrl+K**) jumps to any
screen by name, and **Help** opens the guide page about the one you're on.

| Place | Its screens |
|---|---|
| **Line** | Today, Missions, Board, Schedules, Reminders, Loop |
| **Memory** | Memory, Wiki, Graph, Field notes |
| **Team** | Agents, Teams, Skills, Playbooks |
| **Record** | Audit, Sessions, Notifications, Documents, Gallery |
| **Settings** | Settings, Models, MCP, Tools, Secrets, Voice, Guide |

The model in use, whether the record is intact, and the switch between the dark
and light theme are at the top of **Record** and **Settings**. **Create** is in
Settings until your assistant has a name.

Some of these have their own page in this guide; this is the map.

| Screen | What it's for |
|---|---|
| **Create** | The guided setup that gives your assistant its identity (see [Create your agent](03-create-your-agent.md)). |
| **Today** | The Line itself: your conversation, what waits for you, what was done and what comes next (see below). |
| **Missions** | Give the team a larger job and follow it. A mission opens to its steps, who does each, and what waits for what (see [Chat & missions](04-chat-and-missions.md)). |
| **Board** | Work that goes on for longer: goals, projects and tasks, who does them, and what waits for you to look at (see [Board](20-board.md)). |
| **Schedules** | Routines that run at set times: yours, your config's, and ones the assistant suggests (see [Autonomy & routines](15-autonomy-and-routines.md)). |
| **Notifications** | Where your assistant can reach you outside the Studio, and what it has sent. |
| **Loop** | A list of tasks your assistant works through on its own. Add one, take one off, start and stop it, and read what it wrote down on the way. |
| **Reminders** | What it will remind you of, by day. Tick one off, or put it off for an hour or a day. |
| **Memory** | Everything your assistant has learned, by topic and by day, with search, a map, and the memories that don't agree with each other (see [Memory](05-memory.md)). |
| **Field notes** | Facts about your machines and services: the ones suggested to you and the ones you approved (see [Field notes](21-field-notes.md)). |
| **Wiki** | Your assistant's knowledge as readable per-topic pages (needs the smart memory profile). |
| **Graph** | Your assistant's knowledge as a map of things and the named relationships between them (needs the smart memory profile — see [Memory](05-memory.md)). |
| **Settings** | How far it reaches, how much it does alone, its memory and when it may write to you (see [Access & settings](08-access-and-settings.md)). |
| **Agents** | What you told your assistant, what it learned about you, and the changes to its character it suggests (see [Skills & personality](06-skills-and-persona.md)). |
| **Skills** | What your assistant has learned to do, and how well each skill works. Teach it one here. |
| **Teams** | Your team: its lead and specialists, and what each may do (see [Teams](07-teams.md)). |
| **Documents** | The files your assistant can reach. Open one to read, change, rename or delete it (see below). |
| **MCP** | External tool servers: how each one is doing, and adding, trying, changing and removing them. |
| **Tools** | A searchable catalog of every tool your assistant has, with the permission each one needs. A family of tools opens to its tools, and a tool to what it does, who can use it and the full text the model reads. |
| **Audit** | Everything the assistant did, in a log that shows if it was altered (see below). |
| **Sessions** | What is connected to your assistant right now — each Studio tab, terminal chat and chat app, with its trust level and when it last sent a message. A session leaves the list when its tab or app closes; ones quiet for 30 minutes fold into one strip. |
| **Gallery** | Browse images your assistant has generated through a connected ComfyUI server. |
| **Models** | Which models routing can choose from, what's loaded, and which one this conversation uses, which you can change (see [Models & routing](12-models-and-routing.md)). |
| **Playbooks** | Fixed sequences of steps that run without the model (see [Playbooks](23-playbooks.md)). |
| **Secrets** | Passwords and keys your assistant can use without seeing them (see [Secrets](22-secret-handles.md)). |
| **Voice** | Set up talking to your assistant out loud. |
| **Guide** | This guide. |

## The Line

The Studio opens here. Every job is a **strip**, and the red line across the
page is **now**:

- **Above it** is what's still to come: messages you've queued, routines with
  their next time, and reminders.
- **On it**, in yellow and pulled out to the right, is what **needs you**: a
  step your assistant wants to take, a mission at a gate, a parked step, a
  proposal, a reminder that is due. Yellow means nothing else in the Studio.
- **Below it** is what's running, then what's done, newest first. A failure
  says **Failed** in red.

Click a strip to open it. Its page shows the work: the reply, the change to a
file, the command and what it printed. A strip that waits shows what would
happen, with every detail of the step, and the buttons to answer it.

What your assistant did while you were away is here as well, written straight
from the record with fixed wording: no model is involved. The record keeps only
a hash of each call's details, so such a line can say "I made 3 changes" but
not to which files.

Write at the bottom of the page. **Send** makes a new strip; **Give to the
team** starts a mission with the same words. While a reply is running, what you
send is queued, and **Take back** returns it to the box. **Stop** ends the
running reply.

If the connection to your assistant is lost, the page says so and connects
again by itself. It is then a new conversation, and the page tells you that too.

## Documents

A file browser scoped to exactly what your assistant can reach (set by your
access level). Browse folders, open files, and make edits. Anything destructive —
deleting a file, overwriting one — is confirmed first, and every change is
recorded.

## Voice

Aivyx PA can talk and listen. Voice runs as a local loop on your own machine — your
audio is processed locally, not streamed to a cloud service. The Voice screen is
where you configure it and see whether it's ready; you start a voice session from
the command line.

## MCP servers

MCP is an open standard for plugging external tool servers into an assistant —
things like a GitHub connector, a database, or a web-search service. You add
one on the **MCP** screen or in your config file. The screen shows whether each
server connected, how many tools it offers, and what it wrote if it failed.
**Try it** starts a server once with what the form says, before you save it. A
server you add, change or remove takes effect after a restart. This is how you
extend your assistant with capabilities beyond what ships in the box.

## The record

The pages under **Record** use strips too, without a now line. Press a strip to
open it and again to close it.

**Audit** lists what was done, newest first: when, what kind of step, what it
touched and how it ended. A strip opens to every field of its entry, its number
and its seal. Entries that only go with another one, such as a reply starting
or tokens counted, are left out until you press **Show everything**; the page
says how many. A step that failed or was refused is never left out. **Check
again** goes over the seals of the whole log.

**Notifications** starts with where your assistant can reach you and the
accounts it sends from. Open one to change it. Below is what was sent, and what
could not be sent and why.

**Documents** shows one folder at a time, in the assistant's **Workspace** or
in the **Files** you gave it access to. A file opens on its own strip.
Markdown is shown as it reads until you press **Change the text**. If you press
something else with unsaved changes, the page asks you to save or drop them
first. A folder can be deleted once it is empty.

## Gallery

If you run [ComfyUI](https://github.com/comfyanonymous/ComfyUI) locally, your
assistant can generate images when you ask it to, and this is where you see the
results. Each image shows the prompt that produced it and when it was made,
newest first; click one to view it full-size.

To connect one, add an MCP bridge server (for example
[`comfyui-mcp-server`](https://github.com/joenorton/comfyui-mcp-server)) as an
`[[mcp_server]]` entry named `comfyui` in your config file:

```toml
[[mcp_server]]
name = "comfyui"
command = "/path/to/comfyui-mcp-server/venv/bin/python"
args = ["/path/to/comfyui-mcp-server/server.py", "--stdio"]
env = { COMFYUI_URL = "http://localhost:8188" }
```

Restart the daemon and the Gallery screen picks it up automatically. If no
`comfyui` server is configured, the screen just explains how to add one —
there's nothing else to set up here.
