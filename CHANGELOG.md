# Changelog

All notable changes to Aivyx are recorded here. This project adheres to
[Semantic Versioning](https://semver.org). Dates are ISO-8601.

## [Unreleased]

### Security

- More actions ask you first. Until now these ran without asking, below the
  `manual` level: typing, pressing keys and clicking in desktop apps
  (`app.type`, `app.key`, `app.click`), `web.post`, and every tool of an MCP
  server. They ask at every autonomy level now, as sending email does.
- Deleting memories, schedules, file watches, webhooks, budget entries, tasks
  and health checks, `memory.gc` and `ollama.pull` ask too. Like file deletes,
  they stop asking at the `unleashed` level.

- What the agent saves from a web page, a file or another outside source keeps
  its label. Memories, notebook files and loop notes stored while such text was
  in view, or copied from it later in the conversation, are marked. The model is
  told not to follow instructions in them when it reads or recalls them.

### Added

- `fs.search` finds files by name and lines by text, `fs.edit` replaces a piece
  of text in a file, and `fs.move` moves or renames without ever replacing
  anything. They use the `fs.read` and `fs.write` permissions and the same
  guards. If a role has a `tool_allowlist`, add them there.
- `fs.read` reads long files to the end: pass the returned `next_offset` as
  `offset`.

### Fixed

- `fs.read` no longer calls a long text file binary when its limit falls inside
  a character.

### Changed

- Unattended runs (routines, webhooks, the loop, headless) refuse these
  actions, or park them for your review at `supervised`. If a routine needs an
  MCP server you trust, set `ask_first = false` in its `[[mcp_server]]` entry.
  The built-in web search runs without asking, as before.

## [2.9.0] - 2026-12-29

### Security

- The agent can't read or change Aivyx Wardcorn's settings and its list of
  decoys any more. The file, data and Git tools and `shell.exec` refuse
  `~/.config/aivyx-wardcorn` and `~/.local/state/aivyx-wardcorn`, also where
  `XDG_CONFIG_HOME` and `XDG_STATE_HOME` move them. Confined commands can't
  reach them either (aivyx-blocks 1.5.0).

### Added

- Every process that Aivyx PA starts for the model has `AIVYX_AGENT_COMMAND=1`
  in its environment. A program that is only for you can refuse to run then,
  as Aivyx Wardcorn's `wardcorn` does.
- If Aivyx Wardcorn runs on the same Linux computer, Aivyx PA tells it when a
  tool refuses the agent a file with secrets, or a change to something that
  runs later. The report holds the path and the tool's name, never contents,
  prompts or commands, and stays on the computer. Without Wardcorn nothing is
  sent. For Aivyx PA in a container, mount Wardcorn's report folder (see
  `docs/DOCKER.md`).

## [2.8.1] - 2026-12-28

### Security

- On Linux, another program in the same desktop session could break a call to
  the system keyring or a notification of the desktop app (RUSTSEC-2026-0724 in
  `zbus`). It could read nothing this way. The fixed `zbus` is in now. A
  passphrase saved in the keyring is found as before.

## [2.8.0] - 2026-12-27

### Security

- `git.diff` showed the contents of a tracked file that can hold secrets
  (`.env`, keys), and `git.commit` committed one, though the file tools refuse
  them. A diff now only names such a file, and a commit with one in it is
  refused. `[access] allow_sensitive_paths` allows a file for these too.
- A team mission kept no `manual` level: its agents made changes without
  asking. Nobody is there to ask during a mission, so in a `manual` area a
  change is now refused and the step says why. A team that worked at `manual`
  before needs that area at `assisted` or higher.
- The daily budget now also applies to the turns of a team's agents.
- A conversation that touched something sensitive (`[routing.sensitive]`) stays
  off shared models in the terminal, voice and chats without the daemon too, as
  it did with the daemon.

### Changed

- Every agent, wherever it is started, takes its rules (levels, limits,
  checkpoints, scans, secrets) from one place, and every tool that opens files
  gets the secret-file guard when it is built. Neither can be left out.
- Replies from model servers are read by `aivyx-modelserver`, the crate
  aivyx-coder uses too, so what is learned about a server helps both.
- The context size is also found on Lemonade Server, and on a llama-server
  router, which is now asked about the model in use.

### Fixed

- A reply that broke off, because the model server failed or the connection
  ended, was taken for the whole answer. It is now an error. This goes for
  OpenAI-compatible servers and for Ollama.
- Tool calls were lost or mixed up when a server sent one together with text,
  gave several calls the same number, or, with Ollama, sent them one by one:
  only the last was run.
- Tool calls sent without an id shared an empty one, so their results couldn't
  be told apart.
- Tool arguments that weren't valid JSON ended the turn. The model now gets an
  error it can act on, and a bad call in the history no longer makes every
  later request fail.
- Two user messages in a row, as after a failed turn, are sent as one: strict
  chat templates (Gemma, Mistral) refused them.
- A tool call with a very high number could use up all memory.
- When the model that checks whether work is really done can't be reached, or
  gives no clear answer, the work no longer counts as checked. A story nobody
  reported as done stays open. One the assistant reported as done, and a team
  mission, are done and say that the result couldn't be checked, and why.
- Memory and the character no longer show "no contradictions" when there is no
  model to look, or when some memories couldn't be read. Approving a change to
  the character says when nobody could check it against the rest.
- With a spending limit set, a turn that costs money is refused, and a loop
  stops, when what was spent so far can't be read. It counted as nothing spent.
- `aivyx-pa doctor` names what it couldn't check in its last line instead of
  saying "Looks good". It asks the embedding server for a real embedding, also
  one that isn't Ollama; tells a model list it couldn't read from a missing
  model; and no longer calls every model address local when a team pack couldn't
  be loaded.

### Removed

- The Python example projects `examples/python-channel` and
  `examples/python-tool`. `aivyx-pa tool init` writes a working tool project in
  Rust; `docs/CHANNEL_SDK.md` and `docs/TOOL_SDK.md` still describe the
  protocols for any language.

## [2.7.0] - 2026-12-27

### Added

- `[agent] context_window`: the size of the model's context, for a server that
  doesn't report it or to use less of it.
- `budget.list` shows budget entries with the ids that changing and deleting
  need. `budget.record` and `budget.update` take a `date`, for an expense of
  another day.
- `data.csv` and `data.xlsx` read long files in parts (`skip_rows`), `data.pdf`
  a range of pages (`first_page`, `last_page`).
- Voice settings that were documented but did nothing now work: `[voice.vad]`,
  `[voice.image]` and `abort_requires_double_enter`.
- Starting the desktop app again brings its window back.

### Changed

- Aivyx PA asks the model server how large its context is (llama-server,
  aivyx-broker, vLLM and others that report it, Ollama) and uses all of it. It
  used to assume 8,000 tokens for most servers and 128,000 for an
  OpenAI-compatible one. Until a server answers it assumes 16,384. The tool
  list and room for the reply now count toward the limit.
- More shell commands ask first: `trap`, `coproc`, `git commit --amend`,
  `git pull --rebase`, `git submodule foreach`, `git bisect run`, `make clean`
  and its like, removing containers, volumes, cluster resources or software,
  and stopping services.
- Each turn has its own per-turn tool limits. A call you approved counts once.
- `[rate_limit]` also covers team missions and `role.switch`, which skipped it.
- In voice, the reply is also shown on the screen while it is read aloud. Code is
  shown but not read, and headings, links and lists are read as plain words.

### Fixed

- Every `aivyx-pa mcp recipes` entry works when pasted. The sandbox couldn't
  start any program, tokens arrived as the text `${...}`, `time`, `fetch` and
  `sqlite` named packages that don't exist, and `postgres`, `memory` and
  `puppeteer` were set up wrong. The sandbox also hides other programs now.
- `/image` sends the picture in a chat through the daemon, where it was sent as
  plain text. The terminal interface has it too.
- Chats that run without the daemon (`--no-daemon` and the chat apps) fill in and
  hide secrets, know the field notes and can run playbooks.
- In the terminal interface, a note you were writing for a held action is kept
  when the action stops waiting or the connection is gone.
- In the Studio, a file stays open when its rename or delete is refused, renaming
  can't lose unsaved text, "Add a place" no longer replaces a place with the same
  name, and an empty token form can't be saved.
- `aivyx-pa ... | head` ends quietly instead of with a crash message.
- `aivyx-pa learning` can't be made to control the terminal by a topic's name.
- Two MCP servers with the same name are refused at the start; one used to hide
  the other. This includes two `[[mcp_server]]` entries.

- A reply no longer fails when a network packet ends in the middle of a line.
- A tool call is no longer lost when a server ends it with `stop`. One cut off
  by the length limit is named in the reply.
- Stop also stops the actions still waiting in the same step, and git commands,
  which had no time limit either.
- `git.commit` leaves what you had already staged out of the commit.
- Overwriting a file keeps its permissions, in `fs.write`, the data tools and
  Documents.
- A command that runs out of time returns what it printed.
- An approval that is taken back ("ok, don't do that") is not an approval.
- A reminder that was set is no longer followed by a note that it wasn't.
- Trimming an old conversation never leaves a tool's answer without its call.
- Tool calls that Qwen models write as text keep file names and JSON content as
  written.
- An optional field a model fills with `null` counts as not given.
- A model server that doesn't answer can't hold up memory recall for more than
  half a minute.
- Notes in the agent's workspace are filed under your local date.
- Remembering something in a topic with hundreds of entries took seconds; it no
  longer rewrites the whole topic, and no longer marks it all as read.
- A long note is no longer replaced by one that differs in a word or two ("every
  Tuesday", "every Thursday"). Only a note that contains all of the old one
  replaces it.
- Something forgotten while it was being read no longer comes back.
- Memory clean-up also removes the search data of what it deletes, which could
  crowd out good matches. Data left by older versions is removed at start.
- `memory.search` finds a role's or chat's own notes when others fill the first
  results, and leaves out internal records.
- Several large files read in one step are cut to fit the model's context.
- Team missions know the size of the model's context, so a long step no longer
  outgrows it.
- With bubblewrap installed, a `[[tool_process]]` set up by program name
  (`command = "aivyx-gmail"`) or under another name than its own folder
  (`name = "aivyx-drive"`) never started. Host names now also resolve in the
  sandbox where systemd-resolved manages them.
- An MCP server or tool process that never answers no longer keeps Aivyx PA from
  starting, and Stop and the time limit work on its calls. A tool that crashes or
  returns more than 16 MiB gives an error instead of no answer. A tool process
  that stops at start says why in the log.
- One MCP call that was stopped no longer makes every later call to that server
  fail. All of a server's tools are found, also when it lists them in pages.
- A knowledge wiki page for a topic like "meetings" can be opened. The same
  topics can be read back from memory with `canonicalize_topics` on.
- Two audit entries written at the same moment always reach the disk in order.
- Changing the access level, in the Studio or with `aivyx-pa access set`, takes
  effect after a default setup: `aivyx-pa init` wrote `[fs] root`, which won
  over every level. Choosing a level now removes that setting.
- Folders in `aivyx-pa.toml` and the environment can start with `~/`.
- Two `[[role]]` entries with one name give a warning.
- Stopping PA waits (up to 5 seconds) for the last audit entries to be saved.
- Changing a setting replaces `aivyx-pa.toml` whole, so a crash or a full disk
  can't leave half of it, and a new one is never readable by others.
- Settings in a section PA created can be cleared again: going from access
  level `workspace` to `home` kept the old folder. Servers, targets, schedules
  and peers written as an inline list (`mcp_server = [{ … }]`) are kept.
- A file watch ran again and again when its run read or wrote the watched files,
  stopped after the first save in editors that replace the file, and could start
  on a half-written file. It now runs once the files have settled, never twice at
  the same time, and picks up a changed prompt within a minute.
- Changing, pausing or deleting a routine or webhook while it runs is no longer
  undone when the run ends.
- A reminder that couldn't be delivered is tried again for a day instead of
  being dropped.
- `notify_when = "on_failed"` also reports runs that hit the step limit, repeated
  themselves or needed an approval nobody could give.
- Approving a parked step no longer blocks the review list and other runs until
  it ends, and a step cut off by a restart can't be run a second time.
- The first Studio opened after a crash no longer hangs. A request that arrives
  in pieces is read whole.
- `webhook.create` and `webhook.list` give the address with your `webhook_port`.
- `file_watch.create` refuses a path that could never fire.
- The Studio's other pages no longer wait for PA to finish its reply, nor for an
  approved step to end.
- After a mission's gate was approved in a chat or the terminal session, every
  later message got the answer to the one before it. What the mission did next is
  now shown.
- One error from the daemon no longer comes back for every message after it.
- Notifications in the Studio and `aivyx-pa notify history` show the newest; they
  showed the oldest.
- A persona proposal you had already approved or rejected could still be applied
  again.
- After a crash PA says which sessions and turns were cut off; the list was
  always empty. The first command after one no longer reports a failure for
  something that worked, `aivyx-pa daemon stop` among them.
- What PA learns about which tools and skills help comes from the turn itself,
  not from routines or chats that ran at the same time.
- Memory search leaves out internal records when it falls back to keywords.
- PA no longer grows a little with every command and Studio page opened.
- With a model that thinks before it answers, the check that a story or mission
  was really done ran out of room, gave no verdict and passed everything.
  Planning a team mission, the knowledge wiki and graph, and drafting persona
  and skill proposals could come out empty for the same reason.
- That check no longer turns down finished work because the task had words like
  MUST or NEVER in capitals.
- Approving a team mission's gate, or resuming a mission, in two places at once
  no longer runs it twice.
- A paused team mission can be stopped.
- A team mission stays "running" until its result has been checked. The board
  took it as done, also when it was then sent back.
- A team mission can still be stopped after its progress couldn't be saved, and
  one the autonomous loop started ends when it fails. When one step fails, what
  the others finished is kept. One unreadable mission no longer hides the rest.
- The autonomous loop's `gate_command` also runs after a story was handed to the
  team, and `aivyx-pa loop status` gives the reason a run really ended.
- What PA learns from your conversations counts each of them once. With
  reflection schedules that look back further than they are apart, the same ones
  were added again every time.
- Checks PA makes for itself no longer mark memories as recently used, which
  kept old ones from being cleaned up.
- PA starts again after a persona change, a proposal or a loop story couldn't be
  saved, for example on a full disk. The gap made its signed log look tampered
  with, and PA refused to start.
- "Remember…" is only taken from you. The prompt of a routine or trigger that
  began that way was saved as your own note, every time it ran. "Don't forget
  to…" is a task and no longer saved as a fact.
- When you answer a question from PA, it saves the question and your answer, not
  its whole reply, and nothing for "yes", "thanks" or the reply to "anything
  else?".
- What you forget is no longer brought up from its wiki page, and the page and
  the facts drawn from it are removed at the next sweep.
- Archived parts of long chats no longer take the place of memories in recall. A
  long memory no longer uses up `recall_token_budget` with text that isn't shown.
- A suggestion that is waiting for you, or that you turned down, isn't made
  again.
- An approved reflection is applied once, and its cards no longer stay open.
- Undoing an older name, profile or style leaves the newer one alone.
- The knowledge graph tries a topic again when the model didn't answer, and
  keeps the facts from an answer that was cut off.
- PA can't get around its 15-minute limit for its own schedules with two times
  close together.
- Chat apps work with a running daemon. `aivyx-pa --channel telegram` (and the
  other apps) refused to start next to one, and without one Telegram, Discord
  and Slack started but never answered. The bot now passes messages to the
  daemon, without your passphrase (Matrix still needs it), and answers by itself
  when none is running.
- A long answer reaches Telegram and Discord, as several messages. It was refused
  by the app, and the chat stopped answering.
- A chat goes on after a message couldn't be sent or the daemon restarted, and
  says so when the daemon can't be reached. The next message was lost.
- `/cancel` stops a running answer in Telegram, Discord and Slack.
- A board task you send back is shown its last result, so "make it shorter" works.
- `remind.set` refuses a time that has passed or is in milliseconds.
- A locked PA keeps running when a connection or an unlock attempt fails.
- The check for memories that contradict each other said there were none when
  the model couldn't be reached or its answer was cut off. It now says it
  couldn't check, in the Studio and in `aivyx-pa memory conflicts` and
  `aivyx-pa persona conflicts`. It also compares topics that hold one memory.
- `aivyx-pa --print-role` shows what a role without scopes of its own can really
  do. It left out about half of it, and showed the shell without its folder.
- The notice that a memory is about to expire follows `[[memory.retention]]`: it
  warned about memories that are kept for good, and not about ones with a
  shorter time.
- Drafting a team no longer fails because the model wrote a name with a space or
  used one twice, or because the draft was long.
- `mission.create` tells the model that it only writes a mission down. It
  promised that the mission would be carried out.
- When the model that judges recalled memories or your corrections numbers its
  answers or starts with a sentence, they are read, and for the right items.
- `obsidian.update_note` waits until added text is in the note. On a full disk it
  said the text was added, and the text was lost.
- Edits to `[[schedule]]`, `[[webhook]]` and `[[file_watch]]` blocks in
  `aivyx-pa.toml` take effect at the next start, `enabled = false` and removing a
  block included. Only the first version of each block ever counted. A routine
  you paused in the Studio stays paused. **After updating**: a block you edited
  before without effect is named in the log; change it once more to apply it.
- `aivyx-pa role import` adds a role that PA loads. It wrote it in a form that was
  ignored. The new role gets the prompt and tools of the role it builds on, plus
  what the draft adds.
- A passphrase with a backslash, quotes or spaces at its ends works for the
  background service. systemd read another one from the file.
- `aivyx-pa keyring set` and `daemon install` refuse a passphrase that doesn't
  open your PA's store. The service kept restarting with it.
- `aivyx-pa daemon install` puts the working service back when a re-install fails,
  and works from folders with spaces or `%` in their name. `daemon uninstall`
  keeps your saved passphrase when no service is installed.
- Starting PA from the terminal waits up to two minutes for slow MCP servers. After
  ten seconds it gave up and then couldn't open the store.
- `aivyx-pa lock` works after an upgrade while PA was running.
- `aivyx-pa profile edit` accepts an editor with options (`code --wait`), and keeps
  your text when it can't be used.
- `aivyx-pa team init` writes the team file where PA reads it, not in the current
  folder. `access set --root` accepts a relative folder.
- Installing a newer version of a pack switches to it. The old version stayed in
  use.
- `aivyx-pa doctor` finds an Ollama model named without a tag, and no longer reports
  an empty reply from a model that thinks first.
- `aivyx-pa cost` no longer crashes on long model names with accents, and `init`
  writes folder names with quotes or backslashes correctly.
- The bundled web reader no longer crashes on some Turkish pages, reports an error
  page as an error, and stops downloading at 10 MB.
- Stopping a chat app with SIGTERM saves its last audit entries.
- In the Studio:
  - A routine for several days names them all. One for Monday and Wednesday was
    shown as "every Monday".
  - Field notes you wrote out are written out again after a change. "Save as a
    file" gave you the old ones.
  - Naming a team member no longer makes it the lead when you type past the
    lead's name.
  - Switching between Workspace and Files clears the list at once. A file could be
    opened, or deleted, in the other place.
  - A file with Windows line ends keeps them when you edit it.
  - A failed memory search says so. It showed the earlier results as found.
  - "What it learned" shows the newest changes when there are more than 500.
  - Sending a message again without a connection puts it back in the box, and an
    answer to a suggestion can be given again after the connection was lost.
  - Help on Secrets and Field notes opens their own chapters.
- In the terminal UI:
  - Ending it from outside (`kill`, a closing session) leaves your shell as it
    was. Typing stayed invisible until you ran `reset`.
  - A step you signed that then fails shows as failed, with the reason. It went
    back to waiting for you and could never be signed. The Studio did the same.
  - A notification that can't be sent and a step that lapses are shown while it
    is open, in the Studio too. You saw them only after opening it again.
  - A mission that can't start puts its text back in the box.
  - What a tool prints is no longer broken in the middle of a line.
  - `/record older` says when there is nothing older; it went back to the newest.
  - The hint for Esc is right when a message waits and there is text in the box.
- In Google Contacts:
  - Changing only a first name no longer erases the last name; the same for a
    company and the job title. Labels such as "work" stay on addresses you keep.
  - An update names the contact's source, which Google requires, and refuses to
    write when the contact changed since it was read.
  - The first search finds everyone. Google needs a request before it to fill
    its search list.
  - Deleting a contact that isn't there says so instead of "deleted".
- In Google Calendar:
  - All-day events can be created and moved, also to a time and back.
  - Adding a guest keeps the answers of the others. They were reset.
  - "Tomorrow" is the next date, not 24 to 48 hours from now, and an all-day
    event of today is "today", not "10 hours ago".
  - Two events with the same title and time on one calendar are both shown.
  - A time without an offset or time zone is explained instead of refused by
    Google, and an update with only a time zone no longer reports success.
- In Google Drive:
  - Files on shared drives can be found, read, changed and deleted, and all
    shared drives are listed, not the first ten.
  - Text files and Google Docs, Slides and Sheets come as text. They came
    encoded, as PDF for Docs and Slides, which a model can't read. Text can be
    uploaded as text too.
  - Filtering activity by several actions finds any of them; it found nothing.
    A filter by e-mail address, which Google doesn't give, is refused.
  - Searches in a folder and everything below it look into more than 100
    subfolders of one folder, and say when folders were left out.
- Lists from Gmail, Calendar and Drive can be read past the first page.
- Mail subjects and names with letters outside English arrive intact in other
  mail programs, also when long.
- Signing in to Google no longer fails when the browser opens a second
  connection. When a sign-in has ended, the error says to run `auth init` again.
- A Google service that stops answering fails after two minutes; it held the
  tool forever.
- In Notion:
  - A page is read to its end, with the blocks inside other blocks. It stopped
    after 100 blocks, and nested ones couldn't be read at all.
  - Ticked to-dos, tables, links, files and equations are shown, and so are
    formulas, rollups, relations and the end of a date range. They came empty.
  - Pages and additions of more than 100 blocks work. If adding stops halfway,
    the error says how far it came.
  - Links to pages work in place of ids, and a database shows its columns with
    their types and options.
  - Archiving a page twice is no error, and a busy Notion is asked again.
- In n8n:
  - Starting a workflow works. It used an address that n8n doesn't have; now
    the workflow's Webhook node is called, and the error says what is missing.
  - Ids given as numbers work, runs can be filtered by every status, and
    activating reports what n8n says.
- In Obsidian:
  - The tools find the vault when bubblewrap is installed. The sandbox hid it.
  - Text added to a note starts on its own line. It was glued to the last one.
  - Searches find note names, tags in the frontmatter, nested tags and tags in
    any language, give the right line numbers, and say when results were cut.
  - Changing a note keeps its permissions, and a crash can't leave half of it.
- Calls of 42 tools, most of them of the integrations, now say what they do
  ("Delete", "Read") where the Studio and the terminal show them.
- In Proton Mail:
  - The first call after a pause works. Bridge had closed the connection.
  - When Bridge doesn't confirm a message, the error says that it may have been
    sent. It read like a failure, so it could be sent twice.
  - A reply to a message that asks for answers elsewhere needs the address, and
    one to your own mail goes to whoever got it, not to you.
  - A search says when there are more results.
- `data.csv` reads files saved by Excel and others: UTF-16, Windows-1252, and
  semicolons or tabs between the columns.
- `data.xlsx` gives dates as dates, not as numbers like 46082. An old `.xls` or a
  file with a password gets a clear answer.
- `data.xlsx.write` keeps numbers as numbers, so they can be added up. Long ones,
  such as card numbers, stay whole.
- `data.pdf.write` writes accented letters, wraps a long title and says which
  characters it left out. Text in a script the font can't show is refused; it
  came out garbled, as accents did.
- `data.pdf` says when a PDF holds only pictures of text, and which pages it
  couldn't read. One bad page no longer loses the rest.
- The toolkit program starts without its `config.toml`, which only web search
  needs. It used to stop, and took tasks, budget and health checks with it.
- The budget's days, weeks and months begin at your midnight, not at midnight UTC.
- Tasks take a plain due date (`2026-06-01`), and the next due is listed first.
- `calc.eval`, `convert.units` and budget totals give 0.3 for 0.1 + 0.2.
- A task, budget entry or health check that couldn't be saved is no longer shown
  as if it had been.
- A server on your own network can be watched with `[access]
  allow_private_egress` on. Health checks run side by side, so one page that
  doesn't answer no longer delays the others.
- Web search without a key says where to put one; results come as plain text.
- The desktop tools (`[applications]`) work: PA didn't tell them where the
  display is, so every call failed. A screenshot is now shown to a model that can
  see images, a window that doesn't come up no longer blocks the tool for ever,
  and an empty desktop is an empty list.
- Image tools take back the path they returned, and refuse a wrong size, seed or
  strength; they used to ignore it. With bubblewrap installed they can write
  their images.
- `vision.generate_svg` no longer spends its answer on thinking, says when a
  drawing was cut off, and stops with the turn.
- Voice: Enter and `quit` work while the assistant thinks and speaks. A sound
  device or a sentence that fails no longer ends the program, and a reply that
  failed, timed out or needs your approval says so.
- Voice understands more: sound is converted without distortion, a stereo
  microphone no longer cuts you off twice as early, and silence is no longer taken
  for a word. `output_device` is used, and a wrong device name lists the right ones.
- The voice section of the install guide named settings that were never read, and
  left out that the build needs CMake.
- The desktop app opens on a Linux computer without the tray library; it crashed.
  Closing the window then quits.
- The desktop app finds a Studio on the port set in `[studio]`, and one given as
  `localhost`, by name, without a port or with `https://`. One that doesn't answer
  gets a page that says so.
- "Restart daemon" also restarts one the app didn't start. Quitting lets the
  daemon finish what it is writing, and the window no longer freezes meanwhile.
- Approval notifications come once, not again after each reconnect, survive a
  sleeping computer and pick up a changed sign-in token.
- "Open setup" tries the next terminal when one fails to start, and knows more of
  them.
- The kitchen pack works as `pack install` sets it up: its tools can read their
  settings, and `connect kitchen` no longer adds the same tools a second time.
- A kitchen order whose database function returns nothing is no longer reported
  as failed, which led to sending it again. When the answer is lost, the agent is
  told to check before it tries again.
- A kitchen tool that was given a note of the wrong type says so. It used to
  leave it out, also from food-safety records.
- The kitchen tools give up on a connection that has died, and name a setting
  that is empty.
- A wrong admin PIN for a security key says how many tries are left, and which of
  the two PINs was wrong or is blocked.
- A linked instance that stops reading no longer holds a connection for ever.
- Two programs that make the federation keys at the same moment end up with the
  same ones, and a crash can't leave half a key behind.

### Security

- Error text from tool servers is checked for injected instructions and marked
  as data, like their normal output.
- The file tools refuse Chrome, Chromium, Brave and Thunderbird profiles,
  tokens of the GitHub CLI, Cargo, PyPI, Vault and rclone, and shell histories.
- A bot without an allowlist answers anyone who finds it. Such a chat no longer
  gets your memories, profile, secret names or field notes, and can't add to
  your memory or change the persona. Set `chat_id` (Telegram) or
  `channel_id` (Discord, Slack) to use your own bot fully.
- MCP servers no longer inherit Aivyx PA's environment, which can hold your store
  passphrase and bot tokens. They get `PATH`, `HOME`, the locale and the like. If
  a server needs another variable, add it to its `env`.
- An MCP server can't have your API key sent to another address (`sse`), and no
  MCP server or tool process can offer a tool under the name of a built-in one.
- A web permission for part of a site can't be left with `..` in the address.
- Routines, webhooks and file watches run as the `role` they name. It was
  ignored: they ran as the active role, with its tools and permissions. **Check
  your triggers**: one that names a narrower role now has only that role's
  tools. One the agent set up can only name a role the agent may switch to.
- With `[studio] insecure_no_auth`, a web page could open the Studio's connection
  from another site by using a very long address.
- On Signal, only senders in `team_command_allowed_senders` can approve or reject
  a mission's gates, as in the other apps. **Add your number** if you do this
  from Signal.
- The bundled `web_read` tool keeps to the rules of `web.fetch`: it could read
  addresses on your own machine and network, also through a redirect.
  `[access] allow_private_egress` and `allow_egress_hosts` now apply to it.
- When a SerpAPI search failed, the error shown to the model held your API key.
- Files with secrets become owner-only also when they replace one that others
  could read. Config files are replaced whole, so a crash can't leave half of one.
- A document opened in the Studio can't load pictures from other servers, also not
  from a diagram in it. Opening a file your assistant wrote could send what the
  picture's address held to a stranger. The address is shown instead.
- The Obsidian tools open notes only. They could change Obsidian's settings and
  plugins, which are programs, and follow a link out of the vault when creating
  a note or searching.
- In the default sandbox a tool program can't change its own `config.toml`.
- Ids given to the Notion and n8n tools can't change the address of a request, and
  the n8n key isn't sent on when a server redirects.
- A crafted PDF or a very long calculation could crash Aivyx PA or its toolkit,
  and a small spreadsheet could unpack to fill the memory. The readers now have
  limits for size, unpacked size and time.
- Writing a document or file to a place outside the allowed folder was refused,
  but only after making the folders on the way there.
- A page watched by a health check could redirect to an address on your network.
  Redirects and what a name resolves to are now checked like in `web.fetch`, and
  an `[access] allow_egress_hosts` list covers health checks too.
- Screenshots were readable by other users of the computer and stayed in `/tmp`.
  They are in a private folder now, and the newest 20 are kept.
- `/image` in voice sent your `url_headers`, with any key in them, on to another
  server when the first one redirected there.
- The desktop app sent the local sign-in token to a Studio address that only began
  with `127.0.0.1` or `localhost`, such as `localhost.example.org`.
- A mission's words can't add links or formatting to a desktop notification, and
  the daemon's log written by the desktop app is readable by you only.
- An error in a settings file names the line and the setting without showing the
  line. The text went to
  the log, and the line can be the one with the key or password.
- The Google Calendar, Drive and Contacts, toolkit and kitchen settings files,
  which hold keys, are closed to other users when they are read, as Gmail's was.
- The kitchen tools follow no redirects, which would have handed the database key
  to another server.

## [2.6.0] - 2026-12-26

### Added

- The Studio opens on the **Line**: your conversation, what waits for you, what
  is running, what was done and what comes next are strips around a red line
  that means now. A step that waits opens by itself with everything it would
  do, and you sign it, send it back, or send it back with a note. It replaces
  the Command Center and the Chat screen.
- The Studio has five places (Line, Memory, Team, Record, Settings) in place of
  the sidebar, new colours in a dark and a light theme, and a new typeface. Old
  addresses such as `#command` and `#chat` still work.
- The Studio's **Record** uses strips as well. An audit entry says what was
  done, to what and how it ended, and opens to every field it has. What you
  changed in Documents is marked as yours. Places it can notify you, their
  accounts, sessions and files open where they are.
- The Studio's **Memory** uses strips too. Memories that contradict each other,
  and field notes your assistant suggests, are yellow strips that open to
  the reason and your choices. A field note says if a tool was seen giving back
  its value. The map and the graph list everything on them below, in sentences,
  so nothing needs a mouse.
- The Studio's **Team** uses strips too. Agents shows what you told your
  assistant part by part, what it learned, and every change by day. A suggested
  skill or tip is written out instead of shown as JSON, and can be reworded
  before you approve it. A team you are changing, a profile text or a new skill
  stays until you save it, also when you look at another page.
- The Studio's **Settings** uses strips too. Every setting says in words how it
  is set now, and opens to be changed. What you typed stays until it is saved,
  and a refused save says why where you made it. Models, MCP, Tools, Secrets,
  Voice, the Guide and Create look and work the same way.
- The **Line's other screens** use strips too. Missions opens to its steps and
  a drawing of what waits for what, and takes the place of Mission Control. The
  Board shows tasks by how they are, with your agents and workspaces below. A
  routine can be changed in the Studio, not only paused, and one your assistant
  suggests is yellow until you let it run. Reminders can be ticked off or put
  off. Loop shows its list, where you can add a task or take one off, and what
  the assistant wrote down on the way. The Gallery works without a mouse.
- Documents keeps text you haven't saved: when you open something else it asks
  first, and it is still there after a look at another page.
- A mission started from the Studio that can't be planned puts your words back
  in the box, so you can send them again.
- `aivyx-pa tui` is new. Your conversation, what waits for you and what is
  next are strips around a line that means now. Replies stream in as they are
  written; what was done since your last visit, coming routines, reminders and
  team missions are on the same line; and a strip that waits shows every
  argument of the step and why the assistant wants to take it. `/mission`,
  `/record`, `/tools`, `/done` and `/snooze` replace the numbered views. It
  has a dark and a light theme, or your terminal's own background (`--theme`).
- The terminal UI asks during a reply, like the plain chat and the Studio, so
  the reply goes on after your answer instead of ending there.
- A no can say why: `d` in the terminal UI sends a step back with a note, and
  the assistant is told it (`ResolveApproval` has an optional `note`).
- The desktop app has a new icon, and its setup page has the Studio's new look.
  The page no longer offers a cloud account for the model: Aivyx PA only uses
  models on your computer or your own network.

### Fixed

- The desktop app no longer crashes on Linux when it can't reach the X display
  (RUSTSEC-2026-0717, in its window library `tao`, now 0.37.3).
- A mission that works on a task from the board is called what the task is
  called, on the Line, in the terminal UI and in the briefing. It was called
  "Work this task from the operator's board."
- Opening Memory asks the model which memories contradict each other. While it
  read them, the same Studio tab got no answer to anything else, an approval
  included. The daemon now does the check on the side. The same goes for the
  check of the assistant's character.
- That check often found nothing where there was something: a model that thinks
  first ran out of its allowance before it answered. It now answers directly,
  and much sooner.
- A suggested field note whose value came from a tool result that looks like a
  prompt injection says so in the Studio.
- Agents listed the first 50 changes to the character, so newer ones never
  showed once there were more. It now starts with the newest.
- A new assistant couldn't be given a character in the Studio: the skills it
  starts with counted as one. They no longer do (`SeedPersona`).
- Create widened what the assistant may reach without asking first, and could
  empty parts of the profile you had filled in before.
- MCP: saving a server split an argument with a space in it into two, a line in
  the environment that couldn't be read was dropped without a word, and a
  refused save lost what you typed.
- A mistyped number under Voice or Embedding cleared the setting or was ignored.
  It is now refused, and says so.
- The note that a restart is needed stayed after the restart.
- Teams: renaming the lead left the team without one, so it couldn't be saved.
- Skills: a skill that couldn't be saved was cleared from the form, and one that
  couldn't be forgotten said nothing.
- The Audit screen showed some entries by their internal name only, and none of
  what they said.
- The Studio connects again after the daemon restarts. Before, the page stayed
  offline until it was loaded again.
- Terminal UI: after a mission gate was approved, the mission's next reply was
  shown as the answer to your next message.

## [2.5.2] - 2026-12-23

### Changed

- aivyx-blocks v1.2.5. A playbook step refused for want of its own approval is final through the new `StepExecutor::should_retry`: it fails at once, with no retry wait, and its `on_fail` decides within the same run. This replaces 2.5.1's workaround (re-labelling the runner's cancel and running the rest of the plan again); the report and audit events are unchanged.

## [2.5.1] - 2026-12-22

### Changed

- The shared crates are on aivyx-blocks v1.2.4 (from v1.2.3). Besides the
  playbook changes below, `aivyx-kvcache` accepts rusqlite up to 0.43 and
  `aivyx-stack` gives up on a model download that receives nothing for
  90 seconds.
- The Matrix channel (preview) is on matrix-sdk and matrix-sdk-crypto
  0.21.0 (from 0.20.1), which brings rusqlite 0.43, libsqlite3-sys 0.40 and
  vodozemac 0.12; still one SQLite in the build. Behaviour is unchanged:
  room keys still go only to cross-signed devices, set explicitly as
  before. The 0.21 changelogs list no security fix and no change to an
  encryption, verification, key-sharing or event-cache default pa relies
  on. The vendored serde-saphyr patch stays: matrix-sdk 0.21 still needs
  regex 1.13.2 or newer.
- Playbooks: each step's `playbook_step` audit event is written as the step
  finishes, not after the run, so a crash or a step that never ends during a
  run still leaves the events of the steps that finished.
  `playbook_run_finished` is still written when the run ends.

### Fixed

- Playbooks: a cancel during a step's retry wait now stops the run within
  250 ms; it used to take effect only after the whole wait (up to the
  step's `retry_delay_secs`). A cancel while a step still has retries left
  is reported as "cancelled during step N" (audit outcome
  `cancelled at step N`), from the crate itself rather than pa's own
  relabel. A step declined for want of approval still fails at once, with
  no retry waits and never reported as cancelled; with
  `on_fail = "continue"` the rest of the run still gets the values
  captured before it.

## [2.5.0] - 2026-12-22

### Added

- Playbooks, a preview (Amendment A28, `docs/amendments/2026-12-21-playbooks.md`,
  guide in `docs/PLAYBOOKS.md`). A playbook is a task frozen into a fixed
  list of tool calls, each with a check, kept as `<name>.toml` in the
  instance's playbook directory (`~/.aivyx-pa/playbooks/`); the format comes
  from the shared `aivyx-playbooks` crate (aivyx-blocks v1.2.3). Params,
  field notes (`{{note:target.key}}`), values captured from earlier steps and
  secret handles fill the inputs; a substituted value containing `{{` is
  refused. `aivyx-pa playbook list|show|check|run|freeze`: `run` needs no
  model and asks nothing (asking is the approval); `freeze` drafts a
  playbook from a session's recent tool calls (the last 50 per session, in
  memory until the daemon restarts; handles stay handles), with every check
  `TODO` so a draft can't run until you write them. The agent gets
  `playbook.list` and `playbook.run` (two new Trusted scope bases, 107 in
  all): a run asks once, showing the whole plan, then each step goes
  through the normal tool path (capability check, audit, secrets,
  scrubbing). A Studio Playbooks page lists, shows and runs them. A
  `[[schedule]]` can name a `playbook` with `params` and runs it with no
  model, only if the playbook says `unattended = true`. New IPC queries
  `PlaybookList`, `PlaybookShow`, `PlaybookRun` and `PlaybookFreeze`
  (operator-only). New audit events `playbook_run_started`, `playbook_step`,
  `playbook_run_finished` and `playbook_run` (names, run ids, tool names and
  outcomes, never inputs, outputs or values).
- `aivyx-pa --headless` prints the conversation's session id on standard
  error (`aivyx-pa --headless: session <id>`), for `playbook freeze --session`.

### Security

- Playbooks: the one approval no longer covers what the plan couldn't show
  (A28, "What the one approval covers"). A run whose earlier step's output
  tripped the injection scan (Picket) is now marked tainted (the step's
  report line says so; the finding was dropped before), and a later step
  that reaches the network or sends something out (`net.*`, `web.*`,
  integration sends and writes, `channel.send`, `notify.*`, `mcp.call`,
  kitchen orders, any tool aimed at a URL or host) asks on its own,
  showing its input as it will run. A step whose input holds a captured
  value (`{{var:…}}`) and writes to a persistence target (shell rc files,
  autostart, systemd, cron, git hooks, `authorized_keys`, pa's config)
  asks too. With no one to ask (a schedule, a channel that can't ask) the
  step fails and the run stops per its `on_fail`; it never runs unasked.
- Playbooks (A28 fix wave 1): a `playbook.run` in the same batch as a tool
  call whose output tripped Picket starts its run tainted (it used to run
  untainted). After taint, a command step (`shell.exec`, `shell.spawn`)
  asks too, and a command step fed a captured value asks unless every
  captured value in it is a plain word (`^[A-Za-z0-9._@:+/=,-]+$`, not
  starting with `-`). A step's own ask is never parked for later review
  (a parked step could have run outside its run): it is asked in-line or
  fails. A declined, timed-out or unaskable step fails at once instead of
  waiting out its retries.
- Playbooks (A28 fix wave 2): a `playbook.run` from a batch whose other
  output tripped Picket keeps its taint when approved later (from the
  review list, or by replying on a channel that can't ask), and its
  approval prompt says so. A refused step the plan can't place stops its
  retries too. `aivyx-pa playbook check` warns (never blocks) when a
  captured value is written to a file a later command runs, and when a
  loose capture regex (`\S+`, `.+`, `.*`, …) feeds a command step.
- Portcullis: a repository's `.git/config` (`core.hooksPath`,
  `core.fsmonitor` run a program on the next git command) and
  `/var/spool/cron/crontabs` are persistence targets, like git hooks and
  cron: `fs.write` and `shell.exec`'s scan refuse them when the guard is on.
- Playbook runs: the one approval is bound to the exact plan shown (by
  hash); a plan that changed while you decided (file, params or a field
  note), or an approval with no record of what was shown (pa restarted),
  runs nothing. The approval stands in for the steps' own prompts
  (`confirm_destructive`, integration writes, manual areas) but not for
  capabilities: a step the agent may not run fails. A run pauses the turn's
  120 s deadline, bounded by the playbook's own limits (50 steps, 600 s of
  retry waits per step), each tool's timeout and cancellation. The agent's
  file tools and confined shell can't write the playbook directory. A step
  can't start another playbook; federation peers and team specialists are
  refused (role-switch agents keep the tools). The report is scrubbed and
  treated as untrusted (scanned and fenced). A schedule checks
  `unattended = true` on the copy it plans from, and its refusal notices
  never carry the raw reason. A CLI, IPC or Studio run needs no approval:
  reaching the daemon socket counts as the operator (THREAT_MODEL §5.11).
- matrix-sdk and matrix-sdk-crypto 0.20.1 for the Matrix channel
  (RUSTSEC-2026-0699 to RUSTSEC-2026-0704): a malicious homeserver could
  slip an extra key into a user identity as a master signing key, swap an
  in-progress emoji verification for another, inject its own master
  signing key during QR verification of your own devices, have a
  homeserver-supplied cross-signing identity marked verified when the
  recovery key is entered, use in-room verification invites to reach
  encrypted room history, and have messages sent unencrypted in a newly
  created encrypted room. The upgrade also brings ruma 0.18 with
  ruma-identifiers-validation 0.14.1 (RUSTSEC-2026-0588/0589, a panic on
  validating a content URI or key ID) and rusqlite 0.41 with the bundled
  SQLite fix (RUSTSEC-2026-0459), so those accepted advisories are closed.
  0.21 is not used yet: its SQLite store needs rusqlite 0.43.

## [2.4.2] - 2026-12-21

### Changed

- The shared crates come from aivyx-blocks v1.2.3. The model registry's
  commit-pin rule for Hugging Face sources (also in
  `~/.config/aivyx/models.toml`) now matches the host in any case and
  covers `hf.co`.

## [2.4.1] - 2026-12-20

### Changed

- The shared crates come from aivyx-blocks v1.2.2. The model registry now
  refuses an entry (also in `~/.config/aivyx/models.toml`) whose reasoning
  `map` sends a level the model also takes to a different value, or whose
  `served_as` lists a blank ID or the same ID twice.

### Fixed

- An `[agent] model_entry` that names no registry entry is reported as an
  unknown `model_entry`, not under `reasoning_effort`.

## [2.4.0] - 2026-12-20

### Added

- `AIVYX_PA_OPENAI_API_KEY_FILE` reads the server key from a file (a
  container secret); `AIVYX_PA_REASONING_EFFORT` sets `[agent] reasoning_effort`.
- `[agent] reasoning_effort` and `[agent] model_entry`: reasoning effort on
  a common scale, mapped per model through the shared model registry
  (aivyx-models), checked at start-up; `aivyx-pa doctor` shows the entry and
  the value sent. A model whose registry entry has no effort setting is sent
  nothing, with a note at start-up and in `doctor`. A malformed
  `~/.config/aivyx/models.toml` (shared with aivyx-coder) stops start-up.

### Changed

- The shared crates come from aivyx-blocks v1.2.1.

## [2.3.3] - 2026-12-19

### Fixed

From the Qwen4 trial on the NAS (2026-12-18):

- A reply that writes an ordinary word with different capitals ("Out-of-hours"
  for the handbook's "out-of-hours") no longer gets a false "double-check this
  identifier" note. A hyphenated run of letters counts as an identifier only
  with no lowercase letter (VH-EZT, AMBER-FALCON).
- A promise to remind or check back ("I'll remind you on the 12th", "I'll keep
  an eye out") is a claim that only `schedule.create` fulfils; without one the
  reply gets an honest note. Offers ("I can remind you") don't count. Claims
  written with a typographic apostrophe (U+2019) are now checked too; they
  slipped past every rule before.
- Under `confirm_destructive`, a turn can rewrite a file it created itself
  without a confirm-first approval. A file that existed before the turn still
  needs one, and the next turn the gate applies again.
- A role run's brief names only the board tools the role's allowlist admits,
  so the model no longer reaches for `board.comment` or `board.subtask` it
  can't call.
- With the daemon running, `audit export`, `audit export --verify-only`,
  `cost` and `routing explain` now say to stop the daemon, run the command and
  start it again (they read the store directly). Before, they suggested
  `--headless`, which can't do any of them.

### Changed

- The shared crates come from the aivyx-blocks repository (tag v1.1.1), one
  version for all of them. No behaviour change.

## [2.3.2] - 2026-12-18

### Fixed

- Containers: the image now keeps all of pa's state in the `/root/.aivyx-pa`
  volume. It sets `XDG_DATA_HOME=/root/.aivyx-pa/data` and
  `XDG_CONFIG_HOME=/root/.aivyx-pa/config` and links `~/.local/share/aivyx-pa`
  there, so the Matrix, Proton and Signal channel state, the federation
  identity, the KV-cache index, generated images and `card-unlock.toml`
  survive the container being recreated. Before, they lived in the
  container's own layer and were lost on every recreate (an image update, a
  compose `down`/`up`). A test checks that each of these paths sits on a
  declared volume.
- Studio: a WebSocket refused because its origin isn't allowed is now
  logged (`rejected websocket from origin …`, once a minute per origin,
  naming the setting to change). Before, a Studio opened on a LAN address
  just kept saying "Connection to the agent lost — reconnecting…" with
  nothing in the log.
- The WSL release job waits up to 90 minutes for the Docker image (was 30):
  for 2.3.1 Docker Publish took 41 minutes and the WSL assets needed a
  re-run.
- Container docs and the shipped compose name the published image
  `ghcr.io/aivyx-agent/aivyx-pa` (they still said `…/aivyx`, its name
  before the repository rename).

### Added

- `AIVYX_PA_STUDIO_ALLOWED_ORIGINS`: the Studio's allowed origins as a
  comma-separated list, replacing `[studio] allowed_origins`, so a
  container can name the addresses it is served on without editing the
  config its entrypoint seeded.

## [2.3.1] - 2026-12-18

### Added

- A "Secret handles" page in the user guide (`docs/guide/22-secret-handles.md`),
  also in the Studio's guide.

### Security

- lettre 0.11.26 (RUSTSEC-2026-0665 to RUSTSEC-2026-0669), among them SMTP
  command injection through line breaks in command arguments and header
  injection through CR and LF in custom header names. Email notifications
  send through lettre's SMTP transport; the Proton channel uses lettre
  only to build messages, and its one custom header name is fixed.
- serde_json 1.0.157 (RUSTSEC-2026-0649, RUSTSEC-2026-0650,
  RUSTSEC-2026-0659) and serde 1.0.230.

## [2.3.0] - 2026-12-06

### Added

- Field notes, a preview (Amendment A27, `docs/amendments/2026-12-02-field-notes.md`,
  guide in `docs/FIELD_NOTES.md`). Keep operator-approved facts about named
  targets (a host's address, a service's port). The agent reads them with
  `field_notes.read` and can only propose new ones with
  `field_notes.propose`; you approve, reject, set, expire, import and
  export them with `aivyx-pa notes ...`, or in a new Studio Field notes
  page. A proposal is marked cited when its value appeared in a recent tool
  output of the session (recorded after secret scrubbing), but cited does
  not mean true: the value may come from a web page, and a value cited
  from output that looked like a prompt injection is flagged. Output the
  model essentially wrote itself (memory, past turns, its workspace and
  skills, team, specialist and federation replies, generated SVG, its own
  tasks, notes, webhooks, file watches, budget entries and health checks)
  never counts as a citation. A cited re-proposal of a fact's
  current value refreshes its check date: a best effort, since the model
  could echo a value through a tool it controls; every refresh is audited
  as `field_note_proposed` with outcome `refreshed`. The agent may
  propose a `{{secret:NAME}}` handle, which is stored as written. Facts expire after 90
  days or the target's own limit and are shown as STALE, not hidden. A
  value that holds a stored secret is refused. Not available to federation
  peers, aivyx-coder workers (started with `AIVYX_CODER_NO_FIELD_NOTES=1`),
  or chat-app channel sessions; the local REPL has both tools but no index
  or citations, so its proposals queue uncited. A failed audit append after
  a successful notes operation is only logged to stderr, as for secrets.
  `aivyx-pa notes import` and `notes rm <target>` exit non-zero when their
  prompt is declined, as a declined `approve` does. A new proposal for a
  fact with one already pending replaces it under a new id; the old id is
  refused as "not in the queue". A target's default expiry is
  1 to 3650 days. A citation from output that looked like a prompt
  injection never refreshes a fact (aivyx-fieldnotes 0.1.4). Notes can be exported to and imported from
  aivyx-coder. New: the audit events `field_note_proposed`,
  `field_note_read`, `field_note_approved`, `field_note_rejected` and
  `field_note_changed` (target and key, never a value). Every process pa
  starts for the model (`shell.exec`, `git.*`, the loop gate, tool
  processes, MCP stdio servers, aivyx-coder workers) gets
  `AIVYX_CODER_NO_FIELD_NOTES=1`, a guard against a naive `aivyx-coder
  notes approve`. "Only the operator approves" holds while the confined
  shell can't reach the daemon socket (the Linux default); not on macOS,
  with `[sandbox] allow_unix_sockets`, with `[studio] insecure_no_auth`, or
  through an MCP stdio server or a `[[tool_process]]` without a sandbox
  wrapper that can run commands (THREAT_MODEL §5.11). And a 31st
  encrypted storage domain.

### Changed

- Containers: Podman-first. The appliance docs (`docs/INSTALL.md`, `docs/DOCKER.md`,
  `deploy/docker/README.md`) lead with rootless `podman compose`, with the Docker
  commands beside them; both engines run the same image and compose files. The GPU
  override (`deploy/docker/compose.gpu.yml`) is now a CDI device (`nvidia.com/gpu=all`;
  Docker 25+ needs its CDI feature on). The `puppeteer` MCP recipe runs under
  `podman` (Docker takes the same args) and names its image in full. The image
  publish workflow also runs the published image under rootless Podman.

### Security

- calamine 0.39 for `data.xlsx` spreadsheet reading (RUSTSEC-2026-0628: a
  crafted .xls, .xlsb or .ods file could panic the reader or make it
  allocate without bound).
- snow 0.10.2 under federation's Noise transport (RUSTSEC-2026-0626: a
  failed handshake step did not roll back its cipher state).
- pin-project-lite 0.2.19 (0.2.17 was yanked).

## [2.2.0] - 2026-12-01

### Added

- Secret handles (Amendment A26, `docs/amendments/2026-12-01-secret-handles.md`,
  guide in `docs/SECRETS.md`). Store a credential once with
  `aivyx-pa secret set`, bind it to the tools, hosts, URLs or paths that
  may use it, and the agent writes `{{secret:name}}` instead of the value.
  Aivyx swaps the value in just before the tool runs, and the model, the
  audit log and Studio only ever see the handle. Tool output is scrubbed
  of the value, including base64 and percent-encoded forms. Federation
  peers can never use your secrets. New: `aivyx-pa secret
  set|list|bind|remove|import`, a Studio Secrets page, the audit events
  `secret_used`, `secret_refused` and `secret_changed`, and a 30th
  encrypted storage domain. Caveats: a value in a file path is refused;
  never bind a secret to a file-writing tool (it lands in the file and a
  later call can read it back); a streaming call's raw output is withheld
  while it runs; zeroizing the resolved input is a follow-up.

## [2.1.3] - 2026-12-01

### Fixed

- The turn loop (agent-loop audit, Amendment A25,
  `docs/amendments/2026-11-30-turn-loop-bounds.md`):
  - A model that keeps calling tools that don't exist is retried at most
    3 times per step, then the turn says so, instead of asking the model
    again and again until the turn's deadline.
  - One step runs at most 8 tool calls; the model hears that the rest
    weren't run.
  - File-changing calls in one parallel batch run one after another, so
    each gets its own checkpoint and two writes can't race.
  - A tool that crashes fails its own call ("the tool crashed") instead of
    ending the turn without an audit record or a reply.
  - A call that stops to ask the operator no longer takes a git checkpoint
    first.
  - The approval prompt is recorded in the audit log when it's shown, not
    only once it's answered.
  - "No answer in time" no longer claims 10 minutes (a federation request
    waits for what's left of its own deadline).
  - The refusal ledger no longer forgets everything after 1024 sessions,
    which could lose a refusal you were about to approve.

### Changed

- The small-cycle loop breaker (`[agent] cycle_detection`) is now on by
  default for the interactive agent too. It stops a turn only when the
  model repeats the same short cycle of calls (`A,B,A,B,…`) three times;
  set `cycle_detection = false` to turn it off.
- A single tool call and a parallel batch now go through one code path in
  the turn loop (no behaviour change).

## [2.1.2] - 2026-11-30

### Security

- curve25519-dalek 5.1.0 for the copy under the Matrix channel
  (RUSTSEC-2026-0620, a wrong-result bug in its AVX-512 backend). The 4.1.3
  copy under federation and pack signing stays: that version reaches the
  AVX-512 backend only when built with a nightly compiler, and aivyx-pa
  builds on stable. Noted in `deny.toml`.

### Fixed

- After `aivyx-pa pack install`, a required tool that `connect` can't set
  up (the Toolkit) now gets its real steps: `aivyx-pa tool-programs install`,
  then the `[[tool_process]]` lines to add to the new instance's config, which
  it names. It used to point at `docs/INSTALL.md`, whose Toolkit section
  builds from source.
- Board (preview): a role or coder run that crashes no longer leaves its
  task Running until a restart or a cancel. Its mission closes as failed
  and the task goes back to To do with the note "the run crashed".
- Board: turning off an agent's "wake when a task is assigned" drops the
  wake an earlier assignment had set, so it no longer fires once more.
- Board: waking a paused agent is refused with "the agent is paused;
  resume it to wake it" (`board_not_allowed`), so Studio's **Wake now**
  says so instead of "Wake requested". A wake that errors is now audited as
  `wake_failed` (actor `agent`), not only printed to the daemon's stderr.
- Board: removing an agent clears the `reports_to` of the agents under it
  before deleting it, so a failure part way leaves nothing pointing at an
  agent that's gone.
- Board: at startup, the daemon removes coder run folders
  (`aivyx-pa-coder-<pid>-…` in the temp directory) that a daemon killed
  outright left behind. Folders of another running instance, or of another
  user, are left alone.
- Amendment A24 (`docs/amendments/2026-11-30-board-wake-and-crash-fixes.md`)
  records the board changes above.
- Studio: a task owned by a removed agent shows "agent <id> (removed)" in
  the owner picker, not "unassigned".

## [2.1.1] - 2026-11-24

### Fixed

- The tool-call family hint cools an endpoint whose provider fails to build, as dispatch does, so a second hint inside the cooldown doesn't build it again.
- The release can't be published without `dist-manifest.json`, which 2.1.0 lacked until it was attached by hand.

### Changed

- aivyx-route 0.3.1 (a mapped multicast address gets the right refusal reason) and aivyx-vision 426b7d9.

## [2.1.0] - 2026-11-23

### Security

- `cookie` 0.18.3 (RUSTSEC-2026-0594). Only `aivyx-desktop` uses it (through wry), and it never forks, so it wasn't affected.

### Changed

- **The "shared" tier.** The tier for a less-trusted server on your network is now called `shared`, not `cloud` (nothing in 2.x reaches a hosted service). Write `locality = "shared"`; `locality = "cloud"` is read as an alias until 3.0, and `aivyx-pa doctor` and the config warning say so (``locality = "cloud" is now "shared"; the old name works until 3.0``). The consent command is `/allow-shared`; `/allow-cloud` still works until 3.0 and its reply starts with `/allow-cloud is now /allow-shared.`. `aivyx-pa routing allow-shared` replaces `allow-cloud` the same way. Uses aivyx-route 0.3.0.
- **Downgrade note.** A 2.0 binary can't read a config that 2.1 wrote with `locality = "shared"`; the stable-surface snapshots now show `shared`. Edit it back to `"cloud"` before going back to 2.0.
- **Wire names are unchanged.** The IPC and stream names (`AllowCloudEscalation`, `CloudEscalationAllowed`, `CloudEscalationNotEnabled`, `CloudConsentRequested`, `cloud_allowed`) stay as in 2.0 so 2.0 clients keep working; a 2.1 daemon also accepts the `Shared...` spellings. 3.0 switches them. The audit event names (`CloudEscalation`, `CloudConsentGranted`) are persisted in the HMAC chain and also stay.
- aivyx-kvcache 0.1.2.

### Removed

- `aivyx_llm::verify` (`verify_model_listed`): it had no callers.

### Added

- Studio: an embedding `dimensions` field for the embedding provider.

### Fixed

- The blocking local-only checks no longer run on the async runtime. A provider that fails to build now cools every model on that endpoint (not just the one that failed) for the router's cooldown (60 s). With `[routing.escalation]` mode `auto` and `no_local_candidate`, a call only that endpoint could serve may escalate to a shared endpoint during that window.
- ComfyUI gallery and asset fetches go through the local-only HTTP client: they no longer use `HTTP(S)_PROXY` or follow redirects, and a ComfyUI URL that isn't local gives an empty gallery or a 502, with a log line.
- A team member that isn't local fails with a typed `TeamError::NotLocal { member, reason }`.
- The `grammar_output_is_frozen` test in `aivyx-llm` compared serialised text, so it failed whenever `--features provider-mistral-rs` was on (it turns on serde_json `preserve_order`, which changes key order). It already failed on 2.0.1; it now compares JSON values.
- `aivyx-pa doctor` prints one fix line, not two, for the old `locality` spelling.

## [2.0.1] - 2026-11-23

### Security

- `url` 2.5.9 ([RUSTSEC-2026-0592](https://rustsec.org/advisories/RUSTSEC-2026-0592): a stack overflow in `Url::origin()` on nested `blob:` URLs).
- Accepted for now: [RUSTSEC-2026-0588](https://rustsec.org/advisories/RUSTSEC-2026-0588) and [RUSTSEC-2026-0589](https://rustsec.org/advisories/RUSTSEC-2026-0589), panics when validating a Matrix content URI or key ID. The fix needs a matrix-sdk release that doesn't exist yet (0.19.1 is the latest). Only the Matrix channel, an opt-in preview, is affected.

## [2.0.0] - 2026-11-22

### Breaking

- **Local-only models.** Every model call (chat, embeddings, vision, routing
  and the broker) now goes to a server on this machine or your own network.
  Amendment A23 (`docs/amendments/2026-11-21-local-only-models.md`) amends G6
  and N5. Integrations (Gmail, Calendar, Drive, Notion, n8n), channels and web
  tools are untouched: they stay optional and operator-enabled.
- **The Anthropic provider is removed.** `provider = "anthropic"` (in
  `[agent]`, `AIVYX_PA_PROVIDER` or `--provider`) fails with `provider
  "anthropic" was removed in 2.0 — aivyx is local-only; use <the local kinds>
  with a local base_url`. The hosted routing endpoint kinds `anthropic` and
  `openai` are gone too, and so are the OpenAI cloud default URL and the
  built-in embeddings endpoint.
- **`openai` now means an OpenAI-compatible local server.** It requires
  `[openai] base_url`; its key is optional. The default provider is `llamacpp`
  at `http://127.0.0.1:8080`, and the default model is `local-model`.
  `[embedding]` needs an explicit local `base_url`, `model` and `dimensions`.
- **`[embedding]` has no default model or dimensions.** The defaults were an
  OpenAI model (`text-embedding-3-small`, 1536 dimensions). Migration: set
  `model` and `dimensions` in `[embedding]` (for example `model =
  "nomic-embed-text"`, `dimensions = 768`); a section without them fails to
  load with `[embedding] needs model and dimensions for your local embedding
  model`, and the Studio/IPC writer refuses an incomplete section. 1.x users
  who relied on the default had 1536-dimension vectors from a cloud model and
  must re-embed with a local model.
- **A model URL that isn't local is refused**, at config load, when a provider
  is built and before each connection (so a DNS change can't move traffic off
  your network): `<url> is not local (<reason>) — aivyx is local-only; point it
  at a model server on this machine or your own network`. Local means loopback,
  a private LAN address, Tailscale/CGNAT, link-local, unique-local IPv6, a
  `.local`, `.lan`, `.internal` or `.home.arpa` name, a single-label name, or a
  DNS name whose every resolved address is local. Team members' `base_url`s and
  the vision tool's config are checked too. A `locality = "local"` label on a
  routing endpoint is honoured only through that DNS-verified path.
- **Money caps are removed.** `[budget] per_run_usd`, `per_day_usd` and
  `per_mission_usd`, and `[loop] max_run_usd`, are refused at load, and by the
  Studio and IPC. aivyx-cost ships no cloud price tables: a local run costs
  `$0` unless you set a per-model rate with `[pricing.<model>]`, and reports
  show turns and tokens. Use token or run caps (`per_mission_tokens`,
  `max_run_tokens`).
- **`init` offers only local providers**, and `doctor` has a `local-only` row
  that names each failing endpoint and its reason, team members included. It
  also notes a stored Anthropic key as unused; no key is ever deleted.
- **`/allow-cloud` and the routing consent stay**, but only for endpoints you
  labelled `locality = "cloud"`: local URLs treated as less trusted, such as a
  shared server. They are no longer a way to reach a hosted provider.

#### Migrating from 1.x

1. Run a local model server: llama.cpp's `llama-server`, Ollama, Jan, Lemonade,
   `aivyx-broker`, or an OpenAI-compatible server on your own network.
2. If your config says `provider = "anthropic"`, change it to a local kind.
   Run `aivyx-pa init` again to pick one, or edit `[agent] provider`.
3. If it says `provider = "openai"`, set `[openai] base_url` to your local
   server (it has no default now) and drop any hosted-service key from use.
4. Give `[embedding]` a local `base_url`, a `model` and its `dimensions` (for
   example `nomic-embed-text`, 768), or remove the section (recall is then
   keyword-only).
5. Remove `kind = "anthropic"` and `kind = "openai"` endpoints from
   `[routing.endpoints.*]`; point the endpoint at a local server with a local
   kind, or delete it.
6. Replace money caps with token or run caps.
7. Run `aivyx-pa doctor`: the `local-only` row names anything still failing.
   Nothing in the encrypted store, the audit chain or the instance layout
   changes, and stored keys stay where they are.

### Changed

- Docs: README, CLAUDE.md, the guide, the manual, the THREAT_MODEL (sections
  1, 4.12, 5.4 and 5.5), COMPATIBILITY, the Docker appliance files and the
  example configs describe the local-only product.

## [1.5.0] - 2026-11-21

### Added

- **aivyx-coder as a board worker (preview).** A task owned by
  `coder:<workspace>` is worked by aivyx-coder in a folder you registered:
  `aivyx-pa board workspace add <name> <path>` (also `list` and `remove`).
  The daemon canonicalizes the path and refuses `/`, your home folder
  itself, pa's own data and config folders (and anything inside or above
  them), a missing path and a file; removing a workspace with open tasks or
  an agent working as it is refused. `coder:<name>` works for `board
  assign`, `task add --owner` and `agent add|edit --works-as`, so a standing
  agent can work as a coder workspace. Start runs `aivyx-coder --auto
  <brief> --headless --report <tmp>/report.json` in the workspace
  (`$AIVYX_CODER`, or `aivyx-coder` on `PATH`), with pa's `AIVYX_PA_*`
  variables, well-known cloud-provider credentials and any `*_API_KEY`,
  `*_API_TOKEN`, `*_SECRET_ACCESS_KEY` or `*_SESSION_TOKEN` variable removed
  from its environment: pa and coder are local-only, so point coder's config at
  your local llama-server. coder's exit code decides the result: 0 and 1
  go to Review (Done with review off) with the token count and an answer
  that starts with the changed-file and checkpoint counts ("undo: run
  aivyx-coder --resume in the workspace, then /undo") and then coder's
  notice; 2, 3 and 4 go back to To do with the reason; only your Cancel
  ends Cancelled, and a 130 without one (a daemon stop or restart reaching
  coder) goes back to To do, "coder was stopped by a signal (130)"; death
  by a signal goes back to To do. coder runs in its own process group, and
  on Linux it stops if pa crashes (on macOS a hard kill or a pa crash can
  leave it running). Removing a workspace is also refused while a coder run
  is still in it. One coder run per workspace ("the workspace is
  busy"), a 4 h ceiling (SIGTERM, a kill 30 s later), no turn lock (use
  aivyx-broker to share a llama-server), a `coder:<name>` mission record,
  and the restart sweep returns an interrupted run's task to To do. The
  Studio's owner picker and agent form offer "coder <workspace>", and the
  Agents tab lists the workspaces read-only. New audit ops
  `workspace_added` and `workspace_removed`, with the workspace id only.
  Part of the board preview. Guide: `docs/BOARD.md`. Amendment A22.

## [1.4.0] — 2026-11-19

### Changed

- Once tasks are assigned to agents, aivyx-pa 1.3.0 can no longer read the board.

### Added

- **Standing agents and heartbeats on the work board (preview).** An agent
  is a named worker that starts its own To-do tasks: it works as a role or
  as the team, and wakes 30 s after you assign it a task (each later
  assignment pushes the wake back), on a cron heartbeat, or when you run
  `aivyx-pa board agent wake <name>`. A wake starts the agent's tasks
  oldest first, one at a time, at most 5 per wake and each at most once;
  you still review every result. The heartbeat loop ticks every 15 s and a
  heartbeat doesn't catch up on missed firings. `aivyx-pa board agent
  add|list|edit|pause|resume|remove|wake` manage them, and `board assign
  <task> agent:<name>` or `task add --owner agent:<name>` gives them work.
  `agent list` prints an org chart from each agent's "reports to". Pause
  stops an agent starting more tasks; resuming a wake-on-assign agent with
  waiting tasks wakes it again, and so does a daemon restart. A start the
  board refuses adds one comment to the task. Removing an agent that owns
  open tasks is refused. The Studio's Board view has a Tasks | Agents
  switch: the org chart with Pause/Resume, Wake now and Edit, a form to
  add or edit an agent, and agents in the task owner picker. New audit ops:
  `agent_created`, `agent_edited`, `agent_paused`, `agent_resumed`,
  `agent_removed` and `woke`, with no names or text. Part of the board
  preview. Guide: `docs/BOARD.md`. Amendment A21.

## [1.3.0] — 2026-11-19

### Added

- **The work board (preview).** Write down the work you want done and who
  should do it: goals, projects under them, and tasks in each project,
  each owned by a role (`role:<name>`) or by the team. `aivyx-pa board`
  adds them (`goal add`, `project add`, `task add --owner …`), and
  `board start` runs a task: a role-owned task is one turn of the daemon's
  agent under that role's scopes (32 steps and the turn timeout,
  `[agent] turn_timeout_secs`, 120 s by default; the role's
  `tool_allowlist`, prompt and model aren't applied), a team-owned task is
  a team mission, planned with no human gates. A finished run lands in the
  task's thread with its answer and token count (shown as "—" when the run
  wasn't metered: a team run counts tokens only under a mission budget),
  and the task waits in Review
  for `board approve` or `board send-back <task> "<why>"` (the note goes
  into the next run's brief); you get a "ready for review" notice. A
  failed run sends the task back to To do with the reason. The
  Studio has a Board view under Missions: four columns, goal and project
  filters, a task panel with Start, Approve, Send back and Cancel, and a
  badge counting the tasks in Review. During a role run the agent gets two
  tools, `board.comment` and `board.subtask`, which work only on that
  run's own task. Runs are unattended: a step that needs you parks in
  `aivyx-pa review`. A daemon restart returns a running task to To do,
  marked interrupted, and ends the team mission of a team-owned one.
  Cancel ends a team run's mission, a paused one included. Every change is written to the audit log as a
  `BoardChanged` with no titles or comment text
  (`aivyx-pa audit export --event-type board_changed`). The board runs only
  in the daemon. A preview, outside the 1.x stability promise. Guide:
  `docs/BOARD.md`. Amendment A20.

### Fixed

- A team mission whose run fails (for example, a specialist that can't finish its turn) now halts with the error as its reason. Before, it stayed "executing" with nothing driving it, and abort couldn't end it.

## [1.2.0] — 2026-11-18

### Changed

- `aivyx-pa pack install` now refuses packs that fail the new checks (the same ones `pack check` runs on each role's and team member's tools).

### Added

- `aivyx-pa pack check` (and `pack install`) now checks each pack role's and team member's tools: a tool must exist and be one a pack can use, its scope must be granted, and no scope may be granted that none of its tools needs. Publishers run it, with the pack's own `checks.toml`, through `aivyx-pack check`.

## [1.1.1] — 2026-11-17

### Fixed

- `webhook.create` and `file_watch.create` now refuse from within a
  triggered or scheduled run, as `schedule.create` already did, so an
  unattended run can't create more automation.
- Federation (preview): a peer's `chat` turn is offered no tools, so it no
  longer learns this instance's tool names and descriptions (a chat could
  never call them).
- Federation (preview): a stranger's key retrying in a loop writes one
  `unknown transport key` crossing per key every 10 minutes, not one per
  attempt.

### Changed

- Federation (preview): an outbound request whose turn is cancelled before
  the reply is audited as `abandoned` instead of `denied`, because the
  peer may already have acted on it.

## [1.1.0] — 2026-11-16

### Added

- **Federation between your own machines (preview).** Your PA instances,
  such as a laptop and a desktop, can now talk to each other.
  `aivyx-pa federation card` prints this instance's peer card
  (`aivyx-peer-v1:…`); `federation peer add` on the other machine pastes
  it, says what that peer may ask for (`--verbs chat,task,search`,
  `--scopes`, `--ceiling manual|assisted`, `--task-timeout-secs`) and lets
  this instance send to it. `federation ping` checks the link step by step,
  and `federation send` sends one request from the command line. The
  daemon listens on `[federation] listen` (off by default; a wildcard
  address needs `listen_any = true`) and the assistant gets three tools,
  `federation.chat`, `federation.task` and `federation.search`, which ask
  before each send at the default `assisted` level. Every incoming task
  needs your approval, as a waiting step in `aivyx-pa review` or the
  Studio. A peer's turn gets no memory, persona or profile, and only the
  scopes you allowed. A peer can never be granted scopes that start runs
  outside its limits (`schedule.*`, `webhook.*`, `file_watch.*`, `team.*`)
  or change this instance's prompts, tools or settings (`role.update`,
  `config.write`, `tool.allowlist`). The link is TCP with Noise `XX` encryption, between
  machines you can already reach (a tailnet or a LAN); there is no relay
  or discovery. Every request, reply and refusal is written to the audit
  log on both sides as a `FederationCrossing`. Federation runs only in the
  daemon. A preview: it is tested on one machine with two instances, not
  yet on two real machines, so it is outside the 1.x stability promise
  until `docs/checklists/federation-two-machines.md` passes. Set-up guide:
  `docs/FEDERATION_SETUP.md`. Amendment A19.
- `aivyx-pa audit export --event-type federation_crossing`.

### Changed

- The approval prompt for an integration that sends something out now
  says "an outbound action" instead of "a third-party action", since it
  also covers federation sends. Nothing else changes for setups without
  `[federation]`.

## [1.0.0] — 2026-11-15

Aivyx PA is **1.0**, with a stable surface you can build on.

### The stability promise

From 1.0, pa follows semantic versioning for everything
[`docs/COMPATIBILITY.md`](docs/COMPATIBILITY.md) lists as stable: config keys,
their defaults and the values they accept; the CLI's commands and flags; the
`AIVYX_PA_*` environment variables; the instance layout on disk; the data
stores and the audit chain; pack formats 1 and 2; webhook payloads; and the
`audit export` lines. A breaking change to any of these needs a new
major version. A minor release may add to them or deprecate parts; anything
deprecated keeps working for at least one minor release and warns when used,
and a config key never silently gets a new meaning. Data written by 1.0 is
read by every 1.x. The surface is checked by snapshots in `docs/stable/`,
generated from the code, so a test fails if it changes without an update.

Not covered, and tagged in those snapshots: previews, learning and recall
tuning (`(advanced)`), build-time features, developer commands, the tool
protocol version, and a few defaults that may move (the suggested model,
the built-in prompts). Nor are the daemon IPC, the Studio's HTTP API, the
tools the model sees, the internal crates, or the look of the terminal chat
and the Studio.

**Previews in 1.0:** the Matrix, Proton Mail and Signal channels, and YubiKey
card unlock. None has been checked with a real client or card yet, so they
can still change in any release. Each tag comes off in a 1.x release once
that check passes.

### Added

- **Built-in Aivyx publisher keys.** Packs signed by Aivyx install with no
  `trusted_publishers` entry; `pack inspect` and `pack check` check them
  the same way.
- **Unlock with a YubiKey (preview).** `aivyx-pa card add|list|remove`
  enrolls an OpenPGP card (a YubiKey, or any card with a decryption key); PA's master
  key is then also kept encrypted to the card, so you can remove the saved
  passphrase. A background service with no saved passphrase and an
  enrolled card starts *locked*; `aivyx-pa unlock` (PIN and a touch, or
  `--passphrase`) opens it and `aivyx-pa lock` closes it again.
  `aivyx-pa daemon status` shows `locked:`. After 5 failed unlocks, PA
  waits 30 seconds. The card helper `aivyx-pa-card` comes in the
  tool-programs download and needs `pcscd`; on Linux it is a glibc build
  (Ubuntu 22.04, glibc 2.35 or newer), unlike the musl-static `aivyx-pa`.
  The `.deb` and Docker image don't include it yet. A preview: it is tested
  against a simulated card, not yet with a real one, so it is outside the
  1.x stability promise until then. Amendment A18.

## [0.21.3] — 2026-11-13

### Added

- **`aivyx-pa tool-programs install`** downloads the tool programs
  (Gmail, Calendar, Drive, Contacts, Notion, Obsidian, n8n, the Toolkit)
  for your version and platform, checks them against the release's
  published SHA-256 and puts them beside `aivyx-pa`; `tool-programs list`
  shows where each one is. Each release now carries
  `aivyx-pa-tools-<platform>.tar.gz`. `aivyx-pa connect gmail` (and
  calendar, drive, contacts) offers to install them when they're missing,
  and the desktop app's `.deb` includes them. Packs such as Business
  Manager need them.
- **A Packs page in the user guide** (and the Studio's Guide): where to
  get packs, inspecting and installing one, what a pack can't change,
  the tool programs a pack may need, and trusting a publisher.

### Fixed

- **The background service finds the tool programs.** A `[[tool_process]]`
  command given as a bare name now runs from beside `aivyx-pa` when it's
  there; the service's `PATH` doesn't include `~/.cargo/bin`, so before
  this only programs in a system folder were found.
- **The Studio's Coming up no longer wraps a time** such as
  "in 3 d · 08:00" onto two lines.

## [0.21.2] — 2026-11-13

### Fixed

- **The setup wizard's identity draft works with local thinking
  models.** With Qwen3.5 and similar, the draft was cut off while the
  model was still reasoning, and the wizard said it "couldn't reach the
  model" and asked the same questions again. The setup drafts now ask a
  local server to answer without reasoning first, so a draft arrives in
  seconds. If a draft still fails, the message says so plainly and every
  answer you gave comes back as the default to keep with Enter.
- **The desktop app's first launch is a welcome, not an error.** On a
  machine that isn't set up, it used to start the daemon anyway and show
  "background service stopped before it could start" with a raw log. It
  now says what setup involves, opens `aivyx-pa init` in a terminal
  window with one button (Terminal on macOS; the desktop's default
  terminal on Linux), and continues to the Studio when you're done. If no
  terminal opens, it gives the command.
- **`aivyx-pa keyring set` works without a keyring.** On servers, WSL and
  minimal desktops it failed, though it's the command every "running
  without the daemon" message suggests; it now offers the same owner-only
  file `init` uses.
- **Skipping the passphrase in `aivyx-pa init` says what it costs**: no
  background daemon, so no Studio and no scheduled routines until it's
  stored. The closing steps then show `aivyx-pa keyring set` instead of a
  Studio link that wouldn't answer.
- **`aivyx-pa connect gmail` (and Calendar, Drive, Contacts) checks for
  the tool program first.** The installer ships only `aivyx-pa`, so a
  newcomer went through the whole Google Cloud setup and was then asked
  for the path to a program they never had. It now says where the
  program comes from (the Docker image, or one `cargo install` from a
  clone) before any setup, and stops without changing anything. The
  daemon prints the same hint when a configured first-party tool program
  is missing, and INSTALL.md has a section on the tool programs.
- **`aivyx-pa init` finds Docker Model Runner.** When no llama-server
  answers on port 8080 and Docker Model Runner is running, setup offers
  it as the llama.cpp server at its own address
  (`http://127.0.0.1:12434/engines`) and lists its models.
- **The README leads with local models**, not "your API key talks
  directly to the LLM"; the local servers setup finds are named.
- **INSTALL.md no longer recommends `cargo install aivyx-channel`**, which
  can't work (no Aivyx crate is on crates.io); the embedded-provider and
  voice builds install from a clone.
- **Setup starts with you.** `aivyx-pa init` asks who the assistant is
  for right after the model, before the access level, folders and
  routines, so the routines' morning web scan comes after you've said
  what you use it for.
- **"Ready" means the model answers.** For llama.cpp, Jan, Lemonade and
  Docker Model Runner, setup's closing check and `aivyx-pa doctor` now
  ask the model for a short reply instead of only checking that the
  server is up (Ollama's check already did).
- **The assistant talks to you as "you".** Its charter used to call you
  "the operator", and its replies did too ("the operator's files"); it
  now says "you" and describes what it can do in everyday words rather
  than tool names.
- **No `[turn completed]` line after each reply in a terminal chat.**
  Piped and scripted runs keep it, since scripts use it to find the end
  of a turn; other outcomes (cancelled, failed, timed out) still say so.
- **The Studio's first screen reads in plain words**: "32k context"
  (nothing for the server's default), "nothing remembered yet" /
  "remembers 7 topics", and "record intact" for the audit log, with a
  tooltip. "Coming up" lists up to five runs, with the starter routines
  in words ("Your weekly digest") instead of their names.
- **A calmer message without a keyring**: "No OS keyring here, so
  aivyx-pa asks for your passphrase" with how to store it, instead of
  "couldn't read the OS keyring".
- **The installer says what to do when `aivyx-pa` isn't found yet**
  (open a new terminal), since its "Next" line comes before the PATH
  note.

## [0.21.1] — 2026-11-12

### Fixed

- **The Docker image reads its config again.** Since v0.19.4 pa no longer
  reads `./aivyx-pa.toml` from its working directory, and the image found
  its config only that way, so the daemon ignored the appliance config the
  entrypoint seeds: the Studio bound `127.0.0.1` inside the container and
  couldn't be reached through the published port, and `[fs] root = "/work"`
  and the generated Studio token didn't apply. The image now sets
  `AIVYX_PA_CONFIG_PATH=/root/.aivyx-pa/aivyx-pa.toml`, and the image is
  run and its Studio reached before it is published.

## [0.21.0] — 2026-11-12

Images, 3D and an agent that checks what it made; and the configuration
settles ahead of 1.0: every key pa doesn't know, and every old spelling,
now gets a warning. See [`docs/COMPATIBILITY.md`](docs/COMPATIBILITY.md)
for what 1.0 will promise.

### Added

- **Warnings for config keys pa doesn't read.** Each unknown key gets one
  warning at start, with its full path and a "did you mean" hint, so a
  typo no longer silently does nothing. `aivyx-pa doctor` lists every
  config warning first, under "Config:", with where to fix it.
- **`AIVYX_PA_ANTHROPIC_API_KEY`** sets the Anthropic key, like the other
  `AIVYX_PA_*` variables; the bare `ANTHROPIC_API_KEY` still works.
- **`docs/COMPATIBILITY.md`**: what the 1.0 stability promise will cover
  (config keys, CLI, file formats, stores) and what it won't (preview
  channels, build-time features, developer commands).

- **`[agent] max_reply_tokens`**: the most tokens one reply may use.
  Default 4096 (it was a fixed 1024). The model server's own limit still
  applies. The larger value also raises the context size routing asks a
  model for and the budget gate's worst-case cost estimate, so in routed
  mode a model with a small context is passed over sooner.
- **`[agent] role`**: the role to start in when neither `--role` nor
  `AIVYX_PA_ROLE` picks one. `aivyx-pa init` writes it for templates that
  have no `default` role (coder, researcher, personal, kitchen), so a
  config made from them starts without `--role`. A schedule, webhook or
  file watch with no `role` now runs as this role. For a config made
  earlier, `aivyx-pa doctor` names the line to add.
- **The agent sees the images it makes.** `vision.generate_image` and
  `vision.upscale_image` attach a small preview, and when the model in use
  can take images (Claude, OpenAI, `llama-server` with `--mmproj`, an
  Ollama vision model, or a routing setup with a vision route) it is
  shown after the tool result, so the agent can check its work and try
  again. For `vision.generate_3d` it sees a render of the mesh from two
  angles. Otherwise the result says the image wasn't shown. Turn previews
  off with `show_model_previews = false` under the vision tool's `[mold]`.
  Tool processes can show images the same way (`_images`; see
  `docs/TOOL_SDK.md`).
- **`vision.generate_3d` works.** It makes a `.glb` mesh of one object,
  from a prompt (an image of the object is generated first and kept) or
  from an image `vision.generate_image` made, with mold's Hunyuan3D model
  (`mold pull hunyuan3d-mini-turbo:fp16`). About half a minute per mesh,
  untextured. Hunyuan3D's licence does not apply in the EU, the UK or
  South Korea.
- **`vision.upscale_image`**: enlarges an image `vision.generate_image`
  made 4x with mold's upscaler (`mold pull real-esrgan-x4plus:fp16`).
- **`vision.generate_image` takes `count`** (1–4): that many variations
  with consecutive seeds, returned as `{images, failed}`.
- **`vision.generate_image` takes `strength`** (0.0–1.0, image-to-image
  only): how far the result may move from `reference_image`. Low keeps
  the picture, high changes more; mold's default is 0.75.
- **Notify webhooks carry a version.** The JSON a `kind = "webhook"`
  notify target receives has `"version": 1`. Receivers that ignore
  fields they don't know need no change.

- **Versions on what pa stores, before 1.0.** Each instance gets a
  `layout-version` file in its data directory, the encrypted store
  records each table's record version, the audit chain gets a header
  with its format version (beside the chain, so existing chains verify
  as before), and each `aivyx-pa audit export` line carries
  `"version": 1`. Data from earlier releases is version 1 and is
  recorded as such the first time this release opens it; nothing to do.
  A newer release's data is refused with a message instead of misread.

### Deprecated

Old spellings keep working and warn once; when both are set, the new one
wins.

- **`[confine]` keys move to `[sandbox]`**: `require_enforcement`,
  `allow_unix_sockets`, `allow_leaving_process_group`, `share_system_tmp`.
- **`[daemon] web_ui*` become `[studio]`**: `enabled`, `port`, `host`,
  `allowed_origins`, `auth_token`, `insecure_no_auth`; the flags
  `--web-ui` / `--web-ui-port` become `--studio` / `--studio-port`.
- **`--mcp-server <name:command>` becomes `--mcp`** (coder's
  `--mcp-server` means the opposite: running as a server). The
  `mcp-server` subcommand is unchanged.
- **`[aivyx_pa] passphrase` becomes `[storage] passphrase`.** A
  passphrase read from the config file now warns, naming
  `aivyx-pa keyring set` and `AIVYX_PA_PASSPHRASE`.
- **`[team] config_path` becomes `roster_path`;
  `agent.conversation_history_turns` becomes
  `conversation_history_messages`** (it always counted messages).
- **Chat apps name their allowlisted chat `*_id`**:
  `discord.channel_filter` → `channel_id`, `slack.channel_filter` →
  `channel_id`, `matrix.room_filter` → `room_id`, `telegram.chat_filter`
  → `chat_id`.
- **The singular `notify_target`** on `[[schedule]]`, `[[webhook]]` and
  `[[file_watch]]` warns; use `notify_targets`.

### Changed

- **A config naming both `[fs] root` and a different `[access] root`
  warns** that `[fs] root` wins.
- **A deprecated spelling with a bad value names both keys** in the error
  (`invalid value for studio.port (set as daemon.web_ui_port)`).
- **What pa stores is versioned**: the instance layout, the audit chain,
  the store's tables and exports carry a version (missing means 1), so a
  later release can refuse, rather than misread, data it doesn't know.
- **The `init` templates name the Ollama URL by its real key**,
  `[openai] base_url` (they wrote `[ollama] base_url`, which pa never
  read).
- **`aivyx-pa audit export --event-type` takes snake_case**
  (`tool_call`, `scope_denied`, ...), like every other CLI value. The
  CamelCase names (`ToolCall`) still work.
- **A reply the model server cut off says so.** It ends with "⚠ The reply
  was cut off by the model server's output limit…" instead of passing for
  a finished reply.
- **A trigger with no `role` follows `--role`.** With `--role X` or
  `AIVYX_PA_ROLE=X`, a trigger with no `role` is now checked (notify
  scopes) and listed as role X instead of `default`, so an old config
  whose role X lacks a trigger's notify scope now fails to load, with a
  message.
- **`--headless` prints a turn's notes on stdout**, after the reply (the
  cut-off note, for example), and prints a reply that wasn't streamed.
- **Image generation reports the backend's notes.** `vision.generate_image`
  output gains `warnings`, for example when mold adjusted the requested
  size.

### Security

- **Local traffic no longer goes through a proxy.** With `HTTP_PROXY`,
  `HTTPS_PROXY` or `ALL_PROXY` set, requests to local services (Ollama,
  llama.cpp, Lemonade, the broker, mold, a self-hosted n8n or MCP server,
  a local webhook) went through the proxy, prompts and keys included.
  Requests to a local address now always go direct. Cloud providers and
  internet services still use the configured proxy.
- **Generated images are owner-only.** A new `vision` output directory is
  created `0700` and each image `0600`.

### Fixed

- **Generated images no longer carry their prompt.** mold writes the
  prompt and settings into each image by default; pa now asks it not to
  and strips any that arrive. Text-to-image results also no longer stay in
  mold's own gallery (they go to its trash).
- **Image-to-image keeps the picture's shape.** With a `reference_image`
  and no size, the result came out at the model's default size (a
  1024x768 picture came back square, its layout lost). It now keeps the
  reference's size. A size over the model's pixel limit, such as a phone
  photo used as a reference, is scaled down to fit instead of refused.

- **Studio text is readable in both themes.** Links and brass text in the
  light theme were 3.09:1 and are now 4.98:1. Error, success, info and
  warning text and their chips, notices and the "forget skill" button now pass
  WCAG AA (4.5:1). Rust-coloured text uses a lighter shade in the dark
  theme.
- **Image generation works with mold 0.37.** mold now requires the model,
  size and step count on every request, so every `vision.generate_image`
  call failed. They're now filled from the model's own defaults, a size
  off the model's grid is rounded (with a note), and the vision tool's
  `[mold]` section takes an optional `model` (unset: the image model
  downloaded on mold). Tested against a real mold 0.37 on an RTX 4090.
  A mold in Docker or on another machine must run with
  `--allow-direct-api`; the error now says so.
- **Image generation errors say what went wrong.** A busy GPU is reported
  only when the broker says so (a proxy's or another service's 503 no
  longer reads as "GPU busy"), an unknown mold model and a rejected mold
  API key get their own messages, and an unreadable reference image fails
  before the GPU is reserved.

## [0.20.1] — 2026-11-08

v0.20.0's binaries were never published: GitHub had retired the macOS 14
build machine its release used. This release ships everything in v0.20.0
(below) plus:

### Security

- **Matrix encryption library updated** (vodozemac 0.11.2,
  RUSTSEC-2026-0445 and RUSTSEC-2026-0451: encryption key material was not
  always wiped from memory).

### Fixed

- **Release builds** for Apple Silicon and the macOS desktop app use the
  macOS 15 build machine.

## [0.20.0] — 2026-11-05

### Changed

- **The Studio sidebar is grouped.** Mission Control sits under Missions,
  Wiki and Graph under Memory, and Gallery, Voice, Sessions, MCP and Tools
  under a collapsible "More"; Guide and Settings stay pinned at the bottom.
  Which groups are open is remembered per browser.
- **Readable Studio text.** Help text, empty screens, routine prompts and the
  Audit notes are set in normal sentence case at readable contrast; file and
  config names keep their real case. Screens say "Missions" and "Default
  team", and the status bar shows the model's short name (full name on hover).
- **Empty screens say how to start.** Memory, Wiki, Graph, Models, Loop,
  Gallery and Notifications explain what the feature does and offer a
  button or the exact steps with a link to the guide, instead of raw config.
- **Routines wait for the model at start.** A routine due right after the
  daemon starts no longer fails while the model is still loading, so a new
  install no longer opens on "The routine … failed".
- **Sessions and Tools are plainer.** Sessions shows the channel and client
  and drops closed Studio tabs; Tools shows a short description per tool with
  the full text under "Details".
- **The terminal chat has `/help`, `/quit` and `/exit`.** An unknown `/word`
  gets "unknown command" instead of going to the model. The approval prompt
  reads `[y] allow  [n] deny (default)  [a] show all`, the same words as
  aivyx-coder.
- **A timed-out turn says why and what to do:** the limit, that tool results
  so far are kept, and the `turn_timeout_secs` setting under `[agent]`. Chat
  apps get the same wording.
- **`init` no longer invents an identity from empty answers**, shows the
  drafting time and lets Ctrl-C skip the draft, and says what the background
  service installs (its name, what it runs, its log and how to remove it)
  before asking. The top-level help lists developer commands separately.

### Fixed

- **The Studio link is only printed when the Studio is running, at its real
  port.** If its port is taken (for example by another pa instance), the
  REPL, `aivyx-pa studio` and `doctor` say so and name the setting to change,
  instead of printing a link to the other instance.
- **A daemon that fails to start shows the reason** from its log in the
  message, and names the log once. The Studio's bind error says "port".
- The daemon names `aivyx-pa studio` for the sign-in link.

### Security

- **Spreadsheet reading:** calamine 0.38 (RUSTSEC-2026-0436), so a malformed
  `.xls` file can no longer crash or exhaust memory while being read.
- Dependency updates: async-executor 1.14.1 (1.14.0 was yanked); the zip
  extract advisory RUSTSEC-2026-0429 is accepted with its reason (the
  affected function is never called).

## [0.19.4] — 2026-11-01

### Changed

- **A `./aivyx-pa.toml` in the current directory is no longer read.** The
  config comes from `AIVYX_PA_CONFIG_PATH` or the instance's own file
  (`~/.config/aivyx-pa/aivyx-pa.toml`). To keep using a config elsewhere, set
  `AIVYX_PA_CONFIG_PATH=/path/to/aivyx-pa.toml`. `aivyx-pa daemon install`
  run from a folder that holds a config now writes that path into the unit;
  `aivyx-pa doctor` (and a one-line notice on start) reports a config left in
  the current directory or the service's working directory, and says how to
  point at it. Re-run `aivyx-pa daemon install` for a service that relied on
  its working directory.

- **Mission-gate `/approve` and `/reject` on Telegram, Discord and Slack now
  need your id in `team_command_allowed_senders`**, the list `/team` commands
  already use (empty means nobody). Add your id if you resolve gates from
  chat. Matrix, Signal and Proton admit only you already.
- **A bare `daemon run --web-ui` now serves the Studio on the instance's
  `[daemon] web_ui_port`** (it used the default port and ignored it, so a
  named instance failed to bind). `init` for a named instance writes its own
  port into the config and names it in "Next steps".
- **A config pack can no longer ask for shell, delete, send, post or write
  scopes** in its `[[role]]` entries or team members; `pack check`, `pack
  inspect` and `pack install` list every scope a pack asks for.

### Security

- **Approval prompts show everything they cover.** Recipients (`to`, `cc`,
  `bcc`, arrays too) are named in the summary, every argument is listed with
  short ones first, and any cut says how many characters are hidden: type `a`
  at the terminal prompt to see it all; the Studio card has a "Show
  everything" section. Control, bidirectional and zero-width characters are
  shown as escapes. (audit P4)
- **Chat sessions that run in-process (the fallback when the daemon is down)
  now honour `manual` autonomy areas** like the daemon does. (audit P7)
- **A parked-step preview and the Documents browser refuse a named pipe** in
  the agent's folder instead of hanging a worker. (audit P5)
- **Telegram photo-download errors no longer log the bot token; recalled
  memory topics cannot forge a prompt section; a tool process's stderr is
  drained; the federation signature names its recipient; secret-holding
  structs print `<redacted>` under `{:?}`; CI tokens are read-only; a failed
  tool call shows its reason; an empty reply after tool calls says what ran
  rather than "try again".** (audit P8-P14, P19, P20, P22)
- **The daemon no longer loads a config from its working directory.** The
  installed service runs in `$HOME`, where the agent's shell could create an
  `aivyx-pa.toml` that the next start would obey (tool processes, MCP
  servers, access level). Configs are now loaded only from the explicit path
  or the instance's standard path.
- **Login and session environment files are protected from the file tools**
  (`~/.config/environment.d`, `.pam_environment`, `.xsessionrc`, `.xinitrc`,
  `plasma-workspace/env`, fish `conf.d`, macOS `environment.plist` and
  `LaunchAgents`), so the agent cannot set `AIVYX_PA_CONFIG_PATH` or
  `XDG_CONFIG_HOME` for the next login. `shell.exec` also asks for awk/sed
  programs that run commands or write files, git aliases that run a shell, and
  the destructive archiver forms.
- **At access `home`/`full` the file tools refuse every dot entry of `$HOME`.**
  Login and session files cannot be listed by name (`uwsm/env`,
  `hypr/hyprland.conf`, `niri`, `sway`, fish `functions`, `.kshrc`,
  `~/.local/share/applications/*.desktop`, ...), and each sets
  `AIVYX_PA_CONFIG_PATH` or runs code at the next login. `fs.write`,
  `fs.delete` and the data writers now apply the same dot-entry rule
  `shell.exec`'s confiner enforces: nothing under `~/.*` or `~/bin` is
  writable, except the personal workspace, the generated-image folder and
  `[access] allow_sensitive_paths` (those exceptions are the file tools' own;
  the confiner has its own).
  **Behaviour change:** the agent can no longer edit dotfiles under `$HOME`
  unless you allow the path. The named list still applies to roots that do not
  cover `$HOME`. `shell.exec`'s confirmation now skips options per wrapper
  (`time -p`, `sudo -E`, `timeout -s KILL 5`) and asks for more wrappers,
  interpreters, git settings that store a command, `git apply`, `find -fprint`
  and similar.
- **An approval applies to exactly one call.** The "operator replied" ledger
  was keyed by tool name, so one refusal or one declined prompt let a later
  call to the same tool run unasked. It is now keyed by the call itself
  (tool, arguments, resolved target), counts only in the operator's next
  turn, expires after ten minutes, is used once, and honours only a short
  yes (`yes`, `y`, `ok`, `approve`, `go ahead`, ...): a "no" or any other
  message drops the pending approval.
- **The agent can no longer write pa's own config, packs or tool-process
  files.** The file tools' guard denies the instance config, data,
  `~/.aivyx-pa` and runtime folders, any file named `aivyx-pa.toml` or
  `team.toml`, and the resolved config paths, at every access level, for new
  files as well as overwrites. A refused `fs.write` leaves no directories
  behind.
- **The loop's gate command runs confined.** It executes what the loop agent
  wrote, so it now runs under the `shell.exec` confinement (only the
  working folder is writable), with a cleared environment, in its own process
  group. **Behaviour change:** `[loop] working_dir` is required when
  `gate_command` is set (reported when the config loads), and the gate
  inherits only `PATH`, `HOME`, `LANG`, `TERM` plus the new `[loop] gate_env`
  list (secret-looking names are refused). Captured command output is capped
  at its last 1 MiB.
- **`shell.exec` asks before a destructive command** when
  `confirm_destructive` is on, as the docs and the init wizard promise:
  removals, overwrites, forced or history-rewriting git, `dd`, `mkfs`,
  `chmod -R`, and what the check cannot read (scripts, interpreters,
  `sh -c "$VAR"`). `git` commands follow the git area's posture, the rest the
  file area's. The question is an escalation, so it also applies in loop,
  trigger and headless runs: there it is refused or parked like any other
  confirm-first call instead of running.

## [0.19.3] — 2026-10-29

### Security

- **A repository's own git settings can no longer steer the checkpoint
  git.** The checkpoint git runs outside the sandbox on a repository that
  the sandboxed agent can write. Settings planted in that repository could
  make it run a program, snapshot files from outside the working folder, or
  pick a planted checkpoint when restoring. The checkpoint git now works only
  on its own folder with fixed settings, accepts a repository's config only
  from an allow-list, refuses symlinks in its own git folders, and restores
  only checkpoints it took itself (aivyx-checkpoint `a41da40`).
- **The prompt-injection check now ignores invisible Unicode tag characters
  and variation selectors** that could hide a known injection phrase from it
  (aivyx-injection-guard `a506c9c`).
- Dependency updates for RustSec advisories: rustls 0.23.46, rustls-webpki
  0.103.16, the root-certificate bundles, quinn-proto 0.11.19, tokio 1.54,
  ctutils; zip 9 for the spreadsheet readers and the Kokoro voice loader.

### Changed

- **When a repository's checkpoints are refused, pa says so.** A git
  repository whose settings fall outside the allow-list has no checkpoints,
  so changes there can't be undone or rolled back. pa now prints one warning
  per folder naming the setting, and `aivyx-pa doctor` lists such folders
  under "Checkpoints".
- CI checks dependency advisories with cargo-deny and runs weekly.

## [0.19.2] — 2026-10-25

### Fixed

- **A checkpoint is no longer skipped after a failed one.** When git
  couldn't save a checkpoint, the next checkpoint of the same files was
  taken for a duplicate of it and reported success without saving
  anything, so there was nothing to go back to. Now a checkpoint only
  counts as a duplicate of one that was actually saved (aivyx-checkpoint
  `b8072e7`).

### Security

- `slack-morphism` bumped to 2.28.0 (Dependabot alert, GHSA-26w4-8w32-4x3v:
  when verifying a Slack request failed, the error written to the logs
  could include a valid request signature).

## [0.19.1] — 2026-10-21

### Fixed

- **A killed aivyx-pa no longer leaves its commands running.** A
  `shell.exec` command runs in a process group of its own, which never
  sees the terminal's signals and was only killed when the tool call
  finished. So when aivyx-pa ended on `SIGTERM`, on `SIGHUP` (its terminal
  closed) or on a second Ctrl-C, a running command was left behind and ran
  on indefinitely; `daemon run` did the same on `SIGHUP`. Running commands
  are now killed first in every case, and the daemon kills them before its
  graceful shutdown instead of waiting for them (up to a command's
  ten-minute timeout). `SIGKILL` still leaves them running; a systemd
  service is covered either way.
- **Ctrl-C stops a running command.** Cancelling a turn used to wait for a
  running `shell.exec` command to finish or time out (30 seconds by
  default). It is now killed at once, and the tool call returns what it had
  printed, marked `"cancelled": true`. The same applies when a turn hits
  its deadline.

## [0.19.0] — 2026-10-18

### Added

Three private chat channels, each a **preview**: tested end to end against
local stand-ins, not yet with real accounts. See
[Chat apps and accounts](docs/guide/13-chat-apps-and-accounts.md).

- **Matrix:** talk to your assistant in an end-to-end-encrypted room on a
  homeserver you choose. It answers only people you list whose device
  you've verified (`aivyx-pa connect matrix`, `aivyx-pa matrix verify`).
- **Proton Mail:** email your assistant through Proton Mail Bridge and get
  the answer in the same thread, and let it search, read, draft and send
  in your mailbox (`proton.*` tools; sending asks you every time). It
  answers only mail from your own Proton addresses, or from outside senders
  you list whose mail passed DMARC.
- **Signal:** message your assistant on its own Signal number through a
  signal-cli you run, and let it send a Signal message to a contact you
  list (`signal.send`, asking you every time). It answers only contacts
  whose safety number you've verified (`aivyx-pa signal verify`).

### Security

- **`shell.exec` at access `home` or `full` can't plant code or read your
  secrets in your home folder** (aivyx-confine `6e46575`, audit SH1). A
  confined command could read `~/.ssh` keys, GitHub tokens and keyrings,
  and add code that runs unconfined at your next login (`~/.bashrc`,
  `~/.config/autostart`, a missing `~/.bash_profile`). Now nothing can be
  created, deleted or renamed directly in `~`; dot folders and files,
  `~/bin` and linked dotfiles are read-only; secret stores and Aivyx PA's
  own state (every instance's) are unreadable. Other folders work as
  before. The assistant's `~/.aivyx-pa/workspace` can't be used from
  `shell.exec` at these levels.

## [0.18.2] — 2026-10-11

### Security

- **Tool packs can't write outside the packs folder.** A pack's version
  became part of its install path unchecked, so a signed pack could unpack
  its files anywhere in your home — for example a program onto your PATH.
  A pack's version must now be `x.y.z`.
- **Config packs can't change what's yours to decide.** A pack's starter
  config may only set who the assistant is and what it does (its model,
  profile, persona, roles, autonomy within `supervised`, routines, team,
  memory and skills). A pack that sets how far it reaches, whether its
  Studio is open to the network, which programs it runs, where its requests
  go, whom it trusts, or the prompt-injection check now fails `pack check`,
  `pack inspect` and `pack install`.
- **`web.fetch` blocks more private addresses:** Tailscale and other
  carrier-grade NAT addresses (`100.64.0.0/10`), `0.0.0.0/8`, broadcast,
  multicast, and IPv6 forms that wrap a private IPv4 address.
- **`pack inspect` shows a pack's text escaped**, so a pack can't hide part
  of what you read before installing it.
- Dependency updates clear every `cargo audit` vulnerability, including
  the XML parser behind the xlsx reader (a crafted spreadsheet could stall
  it).

### Fixed

- **The terminal says why a turn stopped.** It showed only
  `[turn escalated]` or `[turn failed]`; it now gives the reason or the
  error. With the model server down, a turn showed `[turn completed]` and
  nothing else — it now fails and says the server couldn't be reached
  (`--headless` exits 1). Notes the assistant adds after its reply are
  shown too.
- Reading a named pipe with `fs.read` or the data readers is refused
  instead of hanging the turn.
- An MCP server can't make the daemon hold a single message over 64 MiB.
- `team run` and `team roster` use the installed team (a pack's, or
  `team.toml` beside your config) without `--config`, like the daemon.
- `doctor` and the end of `init` check llama.cpp and Jan as local servers
  instead of asking for an API key.
- `connect toolkit` (and notion, obsidian, n8n, vision) explains that the
  integration runs as a tool process instead of saying "unknown service".
- `pack inspect` shows a pack's aivyx-pa checks under its aivyx-pa part.

## [0.18.1] — 2026-10-10

### Security

- `rustls` bumped to 0.23.45 (Dependabot alert: TLS 1.3 handshake messages
  were accepted across encryption-level boundaries), with the newer
  `aws-lc-rs` it needs.

## [0.18.0] — 2026-10-10

### Added

- **Config packs.** A pack can now be configuration only — a starter
  config, a team, skills and routines over the tools Aivyx PA already has.
  `aivyx-pa pack install` makes one a **new assistant** (a named instance,
  named after the pack or `--instance <name>`): it runs the usual setup
  pre-filled from the pack, then says which accounts to connect. A pack
  can't set autonomy above `supervised`, and an existing instance is never
  changed. `aivyx-pa pack inspect` shows a config pack's routines, autonomy
  and whether it passes its checks; `aivyx-pa pack check <dir>` runs those
  checks for pack authors; `aivyx-pa instances list` shows which pack each
  assistant came from.

### Changed

- **The pack format moved to its own shared crate,
  [`aivyx-pack`](https://github.com/Aivyx-Agent/aivyx-pack)**, so aivyx-pa
  and aivyx-coder verify packs with the same code. Packs install exactly as
  before; a newer config-only pack (format 2) is refused with a clear
  message until this release learns to install it.

### Fixed

- **`aivyx-pa pack inspect` works before any assistant is set up.** On a
  fresh machine it refused to read a pack at all; it now checks the
  signature against the built-in publisher keys, as `pack install` does.
- **`aivyx-pa pack check` checks routine schedules.** A routine whose
  schedule isn't a valid 6- or 7-field pattern (seconds first) is reported
  by the check instead of failing later in the scheduler.
- **A pack's assistant gets only the pack's routines.** Installing a config
  pack no longer also adds the five starter routines or asks about them;
  on a cloud model, setup says the pack's routines are on and each run
  costs tokens.

## [0.17.0] — 2026-10-07

### Added

- **Supervised batching.** At the `supervised` autonomy level — globally or
  for one area with `[[autonomy.override]]` — an unattended run (a routine,
  webhook, file watch, the autonomous loop or a team mission) parks a step
  that needs your approval instead of refusing it, and carries on without
  it. Review parked steps under *Needs you* in the Command Center, which
  shows what each one touches as it is now, or with `aivyx-pa review`; an
  approved step runs once, exactly as parked. Your default notification
  target hears when something parks, and steps left unreviewed lapse after
  `[autonomy] review_expiry_days` (default 7); at most 100 wait at once. With no area at
  `supervised`, nothing changes.

## [0.16.0] — 2026-10-06

### Added

- **Different autonomy levels for different areas.** `[[autonomy.override]]`
  now does what it says: `domain = "email"`, `level = "manual"` makes every
  email change ask first, and `domain = "fs"`, `level = "unleashed"` stops
  file deletes and overwrites asking, while the rest follow the global
  level. An area is the first word of a capability (`fs`, `shell`, `git`,
  `email`…); an unknown or repeated area is a config error, an override
  looser than the global level is called out at start-up, and
  `aivyx-pa autonomy show` and the Studio list them.

### Fixed

- **Switching to the sandbox stopped deletes and overwrites asking.**
  `aivyx-pa access set` (and the Studio's *Apply access level*) wrote
  `confirm_destructive` into `[access]` — `false` for `sandbox` — and an
  explicit setting beats the autonomy level, so after moving to the sandbox
  nothing asked, at any autonomy level. Changing the access level now
  removes the key instead, so the autonomy level decides again; run
  `aivyx-pa access set <your level>` once to clear an old one.
- **`unleashed` didn't switch confirmation off above the sandbox.** The
  access level's own default was combined with the autonomy level, so at
  `workspace`, `home` or `full` deletes still asked. Now, unless you set
  `confirm_destructive` yourself, the autonomy level alone decides: on at
  every level except `unleashed`. `aivyx-pa init` writes the key only when
  you decline confirmation, and `access show` and the start-up summary show
  the setting that's actually in effect.
- **Emails and other integration writes keep asking at `unleashed`.**
  Sending mail and writing to Drive, Calendar, Contacts, Notion, Obsidian
  or n8n asks first at every autonomy level; only an explicit
  `[access] confirm_destructive = false` turns that off. The Studio's
  Settings now also shows the confirmation setting actually in effect.

## [0.15.0] — 2026-10-06

### Added

- **Named instances** — run several fully separate agents as one OS user,
  each with its own roles, Profile, Persona, memory, audit log, passphrase,
  background service and Studio (amendment A17):
  - `--instance <name>` on every command, or `AIVYX_PA_INSTANCE`.
  - `aivyx-pa instances list | create <name> | remove <name>`; `create`
    picks a free Studio port from 7844 and runs setup for the new instance;
    `remove` refuses the default instance, a running one, or one with an
    installed service, and asks for the name to be typed back.
  - Each Studio shows its instance name in the tab title; `daemon status`
    prints it.
  - The default instance keeps every existing path, so current installs
    are unchanged. The desktop app and chat channels still use the default
    instance.

## [0.14.8] — 2026-10-05

### Security

- `xxhash-rust` bumped to 0.8.19 (Dependabot alert: its safe xxh3
  custom-secret API accepted a too-short secret in release builds).

## [0.14.7] — 2026-10-05

### Changed

- Model routing decides local or cloud by address, not just by kind
  (`aivyx-route` bumped to `d387a52`):
  - A `[routing.endpoints.*]` entry of a non-cloud kind (`openai_compat`,
    `ollama`, `llama_router`, `lemonade`) at a hosted address — e.g.
    `https://api.groq.com/openai/v1` — or an `openai_compat` one with no
    `base_url` now counts
    as cloud: it is rejected under `[routing.escalation] mode = "never"`
    (the error says why), turns escalation on otherwise, and is reachable
    only through the escalation gate, never as an ordinary candidate.
    Previously it counted as local and bypassed `mode = "never"` and the
    sensitivity taint. Mark a box on your own network with a
    public-looking name `locality = "local"`.
  - The `[agent]` backend is judged by its real address (the configured
    `base_url`, `[broker] base_url` for the broker, else the provider's
    default): an Ollama/llama.cpp/Jan/Lemonade/broker backend on a public
    host counts as cloud, so cloud-tagged roster entries on it may be
    chosen, and `routing` warns at startup. `provider = "openai"` with
    any local `base_url` (not just loopback) counts as a local
    OpenAI-compatible server; mistral.rs is always local.
  - `aivyx-pa doctor`, `aivyx-pa init` and residency polling still read
    your own `[agent]` backend whatever its address. Discovery now runs
    concurrently under a 15 s deadline, and never probes or polls a cloud
    endpoint.

- `aivyx-pa federation yubikey-init` (behind the optional `yubikey`
  feature) is safer against hardware mistakes (`aivyx-yubi` bumped to
  `fd93451`):
  - Lists every attached YubiKey (serial + Signature-slot occupancy)
    before touching any of them; with more than one attached, a new
    `--card <serial>` option is now required to pick which one.
  - Refuses to overwrite a Signature slot that already holds a key
    (e.g. a real GPG signing key) unless a new
    `--overwrite-existing-key` flag is passed, and even then requires
    typing the card's serial back at an interactive prompt to confirm
    — previously this command silently destroyed an existing key on
    every run.
  - Surfaces a reduced PIN retry counter (found before this command
    touched the card at all) with guidance to check `gpg --card-status`
    first, instead of the (wrong, in that case) factory-default-PIN
    instructions.
  - The closing post-provisioning verification pass now prompts for the
    real User PIN (hidden) instead of constructing a throwaway signer
    with an empty one, which the bumped `aivyx-yubi` now rejects
    outright at construction.
- `aivyx-vision` bumped to `531aa7d`: generated SVG loses all CSS and
  every reference that doesn't point inside the document, input over
  256 KiB or nested deeper than 64 elements is rejected, and the output
  is no longer indented.

### Security

- `shell.exec` and `git.*` run under a stricter sandbox (`aivyx-confine`
  bumped to `671e0bd`, which fixes the 2026-10-04 subsystem-audit
  findings). What a confined command notices:
  - **No local daemons.** Unix sockets can't be opened and the session
    IPC variables are removed, so ssh-agent (`git push` over ssh),
    `git commit -S`, `docker`, `psql`/`mysql` over their default
    sockets, git credential-cache/libsecret helpers and `systemctl
    --user` fail. Previously the D-Bus session bus (`systemd-run
    --user`) let a confined command run code outside the sandbox.
  - **Private `TMPDIR`.** Each tool gets its own temp directory,
    exported as `TMPDIR`; the shared `/tmp` is no longer writable, and
    tools that hard-code `/tmp` fail.
  - **No leaving the process group.** `setsid`/`setpgid` fail, which
    breaks the `setsid` tool, interactive job control, Python
    `start_new_session=True` and test runners that use per-test process
    groups. Git's background auto-maintenance prints `fatal: setsid
    failed` and skips that run; the git command itself still succeeds.
  - **Carved directories.** Under the `home`/`full` access levels, when
    `~/.cargo/credentials(.toml)`, `~/.config/git/credentials` or
    `~/.git-credentials` (git's default credential store) exists
    (now always unreadable), `rm`/`mv` of entries directly in `$HOME`
    (and the other directories on the path to that file) fail, and a
    file created there can't be written until the next call. Deeper
    subdirectories are unaffected. `aivyx-pa doctor` and `aivyx-pa
    access show` say when this applies.
  - Namespaces (`unshare`, `bwrap`, rootless containers) and signals to
    processes outside the call are blocked.
- Everything a `shell.exec` or `git.*` call starts is killed when the
  command exits, errors, times out or the turn is cancelled. A
  background job (`cmd &`, a git hook's detached child) no longer
  outlives the call, and one still holding the output pipe no longer
  stalls the call until its timeout. On Linux nothing can leave the
  group; on other platforms (no sandbox backend) a process that calls
  `setsid` itself escapes the kill.
- `git.*` commands (and so git hooks) no longer inherit the daemon's
  environment: like `shell.exec`, they get only `PATH`, `HOME`, `USER`,
  `LANG` and `TERM`. A hook planted in a configured repo could read
  `AIVYX_PA_PASSPHRASE` and provider API keys. The operator's
  `GIT_DIR`/`GIT_CONFIG_*` variables no longer apply to `git.*` either.
- New `[confine]` opt-outs, all default `false`: `allow_unix_sockets`,
  `allow_leaving_process_group` and `share_system_tmp` (see
  `examples/aivyx-pa.toml`). With `allow_unix_sockets` on, the sandbox
  no longer contains code execution.
- `git.status`, `git.diff` and `git.commit` refuse a repo whose `.git` is
  a file (a linked worktree or submodule) instead of running git
  unconfined for it. A confined `shell.exec` in the repo could write such
  a file pointing at a gitdir it planted, so the next `git.*` call ran
  that gitdir's hooks outside the sandbox. The daemon warns about such
  entries at startup.

## [0.14.6] — 2026-10-05

### Fixed

- The prompt-injection check (`aivyx-injection-guard` `a0b0e7a`) now
  catches phrases broken up by line breaks, extra spaces, JSON escapes or
  invisible characters, and scans the whole of a fetched page or file
  instead of only its first 64 KB.
- Ordinary text such as "you are now ready" or licence wording no longer
  trips it.

## [0.14.5] — 2026-10-04

### Fixed

- Checkpointing no longer switches itself off for good after a cancelled
  or timed-out snapshot: the stale lock git leaves on the checkpointer's
  private index is cleared on the next run (`aivyx-checkpoint` `0711690`).
- Files matched by a bare deny pattern (`.env`, `.env.*`, `*.pem`, …) are
  now excluded from checkpoint snapshots and left alone by a restore.
- A git configuration check that fails for a real reason now stops the git
  command instead of letting it run without its usual protections.
- Skill files (`SKILL.md`) are read only when they are regular files, up to
  a size cap, so an unusual file can no longer stall or exhaust memory
  (`aivyx-skills` `4ee706e`).

## [0.14.4] — 2026-10-03

### Security

- Checkpoint snapshots and `/undo`-style restores no longer run any program
  a project's own git configuration names. The vendored `aivyx-checkpoint`
  dependency (bumped to `b3aef65`) now runs its git commands with
  repository-configured `clean`/`smudge`/`process` filters switched off,
  hooks disabled (including `reference-transaction`, which `update-ref`
  fires), fsmonitor off and commit signing off. Filters configured in your
  own global git config (such as git-lfs) still apply.

## [0.14.3] — 2026-10-02

### Security

- No tool can write (or delete) inside a `.git` directory any more —
  `fs.write`, `fs.delete`, `workspace.write`, `workspace.delete`,
  `workspace.note`, `data.xlsx.write`, and `data.pdf.write` all refuse a
  `.git`-component path unconditionally, before any confirm-first logic.
  This closes a path to redefining what `git` itself runs on a later
  command (`core.fsmonitor`, a `filter.*.clean`/`.smudge` entry, a planted
  hook) via the checkpointer's own unconfined `git add -A`. The `git.*`
  tools additionally run every git invocation with `-c
  core.fsmonitor=false` (plus `--no-ext-diff --no-textconv` on
  `git.diff`), and the vendored `aivyx-checkpoint` dependency is bumped to
  pick up the same hardening in its own `git add`.

## [0.14.2] — 2026-10-02

### Fixed

- Builds cleanly with Rust 1.99 (`async-trait` 0.1.92). The v0.14.1 tag's
  release build failed on Rust 1.99's new `double_must_use` lint, so no
  v0.14.1 CLI release was published; v0.14.2 carries all of v0.14.1's changes.

## [0.14.1] — 2026-10-02

### Changed

- Command Center briefing polls are cheaper: the daemon caches the audit
  walk across repeated `GetBriefing` polls, and the operator-activity clock
  persists to disk only when it meaningfully changes, not on every action.

### Fixed

- A digest routine that fell back to a plain mission (no digest builder
  configured) no longer counts twice in the Command Center log.
- The 24 h spend instrument now says when it's a lower bound: if any model
  used has no known price, Studio shows `$0.42+ · 24 h` instead of a total
  that looks exact but isn't.

## [0.14.0] — 2026-10-01

### Changed

- **Studio Command Center is now a logbook.** One readable column instead of stat cards: a ruled instrument strip (daemon, model, 24 h spend against your day budget, memory, audit chain), what needs you (mission and team approvals, pending proposals, failed routines and notifications, reminders coming up in the next 2 hours — with Approve/Deny/Done/Snooze right there), a first-person log of what your assistant did since you were last here, and what's coming up. Written from the record with fixed wording — no model involved.

### Added

- **The `manual` autonomy level does what it says.** Every tool call that can
  change something — a note, a file, a command, a message — asks you first
  (Studio card, terminal prompt; reply "yes" in chat apps); looking things up
  doesn't. Scheduled routines aren't affected. It used to behave like
  `assisted`.
- **IPC:** `GetBriefing`, `CompleteReminder`, `SnoozeReminder` queries (see `docs/DAEMON_IPC.md`); the daemon remembers your last activity across restarts.

## [0.13.0] — 2026-10-01

### Added

- **Approve or deny, and the reply carries on.** When the assistant wants to do
  something that can't be undone — delete or overwrite a file, commit, send an
  email, place an order — the terminal chat asks `Approve? [y/N]` and the
  Studio shows an *Approval needed* card. Approve and it does exactly what it
  showed you, then continues; deny (or no answer in 10 minutes) and it tells
  you it didn't. Chat apps keep "reply yes to approve". The assistant can never
  approve for you: the confirmation flag is set by Aivyx PA, not the model.

### Fixed

- **Ctrl-C didn't cancel a reply through the daemon.** The daemon didn't read
  the connection while a turn ran, and the terminal's channel ignored the
  cancel anyway; both fixed, so Ctrl-C stops a reply at once.

## [0.12.2] — 2026-10-01

### Fixed

- **Integrations couldn't act from chat once confirm-first was on** (the
  default since 0.12.1): every email send, calendar or Drive write escalated,
  and plain chat has no approve-and-continue step. Your reply is now the
  approval — the first call asks, and in your next message that tool may run
  once. Unattended runs never get it.
- **The in-process chat ignored `[budget]` and `[rate_limit]` caps**, as did the
  in-process Telegram, Discord and Slack fallbacks; they apply everywhere now.
- **The spreadsheet and PDF writers replaced files unasked** on the model's own
  `overwrite: true`; with confirm-first on, replacing asks you first.
- **The schedule tool told the model crons run in UTC** — they run in your
  local time — and gave no weekday guidance (numbered days count from
  Sunday = 1). It says both now.
- **Hugging Face models pulled through Ollama** (`hf.co/Qwen/…`) lost their
  prompt strategy; family detection reads them now.
- **A failed macOS service install left the passphrase plist behind**; it's
  removed, like the Linux path.
- **The autonomy options overstated what they do.** The Studio's labels and a
  new *Autonomy* section in the guide describe what each level changes today.

### Changed

- **`git.commit` and out-of-process confirm-first tools (like
  `kitchen.order.send`) follow the same rule as file deletes:** the model's
  `confirmed: true` only counts in a turn after the tool refused that same
  commit or call, so the operator's reply is what approves it. For a
  bridged tool the check happens on the daemon side, which knows the real
  conversation.

## [0.12.1] — 2026-09-30

### Changed

- **Deleting or overwriting a file always asks you first — and it has to be
  you.** Confirm-first (`[access] confirm_destructive`) was off at the
  default `sandbox` level, where the files you ask for now live, and even
  where it was on the model could pass `confirmed: true` on its first try.
  It now defaults on at every access level (the autonomy level decides;
  only `unleashed` turns it off, and an explicit setting still wins), and
  for `fs.delete` and overwrites `confirmed: true` only counts in a turn
  after the tool refused that same file — so the assistant has to ask and
  wait for your reply.

## [0.12.0] — 2026-09-30

### Changed

- **`aivyx-pa` finds its config from any directory.** `init` writes
  `~/.config/aivyx-pa/aivyx-pa.toml`, and every command looks there. A
  `./aivyx-pa.toml` in the current directory still takes precedence, so an
  existing setup keeps working unchanged; `AIVYX_PA_CONFIG_PATH` points
  anywhere else. Before, a config written in one folder was "not set up"
  from every other, including for the desktop app.
- **`init` sets up the passphrase.** It asks for the passphrase that
  encrypts your store (twice) and keeps it in the OS keyring, so the daemon
  and the Studio start on their own from the first launch. Without a
  keyring it offers (default yes) to save it in
  `~/.config/aivyx-pa/daemon.env`, readable only by you — the file the
  background service already used — and `aivyx-pa`, the daemon it starts
  and `daemon install` all read it after the keyring. A file other users
  can read is refused. Decline, and aivyx-pa asks each time it starts.
- **`init` offers the background service only where it can work** (a
  systemd user session, or macOS), and ends by checking that your model
  answers — after the last question, not before the passphrase.
- **Every model is told where files live.** The note on the `fs.*` root
  (your files) versus the assistant's own notebook (`workspace.*`) only
  reached Ollama models; Lemonade, llama.cpp, Jan, broker and cloud models
  never got it, so a file you asked for could land in the notebook where
  `fs.*` couldn't find it, and the assistant couldn't say where it was.
- **The Studio welcomes a newcomer.** The Command Center shows a start-here
  card until anything has run; an empty Chat greets you by the assistant's
  name with example first messages; routines read "every day at 07:00"
  instead of cron; the audit feed says "Model usage", not "LlmCost".
- **`aivyx-pa connect` names the Google steps that gate sign-in** (the
  consent screen, adding yourself as a test user) and no longer asks for a
  redirect URI a Desktop-app client doesn't have. A blank Client ID
  cancels.
- **The installer ends with the next step** (`aivyx-pa init`), and the
  README's quick start is installer → `init` → chat. A new guide page,
  *Chat apps & accounts*, covers Telegram, Discord, Slack and Google.
- **`init` asks before turning on background routines**, listing them in
  plain words (default yes). Declined routines are still written, disabled.
- **Quieter first launch.** An interactive chat no longer prints the
  config-provenance block (the daemon's log and `aivyx-pa doctor` still
  have it), and the keyring and persona-seed notices read plainly.

### Fixed

- **The desktop app couldn't start on its own.** Its `.deb` (and `.app`)
  contained only the window, not the `aivyx-pa` daemon it runs, and when the
  daemon failed the window showed a bare connection error. The packages now
  include the daemon (the app prefers the one beside it, so the versions
  match), and a failed start shows a page with what the daemon said, how to
  fix it (usually `aivyx-pa init`), and a **Try again** button. The daemon's
  output goes to `~/.local/state/aivyx-pa/desktop-daemon.log`.
- **Before any setup, `aivyx-pa` said `anthropic_api_key` was missing**, as
  if Anthropic were required. It now says aivyx-pa isn't set up yet and
  where it looked (`aivyx-pa: not set up yet — there's no config at …`).
- **`init`'s service install defaulted to yes, then failed** on an empty
  passphrase in the middle of the "Next steps" list. It reuses the
  passphrase you just chose, and the next steps come last, in one list.
- **A reply ran into the next prompt** in daemon-mode chat (`84.> `).
- **`init` wrote the config readable by others for a moment** before
  tightening it to `0600`; it's created `0600` from the start.
- **Chat without the daemon forgot the conversation.** In-process chat (a
  first run without a keyring, or `--no-daemon`) started every message
  from scratch; it now replays recent messages like the daemon does
  (`[agent] conversation_history_turns`).
- **A failed service install left files behind** — a unit file and a copy
  of the passphrase. `daemon install` now checks for a systemd user
  session before writing anything, and removes what it wrote if a later
  step fails.
- **The weekly digest ran on Sundays.** `init` promised Mondays but wrote
  cron day `1`, which the scheduler counts as Sunday; it's `Mon` now.
  Existing configs keep `1`, and the Studio labels it honestly.
- **Before `init`, `doctor` reported a made-up Anthropic setup** and
  `studio` said to start the daemon; both now say aivyx-pa isn't set up.
- **Smaller first-run rough edges:** the identity preview read "Never
  never …"; drafted names could be built from tasks ("EmailEva"); a
  launch line cited `[persona_seed]` when you'd declined seeding;
  diagnostic lines (skill injection, tool counts) printed into the chat.

## [0.11.0] — 2026-09-30

### Changed

- **Cloud-consent requests read as a request, not an error.** Instead of
  "LLM error: model routing: this needs a cloud model: `m@e` (tier)…",
  the assistant says which model, why, and roughly how many tokens would
  be sent, worded for where you are: send `/allow-cloud` in the terminal,
  press **Allow cloud for this conversation** on the Studio's new consent
  card, or — in Telegram, Discord and Slack, which can't grant it — allow
  it from the terminal or the Studio. Those chat apps no longer show
  "(no reply)" in front of it.

- **The Studio is on by default, behind a sign-in token.** The daemon now
  serves the Studio at `http://127.0.0.1:7843` without any `[daemon]`
  setting. Loopback is reachable by every account on the machine, so
  unless you set `web_ui_auth_token` (or `web_ui_insecure_no_auth`), the
  daemon creates a random token in `studio-token` next to the store
  (0600, reused; delete it to rotate), and the agent can't read it (Ward).
  Sign in once with the link from `aivyx-pa studio`; `aivyx-pa daemon run`
  shows it too when started in a terminal (never in the journal or
  `docker logs`), and so does `aivyx-pa doctor`. **To opt out:
  `[daemon] web_ui = false`**, which now also wins over an explicit
  `web_ui_port`. Side effects of the default: the in-memory "studio"
  notify target now exists on every install that has no default target,
  and a config that already set `web_ui_host` beyond loopback with
  `web_ui_insecure_no_auth = true` but never enabled the Studio now
  serves it (both keys were signed; check that's intended).
- **`aivyx-pa` starts the daemon for you.** An interactive `aivyx-pa`
  with no daemon running now starts one in the background (log next to
  the socket) and connects, when the passphrase is available without a
  prompt (the OS keyring, `AIVYX_PA_PASSPHRASE`, or the TOML). Otherwise
  it chats in-process and says why — and what's unavailable. Piped input
  and `--no-daemon` behave as before; `--provider`, `--mcp-server` and
  `--mcp-sse` keep a session in-process, since they apply to it alone.
  Daemons started this way (and by `aivyx-pa tui`) now run in their own
  process group, so ctrl-C or closing the terminal no longer kills them.
- **`aivyx-pa init` detects every local runtime and never defaults to a
  cloud provider.** It probes Ollama, Lemonade, llama.cpp, Jan and the
  broker, lists the ones running first, and offers their models; with
  nothing found it asks you to choose (no pre-selected answer, unless
  `--template` names a local provider). Every
  provider is listed, and the separate "Also serve the Studio web UI?"
  question is gone.

### Added

- **Model routing is visible everywhere, not just in the CLI.**
  - The Studio's status bar shows the model that answered the last
    message (hover for why), and a new **Models** screen lists the
    candidates, what's loaded, VRAM, and this conversation's model with a
    pin control.
  - `/models`, `/models why`, `/models refresh`, `/model <id>` and
    `/model auto` work in chat — the REPL, terminal UI, Studio and chat
    apps — with the same wording as aivyx-coder. (Chat without the daemon
    isn't routed, so there they say so.)
  - The terminal UI shows the routed model in its status bar; the REPL
    prints `routing → <model> (<why>)` when it changes.
  - New IPC: `ModelRouted` and `CloudConsentRequested` stream events,
    `GetRoutingStatus` and `SetRoutingPin` queries (see
    `docs/DAEMON_IPC.md`). Adapters that skip unknown event kinds are
    unaffected.
  - A new guide page, "Models & routing".

- **Real help.** `aivyx-pa --help` (or `-h`, `help`) lists every command;
  `aivyx-pa <command> --help` shows that command's usage; and an
  unrecognized argument points at the right help instead of a stale list.
- **`aivyx-pa studio [--token]`** prints the Studio sign-in link (or just
  the token). The desktop app uses it to sign in by itself.

- **`aivyx-pa doctor` checks local broker and mistral.rs setups.** With
  `provider = "broker"` it checks that `aivyx-broker` answers and that the
  llama-server behind it is up (a running broker in front of a stopped
  llama-server is reported as such). With `provider = "mistralrs"` it
  checks that the binary was built with mistral.rs support and that the
  configured GGUF exists, without loading it. Both previously fell into
  the cloud check and printed "an API key is configured".

### Fixed

- **`aivyx-pa --headless` treated a cloud-consent stop as success (exit
  0)** — nothing had run, but a cron or batch caller saw a completed
  turn. It now exits 3, the "refused" code, and a one-shot run explains
  how to give consent (in chat or the Studio, or by piping `/allow-cloud`
  and the task into one `--headless` conversation).
- **The Studio's access-level menu always said the sandbox is
  `~/aivyx-pa-sandbox`**, even when `[fs] root` or `AIVYX_PA_FS_ROOT`
  moved it. It now shows the real folder while sandbox is the current
  level, and plain words otherwise.
- **An interactive `aivyx-pa` could never use a running daemon** — it
  opened the store first and hit the daemon's lock. The daemon decision
  now comes before the store is opened.
- **`/allow-cloud` in a session without the daemon was sent to the
  model** as an ordinary message. It now gets a local reply explaining
  that cloud escalation needs the daemon, and such sessions warn at
  startup when routing has a cloud endpoint.
- **`provider = "jan"` sent every request to `/v1/v1/chat/completions`**:
  its default address (and the documented override) ended in `/v1`, which
  the OpenAI provider adds itself. The default is now
  `http://localhost:1337`, and a trailing `/v1` is dropped.
- **The desktop app's approval watcher printed long runs of spaces** in
  its two "401" messages.

- **The release pipeline can no longer publish a release without its CLI
  binaries.** cargo-dist's generated `host` job treated skipped build
  jobs as fine and didn't wait for the quality gate, so a dropped plan
  output (what hit 0.10.0) or a failing quality gate still published a
  green, binary-less release. `host` now depends on the quality gate and
  fails, before uploading anything, unless the gate and every build
  succeeded. `release.yml` is hand-edited for this, so
  `dist-workspace.toml` sets `allow-dirty = ["ci"]` (regenerate and
  re-apply the guard when upgrading cargo-dist).

## [0.10.1] — 2026-09-28

Republishes 0.10.0 with its CLI binaries and shell installer; no code
changes. The 0.10.0 release published only the desktop, WSL and Docker
builds: a literal bearer-token header example in its release notes
looked like a credential to GitHub Actions, which silently dropped the
release plan, so the CLI build jobs were skipped. See 0.10.0 below for
everything in this release.

## [0.10.0] — 2026-09-28

**The product is now Aivyx PA** — a breaking rename of the binary, config
file and data paths (see Changed for the manual migration). Also in this
release: opt-in per-call **model routing** over the shared `aivyx-route`
crate (discovery, residency, consent-gated cloud escalation, a tier
classifier), new local providers (**Lemonade Server**, **aivyx-broker**),
a **2026-09-16 security audit**'s fixes (three rated HIGH — upgrade
promptly), a shared default skill library, local generation tools
(`vision.*`), and YubiKey-backed federation identity.

### Changed

- **The product is now Aivyx PA. BREAKING: binary, config file, and data
  paths all renamed, with no automatic migration.** The CLI binary is
  `aivyx-pa` (previously `aivyx`); the config file the CLI looks for by
  default is `aivyx-pa.toml` (previously `aivyx.toml`), and its
  passphrase section is now `[aivyx_pa]` (previously `[aivyx]`); the
  config/data directories moved from `~/.config/aivyx/` and
  `~/.local/share/aivyx/` to `~/.config/aivyx-pa/` and
  `~/.local/share/aivyx-pa/`; the `AIVYX_*` environment-variable prefix
  is now `AIVYX_PA_*`; and the OS-keyring service name used to store the
  passphrase moved from `aivyx` to `aivyx-pa`. Nothing above is copied,
  renamed, or migrated automatically — an existing install that wants to
  keep its data has to move it by hand before running the new binary:

  ```sh
  mv ~/.config/aivyx ~/.config/aivyx-pa
  mv ~/.local/share/aivyx ~/.local/share/aivyx-pa
  mv aivyx.toml aivyx-pa.toml   # if using a CWD-relative config
  ```

  then edit the moved config's `[aivyx]` section header to `[aivyx_pa]`,
  rename any `AIVYX_*` environment variables it relies on to
  `AIVYX_PA_*`, re-enter the passphrase once if it was stored in the OS
  keyring (a fresh `aivyx-pa` lookup under the new service name won't
  find an entry saved under the old one), and update the binary name in
  any systemd/launchd unit, shell alias, or script that invokes it. The
  passphrase itself and the encrypted store's contents are unaffected —
  this is a path/name rename only, not a re-encryption.
- **The Studio web UI moves to the Wick & Compass identity** — new
  palette, Fraunces + IBM Plex Sans/Mono type, and the finished brand
  marks; glass/blur surfaces retired.
- **The shared crates `aivyx-pa` depends on** (`aivyx-confine`,
  `aivyx-checkpoint`, `aivyx-kvcache`, `aivyx-recall`,
  `aivyx-injection-guard`, …) **are now BUSL-1.1**, matching `aivyx-pa`'s
  own license; pins bumped to their relicense commits.

### Added

- **Lemonade Server as a provider and routing endpoint.** `[agent]
  provider = "lemonade"` targets a local Lemonade Server at
  `http://127.0.0.1:13305/api` by default (override with `[openai]
  base_url`, keeping the `/api` suffix), keyless unless `[openai]
  api_key` is set, with streamed token usage. `[routing.endpoints.*]
  kind = "lemonade"` adds one as a routing endpoint (aivyx-route
  af1b748): discovery lists its downloaded models
  from `/v1/models`, mapping its labels onto capabilities, and residency
  reads `/v1/health` to see which model is loaded. Lemonade holds one LLM
  at a time, so the endpoint is never assumed resident, whether it is
  the default endpoint or an extra one.
- **Lemonade hardening (aivyx-route 5cdc111).** A model Lemonade labels
  `reasoning` is now known to think, so the routing classifier avoids it
  without a roster entry (an unlabelled model may still think: declare
  `capabilities = ["thinking"]` for those). A Lemonade base ending in
  `/v1` is tolerated by discovery and residency. `aivyx-pa doctor` with
  `provider = "lemonade"` now checks the server is reachable and the
  model is downloaded, and says which model is loaded, instead of the
  cloud "an API key is configured" note.
- **The routing classifier avoids thinking models.** A reasoning model
  spends the classifier's few tokens thinking and never answers, so it
  always fell back to medium. Classification now prefers a model not
  known to think (aivyx-route 4ff5b7f), still using one when nothing else
  qualifies. Declare `capabilities = ["thinking"]` in `[[routing.models]]`
  for a thinking model the backend doesn't report.
- **Local OpenAI-compatible backends now report token usage.** Keyless
  providers (`llamacpp`, `jan`, `broker`, and routed OpenAI-compatible or
  llama-server endpoints) never asked for streamed usage, so every local
  turn was billed as zero tokens: the cost ledger, `[budget]` caps and the
  routing classifier's billing all saw nothing. They now request it
  (`stream_options.include_usage`), which llama.cpp-family servers answer
  in a final chunk. Found in a live run against Lemonade Server.
- **Model routing — the routing classifier is wired in.** New
  `[routing.classifier]` (`enabled = false`, `timeout_ms = 2000`). When
  on, a chat conversation with no pinned or sticky model yet is
  classified at most once per conversation, and only when a local model
  can serve it: a side call (`TaskKind::Classify`) asks whether it
  needs a small/medium/large model, bounded by `timeout_ms`; the answer
  becomes its soft tier, remembered for the conversation's later
  unstuck turns, and any failure, timeout, or unparseable answer falls
  back to medium. The side call runs on the model `[routing.tasks]
  classify` picks among the configured candidates: a small local model
  when there is one, but with a cloud `[agent]` provider it can be that
  provider's model. No new destination either way.
  `aivyx-pa routing status` and the `routing.status` tool now show
  whether it's on. Off by default: nothing changes without it. The
  classifier's own call is now billed too — its tokens are added to the
  turn's cost under its own model, alongside the main call's, instead of
  being silently thrown away. See `examples/aivyx-pa.toml`.
- **Model routing (Part 3b) — `on_failure` escalation (Amendment
  A16).** New `[routing.escalation] on_failure` (default `false`). When
  on, a local turn that got stuck — `Looping`, or both tool-call repair
  rounds spent — arms that conversation's **next turn only** for cloud
  escalation, under the same gate as every other escalation: never a
  replay, never a mid-turn model switch, and a tainted conversation
  still never escalates. In `ask` mode the stuck turn ends with "The
  local model got stuck; send /allow-cloud and resend to retry on
  `<model>`." An ignored offer lapses: a turn that stops for consent
  leaves a pending offer that `/allow-cloud` arms for the resend, and
  the next turn sent without it runs locally. Only the operator's own
  turns arm; trigger, cron, webhook and file-watch fires never do. The
  autonomous loop arms only with `mode = "auto"`: a
  Verdict FAIL (the completion judge rejecting a left-pending story)
  arms the next iteration, and a run the stall breaker would end gets
  exactly one armed rescue iteration first (also after a stall on a
  Foreman-delegated story: the rescue always runs as a solo turn, since
  a delegation can't carry the arm, and a delegation drops any pending
  Verdict FAIL arm); a second stall ends it,
  with "(after one on_failure rescue)" on the stop reason. New
  `EscalationArmed` audit entry per new mark; the escalation itself is
  a `CloudEscalation` with trigger `on_failure`. Marks live in memory
  only. With `on_failure = false`, nothing changes. See
  `examples/aivyx-pa.toml` and `docs/THREAT_MODEL.md` §4.12.
- **Model routing (Part 4) — routing prefers loaded models.** A
  background poll, every 5 s, reads which models are already resident:
  Ollama's `/api/ps`, llama-server's `/models` (router mode), or
  aivyx-broker; the `default` endpoint's own model counts as loaded for
  free on a single-model server (llama-server, mistral.rs, or a broker
  fronting one). New `[routing] vram_bytes` adds host GPU memory when
  nothing else reports it. Residency is a soft signal — worth at most
  one tier-step, never a hard filter — so a model that needs a load can
  still win on capability/tier alone. `routing.status` and `aivyx-pa
  routing status` now show it: total/available VRAM, which endpoints
  are fully resident, and each candidate's load note (`loaded` /
  `needs_load` / `wont_fit` / unknown). No config required to keep
  today's behavior: without a source, residency has no opinion and
  ranking is unchanged. See `examples/aivyx-pa.toml`.
- **Model routing (Part 3b) — consent-gated cloud escalation
  (Amendment A15).** Off unless a `[routing.endpoints.*]` entry has
  `kind = "anthropic"` or `"openai"`. Then a conversation whose call no
  local model can serve (`no_local_candidate`), or whose task kind is in
  `[routing.escalation] tiers`, may go to that cloud model under
  `mode = "ask"` (the turn stops and names the model; send `/allow-cloud`
  from a Trusted channel or run `aivyx-pa routing allow-cloud <session>`,
  then resend — the grant lasts until the daemon restarts), `"auto"`, or
  `"never"`. A conversation that has touched sensitive data — a
  `[routing.sensitive] tool_prefixes` tool's output or error (by default
  every tool returning the operator's own data: mail, files, repos,
  shell, screen, history, finances, health, tasks, memory), memory
  recall, a sensitive channel — is tainted permanently (persisted) and
  never escalates, in any mode. Calls outside a conversation never escalate. Every decision
  is a `CloudEscalation` audit entry carrying a payload hash, never
  content; also `CloudConsentGranted` and `ConversationTainted`.
  `routing.status` and `aivyx-pa routing status|explain` show it. New
  `KeyDomain::RoutingTaint`. See `examples/aivyx-pa.toml` and
  `docs/THREAT_MODEL.md` §4.12.
- **Model routing (Part 3a) — an optional `[routing]` section picks a
  model per call.** Off by default: without `[routing]` (or with
  `enabled = false`) nothing changes. With `enabled = true`, a
  `RoutedProvider` (over the shared `aivyx-route` router, the same
  `[routing]` shape `aivyx-coder` reads) chooses among the `[agent]`
  model (the reserved `default` endpoint), the `[[routing.models]]`
  roster, and models discovered on local `[routing.endpoints.*]`
  (Ollama, llama-server router mode, OpenAI-compatible). Routed calls:
  daemon conversation turns (`chat`, sticky per conversation), the
  completion judge and — when `judge_model` is unset — the auto-proposer
  judge (`judge`), and team mission planning (`plan`); every other call
  uses the `[agent]` model unchanged. No new cloud destinations: cloud
  endpoint kinds are rejected at startup, and cloud candidates are
  allowed only on a cloud `[agent]` provider's own endpoint. Connection
  errors, unknown models and HTTP 404/408/5xx cool a model down for 60 s
  and fall back to the next candidate. New read-only, Trusted-tier tools
  `routing.status` / `routing.explain` (registered only when routing is
  on; in the default role's backcompat floor), new offline `aivyx-pa routing status` and `aivyx-pa routing
  explain [--limit N]` commands, a `ModelRouted` audit entry per successfully
  routed call, and `LlmCost` recorded per model actually used. A request
  carrying a PDF is never routed (it goes to the `[agent]` model), and
  models on routed Ollama endpoints are assumed to have the window
  aivyx-pa serves them with — `num_ctx = min(trained window, 16384)`; a
  roster `context_window` can only lower that. Declare your
  `[agent]` model's `capabilities` and `context_window` in
  `[[routing.models]]`, or it ranks below discovered tool-capable models
  (startup warns). See `examples/aivyx-pa.toml` for the full reference.
- **A shared default skill library (Aivyx-Skills Part 3) — two new
  read-only tools plus a `## Default skills` system-prompt section.**
  `skill_defaults.list` / `skill_defaults.read` expose the 5 skills
  bundled in the new `aivyx-skills` crate (e.g. `systematic-debugging`,
  `writing-plans`) — the same small, shared `SKILL.md`-format library
  crate adopted by `aivyx-coder`, distinct from the agent's own
  persona-chain `LearnedSkill`/`skills.*` system. Both tools are
  Trusted-tier and included in the zero-config default role's
  capability floor (read-only over a server-side-fixed set, no
  model-supplied path). A new, optional `[skill_defaults]` config
  section lets an operator layer `project_dir`/`user_dir` overlay
  directories on top of the bundled defaults (project overrides user
  overrides bundled, per same-named skill) — see `examples/aivyx-pa.toml`
  for the required `<dir>/<skill-name>/SKILL.md` directory shape.
- **`aivyx federation yubikey-init` — hardware-backed federation identity
  provisioning (Chapter Passport, Task 8).** Discovers a connected
  YubiKey's OpenPGP card, refuses to proceed on a still-factory-default
  PIN, generates an on-card Ed25519 keypair in the Signature slot, sets
  its touch-policy to fixed (physical touch required on every future
  signature), and writes the resulting `{instance_id, card_serial,
  public_key_base64}` binding record to an operator-chosen path. Off by
  default (`cargo build -p aivyx-cli --features yubikey`) — the
  underlying `aivyx-yubi`/`aivyx-federation` dependencies transitively
  need `libpcsclite`/`pcscd` at build and run time; without the feature
  the subcommand still parses but refuses with a clear rebuild message.
  See `docs/INSTALL.md`'s "Hardware-backed federation identity (YubiKey)"
  section and `docs/FEDERATION.md`.
- **`provider = "broker"` — run through `aivyx-broker`**, a loopback
  daemon (default `http://127.0.0.1:8899`, `[broker] base_url`) that
  coordinates llama-server KV-cache slots across several local processes
  (e.g. `aivyx-pa` and `aivyx-coder`) sharing one server. Also accepted by
  `--provider`, and team specialists pass their slot hints through it.
- **Local generation tools (Aivyx-Vision), in the `aivyx-vision` tool
  process.** `vision.generate_svg` (LLM-generated, sanitized SVG),
  `vision.generate_image` (local image generation via `mold serve`, with
  a `[mold]` section in the tool process's own config), and
  `vision.generate_3d` (registered but not implemented yet: it always
  fails with a clear error). One new scope, `vision.generate`,
  SemiTrusted-reachable. See `crates/aivyx-vision/README.md` and
  `docs/TOOLS.md`.
- **`[kvcache] store_path`** (env `AIVYX_PA_KVCACHE_STORE_PATH`) makes the
  KV-cache store's location configurable, and Ward now denies agent reads
  of it (previously unprotected: its file names match none of Ward's
  patterns).
- **`[agent] injection_scan_enabled` / `injection_scan_exempt`** tune
  Picket's active prompt-injection scan (on by default; exempt named
  tools). Bulwark's fencing is never affected by either.
- **CI now fails fast, by name, if a workspace git dependency ever
  silently reverts to private.** `scripts/check-git-deps-public.sh`
  (Phase 192) is wired into `quality-gate.yml` as an early step —
  closes Chapter N (Release & Distribution Integrity). See
  `docs/archive/phases/PHASE_197.md`.

### Security

Fixes from a full ecosystem security audit (2026-09-16). **HIGH** first:

- **Rampart (the SSRF guard) had two bypasses.** IPv4-mapped IPv6
  addresses (`::ffff:169.254.169.254`, `::ffff:127.0.0.1`, …) were never
  unwrapped, and Rampart's hand-rolled URL parser could see a different
  host than the one reqwest connects to (a backslash in the authority, a
  non-dotted IPv4 literal). Host parsing now uses the same WHATWG parser
  reqwest does, and mapped addresses are classified as IPv4.
- **Connected integrations no longer auto-grant their write/send/delete
  scopes.** A default `aivyx-pa connect gmail` granted unqualified
  `email.send` with no confirmation. The zero-config floor now withholds
  `email.write`, `email.send`, `drive.write`, `notion.write`,
  `obsidian.write`, `n8n.write`, `contacts.write` and `calendar.write`
  unless granted explicitly, and a tool process asking for escalation now
  actually escalates (it used to surface as a plain tool failure).
  **Grant those scopes in your role if a workflow relies on them.**
- **`[access] confirm_destructive` now takes effect.** The gate existed
  but no production agent was built with it; every agent now honors it
  (on by default at any access level above `sandbox`), so irreversible
  operations ask for confirmation.
- **Webhook-triggered turns now require authentication and run at
  `Untrusted`, not `Trusted`.** Part of the 2026-09-16 security-audit
  fixes: previously any local process (or any webpage the operator
  merely visited, via a CORS "simple request") could fire an agent turn
  through the webhook listener with no shared secret, and that turn ran
  at the same trust tier as a local CLI session. Every webhook now
  carries a `secret` (generated once at creation, shown only then) that
  callers must present as a bearer token in the `Authorization` header, and the
  triggered turn runs at `Untrusted`. **If an existing webhook's prompt
  relies on tools gated above `Untrusted`** (e.g. `fs.write`,
  `shell.exec`), those tool calls will now fail their capability check
  after upgrading — grant the narrower scope the webhook's task actually
  needs via that role's `capability_scopes`, or rework the prompt,
  rather than restoring blanket trust. Existing webhook records created
  before this change have no `secret` on disk and, by design, an unset
  secret never authorizes — re-create any such webhook to get a fresh
  secret and keep it callable. The secret is also no longer shown in
  LLM-visible tool output.

**MEDIUM:**

- **Telegram, Discord and Slack now authorize each sender.** All three
  gave every sender SemiTrusted; an allowlisted sender now gets
  SemiTrusted and anyone else Untrusted, as `docs/THREAT_MODEL.md`
  specifies (Slack's `team_id` is now actually checked, daemon path
  included).
- **`shell.exec` and `git.*` output is now fenced (Bulwark) and scanned
  (Picket)** like other untrusted tool output.
- **Tool processes can no longer claim scopes the operator didn't
  expect.** A new `[[tool_process]] expected_scopes` map rejects a
  registered scope exceeding the configured one and, when non-empty,
  refuses tool names it doesn't list. Tool processes also now start
  with a scrubbed environment (proxy variables kept).
- **Local secrets and IPC are written safely.** The daemon's Unix socket
  is bound at 0600 atomically (its directory at 0700); `config.toml` is
  tightened to 0600 on load and written atomically; `daemon.env` is
  written atomically at 0600, only after checking the OS keyring; and
  the TOML passphrase is no longer copied in plaintext during load.
- **The audit chain now detects tail truncation** through a persisted
  chain anchor (last sequence number + MAC); a corrupt anchor fails
  closed instead of being ignored.
- **`toolkit.health_check` URLs are checked against Rampart.**
- **Pack bundles are bounded before signature verification:** entries
  capped at 512 MiB, decompression at 20× the input, and manifest
  `bin`/`team_config` paths validated against traversal.
- **The federation replay guard is hardened:** per-entry expiry instead
  of a global flush (up to ~59 s of replayability), a 5 s future-skew
  bound, and a 10,000-entry cap.

### Fixed

- **Telegram/Discord/Slack's standalone (`--no-daemon`) session paths now
  honor the operator's `[agent]` config.** Previously these three
  in-process-fallback paths constructed every agent via
  `TurnSafety::default()`, silently ignoring `turn_timeout_secs`,
  `cycle_detection`, `injection_scan_enabled`, and `injection_scan_exempt`
  — including a configured `injection_scan_enabled = false`, which had no
  effect on these paths. They now route through `TurnSafety::interactive(...)`
  like every other agent construction site. Daemon-mode dispatch was
  never affected (it never constructs agents client-side).
- **First-launch safety: running `aivyx` before `aivyx init` on a genuinely
  fresh machine no longer silently creates a permanent, unconfirmed
  encrypted store.** Previously a bare `aivyx` invocation with no config
  anywhere would create the sandbox/storage directories, prompt once
  (unconfirmed) for a brand-new passphrase, and open a real encrypted
  store — all before config validation ever ran — so a later, real
  `aivyx init` run could write a config pointing at that same orphaned
  store under a different passphrase, failing to decrypt it with no
  indication why. `run()` now validates first when no store exists yet,
  offering to run the setup wizard inline (interactive) or failing
  immediately with a clear `aivyx init` pointer (non-interactive) —
  zero side effects either way. `aivyx init` also now warns and requires
  confirmation before writing a config that points at a storage path
  where a store already exists, and the first-time interactive
  passphrase prompt for a brand-new store now requires confirm-reentry
  (matching `aivyx keyring set`'s existing shape) instead of accepting
  an unconfirmed, unrecoverable-if-mistyped entry.

## [0.9.4] — 2026-09-05

**Milestone: the first real, working GitHub Release since `v0.8.3`.**
Ships Chapter N's root-cause and release-cutting work (Phases 192-193,
opened this same day after discovering `v0.9.0` never actually
published — see `docs/archive/phases/PHASE_192.md` and `PHASE_193.md`;
the chapter's closing phase, 197, is the `[Unreleased]` entry above)
and closes Chapter Picket (the prompt-injection tripwire,
`PHASE_194.md`-`PHASE_196.md`) in one release.

### Added

- **Active prompt-injection tripwire (Chapter Picket).**
  `aivyx-injection-guard`, a new shared crate extracted from
  `aivyx-coder`'s existing production tripwire, scans untrusted tool
  output for known injection phrasings and escalates the turn via the
  existing `TurnOutcome::Escalated` → `ApprovalGate`/`HeadlessRefusal`
  path — a side-channel signal checked after the tool's real outcome
  is recorded, so a mutating tool's audit trail always reflects what
  actually executed. Complements, doesn't replace, Bulwark's existing
  passive `fence_untrusted_output` labeling. See `docs/THREAT_MODEL.md`
  and `PHASE_196.md`.

### Fixed

- **`aivyx-confine`'s `require_enforcement` check incorrectly required
  `RulesetStatus::FullyEnforced`.** GitHub's own hosted-runner kernel
  only ever achieves `PartiallyEnforced` at the crate's hardcoded
  Landlock ABI version, which made every release build fail its own
  quality gate before reaching the real cross-compile work. Now only
  `NotEnforced` fails closed.
- **`aivyx-confine`'s syscall blocklist referenced
  `libc::SYS_kexec_file_load`, absent from libc's musl bindings for
  aarch64/riscv64,** breaking the `aarch64-unknown-linux-musl` release
  target's build.
- **The WSL release workflow's retry budget for pulling the appliance
  base image (10 minutes) was too short for real-world timing;**
  raised to 30 minutes to match the sibling wait-for-release retry
  loop in the same workflow.
- **The three private git dependencies (`aivyx-confine`,
  `aivyx-checkpoint`, `aivyx-kvcache`) that silently broke every
  `v0.9.0` release workflow — and any outside contributor's
  build-from-source path — are now public** (the CI regression guard
  that enforces this going forward ships in `[Unreleased]` above,
  Phase 197).

## [0.9.0] — 2026-09-03

**Milestone: the Interface Polish phase is complete — v0.9.0 cuts as
the capstone.** `docs/V09_PLAN.md`'s own stated rule ("v0.9.0 cuts as
the capstone when the polish backlog is empty") is now satisfied: all
8 rows of that plan are done. This release folds in the two months of
continuous work since `v0.8.3` that shipped without its own version
cut — **Gatehouse** (Studio remote auth: the refuse-to-bind interlock,
the `web_ui_insecure_no_auth` escape hatch, first-boot token
generation; `docs/GATEHOUSE.md`), **Freight** (signed pack bundles —
format core, the `aivyx pack` CLI, the Kitchen worked example;
`docs/FREIGHT.md`), the full **Vitrine** operator walkthrough across
all 15 Studio screens + the TUI + the desktop shell
(`docs/VITRINE.md`), and the resulting 8-sub-project polish backlog
(`docs/POLISH_WAVES.md`): a small backlog sweep, `/classic` retirement,
Repertoire completions, agent turn-quality fixes, Missions polish, a
UI modernization pass, config-write surface-area completions (memory
profile / embedding / proactive settings, reflection-schedule CRUD),
and tool/server call-stat observability. Also ships as part of this
release: **Chapter Mission Control** (live LEAD/specialist mission
graph, click-to-drill-in, gate approve/reject, abort, pause/resume —
see Added below) and **Phase 185's Terminal TUI foundation**
(`ratatui`/`crossterm` replacing the line-based REPL, plus Missions /
Dashboard / Audit / Tools panels; `docs/ROADMAP.md`'s Chapter I). Full
phase-by-phase detail lives in those docs, not reconstructed here.

### Added

- **KV-cache persistence for `llama-server` users (`provider =
  "llama_cpp"`).** A fresh daemon process's first turn on a system
  prompt + tool-def combination it has seen before can now skip
  re-prefilling that stable prefix, restoring it from disk instead —
  requires `llama-server` started with `--slot-save-path` pointed at
  `<data_local_dir>/aivyx/kvcache/slots`; see `docs/INSTALL.md`'s
  "KV-cache persistence" section. No effect on Ollama or Jan.
- **Pause and resume a running team mission (Chapter Mission Control).**
  `aivyx team pause <id>` requests a graceful pause at the mission's next
  wave boundary — unlike abort, this is resumable. `aivyx team resume
  <id>` continues a paused mission from its preserved checkpoint.
- **A Mission Control screen (`aivyx-web`, Chapter Mission Control).** A
  new "Mission Control" nav destination shows one active mission's
  LEAD/specialist graph live — click a specialist to drill in (current
  step, declared capability scopes, the NT-02 "inert" hint) — plus the
  first UI controls for gate approve/reject, abort, and the new
  pause/resume.

### Changed

- **`shell.exec` and the `git.rs` tools (`git.status`/`git.diff`/
  `git.commit`) now confine every spawned command with Landlock +
  seccomp-bpf, on by default.** Previously, at `[access] level =
  "sandbox"`, `shell.exec` could read and execute anywhere on disk the
  operator's OS permissions allowed, subject only to the string-level
  `[access] guard_sensitive_paths` check — a command that got past that
  guard had the full authority of the daemon's own OS user. Every
  spawned child now additionally runs under kernel-level confinement
  (`aivyx-confine`): filesystem writes are scoped to the tool's own
  working-directory root (`shell.exec`'s `cwd_root` / the git repo being
  operated on) plus a fixed system/toolchain read list, and a
  seccomp-bpf denylist blocks a set of syscalls with no legitimate use
  in a coding agent's spawned commands (`ptrace`, `mount`, `bpf`,
  `perf_event_open`, and others). New `[confine] require_enforcement`
  config key (default `true`) controls what happens if Landlock itself
  fails to establish a ruleset on a given machine: fail-closed (refuse
  to run the command, the default) or fail-open (run unconfined, for
  operators on a kernel without Landlock support who still want
  `shell.exec` usable). It does not provide a way to turn confinement
  off when Landlock is working normally. Linux only — non-Linux builds
  are unaffected (no confinement, same as before). See
  `docs/THREAT_MODEL.md` §5.6/§6 and `docs/INSTALL.md`'s `[confine]`
  section.

## [0.8.3] — 2026-07-08

### Fixed

- **Studio footer showed the wrong version number.** The WASM bundle
  released in 0.8.2 was built before that version bump, so
  `env!("CARGO_PKG_VERSION")` baked "v0.8.1" into the Studio's status bar
  even though the daemon binary itself correctly reported 0.8.2. No
  functional change — the bundle is rebuilt from the same 0.8.2 source,
  now after the version bump.

## [0.8.2] — 2026-07-07

### Added

- **Studio Gallery — view images your assistant generates.** A new screen
  renders images produced through a `comfyui`-named `[[mcp_server]]`
  (e.g. the community `comfyui-mcp-server` bridge in front of a local
  ComfyUI instance). The daemon reads ComfyUI's own `/history` API
  directly and serves bytes to the browser through a new authenticated
  `/studio-asset` proxy route — no MCP-call plumbing involved, and the
  browser never needs to reach ComfyUI's own (loopback-only) port
  directly. Each image shows the prompt that produced it (traced through
  the submitted workflow graph, not guessed by node order) and when it
  was made, newest first, with a click-to-enlarge view. The screen is a
  no-op empty state when no `comfyui` server is configured.

## [0.8.1] — 2026-07-05

**The Vitrine harvest: one day of live operator walkthrough, fifteen-plus
bugs found, nearly all fixed same-day and re-proven on the rig.** The
first five walkthrough sections (Gatehouse baptism, Command Center, Chat,
Missions, Memory, Skills) drove every fix in this release; the standout
theme is honesty under pressure — silent failures now speak, stochastic
judges get deterministic backstops, and skills finally get used.

### Added

- **Conversation-history replay (Chapter Thread).** Interactive-session
  turns now replay the session's recent user/assistant messages as real
  conversation history, so follow-ups like "did you find the correct
  code?" resolve against what was actually said. Default-on
  (`[agent] conversation_history_turns = 8`; `0` restores fresh-context
  turns exactly); trigger-fired turns are structurally unaffected, and
  durable memory remains the persistence layer.
- **Skill trigger injection — skills are finally used.** Each turn, the
  best trigger-matching approved skill's procedure is injected into
  context alongside memory recall (embedding cosine with live-calibrated
  0.50 floor; token-overlap fallback for embedding-free installs). Local
  models never took the `skills.list`/`skills.invoke` indirection, so a
  fresh agent's skills were dead weight. Verified end-to-end: teach →
  use on the next turn with no restart; update → use;
  `[skills] trigger_injection = false` opts out.
- **Deterministic identifier backstop in the completion judge.** When a
  goal names uppercase identifiers (ICAO codes, tickers) and the
  majority appear nowhere in the deliverable or evidence, the verdict
  rejects before any LLM opinion — after a live mission's judge
  hallucinated a PASS over a brief about entirely different airports.
- **Team specialists can use the operator's MCP servers.** The
  researcher/analyst/verifier roles now receive qualified per-server
  `mcp.call` grants and see bridged MCP tools; previously the whole team
  was structurally MCP-blind and approximated one weather-tool call with
  sixteen raw page fetches.

### Fixed

- **Web search reports backend refusals instead of silently returning
  nothing.** DuckDuckGo answers bot-flagged traffic with HTTP 202 + a
  challenge page; the zero-config backend parsed that to an empty result
  set, and the model either went mute or invented answers.
- **Reflection proposals were scope-dead on a clean install** — the
  default capability floor granted neither `reflection.propose` nor
  `persona.propose`, so every organic proposal died with a denial.
- **Reflection no longer fires on every daemon restart** (the last-fired
  anchor was epoch, not boot).
- **Clean systemd stops no longer report "unclean shutdown"** — the
  daemon now handles SIGTERM like Ctrl-C.
- **The planner's context budget honors an explicit `[ollama] num_ctx`**
  instead of an 8k class default, and **giant tool results are capped**
  (~half the context window, with an explicit truncation marker) — one
  raw page fetch used to become an un-prunable 30k-token message that
  pushed the request past the real window and silently truncated the
  system prompt server-side.
- **Pruning can no longer discard the turn's own question.** The task
  message is pinned through context pruning; a fat tool turn used to
  lose its task and reset to a greeting mid-mission.
- **Mission retries are bounded again.** The Reprise attempt counter is
  persisted on the mission record; an approval gate used to reset a
  driver-local counter on every "Approve", producing an infinite
  reject-retry-gate loop.
- **The trigger-injection embedding cache keys on trigger text**, not
  `name@version` — a Tutor `skills update` preserves the version and
  would have served the stale trigger embedding forever.
- **`capture-note`'s starter trigger is written in instance nouns**
  (dates, expiries, favourites) so real volunteered facts actually match
  it; with injection live, a stated fact is now saved to memory and
  confirmed in one line.

## [0.8.0] — 2026-07-04

**Milestone: the self-learning arc is real, live-proven, and honest.**
v0.8.0 marks core refinement converged: across the v0.7.38–v0.7.41 run and
this release, the complete self-learning loop was exercised live on real
hardware — skills invoked, effectiveness measured with honest signals,
underperformers refined, new skills authored from the agent's own
consolidated knowledge, every change gated by operator governance on the
signed persona chain, and the restraint properties (no churn, no
re-nagging, no twin proposals) verified under soak. This begins the run-up
to the v0.9 interface-polish phase.

### Fixed

- **Cron schedules now fire on the operator's local wall clock.** The init
  template always said "local time," but the engine evaluated cron fields
  in UTC — on any non-UTC host every routine fired hours off intent (a
  "nightly" reflection at 10 a.m. local). Both schedulers now share one
  local-time evaluation. One-time upgrade effect: a schedule whose
  local-time tick already passed today fires a single catch-up.
- **Skill authoring no longer proposes twin skills from near-duplicate
  topic names** ("triathlon" and "triathlon-basic"): candidacy skips a
  topic whose normalized name is contained by — or contains — any covered
  skill or prior authoring proposal. Synonym-named twins remain the
  operator's call in the proposal inbox, by design.
- **The memory conflict detector no longer flags change-over-time
  sequences as contradictions** ("file X present" then "file X removed" is
  the world changing, not a conflict) — the recurring false-positive class
  produced by daily environment observations.
- **The agent can now see its own routines**: `schedule.list` joins the
  default-role capability floor (read-only, like `skills.list`). The
  schedule *write* tools deliberately remain outside the floor pending an
  autonomy-gating decision.

## [0.7.41] — 2026-07-04

**Chapter Wire** — headless multi-turn sessions. Pipe newline-delimited
turns into `aivyx --headless` and they run as consecutive turns of one
daemon session, making session-scoped behavior (session-partitioned
memory, recall's conversation window, consecutive-turn signals like the
correction detector) reachable from a terminal, a cron line, or a test
harness for the first time.

### Added

- **`printf "first\nsecond\n" | aivyx --headless`** — bare `--headless`
  with piped stdin reads each non-empty line as one turn of a single
  session. Fail-fast for batch callers: the stream stops at the first
  non-completed turn and exits with the existing headless code (`3`
  gate-refusal, `1` other failure); all turns completed exits `0`. The
  one-shot `aivyx --headless "<task>"` form is unchanged, and bare
  `--headless` on an interactive terminal errors with a hint to pipe.
  Every turn keeps the unattended posture (gates refuse, never park).

### Notes

- A session carries session-partitioned memory, the conversation-window
  relevance feed, and turn adjacency — turns are deliberately
  fresh-context, with continuity flowing through memory and recall
  rather than transcript replay. `docs/WIRE.md` records the distinction.

## [0.7.40] — 2026-07-04

**Chapter Strop** — skill effectiveness now measures how well a skill
*serves*, not how often it runs, so the self-learning refinement loop fires
organically at its default thresholds. Live-verified on the test rig: one
hollow skill turn (result claimed, tool never called) was enough for the
agent to propose a sharper version of that skill — with no healthy skill
swept up. Refinement remains propose-only and operator-governed.

### Changed

- **A completed turn is no longer an automatic +1 in the per-skill
  effectiveness ledger.** The fold now reads Candor's verdict: a turn that
  completed but carries an unfulfilled-claim annotation (the skill's result
  was claimed while the fulfilling tool was never called — the dominant
  local-model failure) folds negative. Failed/looping turns stay negative;
  clean completions stay positive. Ledger format and thresholds unchanged.
- **Corrected skill turns count against the skill.** On the reflection
  cadence, a completed skill turn the operator immediately reworked (the
  correction ledger's definition) retro-folds negative — the
  correction cross-reference the original Whetstone design specified. Each
  correction folds exactly once across the repeating lookback windows via a
  per-schedule watermark keyed on the follow-up turn.

## [0.7.39] — 2026-07-04

The self-learning loops now actually run for a fresh install. A live dogfood
of the skill self-learning arc (Whetstone refinement + Praxis authoring)
found five gaps that together kept it structurally dark; all are fixed and
each was verified live on the test rig — including the first-ever
agent-refined skill and first-ever knowledge-authored skill landing on a
real persona chain under operator governance.

### Fixed

- **The default role can now use its own skills.** `skills.list` and
  `skills.invoke` were never granted in the default-role capability floor, so
  every fresh install's agent was denied on calling them — no skill invocation
  could be audited and the skill-effectiveness ledger could never accumulate.
  Both scopes (read-only over the agent's own operator-approved skill set) are
  now in the floor; `skills.propose` deliberately stays out.
- **Fresh installs get a real reflection schedule.** `aivyx init` never wrote a
  `[[reflection_schedule]]`, so the whole reflection-pass family (persona
  proposals, consolidation, skill refinement, skill authoring) never fired —
  the starter routine *named* "nightly-reflection" is a plain prompt turn, not
  the reflection scheduler. init now plants a daily, skip-when-idle reflection
  schedule (enabled on local providers, written-disabled on cloud).
- **Skill authoring can actually find candidates.** Praxis gated candidacy on
  the wiki topic name appearing verbatim as a knowledge-graph subject — but
  topics are slugs while graph subjects are LLM-extracted phrases, so the
  lookup never matched and the pass was silently starved. Candidacy now joins
  on normalized word overlap, verified against the exact shapes observed live.
- **The loop's bookkeeping no longer pollutes the knowledge base.** The
  `loop:progress` progress log had leaked a knowledge-wiki page;
  `is_internal_topic` now covers the loop's reserved prefix and the wiki sweep
  purges any already-leaked internal pages.
- **Skill authoring skips the agent's own journal.** The authoring pass could
  synthesize a "skill" from a scheduled routine's own memory writes (the agent
  talking to itself). Configured routine and reflection schedule names are now
  excluded authoring topics.

## [0.7.38] — 2026-07-04

Dogfood-surfaced reliability fixes from the 2026-07-04 single-agent loop run,
each live-verified on the test rig before release.

### Fixed

- **A planner-named unknown specialist no longer kills the story.** When the
  LLM planner reaches for a generic role word that isn't in the roster
  ("Operations", "QA-Engineer"), `SpecialistPool::resolve` now maps the word to
  a capability and routes to the best-fit, least-privilege roster member instead
  of hard-failing the whole delegation. Truly unmatchable names still error, and
  naming the lead is still rejected; Keystone's artifact gate keeps a bad
  best-effort attempt honest.
- **`aivyx loop add` no longer trips over the 200-character title cap.** A
  second positional argument is now accepted as the story body
  (`aivyx loop add <title> [body]`), and an over-long title auto-splits at the
  last word boundary that fits — the overflow moves into the body with a printed
  note instead of a bare error. The cap error itself now says where the detail
  belongs.

### Changed

- **`memory.write` supersedes near-duplicate rewrites.** A refinement of an
  already-stored fact (same content with a citation appended, a punctuation or
  case tweak) now replaces the older entry instead of piling up beside it as
  recall noise. Thresholds are deliberately conservative — distinct facts that
  merely share words ("…Tuesday…" vs "…Thursday…") stay side by side — and the
  new entry always lands before any older one is removed, so a mid-way failure
  leaves noise, never loss. Superseded sequence numbers are reported in the tool
  output.

### Security

- Bumped the transitive `cmov` dependency 0.5.3 → 0.5.4 (Dependabot alert:
  wrong Cmov/CmovEq results on aarch64 when register high bits are set; sits
  under the audit chain's HMAC stack).

## [0.7.37] — 2026-07-04

### Added

- **A WSL distribution now ships with each release (`Aivyx.wsl`).** Windows
  users get a one-command-import WSL2 distro with the daemon and all tool
  binaries pre-installed — no in-distro install step. It's the cheapest real
  "Aivyx on Windows" path: it sidesteps the deferred native Windows port because
  the daemon's Unix-domain-socket IPC and `0600` secret-at-rest posture both work
  unchanged inside WSL2's real Linux kernel. Built by reusing the Harbor
  appliance image (no duplicate compile): `Dockerfile.wsl` layers WSL config
  (default user, `/etc/wsl.conf`, `/etc/wsl-distribution.conf`, a first-launch
  OOBE script) and `.github/workflows/wsl-release.yml` exports the root
  filesystem to the release. Install with `wsl --install --from-file Aivyx.wsl`
  (WSL 2.4.4+) or `wsl --import`; see docs/INSTALL.md "Windows".

## [0.7.36] — 2026-07-04

### Added

- **Specialist tool calls are now traced in the mission journal (Chapter
  Spyglass).** A Nonagon specialist's sub-turns previously emitted nothing, so
  you could not see whether (say) the writer actually called `workspace.write` —
  the exact blind spot that made the recent team capability bugs hard to
  diagnose. Each specialist channel now logs its tool activity, labelled by
  role: `aivyx team: [writer] → workspace.write` / `← workspace.write —
  completed`. Pure observability (logging only; no behavioural change).

### Changed

- **The analyst can now fetch data itself.** The Analyst role gained `web.fetch`
  (+ the `net.fetch` capability) alongside `web.search`, so it can pull
  datasets, APIs, and reference pages directly rather than relying on search
  snippets.
- **The `ops` role is now a verify-by-execution `verifier` (Verifier/QA).** The
  old Operations role (`shell.exec` + `fs.read`) was a strict capability subset
  of the coder. It is recast as a Verifier that proves a deliverable works by
  *executing* it — running the tests, reproducing the claim, checking data
  against its source — and reports PASS/FAIL with evidence without modifying the
  work (same `shell.exec` + `fs.read`, plus `net.fetch` to reproduce against
  remote sources). This fills the gap left by the read-only reviewer (which
  cannot run anything) while keeping the team a nine-role Nonagon.

## [0.7.35] — 2026-07-04

### Fixed

- **A team mission retries once when it produced nothing (Chapter Reprise).**
  A specialist sometimes claims to have written the deliverable but doesn't
  (model-ceiling variance — a fresh attempt often succeeds where the first
  missed). When the artifact gate (Keystone) finds no deliverable, the mission
  now re-drives once from a cleared checkpoint before giving up, converting many
  such misses into real completions instead of honest-but-empty rejections.
  Bounded (one retry) so a genuinely impossible mission can't loop; only when
  verification is on.
- **A reviewer gate no longer kills a whole team mission (Chapter Ombudsman).**
  An in-DAG *auto* gate would abort the entire mission on any reviewer `FAIL` —
  so a research→review→write plan died at the review step, before the writer
  ever produced the deliverable. An auto gate is now **advisory**: its verdict
  is recorded and fed to downstream steps as context (a "FAIL: add X" review
  makes the next step better), and the mission continues; final quality is
  enforced end-to-end by the artifact gate (Keystone), and a **human** gate
  still blocks for operator approval. Live-verified: a multi-step mission now
  runs its write step instead of aborting at the review.
- **Team specialists can actually use their tools (Chapter Ensemble).** The root
  cause of "team missions do nothing": a specialist's caps are `declared ∩ what
  the lead grants`, but the coordinator lead held only `[memory, team.delegate]`
  and the roster declares *bare* scopes (`fs.write`, `net.fetch`) that can't
  match the daemon's *qualified* floor (`fs.write:<root>/**`, `net.fetch:<url>`)
  — so every specialist was attenuated to memory-only and couldn't write files,
  fetch, or run commands. The mission lead now holds the daemon's real authority
  and each specialist inherits the lead's floor scopes for the bases its role
  declares. Stays least-privilege (a reviewer remains read-only; a writer gets
  no network/shell) and `⊆ daemon floor`. Live-verified: a writer now writes its
  file to the workspace and the mission completes `Done`. (Supersedes the
  workspace-only Anchorage fix with one general mechanism.)
- **Team missions left `Executing` on a daemon restart no longer become
  permanent zombies (Chapter Reckon).** There is no resume machinery for team
  missions, so a mission interrupted mid-flight would sit `Executing` forever in
  `team list`. On reload, an interrupted `Executing` mission is now reconciled to
  `Halted` with a truthful reason ("interrupted by a daemon restart") and
  persisted; `AwaitingApproval` (a real operator pause) is left untouched.
- **The planner routes save/create-file steps to a specialist that can actually
  write (Chapter Handoff).** The decomposition prompt hid specialist
  capabilities, so the coordinator could assign a `save_file` step to a
  read-only role (e.g. `Operations`, which has `shell.exec, fs.read` but no
  `fs.write`) — a step that then cannot produce the deliverable. The planning
  roster now tags each specialist `[writes files]` / `[writes memory]` from its
  scopes, with a rule that persist steps must go to a write-capable specialist.

### Changed

- **A team mission is `Done` only if its deliverable exists (Chapter
  Keystone).** Live Nonagon dogfooding found the team subsystem's sharpest bug:
  a mission ran every step to "done" — including a `create_file` step — and
  reported `phase: done`, but the file existed nowhere. Steps completed when the
  specialist *sub-turn returned*, with no grounding that the deliverable was
  actually produced. Now, when a mission runs to completion, it is graded
  against its goal — grounded on the workspace/memory artifacts it produced
  (the same `CompletionJudge`) — and a mission that claims done but produced
  nothing is flipped to `Rejected` with the verdict on the audit chain. Opt-in
  via `TeamRunDeps.verify_missions` (the daemon enables it; default off ⇒
  pre-Keystone behavior); best-effort and fails-open (no grounding / LLM error
  ⇒ keeps `Done`). Covers both direct `team start` and loop/Foreman missions.

## [0.7.34] — 2026-07-03

### Changed

- **Accord detector precision: fewer borderline false positives.** The Soul-
  contradiction judge's prompt was teaching itself to over-flag — it used
  "warm" vs "be candid" as a *positive* example, so it intermittently flagged
  complementary traits on a perfectly coherent Soul. Rewrote the prompt around a
  sharp mutual-exclusivity test ("is there NO situation in which both can be
  honored at once?") with explicit NOT-a-contradiction cases (complementary
  traits, default+exception, broad tone next to a specific rule). Live-verified
  on the rig: the real coherent Soul went from intermittent 1–2 false positives
  to 8/8 clean, while a genuine contradiction (one-line vs multi-paragraph) is
  still caught — recall preserved.

## [0.7.33] — 2026-07-03

### Added

- **Accord skill-layer coherence: contradiction detection across learned
  skills.** The contradiction pass now also considers the agent's learned
  *skills* (shown to the judge as `skill "X": when <trigger> → <procedure>`), so
  two skills that give opposite instructions for the same situation — or a skill
  whose procedure contradicts a facet or operator constraint — are flagged by
  `aivyx persona conflicts` alongside facet conflicts. Resolution removes the
  losing skill BY NAME (reusing the Repertoire operator-forget primitive),
  reversible via `aivyx persona revert`; dismiss ("keep both") works too.
  Live-verified: seeded two opposite reply-style skills → detected → resolved.
- **Accord prevent-at-write: the Soul can't accrete a contradiction (coherence
  gate at approval).** Beyond finding contradictions after the fact, approving a
  persona proposal now runs a targeted coherence check first: if the proposed
  facet would contradict an existing facet (or an operator Profile constraint),
  the approval is refused with the specific conflict named — so the operator
  rejects it, resolves the existing facet, or accepts the tension. The override
  reuses Accord's dismiss ("keep both"): `aivyx persona dismiss <id>` then
  re-approve, so a fuzzy-detector false positive is never an unescapable
  lockout. Best-effort (no LLM ⇒ no gate); only gates operator approvals of new
  list facets. Reuses the live-verified detector; the dismiss set is the escape
  hatch.
- **Accord "keep both": dismiss a Soul contradiction (false positive).** The
  contradiction detector is a fuzzy LLM pass, so it can flag a *legitimate*
  nuance ("concise by default" + "detailed when asked") — which `persona
  conflicts` would otherwise re-surface every run. `aivyx persona dismiss <id>`
  now records the pair's stable id (in the existing encrypted dismissals domain,
  namespaced `soul:` so it can't collide with a memory dismissal) and future
  detection passes suppress it; nothing is removed from the Soul. Mirrors
  Chapter Concord's `memory dismiss`. New `DismissSoulConflict` IPC verb.

## [0.7.32] — 2026-07-03

### Added

- **Soul-coherence: contradiction detection over the Persona (Chapter Accord).**
  The identity-stack sibling of Chapter Concord (which does this for memory).
  The Soul accretes reflection-learned facets; the lifecycle layer merges
  near-*duplicates* and decays the *unreinforced*, but nothing flagged two
  approved facets that flatly *contradict* — a seeded "communicate concisely"
  living next to a later "give thorough, detailed explanations", both injected
  every turn — nor a learned facet drifting against an operator Profile
  constraint ("be candid, never flatter me" vs a learned "warm and effusive").
  New `aivyx persona conflicts` runs an on-demand LLM detection pass (zero
  background cost, no config) and `aivyx persona resolve <id> --remove <a|b>`
  removes the losing facet via a `RemoveList` persona delta (operator-authored,
  reversible via `aivyx persona revert`). Operator Profile constraints are
  immutable — flagged, never removed. New wasm-clean `SoulConflict` IPC type +
  `GetSoulConflicts` / `ResolveSoulConflict` verbs (Studio can consume later).

## [0.7.31] — 2026-07-02

### Changed

- **The autonomous loop now verifies-and-closes a finished story the agent
  forgot to complete (Chapter Capstone).** A recurring dogfood finding: small
  local models often do the work but never call `loop.complete` (or report it in
  chat), so a genuinely-finished story stays pending until the stall breaker
  ends the run. When `[loop] verify_completion` is on, at each iteration's end
  the driver judges the still-pending story it handed out against its own
  acceptance criteria — grounded on the memory/workspace artifacts the turn
  produced — and marks it done iff the judge passes. Genuinely-incomplete work
  is left pending (the grounded judge rejects it, e.g. "only 1 of 2 requested
  items"). Reuses the existing completion judge; no new config.

## [0.7.30] — 2026-07-02

### Security

- **The web UI can now require an auth token (Chapter Postern).** The Studio's
  `/ws` WebSocket is its control plane — agent turns, config writes, and memory
  reads all flow over it — and exposing it off-host (`web_ui_host = "0.0.0.0"`,
  the Docker appliance) previously left it unauthenticated. Set `[daemon]
  web_ui_auth_token = "<opaque>"` to require a shared secret: browsers are
  prompted via HTTP Basic (the token is the password) and a cookie is planted
  that gates the `/ws` upgrade; non-browser clients send `Authorization:
  Bearer`. Default-off (localhost posture byte-identical), with a loud daemon
  warning when bound off-host without a token. Not a TLS substitute — terminate
  TLS at a proxy for remote access.

## [0.7.29] — 2026-07-02

### Security

- **`shell.exec` now honors the sensitive-path guards (Ward/Portcullis).**
  Previously the sensitive-read and persistence-write guards protected only the
  `fs.*` tools, so a shell command routed around them — `cat ~/.ssh/id_rsa`,
  `echo … >> ~/.bashrc`. `shell.exec` now scans the command text and refuses a
  command that references a protected location (secret dirs/files, cloud creds,
  or persistence targets like `.bashrc` / `authorized_keys` / `crontab`) before
  `sh` runs. Uses the same `[access] allow_sensitive_paths` opt-in. Best-effort
  by nature (obfuscated paths can still slip through — the docs continue to
  point to OS-level isolation for hard guarantees); disabled-by-default so
  behavior is byte-identical until the guard is configured on.

## [0.7.28] — 2026-07-02

### Changed

- **Loop completion verdicts now ground on FILE artifacts, not just memory.**
  The acceptance judge that gates `loop.complete` (and delegated team missions)
  reads a bounded snapshot of the most recent workspace files alongside recent
  memory, and treats both as ground truth. A file-producing task is graded on
  the file that actually exists rather than on how tersely the agent phrased its
  summary — closing the documented #17b/#17d residual (previously memory-only).

## [0.7.27] — 2026-07-02

### Security

Final hardening pass of the security thread — extending the existing guards to
the last uncovered surfaces:

- **Prompt-injection fencing now covers `fs.read` and every tool-process
  integration (Bulwark extension).** A file's contents (attacker-supplied,
  downloaded, or in a broad-access location) and the output of Gmail / Calendar
  / Contacts / Drive / Obsidian / the web-search toolkit are fenced as untrusted
  data — never instructions. Verified: the agent describes an injection in a
  file rather than obeying it.
- **`net.dns` honors the egress policy (closes a DNS-exfil channel).** A DNS
  lookup is itself an exfiltration channel (`<secret>.attacker.com` leaks to the
  attacker's nameserver); `net.dns` now applies the same
  `[access] allow_egress_hosts` allow-list + private-host block as the web
  tools, so an allow-listed deployment can't be DNS-tunneled.

## [0.7.26] — 2026-07-02

### Security

- **Master passphrase in the OS keyring (Chapter Keyring).** For interactive /
  desktop use, store the master passphrase in the OS credential store (Secret
  Service / Keychain / Credential Manager) instead of the `AIVYX_PASSPHRASE`
  env var or `[aivyx] passphrase` TOML (both plaintext). `aivyx keyring set` /
  `clear` / `status`; the daemon reads it automatically (env/TOML still take
  precedence; the keyring is tried before the interactive prompt; an
  unavailable/locked keyring falls through). The headless systemd service keeps
  using the `0600 daemon.env` file (no session Secret Service there).
- **Fixed a PDF denial-of-service (RUSTSEC-2026-0187).** The `data.pdf` reader
  pulled `lopdf 0.34`, where a crafted ~21 KB PDF with deeply nested arrays
  triggers unbounded-recursion stack overflow (SIGABRT) — crashing the daemon
  on any turn that reads an untrusted PDF. Upgraded `pdf-extract` → 0.12 and
  `lopdf` → 0.42 (the patched line); reader behavior unchanged.

## [0.7.25] — 2026-07-02

### Security

Continuing the privacy-first hardening pass — two more layers, both
live-verified on the dogfood rig:

- **Sensitive-path write guard (Portcullis).** The symmetric completion of
  Ward: `fs.write` now hard-refuses writes to secret *and* persistence
  locations — `~/.ssh/authorized_keys`, shell rc files
  (`.bashrc`/`.zshrc`/`.profile`), `~/.config/autostart` & `systemd`, `cron.*`,
  git hooks — even inside the sandbox and even at `full`. This closes the
  backdoor/persistence vector `confirm_destructive` only *soft*-gated (it's
  self-confirmable; this is a hard refusal). Same `[access]
  allow_sensitive_paths` opt-in. Reads of these files are still allowed; only
  writes are blocked.
- **DNS-rebinding defense (Rampart).** The network egress guard now filters
  private/loopback/link-local addresses at DNS-*resolution* time via a custom
  resolver, so a public hostname that resolves to `127.0.0.1` /
  `169.254.169.254` / an RFC-1918 address is never connected to (TOCTOU-safe).
  Failed requests now also surface the full error cause chain, so a blocked
  request reports why.

## [0.7.24] — 2026-07-02

### Security

A privacy-first hardening pass — three composing, default-on layers, each
live-verified on the dogfood rig:

- **Sensitive-path read guard (Ward).** The agent can no longer read known
  secret locations — `~/.ssh`, `~/.aws`, `~/.gnupg`, cloud/k8s/docker creds,
  `.env` files, private keys, **and Aivyx's own encrypted store + passphrase** —
  at any access level, on the canonical (symlink-resolved) path, across
  `fs.read` and the data readers. Opt specific paths back in with `[access]
  allow_sensitive_paths`; disable with `guard_sensitive_paths = false`.
- **Network egress guard (Rampart).** The web tools refuse loopback /
  link-local / private / unique-local targets by default — on the initial URL
  and every redirect hop — blocking SSRF and cloud-metadata theft
  (`169.254.169.254`) and local-service pivots. `[access] allow_private_egress`
  re-enables localhost/LAN; `allow_egress_hosts` hard-restricts to named hosts.
- **Prompt-injection resistance (Bulwark).** Content the agent ingests (web
  pages, extracted articles, parsed files, third-party MCP outputs) is fenced
  as untrusted DATA — never instructions — via a demarcation envelope plus a
  standing charter rule. Defense-in-depth, composing with the layers above.

### Fixed

- **Auto-delegated stories are held to the real artifact.** Completion
  verification for a loop-delegated team mission is now grounded on the memory
  the team actually wrote (matching the solo `loop.complete` path), so a terse
  mission result over genuine work is no longer false-rejected.

## [0.7.23] — 2026-07-01

### Fixed

Autonomous-loop hardening, all surfaced by a live dogfood run (gpt-oss:20b):

- **Auto-delegated stories no longer skip on a specialist name/role mismatch.**
  The planner refers to a team specialist by its role label ("Operations"), but
  resolution matched only the roster id ("ops") → the mission errored `no
  specialist "Operations"` → retried → skipped a doable story. Resolution now
  matches the name **or** the role, case-insensitively (extends the earlier
  case-only fix, which never covered genuine name↔role differences).
- **Completion verification now judges the real artifact, not just the summary.**
  With `[loop] verify_completion`, the acceptance judge was rejecting
  genuinely-complete research/memory stories because the agent's summary was
  terse — even though the note was in memory. The judge is now shown a snapshot
  of the recent memory the agent wrote and passes when that evidence satisfies
  the criteria (solo `loop.complete` path).
- **A malformed tool call from a local model no longer hard-fails the turn.**
  Ollama returns a bare HTTP 500 when a model emits unparseable tool-call JSON;
  the provider now retries once (resampling almost always parses), while genuine
  500s still surface immediately.

## [0.7.22] — 2026-07-01

### Added

- **`aivyx memory conflicts` / `resolve` / `dismiss` — contradiction detection
  for stored memory (Chapter Concord).** The agent stored whatever it was told,
  so contradictory facts coexisted silently ("home airport is YPPH/Perth" *and*
  "...Sydney/YSSY"). An on-demand LLM pass now flags pairs of entries that assert
  incompatible facts about the same subject — within one topic **or across two
  topics** — and the operator resolves each by keeping one (`resolve <topic>
  --archive <seq>` deletes the other) or dismissing a false positive
  (`dismiss <id>`, durably suppressed). No background cost: detection only runs
  when asked. New `Memory::delete_entry` substrate primitive + a 26th encrypted
  storage domain for dismissals.
- **`aivyx memory wiki` / `graph` — CLI knowledge-base inspection.** The agent's
  synthesized wiki pages and typed knowledge graph, previously Studio-only, are
  now viewable from the terminal.

### Fixed

- **Internal `context:pruned:*` bookkeeping no longer leaks into the knowledge
  base or the agent's context.** The earlier internal-topic filter covered only
  `memory list`; the same machine-state archives still surfaced through six more
  paths — the wiki + graph sweeps, both graph queries, memory search, the agent's
  RAG auto-recall, and its wildcard `memory.read`. All are now filtered from one
  shared definition in the memory substrate.
- **The typed knowledge graph no longer fills with conversation-mechanics
  noise** ("conversation history → messages", "assistant → tool_call →
  web_search"): the extractor drops triples about the session itself and keeps
  domain knowledge.
- **The first daemon query after a restart no longer fails** with a spurious
  `RecoveryNotice` protocol error (the long-standing "memory list transient
  flakiness").

## [0.7.21] — 2026-07-01

### Changed

- **Acceptance verification now covers auto-delegated work too.** When `[loop]
  verify_completion` is on, a story the loop auto-delegates to the agent team is
  judged against its acceptance criteria — the team mission's result must pass
  the same LLM acceptance check a solo `loop.complete` gets — before it's marked
  done; otherwise it's retried (then skipped). Previously a delegated mission was
  accepted on completion alone, skipping the check solo work received.

## [0.7.20] — 2026-07-01

### Fixed

- **Auto-delegated team missions no longer fail and retry (and can no longer skip
  a doable story).** The autonomous loop's `delegate_above` path could hand a
  story to the team, have the mission error out, retry, and eventually skip the
  story — wasting work. The cause was a case-sensitive specialist lookup: the
  planner names a specialist "Researcher" but the roster is "researcher", so the
  mission errored with "no specialist". Specialist matching is now
  case-insensitive. (Unattended decompositions also no longer emit approval gates
  that can't be satisfied without an operator.)

## [0.7.19] — 2026-06-30

### Changed

- **The release pipeline retries transient crates.io network failures.** A
  `.cargo/config.toml` with `[net] retry = 10` plus a step-level retry around
  `cargo install` in the desktop build stop the recurring "curl failed / HTTP2
  framing layer" flakes that needed a manual rerun each release.
- **The loop's completion judge logs its verdict.** When `[loop]
  verify_completion` is on, the daemon now logs each ACCEPT/REJECT decision (and
  the reason) instead of gating silently — so an operator can see why a story was
  held back or accepted.

## [0.7.18] — 2026-06-30

### Added

- **The agent owns up when it claims an action it didn't take (Chapter Candor).**
  After a turn, Aivyx compares what its reply claims against the tools it actually
  called, and appends an honest note if it said it did something (e.g. "saved to
  memory", "scheduled a routine", "sent a notification") without the matching tool
  call. Non-blocking — it annotates, never breaks the turn — and upholds the
  agent's honesty contract instead of quietly papering over a dropped step.

## [0.7.17] — 2026-06-30

### Fixed

- **`aivyx memory list` (and the Studio Memory browser) no longer shows internal
  topics.** The per-session `context:pruned:*` context-pruning archives — machine
  bookkeeping, not operator knowledge — are hidden from topic listings (they were
  swamping the real topics). They remain reachable by exact `aivyx memory show
  <topic>`; only the cluttered enumeration is filtered.

### Changed

- **The autonomous loop skips a story after repeated failed auto-delegations.**
  When `[loop] delegate_above` is set, a story whose delegated mission keeps
  ending non-Done is marked skipped after a couple of attempts instead of
  re-running a full team mission every iteration.

## [0.7.16] — 2026-06-30

### Added

- **Deterministic auto-delegation for the autonomous loop (Chapter Foreman).**
  Opt-in `[loop] delegate_above = N`: before each solo turn the loop scores the
  next backlog story with a structural complexity heuristic and, if it scores
  `>= N`, hands it to the agent team (headless) instead of attempting it solo —
  so delegation no longer depends on a small local model choosing to call
  `team.run`. Default off.

### Fixed

- **`aivyx team status` shows the real halt reason.** A mission stopped with
  `aivyx team abort` (or a budget cap) now reports *why* it halted (e.g.
  "aborted by operator") instead of always labelling it "(budget)". The reason
  is persisted on the mission record and rendered in the detail view.

## [0.7.15] — 2026-06-29

Three multi-agent / autonomy refinements.

### Added

- **Heterogeneous teams (Chapter Ensemble).** Each `[[team.member]]` may now
  declare its own `model` and/or `base_url` (same provider kind). A coordinator
  can run on a big model while grunt specialists run on a small fast one
  (role-fit + cost), and pointing roles at different endpoints (e.g. a second
  Ollama / GPU) gives true parallel execution instead of serializing on one
  server. Both optional — omit them and a role uses the team's shared default.
- **Per-story acceptance verification (Chapter Verdict).** Opt-in
  `[loop] verify_completion`: when the autonomous loop calls `loop.complete`, an
  LLM judge checks the agent's summary against the story's acceptance criteria
  and blocks the completion on a FAIL (the story stays pending) instead of
  trusting the self-report. Fails open; stack with `gate_command` for
  artifact-grounded checks.
- **Abort a running team mission (Chapter Belay).** `aivyx team abort <id>`
  stops a running mission — it halts gracefully at its next step boundary
  (in-flight work finishes, completed outputs preserved). Completes the operator
  control surface alongside budget caps and human-gate approve/reject.

## [0.7.14] — 2026-06-29

### Fixed

- **`aivyx mcp status` no longer falsely reports "no MCP servers".** The status
  snapshot is daemon state, but it was being overwritten by transient CLI
  invocations (a `--headless` turn, the REPL), which clobbered the running
  daemon's snapshot with empty entries — so the command showed no servers while
  MCP was actually live. Only the daemon writes the snapshot now. (Backlog #9.)
- **The `trend-scan` routine never broadcasts fabricated findings.** A new
  delivery gate (`notify_when = "on_completed_grounded"`, now the default for
  `trend-scan`) only pushes a result when the turn actually did work (≥1 tool
  call). A trend-scan that produced "findings" with no real web search is
  suppressed instead of being sent as if real. (Backlog #6 follow-on.)

## [0.7.13] — 2026-06-29

### Fixed

- **The weekly digest no longer fabricates.** A check-in caught the scheduled
  `weekly-digest` inventing profile-themed "accomplishments" that never happened
  (a "Flutter revenue dashboard", etc.) — a local model fills a sparse summary
  with plausible fiction no matter how the prompt is worded. The digest is now
  **assembled deterministically by the daemon** from your actual memory (entries
  written since the last digest) plus the live pending-proposal count, with real
  dates; if nothing was recorded it says so plainly. There is no LLM in the
  content path, so it cannot confabulate. (Backlog #6, Chapter Ledger.)

### Added

- **Chapter Deckhand — opt-in "use your open applications" (experimental).** With
  `[applications] enabled = true`, the agent can use the GUI apps open on your own
  machine: list windows, focus one, type / press keys / click, and screenshot.
  Default **off**; Trusted-tier only; input injection is **confirm-first**; every
  action is an audited tool call. Linux X11 / Xwayland in this release (needs
  `xdotool` + a screenshot tool); native-Wayland windows are a known limitation.
  See `docs/APPLICATIONS.md`.

## [0.7.12] — 2026-06-29

### Added

- **Chapter Helm — autonomous loop runs survive a daemon restart.** A new opt-in
  `[loop] resume_on_boot` resumes an interrupted autonomous-loop run when the
  daemon restarts — so a "runs for days" agent (e.g. under systemd
  `Restart=on-failure`) keeps working through its backlog instead of silently
  stopping after a crash. It resumes only when a run was genuinely active when
  the daemon stopped (a crash or restart) and stories remain pending; an
  explicit `aivyx loop stop` is remembered across the restart and is **not**
  resumed. Default off — auto-resuming a code-committing loop is a deliberate
  operator choice.

## [0.7.11] — 2026-06-29

### Fixed

- **Release pipeline gate.** A test helper added in 0.7.10 (Chapter Ballast)
  triggered a `clone_on_copy` clippy lint, which the cargo-dist release gate
  (`clippy --all-targets -D warnings`) treats as an error — so 0.7.10's CLI
  installer binaries failed to publish (the desktop app and Docker image, built
  by separate workflows, shipped fine). This release republishes the CLI
  binaries with the lint fixed. No runtime behavior change from 0.7.10.

## [0.7.10] — 2026-06-29

### Added

- **Chapter Ballast — a per-mission budget for autonomous team missions.** When
  the autonomous loop delegates a story to a background team mission, that
  mission previously had no aggregate spending limit (only a per-call token
  cap). Two new opt-in `[budget]` caps — `per_mission_tokens` and
  `per_mission_usd` — bound a single mission's total spend across all its
  specialist sub-turns; a tripped cap **halts the mission gracefully** at the
  next step boundary (completed work preserved, the reason recorded). Tokens
  bound local/free runs where the dollar cap (priced at $0) never trips. Both
  default to unbounded, so behavior is unchanged unless you opt in.

### Fixed

- **`aivyx init --template <name>` now matches a plain `aivyx init`.** The
  template path silently skipped semantic-memory setup (`[embedding]` +
  `[memory] profile`), the onboarding persona seed, and the web-search server —
  so a templated agent diverged from a default one. It now applies each of those
  (any a template already declares is respected, never duplicated).

## [0.7.9] — 2026-06-28

### Added

- **Chapter Ember — embedding-free "lite" recall.** `[memory] profile = lite`
  now delivers real recall with **zero setup** — no embedding model, no vectors,
  no paid generation. It fuses BM25 lexical search with a co-occurrence graph
  walk (seeded from the lexical hits) over the memory the agent already has.
  Previously `lite` produced *no* recall because the whole recall stack was gated
  on an embedding provider. `aivyx doctor` reports it as "lite recall active".
  Set `profile = smart` with an `[embedding]` section for semantic recall; a
  `smart` config with no embeddings stays off (and now warns). (Backlog
  opportunity C.)

### Fixed

- **Chapter Etch — the agent now reliably persists explicit "remember this"
  requests.** Previously a local model treated "remember X" as conversation and
  often never called `memory.write`, so a later turn couldn't recall it (and a
  soft charter instruction didn't move it — verified). Now the per-turn memory
  hook **deterministically** detects a leading "remember / note / save / don't
  forget X" request in the operator's message and persists the fact itself —
  independent of the model's tool-calling — embedding it so it's immediately
  recallable. Conservative detection: it ignores questions, reminiscing
  ("remember when…"), reminders ("remember to…"), and first-person mentions.
  Live-verified: "Remember my home airport is YSSY" → a fresh-context "is it good
  flying at my home airport?" now recalls YSSY and answers, instead of asking
  which airport. (Backlog #8.)
- **A `smart` memory profile with no embeddings is no longer silently inert.**
  `[memory] profile = smart` arms the semantic recall stack, but with no
  `[embedding]` provider the semantic source does nothing — the trap that can
  leave "smart" memory dark. The config loader now warns at startup and
  `aivyx doctor` flags the mismatch (use `profile = lite` for embedding-free
  recall, or add an `[embedding]` section). (Backlog #1.)
- **Clearer error when a non-interactive `aivyx` collides with a running
  daemon.** A piped/non-TTY turn (`printf … | aivyx`) opened the store directly
  and failed with redb's opaque "Cannot acquire lock" while the daemon held it.
  It now explains the situation and points to `aivyx --headless "…"` (which
  routes over the daemon) or `aivyx daemon stop`. (Backlog #2.)
- **The daemon no longer logs clean client disconnects as errors.** A finishing
  CLI query dropping its socket produced a `connection handler error: Broken
  pipe` line on every call, spamming `journalctl` and masking real errors. Clean
  hang-ups are now silent; genuine faults still log. (Backlog #4.)

## [0.7.8] — 2026-06-28

### Fixed

- **`aivyx init` no longer shreds list items that contain commas.** The wizard's
  comma-separated Profile fields (use cases, behavioral preferences/constraints,
  character traits) are now split **paren-aware** — a comma inside `(...)`/`[...]`
  no longer splits, so an item like "Research my passions (flying, food, coffee)"
  stays a single entry instead of fragmenting.

## [0.7.7] — 2026-06-28

### Fixed

- **Chapter Plumb — default report routines no longer confabulate.** A fresh-agent
  check-in caught the `weekly-digest` routine *fabricating* a week of
  accomplishments (zero tool calls) — and `trend-scan` silently doing nothing —
  because those default `[[schedule]]` prompts were passive "summarize / search"
  instructions the local model could satisfy by inventing prose instead of
  reading (empty) memory/journal. The reporting prompts now **name an explicit
  first read** (recall memory + read the journal; *actually* web-search for
  trend-scan), report **only what's genuinely found**, and say "nothing notable
  to report yet" when the record is empty — never invent, infer, or pad.
  Re-verified live: the digest now grounds in real memory instead of fabricating.
  (A daemon-level "an aggregation routine that made no tool calls is a no-op"
  backstop is noted as a follow-up.)

## [0.7.6] — 2026-06-28

### Added

- **Chapter Anchor — `aivyx daemon install` (run for days).** The bare daemon —
  the default install — now installs as a first-class persistent **user**
  service so a local-first agent meant to run for days actually stays running
  (its scheduled routines firing, its loop available) across logout and reboot,
  without hand-rolled `systemd`/`launchd` files.
  - **`aivyx daemon install [--web-ui] [--no-start]`** + **`aivyx daemon
    uninstall`**. Linux = a systemd user unit + `loginctl enable-linger` (no
    root); macOS = a launchd `LaunchAgent`. Idempotent re-install.
  - The unattended store passphrase is captured at install (`AIVYX_PASSPHRASE`
    or a one-time hidden prompt) and kept owner-only at rest — a `0600`
    `EnvironmentFile` the unit references on Linux (never in the unit itself),
    the `0600` plist's `EnvironmentVariables` on macOS.
  - `aivyx doctor` gains a **Service** section (installed / running), and
    `aivyx init` points new users at `daemon install`. Documented in
    `docs/INSTALL.md`. Live-verified end to end on the dogfood rig.

- **Chapter Passport — the identity & cross-boundary trust keystone (FED.1–5).**
  The open-core trust **substrate** for agent-to-agent interaction across an
  operator boundary — the one primitive `VISION.md` flags as impossible to
  retrofit (*"a network of agents is a Nonagon team with the trust boundary
  moved"*). New `crates/aivyx-federation`:
  - **Identity** — an operator-owned Ed25519 keypair + signed, replay-guarded
    request envelope; key-at-rest sealed with a subkey derived from the storage
    `MasterKey`; key material never logged.
  - **Trust** — a per-peer `TrustPolicy` (deny-by-default; allowed scopes in the
    `Scope` vocabulary; a confirm-first autonomy ceiling) and the cross-operator
    attenuation (`effective = asked ∩ policy ∩ host-ceiling`, autonomy floored) —
    NT-02 generalized so a peer can never exceed what *both* operators allow, and
    revocation narrows reach immediately.
  - **Relay shape** — the `chat`/`task`/`search` verbs as wasm-clean
    `aivyx-ipc::federation` types ("as if the peer is a stranger"), plus the
    forensic `Crossing` shape for the audit chain.
  - **Untrusted peer content** — provenance-tagged, payload-validated, runnable
    only under its attenuated authority (never the host's broader caps).
  - **Operator consent** — peer-initiated effect (a `task`, or any irreversible
    scope) routes through the existing confirm-first gate; no cross-boundary
    self-escalation.

  Substrate only — no transport, peer discovery, reputation, or the Nexus
  product (built last, on an installed base). Proven end-to-end by a
  two-identity in-process integration test.

## [0.7.5] — 2026-06-28

### Added

- **Chapter Circuit — agentic-loop hardening (CI.0–CI.6).** A deliberate
  audit + hardening pass over the autonomous loop, prompted by the v0.7.4
  scope-floor bug.
  - **CI.0** — the loop's `team.run` delegation tool is now granted to the
    default role when the loop is armed (it was registered and offered in the
    iteration prompt but, like `loop.*` before v0.7.4, never floor-granted, so
    the "delegate to a team" branch was dead). `git.write` stays operator-opt-in
    by design. Adds a prompt↔floor drift guard so the two can't silently
    diverge again.
  - **CI.1** — a **cross-iteration stall breaker**. The loop driver now stops a
    run after `[loop] max_idle_iterations` consecutive iterations make no
    progress — neither completing/delegating a story nor recording a fresh
    progress note. This catches a loop spinning on an unrecoverable error (the
    v0.7.4 bug burned all 25 iterations / 631k tokens re-failing identically)
    instead of letting it exhaust the iteration/token caps. Default 3; set `0`
    to disable. Distinct from Bridle's within-turn repeat breaker — this is
    across fresh-context iterations.
  - **CI.2** — the iteration prompt is now **task-agnostic**. It previously
    hardcoded a software-dev flow (run the build/tests, commit with `git`),
    which stranded everyday-PA stories — the model had to improvise past
    instructions for work that has no project and no granted `git.write`. The
    verification step now offers a fitting check per task type (gates for code,
    re-read for research/writing, read-back for a file), and the persistence
    step routes the result to its proper home (a commit for code *only if
    committing is available*, memory for notes, the requested path for a file).
  - **CI.3** — audit of gate verification and `team.run` delegation governance
    (documentation, no behavior change). Clarified that the loop gate is a
    tree-level regression guard, not a per-story completion verifier; and
    decided to keep `team.run` available whenever the loop is armed (rather than
    posture-gate it) while documenting that loop-delegated team missions are not
    yet bounded by an aggregate budget — both captured as tracked follow-ups.
  - **CI.4** — durability & re-entrancy audit. Fixed a wedge: if the loop driver
    task panicked mid-run it left the run flagged `active` with no driver behind
    it, so every later `loop start` silently no-op'd ("already running") until a
    daemon restart — a new run-scoped guard now clears the flag on an abnormal
    exit. Documented that loop run-state is in-memory only (a daemon restart
    mid-run does not auto-resume; stories persist, the operator re-issues
    `loop start`); opt-in auto-resume is a tracked follow-up.
  - **CI.5** — observability. `aivyx loop status` now shows the stall-breaker
    configuration (`stall breaker: stop after N idle iteration(s)` / `off`)
    alongside the other run caps, and a live warning while a run is spinning
    (`no progress for N of M iteration(s) before the stall breaker stops the
    run`) — so a stalling run is legible without reading `journalctl`. The
    stall threshold + live idle count ride the `LoopStatus` IPC / run-state.
  - **CI.6** — live-verified the chapter end-to-end on the dogfood rig: research
    stories complete through the task-agnostic path with no git noise (CI.2); an
    unrecoverable story trips the stall breaker after 3 idle iterations instead
    of burning the 25-iteration cap, and stays pending rather than being
    false-completed (CI.1); `loop status` shows the stall-breaker config + stop
    reason (CI.5). (The `team.run` grant is present and never scope-denied;
    delegation dispatch wasn't observed because the small local model
    consistently self-implements even when told to delegate.)

### Fixed

- **Flaky e2e store-path collision.** Four `aivyx-channel` integration suites
  (`fs_tool_e2e`, `cli_e2e`, `audit_persistence_e2e`, `memory_tool_e2e`) built
  their scratch `store.redb` path from `pid + nanos`, which is not unique across
  the crate's parallel test threads — under CI load two tests could land on the
  same clock tick, collide on the path, and fail the second `RedbStorage::open`
  on the redb lock (this failed the v0.7.4 release's quality gate). Each path now
  carries a uuid, matching the existing `storage_persistence_e2e` fix.

## [0.7.4] — 2026-06-28

### Fixed

- **The autonomous loop's tools were never granted to the default role.** Arming
  `[loop]` (or an `[autonomy]` level that arms it) spawned the loop driver, but
  the default role's backcompat scope floor granted `memory.*` / `fs.*` /
  `net.*` / `shell.exec` / `workspace.*` / `ollama.*` / `mcp.call:*` and **never
  `loop.*`** — so every iteration was denied at step one (`loop.next ... not
  currently granted`) and the driver burned its full iteration cap re-failing at
  the same wall. The autonomous-loop backlog mechanism was effectively dead on
  arrival for the zero-config default role. The floor now grants
  `loop.next` / `loop.complete` / `loop.note` when the loop is armed, mirroring
  the existing ollama/MCP grants; self-escalation scopes are still withheld.
  Found and verified on a live multi-day dogfood run.

## [0.7.3] — 2026-06-27

### Added

- **Default starter skills (Chapter Outfit).** A brand-new agent now ships with a
  curated starter repertoire — `summarize-document`, `research-and-summarize`,
  `draft-reply`, `daily-briefing`, `capture-note` — so it can do real work on
  turn one instead of arriving with none. Each is a lightweight
  `{name, trigger, procedure}` recipe whose steps compose the agent's own tools
  and pillars (the structured-data readers, web search/extract, memory,
  workspace, persona). Compiled-in and default-on, planted onto a fresh agent's
  persona chain at first boot; an already-running agent is never retro-injected.
  Opt out with `[skills] starter = false`.
- **Operator-initiated skill teaching (Chapter Tutor).** New
  `aivyx skills teach | update | forget` commands let the operator author a skill
  directly onto a **grown** agent's persona chain — the channel that was missing
  (genesis seeding is empty-chain-only, and the agent's own `skills.teach` tool is
  gated behind a scope an autonomous agent shouldn't hold). Operator authoring
  routes over the local daemon socket (same authority as `aivyx persona revert`)
  and is cleanly separated from agent self-teaching, so it needs no agent scope.
  Signed, audited on the persona chain, and reversible via `aivyx persona revert`.

### Changed

- **Semantic memory works out of the box (Chapter Engram).** `aivyx init` now
  configures an embedding provider — pulling `nomic-embed-text` on the local
  Ollama path, or using OpenAI embeddings on the cloud path — and turns on the
  full memory profile (`[memory] profile = "smart"`). Previously the whole
  graph-augmented memory stack was dormant on a fresh install: the daemon only
  builds the auto-recall pipeline when `[embedding]` is configured, and `init`
  never wrote one, so a new agent did no semantic recall at all regardless of the
  memory profile. (Existing installs are unchanged on upgrade — the new defaults
  are written only into new configs, so the token-spending extraction sweeps are
  never a surprise.) `aivyx doctor` gained a Memory section reporting the
  embedding provider, the active profile, and — on the local path — whether the
  embedding model is actually downloaded.

## [0.7.2] — 2026-06-27

### Changed

- **The default system prompt is now an operating charter (Chapter Keel).** The
  out-of-box base layer was a single line ("a terse and thoughtful assistant
  running in a local terminal"). It is now a compact (~270-token) operating
  charter that states, in prose the model actually reads, what the dynamic
  Profile/Persona/Tools/Skills layers don't: how the agent works (terse and
  honest, tool-first, uses its memory and workspace, doesn't loop), its safety
  posture (confirm-first on irreversible/outbound actions, never widens its own
  authority/reach/autonomy, everything is recorded — mirroring
  `docs/SECURITY_POSTURE.md`, previously stated only in code), and turn
  discipline. It remains a compiled-in default, fully overridable via
  `[agent] system_prompt`, a per-`[[role]]` `system_prompt`, or
  `AIVYX_SYSTEM_PROMPT` — existing installs inherit it live and pick up future
  refinements on upgrade. No new config is planted into `aivyx.toml`.
- **The Studio's Command Center reflects a live, working agent.** The home
  dashboard now surfaces an agent-vitals rail (model · provider · context ·
  autonomy · access, with a pulsing "live" dot when the daemon is online) and a
  Routines panel showing each scheduled background routine's cadence, enabled
  state, and last/next fire — the clearest "the agent is working on its own"
  signal. Backed by a new read-only `GetSchedules` IPC; no new capability.

### Fixed

- **Eliminated a parallel-test flake in `aivyx-config`.** Two config-load tests
  read the ambient environment without holding the test suite's env-guard,
  occasionally racing parallel env-mutating tests (intermittent failures under
  default test threads; green at `--test-threads=1`). Both now hold the guard,
  and the invariant is enforced via a thread-local check so any future unguarded
  config-load fails deterministically with an actionable message instead of
  flaking.

## [0.7.1] — 2026-06-27

### Security

- **Bumped `quinn-proto` 0.11.14 → 0.11.15** (RUSTSEC-2026-0185): a remote
  memory-exhaustion via unbounded out-of-order QUIC stream reassembly. A
  transitive dependency (via `reqwest`'s HTTP/3 path); a lockfile-only patch
  bump, no API change. `cargo audit` no longer reports any vulnerability.
- **Documented the `aivyx-desktop` GTK3 advisory cluster in `deny.toml`.** The
  native desktop app's webview (tao/wry/webkit2gtk → the frozen gtk-rs GTK3
  bindings, pinned at glib 0.18) pulls 11 `unmaintained` advisories
  (RUSTSEC-2024-0370 + 0411–0420) plus the glib `VariantStrIter` unsoundness
  (RUSTSEC-2024-0429 = GitHub Dependabot alert #6). All are transitive,
  desktop-build-only (the daemon/core/CLI never link them), unfixable until the
  webview ecosystem moves off GTK3, and not exploitable in the thin shell. The
  unmaintained ones are now ignored with documented rationale (restoring
  `cargo deny` to green); the glib unsoundness is recorded as the accepted
  disposition for the Dependabot alert (dismiss as "tolerable risk").

### Changed

- **`aivyx init` ends on real next steps.** The completion message now surfaces
  the three things a new operator actually needs — `aivyx` (terminal chat),
  `aivyx daemon run --web-ui` to open the **Studio** at `http://127.0.0.1:7843`
  (the web GUI a first-run user wouldn't otherwise discover), and `aivyx doctor`
  to re-check — plus, on the local path, a pointer to `docs/LOCAL_HOSTING.md` for
  sizing the model/context to a capable GPU. The Studio port comes from the
  canonical `DEFAULT_WEB_UI_PORT` so it can't drift.
- **One `TurnSafety` choke point for the per-turn knobs.** The deadline + cycle
  breaker were applied ad-hoc at ~7 `ConcreteAgent::new` sites — which is exactly
  why three of them drifted and shipped unprotected. Now every agent-construction
  path ends with `TurnSafety::<posture>(…).apply(agent)`: `interactive` inherits
  the operator's `[agent]` config (REPL, voice, daemon, role-switch child),
  `autonomous` forces the breaker floor (team lead + specialists), and the
  standalone remote-channel builders route through `default()`. `SessionConfig` /
  `AgentStackSpec` now carry a single `turn_safety` field instead of two. No
  behaviour change — the wiring just can't drift across sites again.

### Added

- **`aivyx autonomy` — one dial for how autonomous your agent is (Chapter Reins).**
  A new `[autonomy] level` (`manual` → `assisted` *(default)* → `supervised` →
  `autonomous` → `unleashed`) composes the scattered autonomy knobs (access,
  confirm-first, gate policy, loop arming, self-improvement adoption) into named
  tiers, with per-domain `[[autonomy.override]]` exceptions ("autonomous at
  shell, manual on email") and an `[autonomy.auto_approve]` reversible-scope
  allowlist. `aivyx autonomy show` renders the resolved level and the posture it
  expands to; `aivyx autonomy set <level>` rewrites the section
  (`autonomous`/`unleashed` confirm first). The default `assisted` expands to
  today's behavior byte-for-byte, so an absent `[autonomy]` section changes
  nothing. Its **first runtime effect**: a `supervised`/`autonomous`/`unleashed`
  level **arms the autonomous loop** even without an explicit `[loop] enabled`
  (additive — it never disarms an explicitly-enabled loop). Arming only makes the
  loop *available* (a run still needs `aivyx loop start`) and takes effect only
  when a `[loop]` section exists (which carries the iteration/budget caps). The
  remaining dimensions (gate policy, growth) are wired incrementally — see
  `docs/AUTONOMY.md`. No new capability base; a composition front end to
  primitives already enforced. Settable from the **Studio Settings** screen too
  (an "Autonomy" section with a level picker over a new `SetAutonomyLevel` IPC,
  server-side confirm-first on the autonomy-granting levels).
- **`aivyx --headless "<task>"` — one-shot unattended runs from the CLI.** The
  headless execution mode (Chapter H) was reachable over IPC and from the
  operator-absent drivers, but never from the command line. This wires the
  missing entry: it connects to a **running daemon**, submits one turn that
  *refuses* (records the reason on the audit chain) at any approval gate rather
  than parking for an operator, streams the output, and maps the turn's outcome
  onto a **process exit code** for cron / batch / autonomous callers — `0`
  completed, `3` refused-at-a-gate, `1` any other non-completion. No daemon
  running yields a clear "start `aivyx daemon run` first" error (there is no
  in-process fallback — headless relies on the daemon's gate interception). No
  new tool/base/dep; the interactive paths are byte-identical when the flag is
  absent.
- **Small-cycle breaker (`[agent] cycle_detection`).** A loop-safety companion
  to the consecutive-identical breaker (Chapter Bridle): it catches a repeating
  *cycle* of tool calls (`A,B,A,B,…`) that the consecutive counter resets on —
  the one runaway shape that previously ran until the 32-step cap or the 120s
  deadline. A bounded ring of recent call signatures trips when the tail is
  `min_repeats` back-to-back copies of a `2..=max_period` block, reusing the
  existing `Looping` outcome (no new audit surface). **Default-off** (the turn
  loop stays byte-identical); operators arm it with `[agent] cycle_detection =
  true` — or toggle it from the **Studio Settings screen** (a new "Agent" section
  with a Cycle-breaker toggle, over a `SetCycleDetection` IPC that rewrites the
  `[agent]` section; `GetSettings` now reports the current state).
- **Nonagon team agents get the cycle breaker as a built-in safety floor.** The
  lead and every specialist run autonomously inside a mission — no human watches
  each turn to `/cancel` a runaway — so they always get the small-cycle breaker
  (like `MAX_STEPS_PER_TURN` is always on), independent of the interactive
  `[agent] cycle_detection` knob.
- **Default scheduled "starter routines" at first-run.** `aivyx init` now plants
  a small set of read-only, self-contained `[[schedule]]` routines so a fresh
  agent orients itself and stays useful unattended: a daily **environment-review**
  (self-bootstrapping — first run builds a baseline of the accessible
  environment, later runs diff it and journal changes), a nightly
  **reflection** (consolidate the day's memory into the knowledge base), a
  6-hourly **health-check** (silent unless something breaks), a Monday
  **weekly-digest** (learnings + pending proposals), and an opt-in daily
  **trend-scan** (web research across the operator's interests). Each prompt is
  read-only and explicitly forbids destructive actions — they run unattended.
  Gated by the wizard's existing answers: the four core routines are **enabled on
  a local (Ollama) provider** and written **present-but-disabled on a cloud
  provider** (discoverable, a one-line flip to enable, and cost-aware since
  cloud schedules spend tokens); `trend-scan` additionally requires web search.
  The wizard prints what it set up, so it is never surprise behavior. Verified
  live on real hardware (all five fire and execute) before shipping. See
  `docs/ROUTINES.md`.

### Fixed

- **Daemon no longer panics when a runaway turn ends in `MaxStepsExceeded` /
  `Looping` with failure-learning on.** A `match` building the failure summary
  for the skill auto-proposer handled `Failed`/`Cancelled`/`TimedOut`/`Escalated`
  but fell through to `_ => unreachable!()` for the two outcomes a *local model*
  is most likely to produce when it runs away (the step cap or the cycle
  breaker) — so with `[skills.auto_propose] from_failed_turns = true`, exactly
  that scenario killed the daemon mid-mission. The match is now **exhaustive**
  (no `_` arm), so the compiler forces every present and future `TurnOutcome` to
  be handled here — a single turn can never panic a 24/7 daemon. Surfaced by the
  Pass A panic-resistance audit, which otherwise found the untrusted-input parse
  boundaries (LLM responses, tool-call JSON, tool inputs, IPC frames, config,
  channel ingestion) already defensive.
- **`[agent]` per-turn knobs now reach the daemon agent and the role-switch
  child** (the Studio + persistent chat path, and role sub-sessions).
  `turn_timeout_secs` and the new `cycle_detection` were applied only on the
  REPL/voice paths (`build_agent_stack`); the daemon agent and the `role.switch`
  child factory built raw `ConcreteAgent`s that skipped them, so they always ran
  the 120s default and no cycle breaker — a latent gap on the primary path, now
  closed (the child inherits the operator's config, like its parent).
- The `channel-voice-full` feature build: the voice `AgentStackSpec` literal had
  drifted from the struct (it predated `turn_timeout`), so it failed to compile
  under that feature. Restored, with the new cycle-detection knob wired in.
- **`access_level = full` granted nothing — the most permissive level was the
  only broken one.** `full` resolves the sandbox root to `/`, and every
  root-anchored scope grant was built as `format!("{root}/**")`, which at root
  `/` produced `fs.read://**` (double slash) — a glob whose leading `//` matches
  no single-rooted path. So a `full`-access agent could not read or write a
  single file (it would narrate a permission refusal). Fixed with a `rooted_glob`
  helper that collapses the trailing slash (`/` → `/**`), routed through all five
  root-anchored grant sites (`fs.read`/`fs.write`/`fs.metadata` +
  `shell.exec:cwd` + `fs.delete`). Found live on a real-hardware dogfood; the
  needed scope was always correct, so it hid behind a model that politely
  refused. Regression test added.
- **Local thinking-model output was verbose and off-style — the `think` flag was
  inverted.** For a model advertising the `thinking` capability the Ollama
  provider sent `think: false`, assuming that forces the answer into `content`.
  On current Ollama (0.30) that is wrong for hybrid-reasoning models: e.g.
  `qwen3:30b-a3b` ignores `think: false` and dumps its whole chain-of-thought
  into `content`. `think: true` instead cleanly routes reasoning into the
  separate `thinking` field (which the agent already discards) and leaves the
  answer — or tool_calls — in `content`. Now sends `think: true` for
  thinking-capable models (verified for qwen3:8b and qwen3:30b-a3b, with and
  without tools). Test updated.
- **Configured MCP servers' tools were registered but un-callable by the default
  role.** Each MCP tool call needs the scope `mcp.call:<server>:<tool>`, but the
  default-role capability floor granted no `mcp.call` scope at all — so the
  bundled web-search server the wizard's "Enable web search?" adds was dead on
  arrival (the agent saw the tool, lacked the scope, and reported it as "not
  authorized"). The floor now grants `mcp.call:<server>:*` per configured MCP
  bridge (mirroring the existing `ollama.*` grant) — least-privilege per server.
  Roles that declare their own `capability_scopes` still name `mcp.call:<server>`
  grants explicitly. Scope-matching regression test added.

## [0.7.0] — 2026-06-24

The desktop & experience release. A native desktop app, a top-to-bottom Studio
overhaul, end-user documentation, and the first ecosystem seam for vertical
packs — all over the unchanged security core (no new P10 amendment, no new
capability surface).

### Added

- **Native desktop app (`aivyx-desktop`).** A thin `tao` + `wry` shell that
  hosts the Studio in a system webview (reusing the exact WASM UI, no port),
  with daemon lifecycle (attach or spawn), a **system tray** (Open Studio ·
  Restart daemon · Start at login · Quit) and hide-to-tray, **native
  approval-gate notifications** (a background WS client watches for missions
  awaiting approval), a **global hotkey** (`Ctrl+Shift+A`) to summon the window,
  and launch-on-login. Packaged with `cargo-bundle` (a `.deb` on Linux, a
  `.app`/`.dmg` on macOS) via a dedicated release workflow. Linux runtime deps:
  `webkit2gtk-4.1`, `libayatana-appindicator`, `xdotool`/`libxdo`.
- **`aivyx-vertical-sdk`** — a thin, semver-stable facade that re-exports only
  the pack-facing slice of the engine, so vertical packs survive core refactors.
  The Kitchen pack is re-pointed at it as the open reference example;
  `crates/verticals-private/` (git-ignored, auto-joined via a workspace member
  glob) is the home for commercial packs.
- **End-user guide** — a task-oriented `docs/guide/` (welcome, getting started,
  the Genesis wizard, per-feature pages, the desktop app, troubleshooting),
  surfaced as a **Guide screen** in the Studio (markdown rendered in-app via
  `pulldown-cmark`) with working cross-page links.
- **Studio command palette** — `Ctrl/Cmd-K` to fuzzy-jump to any screen.
- **Deep-linking** — the active screen is mirrored in the URL hash, so screens
  are bookmarkable/shareable and survive a reload, and back/forward navigate.
- **Contextual help** — a topbar "?" that opens the Guide to the page for the
  current screen.

### Changed

- **Responsive Studio shell** — the sidebar collapses to a hamburger drawer
  below tablet width, the nav is grouped into labeled sections, and the screen
  grids stack on narrow viewports.
- **Loading skeletons** across every data-driven screen (Command Center, Memory,
  Skills, MCP, Teams, Documents) instead of flashing empty/zero states.
- **UI polish** — a distinct icon per nav item, a single daemon-status indicator
  (was duplicated), and a corrected version footer.
- **Windows** is documented as supported via WSL2 or the Docker appliance (no
  native binary yet — the daemon's IPC is Unix-socket-only).

### Accessibility

- Visible `:focus-visible` keyboard focus rings (there were none), a
  skip-to-content link, `main`/`nav` landmarks, and `aria-label`s on
  previously-unlabeled inputs and icon-only buttons.

### Fixed

- The CI quality gate is green again: install the desktop crate's GTK/WebKit
  system deps for the `--workspace` build, and clear a `clippy::type_complexity`
  lint in `aivyx-web`.

## [0.6.0] — 2026-06-21

The toolbox release. Three chapters **widen what the agent can do** without
touching the security model: a pack of exact pure-compute utilities, readers
that turn operator files into legible structured content, and the wiring that
makes the whole MCP server ecosystem an operator-config story. None adds a P10
substrate amendment or a new capability surface beyond what each tier already
allows.

### Added

- **Utilities pack (Chapter Abacus).** Five exact, deterministic helpers a
  language model is structurally bad at doing in its head, in the existing
  `aivyx-toolkit` process: **`calc.eval`** (a hand-rolled, zero-dependency
  arithmetic evaluator — `+ - * / % ^`, parens, `sqrt/abs/round/floor/ceil/
  min/max`), **`convert.units`** + **`convert.time`** (length/mass/temperature/
  volume/digital via a curated table, and IANA-timezone conversion via
  `chrono-tz`), and **`date.diff`** + **`date.add`** (calendar-correct date
  arithmetic). Three group bases (`calc.eval`, `convert.units`, `date.compute`)
  — the **first toolkit surface reachable below the Trusted tier** (SemiTrusted),
  because pure compute touches no network, filesystem, or operator data.
- **Structured-data readers (Chapter Sheaf).** Three tools in the new
  `aivyx-dataread` crate that turn a file the agent can already reach into
  legible structured content — the file analogue of `web.extract`:
  **`data.csv`** (delimited text → rows), **`data.xlsx`** (a spreadsheet's
  binary zip+XML, which `fs.read` cannot expose, via `calamine`), and
  **`data.pdf`** (a PDF's text layer via `pdf-extract`, no OCR). Each **reuses
  the existing `fs.read` capability and sandbox** — it only parses bytes the
  agent could already read, so it adds no new capability base and no new I/O
  reach (infrastructure tier, no P10 amendment).
- **MCP servers that actually work, especially keyed ones (Chapter Conduit).**
  The MCP client could connect to servers but not *authenticate* to them, and a
  misconfigured server failed silently. Conduit adds **`[[mcp_server]] env`**
  (secrets to a stdio child — the GitHub MCP server's
  `GITHUB_PERSONAL_ACCESS_TOKEN` was previously unconfigurable) and
  **`[[mcp_server]] headers`** (e.g. `Authorization: Bearer` to a remote server,
  never overriding protocol-reserved headers), both with **`${VAR}`
  interpolation** resolved from the daemon environment so secrets stay out of
  `aivyx.toml`. Stdio **stderr is now captured** (last 50 lines) instead of
  discarded, and **`aivyx mcp status`** reports each configured server as
  connected (with its tool count) or failed (with the reason and captured
  stderr). No new capability base, P10 amendment, or dependency — the
  GitHub/weather/Google-Tasks integrations are now operator config, not in-tree
  builds.

## [0.5.0] — 2026-06-21

The local tool-calling release. A small local model (an in-process GGUF on the
mistral.rs engine) can now reliably **drive the agent loop to completion** —
emitting a valid, real-named tool call by construction, then finishing its turn
instead of looping. Both chapters are **opt-in and byte-identical by default**;
no new tool, capability base, P10 amendment, or dependency.

### Added

- **Reliable local tool-calling (Chapter Stencil).** Small local models are
  fragile on the agent loop — they hallucinate tool names and emit malformed
  arguments, and four prompt-substrate phases proved it can't be fixed from the
  prompt. Stencil adds the lever the prompt can't reach: **grammar-constrained
  decoding** on the in-process mistral.rs engine. With **`[mistralrs]
  constrain_tool_calls = true`** (default off), the decoder is constrained to a
  JSON-Schema grammar built from the registered tools, so a small GGUF emits a
  valid, *real-named* tool call — or a `respond` text escape — **by
  construction**, not by hoping. Live-proven on Qwen3-4B: it called real
  `fs.read` + `memory.write` with schema-valid arguments where prior phases
  never got it to invoke a write tool at all. No new tool, capability base, P10
  amendment, or dependency; byte-identical when off.
- **Hardened local tool-calling (Chapter Bridle).** The harness that makes
  Stencil's primitive usable in the wild — a grammar that forces a valid call is
  necessary but not sufficient if the model then can't stop calling it (Stencil's
  live run watched a constrained model loop on one tool call until the deadline).
  Three guarded, default-safe fixes: **(A)** a turn-loop **repeated-call breaker**
  that stops a turn after *N* consecutive identical tool calls (default 3) with a
  distinct `[turn stopped: repeated tool call]` outcome — a generalizable safety
  net for any local model, on by default because it only fires on identical
  repeats; **(B)** a constrained-mode **`respond` preamble** that teaches the
  model how to reply in plain text and finish (the root-cause fix for the loop);
  and **(C)** an operator-configurable **`[agent] turn_timeout_secs`** so a
  legitimately slow local backend can complete a turn (unset → the 120s default,
  byte-identical). Live re-verified on Qwen3-4B: the looping scenario now ends
  cleanly — one tool call, a plain-text answer, a completed turn. No new tool,
  capability base, P10 amendment, or dependency.

## [0.4.0] — 2026-06-20

The memory + skills release. Everything below is **opt-in and byte-identical by
default** — nothing changes for an existing config until you enable it. The
agent's memory now compounds (graph-augmented recall + a knowledge-wiki + a
typed knowledge graph, all behind one `[memory] profile` switch), and its
skills now learn (they sharpen when they underperform, the agent authors new
specialized ones from its own knowledge, and a Studio Skills screen makes the
whole repertoire legible). Plus a pre-release cleanup sweep that cleared the
chapter deferrals and stabilized the test suite.

### Added

- **The Skills library (Chapter Repertoire).** A new Studio **Skills** screen
  (the thirteenth) gives the agent's skills a home: every skill — operator-
  taught, agent-authored (Praxis), agent-refined (Whetstone) — with its
  effectiveness (the WH.2 decayed EWMA as a bar + bucket label), provenance
  badge, `domain`, version, and lineage, and the full procedure on demand. A
  banner links pending skill proposals to the Agents screen (where their
  approval already lives). Read-only over a new `GetSkills` IPC; no new
  capability base, tool, or storage domain.
- **Skills authored from knowledge (Chapter Praxis).** The agent now writes its
  own **specialized skills** from what it has learned: on the reflection cadence
  it finds a topic with rich, connected knowledge (a substantial wiki page + a
  typed-graph neighbourhood) but no skill, and proposes a grounded specialized
  skill synthesized from that page + those relations (tagged with the topic's
  `domain`, agent provenance). Like Whetstone's refinements, it's a governed,
  propose-only persona proposal in the existing Agents UI. Opt-in via
  `[skill_authoring]`, off by default; reuses the wiki/graph stores — no new
  agent tool, capability base, or storage domain.
- **Skills that sharpen (Chapter Whetstone).** Skills are no longer a static
  list. Each turn folds its skill outcomes into a decayed per-skill
  effectiveness ledger, and on the reflection cadence the agent **proposes a
  refined version** of an underperforming skill — the operator's *or* its own —
  as a governed supersession pair (provenance + lineage) that surfaces in the
  existing Agents approve / edit / reject UI. Opt-in via `[skill_refinement]`,
  off by default, propose-only; no new agent tool or capability base.
- **One-switch smart memory (Chapter Synapse).** The whole memory stack above
  (graph-augmented recall + the knowledge-wiki and typed-graph layers + their
  extraction sweeps) was opt-in and spread across ~14 knobs. **`[memory] profile
  = "smart"`** now arms the coherent bundle with one line (explicitly-set knobs
  still win; the default stays `off` ⇒ byte-identical). Plus the end-to-end
  integration proof the layered arc lacked — the real memory + wiki synthesizer
  + graph extractor + `graph.query` + recall fusion, verified to compose into a
  single turn — and an operator live-verify runbook.
- **Typed knowledge graph (Chapter Lattice).** A real, **directed, typed**
  graph the agent extracts from memory: nodes are entities, edges are directed
  `(subject)-[predicate]->(object)` relations (`deploy` —*depends-on*→ `ci`),
  stored in a new encrypted `KnowledgeGraph` domain. The agent can **query** it
  with a new **`graph.query`** tool (a multi-hop typed traversal — "what depends
  on X?", "what did Y cause?"; gated by a new `graph.read` *infrastructure*
  capability base, no P10 amendment); a new **Studio "Graph" screen** browses
  the directed graph; and `recall_graph_typed_weight > 0` lets the typed
  relations steer recall along *meaningful* edges (vs. mere co-occurrence).
  Opt-in via `[graph].enabled` (a periodic extraction sweep); always derived
  from memory; zero new dependencies. **Chapter Lexicon** then gives the graph
  a **controlled relation vocabulary** — a curated set of canonical relation
  types (`depends-on`, `causes`, `part-of`, …) that synonymous predicates fold
  into, so `depends on` / `requires` / `needs` become one edge instead of three
  (applied at extraction + query, with a sweep that merges existing synonyms);
  unknown relations are kept as-is.
- **Knowledge-wiki layer (Chapter Codex).** A derived, browsable layer over
  memory: the agent consolidates each topic's entries into a **`WikiPage`** —
  an LLM-written summary plus co-occurrence **backlinks** — persisted in a new
  encrypted `KnowledgeWiki` storage domain. A new **Studio "Wiki" screen**
  browses the pages (index → summary + clickable backlinks + source-entry
  count) over read-only IPC. Opt-in: `[wiki].enabled` arms a periodic
  stale-page sweep on the maintenance cadence, and `recall_wiki_weight > 0`
  lets a page summary compete in recall as a single high-signal unit. Pages are
  always *derived* — memory stays the source of truth. Zero new dependencies.
- **`web.extract` + `git.commit` (Chapter Forge).** Two new substrate tools:
  `web.extract` returns a page's readable article text (readability over the
  existing `net.fetch` capability), and `git.commit` stages + commits in an
  operator-allowed repo (a new `git.write` capability base, Trusted-tier only,
  confirm-first). The substrate count moves 13 → 15 (**Amendment A13b**).
- **`tools.list` runtime tool introspection (Chapter Atlas).** A refinement
  pass over the ~92-tool surface: a runtime `tools.list` tool, a drift-guarded
  [`docs/TOOLS.md`](docs/TOOLS.md) catalog, and a tool-metadata quality guard.
- **Permissive voice (Chapter Timbre).** Swapped the GPL Piper TTS for
  **Kokoro-82M (Apache-2.0)** + an espeak-free MIT G2P, closing the last GPL
  door (`cargo deny check licenses` clean with no copyleft exception).

### Changed

- **Graph-augmented recall (Chapter Loom).** Auto-recall now fuses three signals
  on one ranking via weighted Reciprocal Rank Fusion: **semantic** (vectors),
  **lexical** (a real BM25 scorer, replacing the old substring match), and a
  **multi-hop co-occurrence graph-walk** (the agent's topic-affinity graph,
  promoted from a passive view to an active retrieval signal). Tunable per
  source under `[embedding]` and proven by a `recall@k` eval harness; default
  off ⇒ identical to prior recall.

## 0.3.0 — source-available (BUSL-1.1) (2026-06-19)

**The headline is the license.** Aivyx moves from **MIT** to the **Business
Source License 1.1 (BUSL-1.1)**: the whole public workspace is now
**source-available** — **free for personal, individual, and non-commercial use**,
with a **paid commercial license for business or production use** — and **every
released version auto-reverts to MIT four years after it ships.** BUSL-1.1 is
source-available, *not* OSI "open source," and we no longer call it that.
**v0.2.0 and every prior release remain MIT in perpetuity** — a license can't be
revoked; the relicense applies from this tag forward. See [`LICENSE`](LICENSE),
[`COMMERCIAL.md`](COMMERCIAL.md), and [`docs/LICENSING.md`](docs/LICENSING.md)
(model + FAQ). This release also lands three breadth chapters since the Studio:
Contacts, Genesis, and the Docker appliance (Harbor).

### Changed

- **Relicensed MIT → BUSL-1.1 (Chapter Charter).** `LICENSE` is the full
  canonical BUSL-1.1 (Additional Use Grant = personal/non-commercial; Change
  Date = 4 years per release; Change License = **MIT**, preserved at
  [`LICENSES/MIT.txt`](LICENSES/MIT.txt)). A dependency-license audit (`cargo
  deny check licenses`, all-features) confirmed no copyleft poisons the combined
  work. Every "open source"/"MIT" claim about Aivyx's own code is now
  "source-available under BUSL-1.1" (README, TRADEMARK, and DESIGN.md's
  open-core deliverable via **Amendment A14**).
- **Contributing now requires a CLA** ([`CONTRIBUTING.md`](CONTRIBUTING.md) +
  [`CLA.md`](CLA.md)), accepted via a `git commit -s` sign-off — necessary so the
  free + commercial dual model can lawfully cover contributed code.

### Added

- **Google Contacts (Chapter Contacts).** A new `aivyx-contacts` tool process
  (People API) with six tools over `contacts.read`/`contacts.write`
  (`contacts.search`/`list`/`get`/`create`/`update`/`delete`); connect with
  `aivyx connect contacts`. The fifth Google integration on the substrate
  pattern. See [`docs/CONTACTS.md`](docs/CONTACTS.md).
- **Unified agent creation (Chapter Genesis).** One onboarding flow across CLI
  and web: the Profile drafter is lifted into the daemon (`DraftProfile` IPC)
  and a "Create your agent" flow (Profile → Persona → access) lands in the
  Studio. See [`docs/ONBOARDING.md`](docs/ONBOARDING.md).
- **Docker server appliance (Chapter Harbor).** A `docker-compose` deployment of
  the daemon + Studio in a container (distinct from the desktop local-first
  install), with two opt-in web-exposure knobs (`web_ui_host`,
  `web_ui_allowed_origins`); CI publishes the image to GHCR. See
  [`docs/DOCKER.md`](docs/DOCKER.md).
- **Tool-call rate limits & quotas (Chapter Throttle).** A third dispatch gate —
  after the capability + role gates, before execute — bounds *how often* tools
  run, the sibling of Chapter K's dollar budgets for call counts. Opt-in
  `[rate_limit]` config sets per-turn-per-tool, per-turn-total, and per-tool
  sliding-window caps with an `alert` (warn + proceed) or `deny` (block) action;
  a throttled call yields a forensically-distinct `ToolOutcome::RateLimited` and
  a dedicated `RateLimited` audit record (separate from capability/role denials).
  Bounds a runaway turn — autonomous loop, Nonagon mission, or interactive — from
  hammering `web.fetch` / `shell.exec`. Uncapped by default, so existing configs
  are unchanged. See [`docs/RATE_LIMITS.md`](docs/RATE_LIMITS.md); closes backend
  audit finding **F2**.

### Fixed

- **Storage-domain count corrected (21, was documented as 20)** — the Phase-183
  `Reminders` `KeyDomain` was never propagated to the docs. Added a
  `key_domain_count_matches_docs` drift-guard test (audit **F7**).

### Security

- **The Studio `/ws` bridge now enforces an `Origin` check** (closes a
  Cross-Site WebSocket Hijacking / DNS-rebinding vector). A loopback bind is
  not a boundary against the browser — WebSockets are exempt from the
  same-origin policy — so a malicious page the operator visited could
  otherwise open `ws://127.0.0.1:7843/ws` and drive the already-unlocked
  daemon, which since the Studio's write screens can change config and the
  filesystem. The `/ws` upgrade is now accepted only when `Origin` is absent
  (a non-browser client, already inside the trust boundary) or exactly matches
  a loopback origin on the bound port; cross-site, rebinding, wrong-port, and
  `null` origins are rejected with `403`. See `THREAT_MODEL.md` §4.11.

## 0.2.0 — the Studio (2026-06-16)

The headline is the **Studio** — the daemon's web GUI grew from two tabs into a
**complete** local-first mission-control surface, one screen per chapter (R–Z
plus Voice), every one live-verified in a real browser with its WASM bundle
committed. The entire screen inventory is now live: Command, Missions, Chat,
Memory, Settings, Agents, Teams, Documents, Voice.

### Added

- **The Studio web GUI is complete.** Every screen is live, offline, and
  Stitch-styled, served from the daemon's embedded bundle on `:7843`:
  - **Command Center** (S) — the default dashboard: stat cards, active missions,
    a live audit-trail feed, agent status.
  - **Memory** (T) — topic rail + entry cards + keyword/semantic search over the
    self-learning memory, **plus a knowledge-graph view** (MG): a real weighted
    graph (nodes = topics, edges = the co-occurrence ledger's pair scores) laid
    out in-WASM with a deterministic force-directed simulation; click a node to
    filter its entries.
  - **Settings** (U) — the **first config-write surface**: edit the access level
    (confirm-first, enforced server-side) and budgets; section-scoped `toml_edit`
    rewrites with a `ConfigChanged` audit and an honest "restart to apply".
  - **Agents** (V) — a direct **Profile** editor plus the self-learned **Persona**
    governance loop (approve / edit / reject proposals, revert deltas), live.
  - **Teams** (Y) — a read-only view of the active **Nonagon** roster.
  - **Documents** (Z) — a **file browser and editor** over the agent workspace and
    the access-scoped `fs_root`: read files, and (DW) edit + save, create
    files/folders, rename, and delete.
  - **Voice** — a `[voice]` config editor with a daemon-side readiness check
    (ASR/TTS model + espeak data: present / missing / unset) and the launch
    command. Voice itself is a host-local CLI loop (`aivyx --channel voice`), so
    the screen configures it rather than doing browser audio.
- **Onboarding Persona/Skills seed (Chapters W–X).** The end user can give the
  agent a starting Persona + Skills — by hand or by **describing it in words**
  (the model drafts it) — at first launch (`aivyx init` → `[persona_seed]`,
  planted on the signed chain at boot iff empty, adopted turn-one) or live from
  the Studio. See [`docs/PERSONA_SEED.md`](docs/PERSONA_SEED.md).

### Security

- **Documents browsing never escapes its root.** `ListDir`/`ReadFile` reuse the
  fs tools' lexical-resolve → canonicalize → `starts_with(root)` guard, so `..`
  and symlink escapes are rejected over IPC; reads are size-capped + binary-aware;
  the `fs` root is exactly the operator-granted access level.
- **Editable Documents is the most safety-sensitive surface, and gated to match
  (DW).** Writes canonicalize the *parent* dir (a new file can't be canonicalized)
  and re-check `starts_with(root)`; `WriteFile` carries an explicit `overwrite`
  flag (no accidental clobber); rename/mkdir refuse existing targets; `DeleteFile`
  is **empty-only, never recursive, and always requires `confirm: true`** (the web
  shows a confirm modal). Writes are atomic (temp-file + rename), and **every
  mutation is recorded as a signed `DocumentMutated` audit event.**

### Fixed

- The `web_asset_lookup` unit test asserted the bundle was *absent*, which has
  been false since the bundle became committed in Chapter R; rewritten for the
  shipped reality. The full workspace test suite is green (4,666 passing).

## 0.1.0 — first public pre-release (2026-06-13)

**This is an early pre-release.** Aivyx is a capable, actively-developed personal
agent, but `0.1.0` is its first published binary and has not yet had external
users. Expect rough edges, breaking changes between releases, and gaps in the
docs. Try it, file issues — but don't depend on it for anything critical yet.

### What Aivyx is

A local-first, capability-secured personal AI agent that runs as a daemon on
**your** machine. Its headline path is **"runs on your hardware, no API key"**
via [Ollama](https://ollama.com) — cloud providers (Anthropic, OpenAI) are
optional. The agent has a persistent, self-learning Profile/Persona/Soul, an
HMAC-chained audit log of everything it does, and a capability/trust-tier model
that bounds exactly what it can reach.

### Highlights in this release

- **Local-first on-ramp that just works.** Pick Ollama in `aivyx init` and you
  get a working, tool-using first conversation with **zero manual config**:
  context length is auto-detected from the model (no more starved `num_ctx`
  one-token replies), the wizard recommends and offers to download a vetted
  tool-capable model, and `aivyx doctor` verifies the whole path end to end.
- **Operator-chosen access levels.** *You* decide how far the agent reaches —
  from a sandbox, to your home directory, to full-machine access — via
  `aivyx access` and the init wizard. Irreversible filesystem operations are
  confirm-first; remote channels are automatically attenuated.
- **The agent's own workspace.** A private, always-available directory
  (`~/.aivyx/workspace`) the agent uses for its own thoughts, ideas, plans, and
  projects, with optional proactive journaling.
- **Multi-agent teams in the daemon.** Goal → plan → delegated execution with a
  live TUI feed and human approval gates.
- **A browser Mission-Control GUI.** A Rust→WASM (Dioxus) web client that speaks
  the daemon's wire protocol directly — Missions and Chat in the browser.
- **Productivity integrations.** Gmail, Google Calendar, Google Drive, Notion,
  Obsidian, n8n, and a web/task/health toolkit, each as an isolated tool process
  with operator-provided OAuth.

### Install

```sh
curl --proto '=https' --tlsv1.2 -LsSf \
  https://github.com/Aivyx-Agent/aivyx/releases/download/v0.1.0/aivyx-cli-installer.sh | sh
```

Then run `aivyx init` to set up your agent. See `docs/INSTALL.md` for building
from source and `docs/LOCAL_FIRST_RUN.md` for the local-model path.

### Platforms

Prebuilt binaries for Linux (x86_64, aarch64; musl-static) and macOS (x86_64,
aarch64). Windows is not yet supported (the daemon currently uses Unix domain
sockets). All platforms can build from source.
