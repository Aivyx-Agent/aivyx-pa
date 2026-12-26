# Models and routing

By default your assistant uses one model for everything: the one you picked in
`aivyx-pa init`. **Model routing** lets it choose among several local models for
each request: a small, fast one for quick replies and summaries, a bigger one for
planning or hard questions. It prefers a model that's already loaded, so it
doesn't keep swapping models in and out.

Routing is off until you turn it on. Once it's on, it applies to conversations
that go through the daemon: the Studio, `aivyx-pa` chat when the daemon is
running, the terminal UI, and the chat apps.

## Turning it on

Add a `[routing]` section to `aivyx-pa.toml` and list the models you want it to
choose from:

```toml
[routing]
enabled = true

[[routing.models]]
id = "Qwen3-4B-Instruct-2507-GGUF"
tier = "small"
capabilities = ["completion", "tools"]

[[routing.models]]
id = "Qwen3.5-9B-GGUF"
tier = "medium"
capabilities = ["completion", "tools", "vision", "thinking"]
```

It can also find models on other local servers (Ollama, Lemonade, llama.cpp)
by itself. The example config (`examples/aivyx-pa.toml`, the "Model routing"
section) walks through every option. Restart the daemon after changing it.

## Seeing what it chose

- **The top of Settings and Record** in the Studio shows the model routing last
  chose for this conversation; hover over it for the reason.
- **The Models screen** (under **Settings**) lists every model routing
  can choose from: what each can do, how much it can read at once (context),
  and whether it's loaded or would need loading. The first strip says which model
  this conversation uses and why; open it to choose one yourself.
- **In chat** — in the terminal, the Studio or a chat app — these commands work
  anywhere:

  | Command | What it does |
  |---|---|
  | `/models` | Lists the models routing can choose from, and what's loaded. |
  | `/models why` | Explains the last choice in this conversation. |
  | `/models refresh` | Looks for models on your servers again. |
  | `/model <name>` | Pins this conversation to one model. If two servers offer a model with that name, write it as `name@server` (as `/models` shows it). |
  | `/model auto` | Lets routing choose again. |

  A pin lasts for the current conversation only.

## When a request needs a less-trusted server

Aivyx PA is local-only: models run on your machine or your own network, and a
model URL that isn't local is refused. Within that, you can label a server you
run — say a shared box that other people use — with `locality = "shared"` in its
routing endpoint to mark it **less trusted**. Some requests can go to such a
server for **escalation**, but only with your consent, and never for a
conversation that has touched your private data (mail, files, memory and the
like). When that happens, the assistant stops and tells you which model, why,
and roughly how much would be sent.

The command is `/allow-shared`. The old `/allow-cloud` and `locality = "cloud"` still work until 3.0, and the audit
record names still say "cloud"; none of them means a hosted service.

- **In the Studio** you get a card with an **Allow for this
  conversation** button. Allow it, then press **Resend**.
- **In the terminal or terminal UI**, send `/allow-shared`, then send your
  message again.
- **In a chat app** (Telegram, Discord, Slack), this can't be allowed from
  the chat itself. Allow it from your terminal or the Studio.

Permission lasts for that one conversation, until the daemon restarts (in the
Studio, reloading the page also starts a new conversation). If you
never label a server this way, every model call stays on your own machine or network.
