#!/usr/bin/env python3
"""Generate docs/manual/reference/02-configuration.md from the config structs.

The reference is built from the code itself — `RawToml` in
crates/aivyx-config/src/lib.rs (the TOML file's shape) and the structs it
points to — so it lists exactly the sections and keys the loader accepts.
Each key's meaning comes from, in order: its doc comment, the doc comment on
the resolved struct it loads into, `MEANINGS` below, and the trailing comment
in examples/aivyx-pa.toml (which also supplies the Example column).

Re-run after changing the config schema:

    python3 scripts/gen-config-reference.py > docs/manual/reference/02-configuration.md

A new top-level section, or a key with no meaning from any source, fails the
run until it is placed in `GROUPS`/`INTROS` or given a doc comment, so the
reference can't silently fall behind.
"""
import json
import pathlib
import re
import subprocess
import sys

ROOT = pathlib.Path(__file__).resolve().parent.parent
EXAMPLE = ROOT / "examples" / "aivyx-pa.toml"
GUIDE = "../../guide"


def dependency_sources(names):
    """`src/**/*.rs` of the named Cargo dependencies (e.g. aivyx-route)."""
    try:
        meta = subprocess.run(
            ["cargo", "metadata", "--format-version", "1", "--offline"],
            cwd=ROOT, capture_output=True, text=True, check=True,
        ).stdout
    except (OSError, subprocess.CalledProcessError):
        return []
    out = []
    for pkg in json.loads(meta)["packages"]:
        if pkg["name"] in names:
            out += sorted(pathlib.Path(pkg["manifest_path"]).parent.glob("src/**/*.rs"))
    return out


SOURCES = sorted((ROOT / "crates").glob("*/src/**/*.rs")) + dependency_sources({"aivyx-route"})
TEXTS = {p: p.read_text(encoding="utf-8", errors="replace") for p in SOURCES}
PRIMITIVES = {
    "String", "bool", "u8", "u16", "u32", "u64", "usize", "i32", "i64",
    "f32", "f64", "PathBuf", "SecretString", "Value",
}

# ---------------------------------------------------------------------------
# Hand-written parts: section grouping, intros, and meanings for keys whose
# code has no doc comment. Plain words, for operators.
# ---------------------------------------------------------------------------

GROUPS = [
    ("Models and providers", [
        "agent", "anthropic", "openai", "ollama", "mistralrs", "broker", "kvcache",
        "providers", "routing", "embedding",
    ]),
    ("Reach and safety", ["fs", "access", "autonomy", "sandbox", "git", "storage"]),
    ("Identity and roles", ["profile", "persona_seed", "role", "team", "pack"]),
    ("Memory and learning", [
        "memory", "workspace", "recall_cluster", "wiki", "graph", "recall_judgment",
        "recall_feedback", "correction_judgment", "correction_signal", "persona_lifecycle",
        "persona_consolidation", "correction_consolidation", "skills", "persona",
        "skill_refinement", "skill_authoring", "skill_defaults", "tool_relevance",
        "reflection_schedule",
    ]),
    ("Chat apps and voice", ["telegram", "discord", "slack", "matrix", "proton", "signal", "voice", "email"]),
    ("Tools and integrations", ["mcp_server", "tool_process", "applications"]),
    ("Your other instances", ["federation"]),
    ("Routines and the autonomous loop", [
        "schedule", "webhook", "file_watch", "notify_target", "reminders", "proactive", "loop",
    ]),
    ("Cost and limits", ["pricing", "budget", "rate_limit"]),
    ("The daemon and the Studio", ["daemon", "studio"]),
]

INTROS = {
    "agent": "The model the agent uses and how a turn behaves. Pairs with one provider section below. "
             f"See [Models and routing]({GUIDE}/12-models-and-routing.md).",
    "anthropic": "Unused since 2.0: the Anthropic provider was removed (aivyx is local-only), and `provider = \"anthropic\"` fails to load. The section is still read so a stored key isn't lost; `aivyx-pa doctor` notes it.",
    "openai": "An OpenAI-compatible server on this machine or your own network (llama.cpp, LM Studio, vLLM, Jan, Lemonade…), through `base_url`, which is required and must be local.",
    "ollama": "Generation options passed to Ollama when it is the provider. Unset keys keep Ollama's own defaults. `prompt_strategies` is advanced: not covered by the 1.x compatibility promise.",
    "mistralrs": "The embedded, in-process mistral.rs engine (`provider = \"mistralrs\"`) — runs a local GGUF model with no separate server. Build-time feature: only a build with `provider-mistral-rs` has it (release binaries don't), and it is not covered by the 1.x compatibility promise.",
    "broker": "Share one local GPU server fairly with other processes (such as aivyx-coder) through `aivyx-broker`.",
    "kvcache": "Where saved KV-cache slots live when a local llama.cpp server is the backend.",
    "providers": "Provider-independent model settings. Advanced: not covered by the 1.x compatibility promise.",
    "routing": "Per-call model routing: send each task to the best-suited model you have, escalate when needed, "
               f"never send sensitive conversations to a less-trusted server. Off by default. See [Models and routing]({GUIDE}/12-models-and-routing.md).",
    "embedding": "Semantic memory search: the embeddings server, and how recall picks memories for each turn. The `rag_*`, `recall_*` and `ann_*` keys are advanced: not covered by the 1.x compatibility promise. `[memory] profile` sets them for you.",
    "fs": f"The directory the file tools work in. Usually set through `[access]` instead — see [Access and settings]({GUIDE}/08-access-and-settings.md).",
    "access": "How far the agent can reach on your machine and network: the access level, plus the guards for secrets "
              f"and private network addresses. See [Access and settings]({GUIDE}/08-access-and-settings.md).",
    "autonomy": "How much the agent may do without asking you, with per-domain exceptions. "
                f"See [Autonomy and routines]({GUIDE}/15-autonomy-and-routines.md).",
    "sandbox": "OS-level process confinement (Landlock + seccomp) for the commands the agent runs, and the default sandbox wrapped around tool processes that don't declare their own.",
    "git": "The repositories the `git.*` tools may read. Empty means the git tools are not offered.",
    "storage": "Where the encrypted store lives, and its passphrase. Prefer the OS keyring (`aivyx-pa keyring set`) or `AIVYX_PA_PASSPHRASE` over writing the passphrase here.",
    "profile": f"Who you are and how you like to work — the agent reads this every turn. See [Create your agent]({GUIDE}/03-create-your-agent.md).",
    "persona_seed": "Facets the agent's Persona starts with on first launch.",
    "role": "Roles: named bundles of model, prompt and capabilities you can switch between (`--role`). "
            "With no `[[role]]` blocks, a single `default` role is made from `[agent]`.",
    "team": f"A custom team for multi-agent missions. See [Teams]({GUIDE}/07-teams.md).",
    "pack": "Publisher keys you trust for `aivyx-pa pack install`, on top of the built-in Aivyx key.",
    "memory": f"Long-term memory: the profile, size caps and retention. See [Memory]({GUIDE}/05-memory.md).",
    "workspace": "The agent's own workspace — a directory for its notes, plans and journal, separate from your files.",
    "recall_cluster": "Recall memories that usually come up together. Off by default. Advanced: not covered by the 1.x compatibility promise, except `enabled`.",
    "wiki": "Background synthesis of a knowledge wiki from memory. Off by default. Advanced: not covered by the 1.x compatibility promise, except `enabled`.",
    "graph": "Background extraction of a typed knowledge graph from memory. Off by default. Advanced: not covered by the 1.x compatibility promise, except `enabled`.",
    "recall_judgment": "Let a model judge, during reflection, whether each recalled memory actually helped. Off by default; costs model calls. Advanced: not covered by the 1.x compatibility promise, except `enabled`.",
    "recall_feedback": "Use the model's judgments (above) instead of the built-in heuristic when scoring recall. Advanced: not covered by the 1.x compatibility promise, except `enabled`.",
    "correction_judgment": "Let a model classify your corrections during reflection. Off by default; costs model calls. Advanced: not covered by the 1.x compatibility promise, except `enabled`.",
    "correction_signal": "Also attribute your corrections to the tools the corrected turn used. Advanced: not covered by the 1.x compatibility promise, except `enabled`.",
    "persona_lifecycle": "Merge near-duplicate Persona facets and retire unhelpful ones over time. Advanced: not covered by the 1.x compatibility promise, except `enabled`.",
    "persona_consolidation": "Propose Persona updates from patterns in what you recall together. Advanced: not covered by the 1.x compatibility promise, except `enabled`.",
    "correction_consolidation": "Propose Persona updates from topics you keep correcting. Advanced: not covered by the 1.x compatibility promise, except `enabled`.",
    "skills": f"In aivyx-coder, `[skills]` is the shared `SKILL.md` library, which is `[skill_defaults]` here. Have the agent propose new skills from turns that went well. Proposals wait for your approval. See [Skills and persona]({GUIDE}/06-skills-and-persona.md). `[skills.auto_propose]` is advanced: not covered by the 1.x compatibility promise, except `enabled`.",
    "persona": "In aivyx-coder, `[persona]` only lets the model propose additions to `AGENTS.md`; here it governs the learned Persona. Have the agent propose Persona and Profile updates, per category. Proposals wait for your approval. `[persona.auto_propose]` is advanced: not covered by the 1.x compatibility promise, except the `enabled` switches.",
    "skill_refinement": "Propose improvements to skills that keep underperforming. Advanced: not covered by the 1.x compatibility promise, except `enabled`.",
    "skill_authoring": "Propose new skills from well-developed wiki topics. Advanced: not covered by the 1.x compatibility promise, except `enabled`.",
    "skill_defaults": "Extra directories of `SKILL.md` capability packages, alongside the bundled defaults. aivyx-coder spells this section `[skills]`.",
    "tool_relevance": "Track which tools and skills help for which kinds of request, and tell the model each turn. Advanced: not covered by the 1.x compatibility promise, except `enabled`.",
    "reflection_schedule": "When the agent reflects on recent turns — the pass that feeds the learning features above.",
    "telegram": f"The Telegram bot channel. See [Chat apps and accounts]({GUIDE}/13-chat-apps-and-accounts.md).",
    "discord": f"The Discord bot channel. See [Chat apps and accounts]({GUIDE}/13-chat-apps-and-accounts.md).",
    "slack": f"The Slack bot channel (Socket Mode). See [Chat apps and accounts]({GUIDE}/13-chat-apps-and-accounts.md).",
    "matrix": f"The Matrix channel: an end-to-end-encrypted room with your assistant. See [Chat apps and accounts]({GUIDE}/13-chat-apps-and-accounts.md). Preview: not covered by the 1.x compatibility promise yet.",
    "proton": f"Proton Mail through Proton Mail Bridge: the email channel and the `proton.*` tools. See [Chat apps and accounts]({GUIDE}/13-chat-apps-and-accounts.md). Preview: not covered by the 1.x compatibility promise yet.",
    "signal": f"Signal through your own signal-cli daemon: the channel and `signal.send`. See [Chat apps and accounts]({GUIDE}/13-chat-apps-and-accounts.md). Preview: not covered by the 1.x compatibility promise yet.",
    "voice": "The voice channel (`--channel voice`): speech recognition and text-to-speech engines and devices. Build-time feature: only a build with `channel-voice` has it (release binaries don't), and it is not covered by the 1.x compatibility promise.",
    "email": "Outgoing mail (SMTP) for the email tools and notifications.",
    "mcp_server": "MCP servers whose tools the agent can use. One block per server.",
    "tool_process": "Tool processes: out-of-process tools (any language) that speak the tool protocol. One block per tool.",
    "applications": "Let the agent see and drive the desktop apps you have open (Linux/X11). Off by default.",
    "federation": "Federation between your own PA instances, such as a laptop and a desktop. Off unless the section is present; the listener is off unless `listen` is set. `aivyx-pa federation card` and `peer add` write this section for you. See [FEDERATION_SETUP.md](https://github.com/Aivyx-Agent/aivyx-pa/blob/main/docs/FEDERATION_SETUP.md). Preview: not covered by the 1.x compatibility promise yet.",
    "schedule": f"Routines: run a prompt on a cron schedule. See [Autonomy and routines]({GUIDE}/15-autonomy-and-routines.md).",
    "webhook": "Run a prompt when a webhook is called.",
    "file_watch": "Run a prompt when a file or directory changes.",
    "notify_target": "Where routines and the agent can send notifications (`notify.send`).",
    "reminders": "How often due reminders are checked.",
    "proactive": "Let the agent reach out first — rarely, and only for a concrete reason. Off by default.",
    "loop": f"The autonomous loop: works through a queue of stories until done or a limit is hit. Off by default. See [Autonomy and routines]({GUIDE}/15-autonomy-and-routines.md).",
    "pricing": "Optional per-model rate overrides, in USD per million tokens. Local models cost `$0` by default; used only for cost reports.",
    "budget": "Token caps, and what happens when one is reached. The `*_usd` money caps were removed in 2.0 and are refused at load.",
    "rate_limit": "Caps on tool calls per turn, overall and per tool.",
    "daemon": "The daemon's webhook listener. (The Studio's settings were `web_ui*` keys here; they are `[studio]` now.)",
    "studio": f"The Studio, the daemon's web app. See [Desktop app]({GUIDE}/11-desktop-app.md) and [Named instances]({GUIDE}/16-named-instances.md).",
}

# Plain-words meanings. An exact "<section path>.<key>" entry wins over the
# key's doc comment (use it where the comment is written for developers); a
# "*.<tail>" entry is only a fallback for keys with no doc comment anywhere.
MEANINGS = {
    "agent.reasoning_effort": "How hard the model reasons: `off`, `low`, `medium`, `high` or `max`, which pa maps onto the values your model's chat template accepts (Qwen4-35B-A3B has no `medium`, so `medium` sends `high`), or one of the model's own values. Unset: pa sends nothing and the server's default applies. A value the model doesn't accept stops pa at start-up and lists the valid ones; `aivyx-pa doctor` shows what is sent. Also settable with `AIVYX_PA_REASONING_EFFORT`. Only the OpenAI-compatible providers (`openai`, `llamacpp`, `jan`, `lemonade`, `broker`) send it, not `ollama` or `mistralrs`. A model whose registry entry has no effort setting is sent nothing, and pa says so at start-up and in `doctor`. Applies to the `[agent]` model only: other models that routing sends to the same server get no effort.",
    "agent.model_entry": "The model registry entry to use when the server's model ID isn't one the registry knows. Models and overrides go in `$XDG_CONFIG_HOME/aivyx/models.toml` (default `~/.config/aivyx/models.toml`, on every platform; in the container image `/root/.aivyx-pa/config/aivyx/models.toml`).",
    "agent.context_window": "The model's context window in tokens (at least 2048). Unset: Aivyx PA asks the model server, and uses 16384 until it answers. Set it for a server that doesn't report its size, or to use less of it. Older conversation is dropped when it gets close to full.",
    "openai.api_key": "Optional API key, only if your local server wants one. Prefer the encrypted store or `AIVYX_PA_OPENAI_API_KEY`; `AIVYX_PA_OPENAI_API_KEY_FILE` reads it from a file (a container secret) when that is unset.",
    "sandbox.allow_unix_sockets": "Let confined commands reach local daemons (Unix sockets). Any daemon that runs commands (D-Bus, docker) is then a way out of the sandbox, and so is pa's own daemon socket: the model could then approve field notes and change secrets as the operator (`docs/THREAT_MODEL.md` §5.11).",
    "*.enabled": "Turn this on or off.",
    "*.name": "A unique name for this entry.",
    "*.role": "The role the prompt runs as. Unset: the active role (`--role`, `AIVYX_PA_ROLE` or `[agent] role`, else `default`).",
    "*.prompt": "The prompt sent to the agent when this fires.",
    "*.wrap_mission": "Record each run as a mission (visible in missions and the Studio).",
    "*.auto_accept_confidence_threshold": "Apply a proposal without asking when the judge's confidence is at least this (0–1).",
    "anthropic.api_key": "Unused since 2.0. A stored key is kept, never deleted.",
    "agent.model": "The model id, as the provider names it (e.g. `qwen3:14b`).",
    "agent.system_prompt": "Extra instructions added to the agent's system prompt.",
    "agent.provider": "Which backend serves the model.",
    "agent.max_reply_tokens": "The most tokens the model may use for one reply (the request's `max_tokens`). Default 4096. The model server's own limit still applies; a server that refuses a larger value reports an error. A reasoning model's thinking counts toward it.",
    "agent.role": "The `[[role]]` to start in when neither `--role` nor `AIVYX_PA_ROLE` picks one. Default `default`. `aivyx-pa init` sets it for templates that have no `default` role.",
    "federation.id": "This instance's federation id: the name its peers know it by (ASCII letters, digits, `-`, `_`). Required when the section is present. `aivyx-pa federation card` asks for it the first time.",
    "federation.listen": "Where the listener accepts peers, e.g. your Tailscale address `100.64.0.2:7650`. Unset: the listener is off (this instance can still send). Runs only in the daemon, after unlock.",
    "federation.listen_any": "Allow a wildcard `listen` address (`0.0.0.0`, `::`), which listens on every interface. Default `false`: a wildcard is refused.",
    "federation.peers.id": "The peer's federation id. Must match the id on its card.",
    "federation.peers.card": "The peer's card (`aivyx-peer-v1:…`), from `aivyx-pa federation card` on the peer.",
    "federation.peers.address": "The peer's `host:port`, e.g. `100.64.0.3:7650`.",
    "federation.peers.verbs": "What the peer may ask this instance for: `chat`, `task`, `search`. Default `[\"chat\"]`.",
    "federation.peers.allowed_scopes": "The most a peer's task may use, e.g. `[\"fs.read\"]`. Empty (the default): this peer's tasks are refused.",
    "federation.peers.ceiling": "The autonomy a peer's task runs at: `manual` (default, every action asks) or `assisted` (irreversible actions ask). Higher levels are refused.",
    "federation.peers.task_timeout_secs": "How long a peer's task may take, approval included. Default 900 (15 minutes).",
    "fs.root": "The directory the file tools may work in. Wins over `[access] root`; setting both to different directories warns at startup.",
    "access.level": "How far the agent reaches: `sandbox` (its own directory), `workspace` (a directory you choose), `home`, `full`, or `custom`.",
    "access.root": "The directory for the `workspace` and `custom` levels (required for those).",
    "access.confirm_destructive": "Ask before irreversible actions (delete, overwrite, destructive shell, outbound messages). Unset — the usual case — means the autonomy level decides: on at every level except `unleashed`. Set it only to override that.",
    "autonomy.level": "The global autonomy level.",
    "autonomy.override.domain": "The area this applies to: the first word of a capability (`fs`, `shell`, `git`, `email`…; `aivyx-pa autonomy show` lists them). An unknown area is an error; `schedules` also works.",
    "autonomy.override.level": "The autonomy level for calls in that area: `manual` asks before every change there; `unleashed` stops deletes and overwrites asking for that area's tools.",
    "autonomy.review_expiry_days": "How many days a step parked for your review (areas at `supervised`) waits before it lapses unreviewed. Default 7; at least 1.",
    "autonomy.auto_approve.scopes": "Reversible capability scopes that may run without asking. Never covers irreversible actions.",
    "workspace.enabled": "Turn the agent's workspace on or off. On by default.",
    "kvcache.store_path": "The KV-cache store directory. When aivyx-coder shares the same llama.cpp server, point both at the same directory.",
    "memory.max_per_topic": "Most entries kept per topic; past it, the least recently read entry is evicted.",
    "memory.retention.topic_glob": "Topics this retention rule applies to (glob, e.g. `project/**`).",
    "git.repos": "Paths to the repositories the git tools may read. Each must exist and contain `.git`.",
    "team.config_path": "Path to a team-config TOML file. Unset means the built-in team.",
    "pack.trusted_publishers": "Base64 Ed25519 public keys of pack publishers you trust.",
    "pack.source": "The config pack this assistant was installed from (`<name>@<version>`). Written by `aivyx-pa pack install`; shown by `aivyx-pa instances list`.",
    "proactive.signal_recall_cluster": "Surface a topic whose memories have proved consistently helpful.",
    "proactive.signal_due_reminder": "Surface a reminder whose time has arrived.",
    "persona_lifecycle.signal_decay": "Retire Persona facets that keep proving unhelpful.",
    "routing.sensitive.tool_prefixes": "Tool-name prefixes that mark a conversation sensitive (it then never escalates to a server you labelled less trusted). The default list covers tools that return your own data.",
    "reminders.check_interval_secs": "Seconds between checks for due reminders. Default 30.",
    "skills.auto_propose.judge_model": "Model that judges candidate proposals. Unset means the agent's own model.",
    "skills.auto_propose.judge_max_tokens": "Most tokens the judge may write. Default 800.",
    "skills.auto_propose.fuzzy_match_threshold": "Similarity (0–1) above which a candidate skill counts as a duplicate of an existing one.",
    "*.heuristic.tool_call_count_min": "A turn qualifies only with at least this many tool calls…",
    "*.heuristic.distinct_tool_id_min": "…and at least this many different tools…",
    "*.heuristic.duration_ms_min": "…and lasting at least this long, in milliseconds.",
    "*.heuristic.require_gate_resolve": "Also require that you approved a gated action during the turn.",
    "persona.auto_propose.failure_outcomes.failed": "Learn from turns that failed.",
    "persona.auto_propose.failure_outcomes.cancelled": "Learn from turns you cancelled.",
    "persona.auto_propose.failure_outcomes.timed_out": "Learn from turns that timed out.",
    "persona.auto_propose.failure_outcomes.escalated": "Learn from turns that escalated to you.",
    "providers.tool_name_auto_correct_threshold": "When the model calls a tool name that doesn't exist, use the closest real tool if the similarity is at least this (0–1).",
    "ollama.num_ctx": "Context window, in tokens.",
    "ollama.num_predict": "Most tokens to generate per reply.",
    "ollama.num_thread": "CPU threads to use.",
    "ollama.mirostat": "Mirostat sampling: 0 off, 1 or 2 on.",
    "ollama.top_k": "Top-k sampling.",
    "ollama.top_p": "Top-p (nucleus) sampling.",
    "ollama.repeat_penalty": "Penalty for repeating tokens.",
    "ollama.repeat_last_n": "How many recent tokens the repeat penalty looks at.",
    "ollama.seed": "Random seed, for repeatable output.",
    "pricing.input": "USD per million input tokens.",
    "pricing.output": "USD per million output tokens.",
    "pricing.cache_read": "USD per million cached input tokens read.",
    "pricing.cache_write": "USD per million input tokens written to the cache.",
    "broker.base_url": "The broker's address.",
    "storage.passphrase": "The store passphrase in plain text. Avoid this outside throwaway setups; it warns at startup.",
    "mcp_server.sandbox.wrapper": "The sandbox program to run the server under (e.g. `bwrap`).",
    "mcp_server.sandbox.args": "Arguments for the sandbox program.",
    "tool_process.command": "The program to run.",
    "tool_process.args": "Arguments for the program.",
    "tool_process.env": "Extra environment variables for the program.",
    "tool_process.sandbox.wrapper": "The sandbox program to run the tool under (e.g. `bwrap`).",
    "tool_process.sandbox.args": "Arguments for the sandbox program.",
    "sandbox.default_backend": "`none` (no default sandbox), `auto` (bubblewrap, else firejail), `bubblewrap` or `firejail`. `aivyx-pa init` writes `auto`.",
    "schedule.team_mission.goal": "Run a team mission with this goal instead of a single prompt.",
    "file_watch.path": "The file or directory to watch.",
    "file_watch.debounce_ms": "Wait this long, in milliseconds, for changes to settle before firing.",
    "*.notify_targets": "Names of `[[notify_target]]` entries to send the result to.",
    "*.notify_when": "When to send it: `always` (default), `on_failed`, or `on_completed_non_empty`.",
    "routing.endpoints.kind": "What kind of server this is.",
    "routing.endpoints.base_url": "The server's URL. Unset uses the kind's usual local address.",
    "routing.endpoints.locality": "`shared` labels a server less trusted (say, a box other people use on your network): a conversation only escalates to it with your consent (`/allow-shared`), and never when it is sensitive. `\"cloud\"` is the old name for `shared` and still works until 3.0. `local` lets a LAN box with a DNS name that isn't local by spelling count as local, and only once a lookup at load confirms every address it resolves to is local. Neither makes a non-local URL usable: aivyx is local-only.",
    "routing.tasks.tier": "The tier this task prefers. Keyed by task name (`chat`, `code_edit`, `plan`, `judge`, `summarize`, `compact`, `classify`, `embed`).",
    "routing.tasks.strengths": "Strengths this task prefers in a model.",
    "sandbox.allow_leaving_process_group": "Allow `setsid`/`setpgid` (job control, some test runners). A process that leaves survives the call.",
    "sandbox.share_system_tmp": "Give confined commands read and write on the shared `/tmp`, including other programs' temp files.",
    "persona_lifecycle.signal_consolidate": "Merge near-duplicate Persona facets.",
    "proactive.signal_ttl_expiry": "Surface a memory about to expire.",
    "skill_defaults.project_dir": "A directory holding one `<skill-name>/SKILL.md` per skill. A wrong layout gives zero skills, not an error.",
    "skill_defaults.user_dir": "A second such directory, e.g. under `~/.config/aivyx-pa/skills`.",
    # Overrides for doc comments written for developers.
    "*.cron": "When it runs, as a cron pattern in your local time: 6 or 7 fields, seconds first (`0 0 9 * * *` = 09:00 daily). A 5-field pattern is rejected.",
    "schedule.cron": "When it runs, as a cron pattern in your local time: 6 or 7 fields, seconds first (`0 0 9 * * *` = 09:00 daily). A 5-field pattern is rejected.",
    "reflection_schedule.cron": "When it runs, as a cron pattern in your local time: 6 or 7 fields, seconds first. A 5-field pattern is rejected.",
    "reflection_schedule.role_override": "Run the reflection as this role instead of the built-in reflection setup.",
    "reflection_schedule.skip_when_idle": "Skip a run when little has happened since the last one. Off by default.",
    "reflection_schedule.min_audit_entries_to_fire": "With `skip_when_idle`, the fewest new audit entries that still count as activity. Default 1.",
    "telegram.chat_id": "Your chat with the bot. When set, only messages from this chat are handled. Unset, any chat can talk to the bot, at the `Untrusted` tier (public memory only).",
    "notify_target.retry_count": "Retries after a transient failure (network error, timeout, or a 5xx reply). Default 0.",
    "proactive.max_per_window": "Most proactive messages per `window_secs`, whatever the signals say. Default 3.",
    "budget.per_mission_usd": "Removed in 2.0 (local-only: every model costs `$0`); refused at load. Use `per_mission_tokens`.",
    "studio.auth_token": "Your own Studio sign-in token. Unset means the automatic one, kept in a `studio-token` file next to the store.",
    "studio.enabled": "Serve the Studio. On by default; `false` wins over `port`.",
    "studio.port": "The Studio's port. Default 7843; each named instance needs its own (`instances create` picks one from 7844).",
    "studio.host": "The address the Studio binds. Unset → `127.0.0.1` (localhost only). Beyond loopback it needs `auth_token`.",
    "studio.allowed_origins": "Extra WS Origin allowlist entries beyond the built-in loopback origins. Empty (default) keeps the localhost-only CSWSH posture.",
    "studio.insecure_no_auth": "Allow the Studio with no token at all — only for binding beyond loopback behind your own authenticating proxy.",
    "*.notify_target": "Deprecated (warns): a single notify target, the older spelling of `notify_targets`. Don't set both.",
    "telegram.token": "The bot token from @BotFather. Prefer the encrypted store (`aivyx-pa connect`) over writing it here.",
    "tool_process.expected_scopes": "Per tool name, the widest scope that tool may declare for itself. Once set, it also acts as an allowlist of tool names for this process.",
    "openai.base_url": "The server's URL. Required for `provider = \"openai\"`, and must be local (this machine or your own network); a URL that isn't local is refused.",
    "embedding.api_key": "API key for the embeddings server. Not needed for a local one.",
    "routing.enabled": "Turn routing on. Off (the default) means every call uses `[agent] model`.",
    "routing.discover": "Ask each endpoint what models it serves at startup. Off means use only `[[routing.models]]`.",
    "routing.models.id": "The model id, as its endpoint names it.",
    "routing.models.endpoint": "Which `[routing.endpoints.<name>]` serves it. Unset means the main provider.",
    "routing.models.tier": "Its size class, for matching tasks to models.",
    "routing.models.strengths": "What it is good at.",
    "routing.models.context_window": "The context window you actually serve it with, in tokens.",
    "routing.escalation.mode": "Whether a call may escalate to a server you labelled `locality = \"shared\"` (less trusted): `never`, `ask` (default) or `auto`.",
    "routing.escalation.on_failure": "After a local failure, escalate the next turn (through the same `mode` gate; sensitive conversations never escalate).",
    "routing.sensitive.channels": "Channels whose conversations count as sensitive, e.g. `[\"telegram\"]`.",
    "sandbox.require_enforcement": "Refuse to run a command when confinement can't be set up. On by default; off fails open.",
    "role.name": "The role's unique name.",
    "role.system_prompt": "The role's system prompt. Unset uses the built-in default prompt.",
    "role.tool_allowlist": "Tools this role may call. Leave it out to allow every tool; an empty list allows none.",
    "role.memory_topic_prefix": "Prefix added to every memory topic while this role is active (e.g. `coder/`), keeping roles' memories apart.",
    "role.capability_scopes": "Capability scopes this role adds to what it inherits from its parent.",
    "role.trust_ceiling": "The highest trust tier this role may run at.",
    "role.parent_role": "The role this one inherits from. Cycles and missing parents are rejected at load time.",
    "memory.profile": "`lite` (smarter recall over existing memory, no model calls), `smart` (adds the wiki and knowledge graph, which cost model calls), or unset for neither.",
    "memory.ttl_secs": "Forget memory entries older than this many seconds. Unset keeps them.",
    "memory.canonicalize_topics": "Normalise topic names so near-identical topics merge. Off by default.",
    "workspace.path": "Where the workspace lives. Default `~/.aivyx-pa/workspace`.",
    "workspace.journaling.enabled": "Let the agent write in its journal on its own after recent activity. On by default.",
    "workspace.journaling.interval_secs": "Seconds between journaling passes. Default 21600 (6 hours).",
    "skills.starter": "Give a fresh agent the built-in starter skills. On by default.",
    "skills.trigger_injection": "Each turn, add the procedure of the best-matching approved skill to the agent's context. On by default; off means the agent must look skills up itself.",
    "skills.auto_propose.heuristic.mode": "`any` (default) — one condition above is enough; `all` — every one must hold.",
    "persona.auto_propose.heuristic.mode": "`any` (default) — one condition above is enough; `all` — every one must hold.",
    "persona.auto_propose.enabled": "Turn proposals on. Defaults on once the section exists.",
    "persona.auto_propose.judge_model": "Model that judges candidate proposals. Unset means the agent's own model.",
    "persona.auto_propose.fuzzy_match_threshold": "Similarity (0–1) above which a candidate skill counts as a duplicate of an existing one.",
    "persona.auto_propose.from_failed_turns": "Also learn from turns that went wrong (see `failure_outcomes`). Off by default.",
    # R6: the advanced learning and recall keys, in plain words.
    "ollama.prompt_strategies": "Per model family (`qwen3`, `gemma4`, `llama3`, …), how tool use is explained to the model: `none`, `structured_injection` or `few_shot_examples`. Unset families use the built-in choice for that family.",
    "embedding.rag_top_k": "Most memories recall may add to a turn. Default 5.",
    "embedding.rag_min_similarity": "Recall leaves out a memory less similar than this (0–1) to what you asked, so unrelated memories don't crowd in.",
    "embedding.recall_window_turns": "How many recent turns (yours included) recall looks at to find relevant memories. Default 1.",
    "embedding.recall_gate_min_chars": "Skip recall for a message shorter than this many characters (\"ok\", \"thanks\"). Default 0 (never skip).",
    "embedding.ann_index": "Use an approximate index to search memory faster when it is large. Off by default.",
    "embedding.ann_rebuild_threshold": "How many new memories are written before the index is rebuilt. Default 100.",
    "embedding.recall_token_budget": "Most tokens recalled memories and Persona facets may add to a turn. Default 0 (no cap beyond `rag_top_k`).",
    "embedding.recall_hybrid": "Find memories by matching words as well as by meaning, and merge the two lists. Off by default; `memory.profile` `lite` and `smart` turn it on.",
    "embedding.recall_lexical_weight": "How much word matching counts in hybrid recall, against meaning. Default 1.0 (equal).",
    "embedding.recall_graph_hops": "Also recall memories that usually come up with the ones found, this many links away. Default 0 (off); 1 with `memory.profile` `lite` or `smart`.",
    "embedding.recall_graph_decay": "How much weaker each further link counts (0–1). Default 0.5 (half per link).",
    "embedding.recall_graph_weight": "How much those linked memories count in recall. Default 1.0.",
    "embedding.recall_wiki_weight": "How much knowledge-wiki pages count in recall. Default 0.0 (off); 1.0 with `memory.profile = \"smart\"`.",
    "embedding.recall_graph_typed_weight": "How much the knowledge graph (topics linked by relations such as depends-on) counts in recall. Default 0.0 (off); 1.0 with `memory.profile = \"smart\"`.",
    "recall_judgment.max_recalls_per_cycle": "Most recalled memories judged per reflection pass. The rest wait for a later pass. Default 30.",
    "correction_judgment.max_corrections_per_cycle": "Most corrections classified per reflection pass. The rest are counted the simpler way for that pass.",
    "correction_signal.attribute_tools": "Count a correction against the tools the corrected turn used, too, not only the memories it recalled.",
    "persona_lifecycle.decay_unhelpful_threshold": "A facet whose topic's helpfulness score is at or below this (a negative number) may be retired before it is old; a topic scoring at least as high the other way keeps its old facet.",
    "persona_lifecycle.decay_min_samples": "Use a topic's helpfulness only after this many observations. Default 3.",
    "persona_lifecycle.decay_pair_below_affinity": "A facet made from two topics that no longer come up together this often may be retired early; a pair that still does keeps its facet.",
    "persona_consolidation.min_affinity": "How often two topics must come up together before a Persona update is proposed from them. Default 1.0, as `recall_cluster.min_affinity`.",
    "persona_consolidation.min_samples": "Observations of the pair needed before a proposal. Default 3.",
    "persona_consolidation.min_topic_helpfulness": "Both topics' helpfulness scores must be at least this. Default 0.0 (neither topic unhelpful).",
    "persona_consolidation.max_proposals_per_cycle": "Most proposals filed per reflection pass. Default 3.",
    "persona_consolidation.enable_supersession": "When a pair of topics has faded and one of them now comes up with a new topic, propose replacing the old facet with a new one, as one decision.",
    "correction_consolidation.min_corrections": "How many recent corrections a topic needs before a Persona update is proposed for it. Default 3.0.",
    "correction_consolidation.min_samples": "Reflection passes that saw the topic before a proposal. A single pass is never enough.",
    "correction_consolidation.max_proposals_per_cycle": "Most proposals filed per reflection pass.",
    "skill_refinement.floor": "A skill whose recent helpfulness score is below this is a candidate for improvement. Default 0.0.",
    "skill_refinement.min_samples": "Reflection passes that scored the skill before it is a candidate. Default 4.",
    "skill_refinement.max_per_cycle": "Most improvement proposals filed per reflection pass. Default 2.",
    "skill_authoring.min_summary_chars": "A wiki topic's summary must be at least this many characters to become a skill. Default 200.",
    "skill_authoring.min_edges": "The topic must have at least this many knowledge-graph links. Default 2.",
    "skill_authoring.max_per_cycle": "Most new skills proposed per reflection pass. Default 1.",
    "tool_relevance.max_keywords": "How many words of your message are used to look up which tools helped before. Default 5.",
    "tool_relevance.min_outcomes_to_show": "Show a tool only after it has been tried this many times for such requests. Default 2.",
    "tool_relevance.top_k_per_section": "Most tools (and skills) shown to the model each turn. Default 5.",
    "recall_cluster.max_siblings": "Most related memories added per turn. They come out of the `rag_top_k` allowance.",
    "recall_cluster.min_affinity": "How often two memories must have come up together for one to bring in the other. Default 1.0.",
}

# ---------------------------------------------------------------------------


def crate_of(path):
    """The `src` directory a source file belongs to."""
    parts = path.parts
    return pathlib.Path(*parts[: len(parts) - 1 - parts[::-1].index("src") + 1]) if "src" in parts else path


DEF = re.compile(
    r"^[ \t]*(?:pub(?:\([a-z]+\))?\s+)?struct\s+(?P<struct>\w+)\s*\{"
    r"|^[ \t]*pub\s+type\s+(?P<alias>\w+)\s*=\s*(?P<target>[^;]+);"
    r"|^[ \t]*pub\s+struct\s+(?P<newtype>\w+)\s*\(\s*pub\s+(?P<inner>[^;]+)\)\s*;"
    r"|^[ \t]*pub\s+enum\s+(?P<enum>\w+)\s*\{",
    re.M,
)


def index_definitions():
    """{name: [(file, kind, payload)]} for every struct, alias, newtype and enum."""
    defs = {}
    for path, text in TEXTS.items():
        for m in DEF.finditer(text):
            if m["struct"]:
                i, depth = m.end(), 1
                while depth and i < len(text):
                    depth += {"{": 1, "}": -1}.get(text[i], 0)
                    i += 1
                entry = (m["struct"], "struct", text[m.end(): i - 1])
            elif m["alias"] or m["newtype"]:
                target = (m["target"] or m["inner"]).strip()
                entry = (m["alias"] or m["newtype"], "alias", re.sub(r"\bBTreeSet<", "Vec<", target))
            else:
                attrs = []
                for line in reversed(text[: m.start()].splitlines()):
                    if not line.strip().startswith(("#[", "///")):
                        break
                    attrs.append(line)
                body = text[m.end(): text.index("\n}", m.end())]
                entry = (m["enum"], "enum", (" ".join(attrs), body))
            defs.setdefault(entry[0], []).append((path, entry[1], entry[2]))
    return defs


DEFS = index_definitions()


def lookup(name: str, kinds, near):
    """The best definition of `name` among `kinds`: `near`'s file, then its crate, then any."""
    found = [d for d in DEFS.get(name.split("::")[-1], []) if d[1] in kinds]
    if not found:
        return None
    if near is not None:
        for test in (lambda p: p == near, lambda p: crate_of(p) == crate_of(near)):
            for d in found:
                if test(d[0]):
                    return d
    return found[0]


def find_struct(name: str, near=None):
    """(fields, file) of `struct <name> { … }`, preferring `near`'s file and crate.

    A `type` alias or a newtype (`struct X(pub BTreeMap<String, T>)`) comes back
    as `({"alias": "<type>"}, file)`."""
    d = lookup(name, ("struct", "alias"), near)
    if d is None:
        return None, None
    path, kind, payload = d
    return (parse_fields(payload) if kind == "struct" else {"alias": payload}), path


def resolve(type_name: str, near):
    """Follow aliases: (final type, file it was found in)."""
    for _ in range(5):
        found, path = find_struct(unwrap(type_name)[1], near)
        if not isinstance(found, dict):
            return type_name, near
        kind, _ = unwrap(type_name)
        inner = found["alias"]
        type_name = {"array": f"Vec<{inner}>", "map": f"BTreeMap<String, {inner}>"}.get(kind, inner)
        near = path
    return type_name, near


def find_enum(name: str, near=None):
    """Serde spellings of `enum <name>`'s variants, or None."""
    d = lookup(name, ("enum",), near)
    if d is None:
        return None
    attrs, body = d[2]
    rule = re.search(r'rename_all\s*=\s*"([^"]+)"', attrs)
    if name == "ProviderKind" and not rule:  # parsed by FromStr, spelled lowercase
        rule = re.match(r"(lowercase)", "lowercase")
    out, rename = [], None
    for line in body.splitlines():
        s = line.strip()
        r = re.search(r'(?<![_a-z])rename\s*=\s*"([^"]+)"', s)
        if s.startswith("#[") and r:
            rename = r.group(1)
        v = re.match(r"^([A-Z][A-Za-z0-9]*)\s*(,|\{|\(|$)", s)
        if v:
            out.append(rename or spell(v.group(1), rule.group(1) if rule else None))
            rename = None
    return out


def spell(variant: str, rule):
    words = re.findall(r"[A-Z][a-z0-9]*", variant)
    if rule == "lowercase":
        return variant.lower()
    if rule == "snake_case":
        return "_".join(w.lower() for w in words)
    if rule == "kebab-case":
        return "-".join(w.lower() for w in words)
    return variant


FIELD = re.compile(r"^    (pub(\([a-z]+\))?\s+)?([a-z_][a-z0-9_]*)\s*:\s*(.+?),?\s*$")


def parse_fields(body: str):
    """Top-level fields of a struct body (4-space indent), with docs and attributes."""
    fields, docs, attrs = [], [], []
    for line in body.splitlines():
        s = line.strip()
        if s.startswith("///"):
            docs.append(s[3:].strip())
            continue
        if s.startswith("#["):
            attrs.append(s)
            continue
        if s.startswith("//") or not s:
            continue
        m = FIELD.match(line)
        if m:
            fields.append({"name": m.group(3), "type": m.group(4).rstrip(","),
                           "docs": docs, "attrs": " ".join(attrs)})
        docs, attrs = [], []
    return fields


def serde_name(field):
    m = re.search(r'(?<![_a-z])rename\s*=\s*"([^"]+)"', field["attrs"])
    return m.group(1) if m else field["name"]


def skipped(field):
    return bool(re.search(r"\bskip\b(?!_)", field["attrs"]))


def flattened(field):
    return "flatten" in field["attrs"]


def unwrap(t: str):
    """('array'|'map'|'single', inner type) for a field type."""
    t = t.strip()
    m = re.fullmatch(r"Option<(.+)>", t)
    if m:
        t = m.group(1).strip()
    m = re.fullmatch(r"(?:Vec|BTreeSet|HashSet)<(.+)>", t)
    if m:
        return "array", m.group(1).strip()
    m = re.fullmatch(r"(?:[\w:]+::)?(?:BTreeMap|HashMap)<\s*String\s*,\s*(.+)>", t)
    if m:
        return "map", m.group(1).strip()
    return "single", t


def short_type(t: str, near=None) -> str:
    kind, inner = unwrap(t)
    base = inner.split("::")[-1]
    names = {"String": "string", "SecretString": "string", "bool": "bool", "PathBuf": "path",
             "f32": "number", "f64": "number", "Value": "any"}
    for n in ("u8", "u16", "u32", "u64", "usize", "i32", "i64"):
        names[n] = "integer"
    if base in names:
        shown = names[base]
    elif unwrap(inner) != ("single", inner):
        shown = short_type(inner, near)
    elif "<" in inner:
        shown = f"`{inner}`"
    else:
        variants = find_enum(base, near)
        shown = " \\| ".join(f"`{v}`" for v in variants) if variants else base
    if kind == "array":
        return f"list of {shown}"
    if kind == "map":
        return f"table of {shown}"
    return shown


PROVENANCE = re.compile(
    r"^(?:(?:Phase|Chapter|Piece|Security-audit|Team-Command|Model routing|Aivyx-Skills|Q\d|A\d+\b"
    r"|Task \d+|[A-Z][a-z]+ §\d+)[^—]{0,80}—\s*)+"
)
CONST_REF = re.compile(r"\[`([A-Z][A-Z0-9_]+)`\]")
# Developer-history asides that mean nothing to an operator.
NOISE = [
    (r"^`\[[a-z_.]+\] [a-z_]+`(?: \(default [^)]*\))?[.:]\s*", ""),
    (r"^(?:[Oo]ptional )?`\[\[?[a-z_.]+\]\]?`(?: (?:table-array|sub-table|nested block|section))?[.:]\s*", ""),
    (r"\s*[,;(—–-]*\s*(?:and is |is |are |stays |which is |keeps it )?byte-\s?identical(?: to)?[^.;)]*\)?", ""),
    (r"\s*\((?:[^()]*\bQ\d+[a-z]?\b[^()]*|[^()]*\bPhase \d+[^()]*|pre-[A-Z][a-z]+[^()]*)\)", ""),
    (r"\s*,?\s*pre-Phase-\d+ behaviou?r", ""),
    (r"\bper Q\d+[a-z]?\b\s*", ""),
    (r"\bQ\d+[a-z]?(?:'s)?\s+", ""),
    (r"(?:^|(?<=[.!?]) )(?:Q-block|Phase \d+(?: Task \d+)?)[^.]*\.", ""),
    (r"\bPhase \d+(?:'s)? ", ""),
    (r"\s*\((?:today's|unchanged|Step \d)[^)]*\)", ""),
    (r"Reuses `Raw\w+`[^.]*\.", ""),
    (r"`None`/absent|`None`|\bAbsent\b", "Unset"),
    (r"\babsent\b", "unset"),
    (r"`Some\(([^)]*)\)`", r"`\1`"),
    (r"Empty `Vec`", "An empty list"),
    (r"`(\S+)` \(`\1`\)", r"`\1`"),
    (r"`Self::([a-z_]+)`", r"`\1`"),
    (r"`Option` because ([^.]*)\.", ""),
    (r"\s{2,}", " "),
]


def const_value(name: str):
    pat = re.compile(r"const\s+" + re.escape(name) + r"\s*:\s*[^=]+=\s*([^;]+);")
    for text in TEXTS.values():
        m = pat.search(text)
        if m and len(m.group(1).strip()) <= 40:
            return m.group(1).strip()
    return None


def clean(text: str) -> str:
    text = PROVENANCE.sub("", text).strip()
    text = CONST_REF.sub(lambda m: f"`{const_value(m.group(1)) or m.group(1)}`", text)
    text = re.sub(r"\[`([^`]+)`\]", r"`\1`", text)
    for pat, rep in NOISE:
        text = re.sub(pat, rep, text)
    text = re.sub(r"\s+([.,;])", r"\1", text).strip(" ,;—")
    if re.match(r"^see `", text, re.I) or text.lower().strip(".") in {"default", "optional", ""}:
        return ""
    # Two sentences are plenty for a table cell; one if they're long.
    parts = [p for p in re.split(r"(?<=[.!?])\s+(?=[A-Z`(*])", text) if p]
    text = " ".join(parts[:2])
    if len(text) > 320:
        text = parts[0]
    text = text[:1].upper() + text[1:]
    return text.replace("|", "\\|")


def first_paragraph(docs):
    out = []
    for d in docs:
        if not d:
            if out:
                break
            continue
        if d.startswith("```"):
            break
        if out and out[-1].endswith("-") and not out[-1].endswith(" -") and d[:1].islower():
            out[-1] += d
        else:
            out.append(d)
    return clean(" ".join(out))


# --- examples/aivyx-pa.toml ------------------------------------------------

HEADER = re.compile(r"^#?\s*\[\[?([a-z0-9_.]+)\]\]?\s*(#.*)?$")
KEYLINE = re.compile(r"^#?\s*([a-z][a-z0-9_]*)\s*=\s*(.*)$")
CONT = re.compile(r"^#\s{2,}#\s?(.*)$")


def split_value(rest: str):
    """('value', 'trailing comment') — a `#` outside quotes starts the comment."""
    in_str, quote = False, ""
    for i, ch in enumerate(rest):
        if ch in "\"'" and (not in_str or ch == quote):
            in_str, quote = (not in_str), ch
        elif ch == "#" and not in_str:
            return rest[:i].strip(), rest[i + 1:].strip()
    return rest.strip(), ""


def example_keys():
    """{(section, key): (example value, comment)} from examples/aivyx-pa.toml."""
    out, section, last = {}, "", None
    for line in EXAMPLE.read_text(encoding="utf-8").splitlines():
        s = line.strip()
        m = HEADER.match(s)
        if m and not KEYLINE.match(s):
            section, last = m.group(1), None
            continue
        c = CONT.match(s)
        if c and last:
            v, com = out[last]
            out[last] = (v, (com + " " + c.group(1).strip()).strip())
            continue
        last = None
        m = KEYLINE.match(s)
        if m and section:
            value, comment = split_value(m.group(2))
            if len(value) > 40 or value.count("[") != value.count("]") or value.count("{") != value.count("}"):
                value = ""
            key = (section, m.group(1))
            if key not in out:
                out[key] = (value, comment)
                last = key
    return out


EXAMPLES = example_keys()

# --- rendering --------------------------------------------------------------

UNDOCUMENTED = []


def twin_docs(struct_name: str, near):
    """Field docs from the resolved struct a `RawX` loads into (X, XConfig, XSettings)."""
    base = struct_name.split("::")[-1]
    if not base.startswith("Raw"):
        return {}
    stem = base[3:]
    for cand in (stem, stem + "Config", stem + "Settings"):
        found, _ = find_struct(cand, near)
        if isinstance(found, list) and found:
            return {f["name"]: f["docs"] for f in found}
    return {}


def plain(header: str) -> str:
    """`[[a.b]]` / `[a.<name>.c]` → `a.b` / `a.c` (the lookup path)."""
    return re.sub(r"\.<[a-z]+>", "", header.strip("[]"))


def meaning_for(path: str, key: str):
    full = f"{path}.{key}"
    if full in MEANINGS:
        return MEANINGS[full]
    parts = full.split(".")
    for i in range(1, len(parts)):
        wild = "*." + ".".join(parts[i:])
        if wild in MEANINGS:
            return MEANINGS[wild]
    return ""


def row(header, key, f, twins, type_name, near):
    path = plain(header)
    value, comment = EXAMPLES.get((path, key), ("", ""))
    meaning = (
        MEANINGS.get(f"{path}.{key}")
        or first_paragraph(f["docs"])
        or first_paragraph(twins.get(f["name"], []))
        or meaning_for(path, key)
        or clean(comment)
    )
    if not meaning:
        UNDOCUMENTED.append(f"{path}.{key}")
    shown = f"`{value}`".replace("|", "\\|") if value else ""
    return f"| `{key}` | {short_type(type_name, near)} | {shown} | {meaning} |"


def is_struct(type_name: str, near) -> bool:
    base = type_name.split("::")[-1]
    if base in PRIMITIVES or not base[:1].isupper() or "<" in base:
        return False
    found, _ = find_struct(base, near)
    return isinstance(found, list) and bool(found)


def collect(struct_name, near):
    """(flat fields, nested tables) for a struct, expanding `#[serde(flatten)]`."""
    fields, here = find_struct(struct_name, near)
    if not isinstance(fields, list):
        return [], []
    twins = twin_docs(struct_name, here)
    flat, nested = [], []
    for f in fields:
        if skipped(f) or f["name"].startswith("legacy"):
            continue
        type_name, where = resolve(f["type"], here)
        kind, inner = unwrap(type_name)
        if flattened(f):
            sub_flat, sub_nested = collect(inner, where)
            flat += sub_flat
            nested += sub_nested
        elif is_struct(inner, where):
            nested.append((kind, serde_name(f), inner, f["docs"], where))
        else:
            flat.append((f, twins, type_name, where))
    return flat, nested


def emit_section(out, header, struct_name, docs, near=None, depth=0, seen=frozenset(), intro=None):
    if struct_name in seen:
        return
    seen = seen | {struct_name}
    flat, nested = collect(struct_name, near)
    out.append(f"\n{'#' * min(3 + depth, 5)} `{header}`\n")
    text = intro or first_paragraph(docs)
    if text:
        out.append(text + "\n")
    if flat:
        out.append("| Key | Type | Example | Meaning |\n|---|---|---|---|")
        out.extend(row(header, serde_name(f), f, twins, t, w) for f, twins, t, w in flat)
    prefix = header.strip("[]")
    # Several sibling sub-tables of one type (one per Persona category, say)
    # are documented once.
    by_type = {}
    for kind, key, inner, d, where in nested:
        by_type.setdefault((kind, inner, where), []).append((key, d))
    for (kind, inner, where), entries in by_type.items():
        if len(entries) > 2 and kind == "single":
            keys = ", ".join(f"`{k}`" for k, _ in entries)
            emit_section(out, f"[{prefix}.<category>]", inner, [], where, depth + 1, seen,
                         intro=f"One sub-table per category: {keys}.")
            continue
        for key, d in entries:
            if kind == "array":
                h = f"[[{prefix}.{key}]]"
            elif kind == "map":
                h = f"[{prefix}.{key}.<name>]"
            else:
                h = f"[{prefix}.{key}]"
            emit_section(out, h, inner, d, where, depth + 1, seen)


PREAMBLE = """# Configuration reference

Every section and key `aivyx-pa.toml` accepts. This page is generated from
the config structs in `crates/aivyx-config` by
`scripts/gen-config-reference.py` — edit the code or the script, not this
page. For a ready-to-copy, commented example, see
[`examples/aivyx-pa.toml`](https://github.com/Aivyx-Agent/aivyx-pa/blob/main/examples/aivyx-pa.toml);
the **Example** column below comes from it.

## How the config is found

The first that exists wins:

1. `$AIVYX_PA_CONFIG_PATH`
2. your instance's config file — `~/.config/aivyx-pa/aivyx-pa.toml` for the
   default instance, `~/.config/aivyx-pa/instances/<name>/aivyx-pa.toml`
   for a named one (see [Files and paths](04-files-and-paths.md))

Every section is optional; a missing section means its defaults. Where a
setting also has an environment variable, the variable wins — see
[Environment variables](05-environment-variables.md).
`aivyx-pa doctor` checks the config and tells you what to fix. A key this
version does not know is reported at startup under "config warnings", once
per key, with the nearest known key if there is one; the file still loads and
the key is ignored.

## Reading the tables

- **Type**: `string`, `integer`, `number`, `bool`, `path`, a list, or the
  allowed words (`` `a` | `b` ``).
- `[[name]]` is an array of tables: repeat the block once per entry.
- `<name>` in a heading is a name you choose (e.g. `[pricing.<name>]` →
  `[pricing."qwen3:14b"]`).
"""


# Hand-maintained, copied verbatim to the end of the page. The
# `reference_lists_every_deprecated_key` test in aivyx-config checks it
# against deprecated_keys.rs, so it can't drift.
POSTAMBLE = """
## Deprecated spellings

These older spellings still load through 1.x, with one warning each at
startup (under "config warnings"). New configs use the new spelling. For a
renamed key, when both spellings are set the new one wins (the warning says
so). `notify_target` is not a rename: it is still read, and setting it
together with `notify_targets` on one trigger is a load error.

| Old spelling | Use instead |
|---|---|
| `agent.conversation_history_turns` | `agent.conversation_history_messages` |
| `aivyx_pa.passphrase` | `storage.passphrase` |
| `confine.allow_leaving_process_group` | `sandbox.allow_leaving_process_group` |
| `confine.allow_unix_sockets` | `sandbox.allow_unix_sockets` |
| `confine.require_enforcement` | `sandbox.require_enforcement` |
| `confine.share_system_tmp` | `sandbox.share_system_tmp` |
| `daemon.web_ui` | `studio.enabled` |
| `daemon.web_ui_allowed_origins` | `studio.allowed_origins` |
| `daemon.web_ui_auth_token` | `studio.auth_token` |
| `daemon.web_ui_host` | `studio.host` |
| `daemon.web_ui_insecure_no_auth` | `studio.insecure_no_auth` |
| `daemon.web_ui_port` | `studio.port` |
| `discord.channel_filter` | `discord.channel_id` |
| `matrix.room_filter` | `matrix.room_id` |
| `slack.channel_filter` | `slack.channel_id` |
| `team.config_path` | `team.roster_path` |
| `telegram.chat_filter` | `telegram.chat_id` |
| `file_watch[].notify_target` | still read; see its row above |
| `schedule[].notify_target` | still read; see its row above |
| `webhook[].notify_target` | still read; see its row above |"""


def main():
    sections = {}
    fields, root_file = find_struct("RawToml")
    for f in fields:
        if not skipped(f) and not f["name"].startswith("legacy"):
            sections[serde_name(f)] = f
    placed = [s for _, names in GROUPS for s in names]
    missing = sorted(set(sections) - set(placed))
    unknown = sorted(set(placed) - set(sections))
    no_intro = sorted(set(sections) - set(INTROS))
    if missing or unknown or no_intro:
        sys.exit(f"update GROUPS/INTROS: unplaced {missing}, unknown {unknown}, no intro {no_intro}")

    out = [PREAMBLE]
    for title, names in GROUPS:
        out.append(f"\n## {title}")
        for key in names:
            type_name, where = resolve(sections[key]["type"], root_file)
            kind, inner = unwrap(type_name)
            h = {"array": f"[[{key}]]", "map": f"[{key}.<name>]"}.get(kind, f"[{key}]")
            emit_section(out, h, inner, sections[key]["docs"], where, intro=INTROS[key])
    out.append(POSTAMBLE)
    if UNDOCUMENTED:
        sys.exit("no meaning for: " + ", ".join(UNDOCUMENTED)
                 + " — add a doc comment or a MEANINGS entry in this script")
    sys.stdout.write("\n".join(out) + "\n")


if __name__ == "__main__":
    main()
