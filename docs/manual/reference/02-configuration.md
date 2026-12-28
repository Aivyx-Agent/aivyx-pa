# Configuration reference

Every section and key `aivyx-pa.toml` accepts. This page is generated from
the config structs in `crates/aivyx-config` by
`aivyx-refdoc` — edit the code or `docs/reference-pages/config.toml`, not this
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


## Models and providers

### `[agent]`

The model the agent uses and how a turn behaves. Pairs with one provider section below. See [Models and routing](../../guide/12-models-and-routing.md).

| Key | Type | Example | Meaning |
|---|---|---|---|
| `model` | string |  | The model id, as the provider names it (e.g. `qwen3:14b`). |
| `system_prompt` | string |  | Extra instructions added to the agent's system prompt. |
| `provider` | `openai` \| `ollama` \| `llamacpp` \| `jan` \| `mistralrs` \| `broker` \| `lemonade` | `"llamacpp"` | Which backend serves the model. |
| `turn_timeout_secs` | integer |  | Per-turn wall-clock deadline override (seconds). Unset → the built-in 120s default. |
| `reasoning_effort` | string |  | How hard the model reasons: `off`, `low`, `medium`, `high` or `max`, which pa maps onto the values your model's chat template accepts (Qwen4-35B-A3B has no `medium`, so `medium` sends `high`), or one of the model's own values. Unset: pa sends nothing and the server's default applies. A value the model doesn't accept stops pa at start-up and lists the valid ones; `aivyx-pa doctor` shows what is sent. Also settable with `AIVYX_PA_REASONING_EFFORT`. Only the OpenAI-compatible providers (`openai`, `llamacpp`, `jan`, `lemonade`, `broker`) send it, not `ollama` or `mistralrs`. A model whose registry entry has no effort setting is sent nothing, and pa says so at start-up and in `doctor`. Applies to the `[agent]` model only: other models that routing sends to the same server get no effort. |
| `model_entry` | string |  | The model registry entry to use when the server's model ID isn't one the registry knows. Models and overrides go in `$XDG_CONFIG_HOME/aivyx/models.toml` (default `~/.config/aivyx/models.toml`, on every platform; in the container image `/root/.aivyx-pa/config/aivyx/models.toml`). |
| `cycle_detection` | bool |  | Small-cycle breaker switch. On by default (since 2.1.3): the loop's repeating-cycle detector catches `A,B,A,B,…` that the consecutive-identical breaker misses. |
| `conversation_history_messages` | integer |  | Conversation-history replay depth in messages (user and assistant lines each count as one). Unset → `8`; `0` disables. |
| `injection_scan_enabled` | bool |  | Global on/off for the active injection scan. Unset → `true` (fail-closed, matching `[sandbox] require_enforcement`'s posture). |
| `injection_scan_exempt` | list of string |  | Tool names exempted from the active injection scan even when `injection_scan_enabled` is `true`. Matched exactly against `Tool::name()`. |
| `role` | string |  | The `[[role]]` to start in when neither `--role` nor `AIVYX_PA_ROLE` picks one. Default `default`. `aivyx-pa init` sets it for templates that have no `default` role. |
| `max_reply_tokens` | integer |  | The most tokens the model may use for one reply (the request's `max_tokens`). Default 4096. The model server's own limit still applies; a server that refuses a larger value reports an error. A reasoning model's thinking counts toward it. |
| `context_window` | integer |  | The model's context window in tokens (at least 2048). Unset: Aivyx PA asks the model server, and uses 16384 until it answers. Set it for a server that doesn't report its size, or to use less of it. Older conversation is dropped when it gets close to full. |

### `[anthropic]`

Unused since 2.0: the Anthropic provider was removed (aivyx is local-only), and `provider = "anthropic"` fails to load. The section is still read so a stored key isn't lost; `aivyx-pa doctor` notes it.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `api_key` | string |  | Unused since 2.0. A stored key is kept, never deleted. |

### `[openai]`

An OpenAI-compatible server on this machine or your own network (llama.cpp, LM Studio, vLLM, Jan, Lemonade…), through `base_url`, which is required and must be local.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `api_key` | string |  | Optional API key, only if your local server wants one. Prefer the encrypted store or `AIVYX_PA_OPENAI_API_KEY`; `AIVYX_PA_OPENAI_API_KEY_FILE` reads it from a file (a container secret) when that is unset. |
| `base_url` | string | `"http://192.168.1.20:8000"` | The server's URL. Required for `provider = "openai"`, and must be local (this machine or your own network); a URL that isn't local is refused. |
| `constrain_tool_calls` | bool |  | Grammar-constrained tool-calling for the llama.cpp-family OpenAI-compat servers (`provider = "llamacpp"` / `"jan"`). Unset → off. |

### `[ollama]`

Generation options passed to Ollama when it is the provider. Unset keys keep Ollama's own defaults. `prompt_strategies` is advanced: not covered by the 1.x compatibility promise.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `num_ctx` | integer |  | Context window, in tokens. |
| `num_predict` | integer |  | Most tokens to generate per reply. |
| `num_thread` | integer |  | CPU threads to use. |
| `mirostat` | integer |  | Mirostat sampling: 0 off, 1 or 2 on. |
| `top_k` | integer |  | Top-k sampling. |
| `top_p` | number |  | Top-p (nucleus) sampling. |
| `repeat_penalty` | number |  | Penalty for repeating tokens. |
| `repeat_last_n` | integer |  | How many recent tokens the repeat penalty looks at. |
| `seed` | integer |  | Random seed, for repeatable output. |
| `prompt_strategies` | table of string |  | Per model family (`qwen3`, `gemma4`, `llama3`, …), how tool use is explained to the model: `none`, `structured_injection` or `few_shot_examples`. Unset families use the built-in choice for that family. |

### `[mistralrs]`

The embedded, in-process mistral.rs engine (`provider = "mistralrs"`) — runs a local GGUF model with no separate server. Build-time feature: only a build with `provider-mistral-rs` has it (release binaries don't), and it is not covered by the 1.x compatibility promise.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `model_path` | path |  | Absolute path to either a directory containing GGUF file(s) or a single GGUF file. Required when `provider = "mistralrs"`. |
| `model_file` | string |  | When `model_path` is a directory, names the specific GGUF file to load. Ignored when `model_path` is a file. |
| `chat_template_path` | path |  | Optional path to a chat-template JSON file. When Unset, mistralrs uses the chat template embedded in the GGUF (which most modern quantizations ship). |
| `max_seq_len` | integer |  | Optional maximum sequence length. When Unset, defers to the model's declared `max_seq_len`. |
| `constrain_tool_calls` | bool |  | Grammar-constrained tool-calling. When `true`, the in-process engine constrains decoding to a JSON-Schema grammar (`aivyx_llm::tool_grammar`) so a small GGUF model emits a valid, real-named tool call (or the `respond` text escape) *by construction* instead of hallucinating tool names or malformed arguments. |

### `[broker]`

Share one local GPU server fairly with other processes (such as aivyx-coder) through `aivyx-broker`.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `base_url` | string |  | The broker's address. |

### `[kvcache]`

Where saved KV-cache slots live when a local llama.cpp server is the backend.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `store_path` | path |  | The KV-cache store directory. When aivyx-coder shares the same llama.cpp server, point both at the same directory. |

### `[providers]`

Provider-independent model settings. Advanced: not covered by the 1.x compatibility promise.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `tool_name_auto_correct_threshold` | number |  | When the model calls a tool name that doesn't exist, use the closest real tool if the similarity is at least this (0–1). |

### `[routing]`

Per-call model routing: send each task to the best-suited model you have, escalate when needed, never send sensitive conversations to a less-trusted server. Off by default. See [Models and routing](../../guide/12-models-and-routing.md).

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool | `true` | Turn routing on. Off (the default) means every call uses `[agent] model`. |
| `discover` | bool | `true` | Ask each endpoint what models it serves at startup. Off means use only `[[routing.models]]`. |
| `vram_bytes` | integer | `25769803776` | Host GPU memory in bytes, for residency scoring when no `aivyx-broker` reports it. Unset: no won't-fit term without a broker. |

#### `[routing.endpoints.<name>]`

| Key | Type | Example | Meaning |
|---|---|---|---|
| `kind` | `ollama` \| `llama_router` \| `openai_compat` \| `lemonade` |  | What kind of server this is. |
| `base_url` | string |  | The server's URL. Unset uses the kind's usual local address. |
| `locality` | `local` \| `shared` |  | `shared` labels a server less trusted (say, a box other people use on your network): a conversation only escalates to it with your consent (`/allow-shared`), and never when it is sensitive. `"cloud"` is the old name for `shared` and still works until 3.0. `local` lets a LAN box with a DNS name that isn't local by spelling count as local, and only once a lookup at load confirms every address it resolves to is local. Neither makes a non-local URL usable: aivyx is local-only. |

#### `[[routing.models]]`

| Key | Type | Example | Meaning |
|---|---|---|---|
| `id` | string | `"qwen3:8b"` | The model id, as its endpoint names it. |
| `endpoint` | string | `"gpu-box"` | Which `[routing.endpoints.<name>]` serves it. Unset means the main provider. |
| `locality` | `local` \| `shared` |  | `shared` marks this model shared even on a local endpoint. `local` never makes a model on a shared endpoint local (it is ignored, and `RoutingConfig::validate` reports it). |
| `tier` | `small` \| `medium` \| `large` | `"medium"` | Its size class, for matching tasks to models. |
| `strengths` | list of `code` \| `reasoning` \| `chat` \| `summarize` | `["chat"]` | What it is good at. |
| `priority` | integer | `10` | Operator tie-break; higher wins. Unset = 0 (or an earlier entry's). |
| `capabilities` | list of `completion` \| `tools` \| `vision` \| `thinking` \| `audio` \| `embedding` | `["completion", "tools"]` | Added to what discovery found. |
| `capabilities_deny` | list of `completion` \| `tools` \| `vision` \| `thinking` \| `audio` \| `embedding` | `["vision"]` | Removed from what discovery found (e.g. unreliable tool calling). |
| `context_window` | integer | `32768` | The context window you actually serve it with, in tokens. |

#### `[routing.tasks.<name>]`

| Key | Type | Example | Meaning |
|---|---|---|---|
| `tier` | `small` \| `medium` \| `large` |  | The tier this task prefers. Keyed by task name (`chat`, `code_edit`, `plan`, `judge`, `summarize`, `compact`, `classify`, `embed`). |
| `strengths` | list of `code` \| `reasoning` \| `chat` \| `summarize` |  | Strengths this task prefers in a model. |

#### `[routing.escalation]`

| Key | Type | Example | Meaning |
|---|---|---|---|
| `mode` | `never` \| `ask` \| `auto` | `"ask"` | Whether a call may escalate to a server you labelled `locality = "shared"` (less trusted): `never`, `ask` (default) or `auto`. |
| `no_local_candidate` | bool | `true` | Escalate when no local candidate can serve the call. |
| `tiers` | list of string | `[]` | `TaskKind` names (`[routing.tasks]` keys, e.g. `"plan"`) that always prefer a shared endpoint. |
| `on_failure` | bool |  | After a local failure, escalate the next turn (through the same `mode` gate; sensitive conversations never escalate). |

#### `[routing.sensitive]`

| Key | Type | Example | Meaning |
|---|---|---|---|
| `tool_prefixes` | list of string |  | Tool-name prefixes that mark a conversation sensitive (it then never escalates to a server you labelled less trusted). The default list covers tools that return your own data. |
| `channels` | list of string | `[]` | Channels whose conversations count as sensitive, e.g. `["telegram"]`. |

#### `[routing.classifier]`

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool | `false` | Turn this on or off. |
| `timeout_ms` | integer | `2000` | Bounds the whole classifier call, planning and stream included. |

### `[embedding]`

Semantic memory search: the embeddings server, and how recall picks memories for each turn. The `rag_*`, `recall_*` and `ann_*` keys are advanced: not covered by the 1.x compatibility promise. `[memory] profile` sets them for you.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `base_url` | string | `"http://localhost:11434"` | Embeddings API base URL (required, local). The provider POSTs to `{base_url}/v1/embeddings`. |
| `model` | string | `"nomic-embed-text"` | Embedding model id (required; no default since 2.0). |
| `api_key` | string |  | API key for the embeddings server. Not needed for a local one. |
| `dimensions` | integer | `768` | Expected vector dimensionality of the model (required; no default since 2.0 — e.g. 768 for nomic-embed-text). The vector store uses this to detect a model swap: stored vectors with a different length are treated as unembedded and lazily re-embedded. |
| `rag_top_k` | integer | `5` | Most memories recall may add to a turn. Default 5. |
| `rag_min_similarity` | number | `0.20` | Recall leaves out a memory less similar than this (0–1) to what you asked, so unrelated memories don't crowd in. |
| `recall_window_turns` | integer | `1` | How many recent turns (yours included) recall looks at to find relevant memories. Default 1. |
| `recall_gate_min_chars` | integer | `0` | Skip recall for a message shorter than this many characters ("ok", "thanks"). Default 0 (never skip). |
| `ann_index` | bool | `false` | Use an approximate index to search memory faster when it is large. Off by default. |
| `ann_rebuild_threshold` | integer | `100` | How many new memories are written before the index is rebuilt. Default 100. |
| `recall_token_budget` | integer | `0` | Most tokens recalled memories and Persona facets may add to a turn. Default 0 (no cap beyond `rag_top_k`). |
| `recall_hybrid` | bool | `false` | Find memories by matching words as well as by meaning, and merge the two lists. Off by default; `memory.profile` `lite` and `smart` turn it on. |
| `recall_lexical_weight` | number | `1.0` | How much word matching counts in hybrid recall, against meaning. Default 1.0 (equal). |
| `recall_graph_hops` | integer | `0` | Also recall memories that usually come up with the ones found, this many links away. Default 0 (off); 1 with `memory.profile` `lite` or `smart`. |
| `recall_graph_decay` | number | `0.5` | How much weaker each further link counts (0–1). Default 0.5 (half per link). |
| `recall_graph_weight` | number | `1.0` | How much those linked memories count in recall. Default 1.0. |
| `recall_wiki_weight` | number | `0.0` | How much knowledge-wiki pages count in recall. Default 0.0 (off); 1.0 with `memory.profile = "smart"`. |
| `recall_graph_typed_weight` | number | `0.0` | How much the knowledge graph (topics linked by relations such as depends-on) counts in recall. Default 0.0 (off); 1.0 with `memory.profile = "smart"`. |

## Reach and safety

### `[fs]`

The directory the file tools work in. Usually set through `[access]` instead — see [Access and settings](../../guide/08-access-and-settings.md).

| Key | Type | Example | Meaning |
|---|---|---|---|
| `root` | path |  | The directory the file tools may work in. Wins over `[access] root`; setting both to different directories warns at startup. |

### `[access]`

How far the agent can reach on your machine and network: the access level, plus the guards for secrets and private network addresses. See [Access and settings](../../guide/08-access-and-settings.md).

| Key | Type | Example | Meaning |
|---|---|---|---|
| `level` | `sandbox` \| `workspace` \| `home` \| `full` \| `custom` |  | How far the agent reaches: `sandbox` (its own directory), `workspace` (a directory you choose), `home`, `full`, or `custom`. |
| `root` | path |  | The directory for the `workspace` and `custom` levels (required for those). |
| `confirm_destructive` | bool |  | Ask before irreversible actions (delete, overwrite, destructive shell, outbound messages). Unset — the usual case — means the autonomy level decides: on at every level except `unleashed`. Set it only to override that. |
| `guard_sensitive_paths` | bool |  | Master switch for the sensitive-path read guard. Unset ⇒ on (privacy-by-default). |
| `allow_sensitive_paths` | list of string |  | Paths the operator allows the agent to read despite the built-in secret set (e.g. a project's own `.env`). `~` is expanded. |
| `allow_private_egress` | bool |  | Allow the network tools to reach loopback / private / link-local addresses. Unset ⇒ false (SSRF guard on). |
| `allow_egress_hosts` | list of string |  | When non-empty, the network tools may ONLY reach these hosts (exact or dot-suffix subdomain). Empty ⇒ any public host. |

### `[autonomy]`

How much the agent may do without asking you, with per-domain exceptions. See [Autonomy and routines](../../guide/15-autonomy-and-routines.md).

| Key | Type | Example | Meaning |
|---|---|---|---|
| `level` | `manual` \| `assisted` \| `supervised` \| `autonomous` \| `unleashed` |  | The global autonomy level. |
| `review_expiry_days` | integer |  | How many days a step parked for your review (areas at `supervised`) waits before it lapses unreviewed. Default 7; at least 1. |

#### `[[autonomy.override]]`

| Key | Type | Example | Meaning |
|---|---|---|---|
| `domain` | string |  | The area this applies to: the first word of a capability (`fs`, `shell`, `git`, `email`…; `aivyx-pa autonomy show` lists them). An unknown area is an error; `schedules` also works. |
| `level` | `manual` \| `assisted` \| `supervised` \| `autonomous` \| `unleashed` |  | The autonomy level for calls in that area: `manual` asks before every change there; `unleashed` stops deletes and overwrites asking for that area's tools. |

#### `[autonomy.auto_approve]`

| Key | Type | Example | Meaning |
|---|---|---|---|
| `scopes` | list of string |  | Reversible capability scopes that may run without asking. Never covers irreversible actions. |

### `[sandbox]`

OS-level process confinement (Landlock + seccomp) for the commands the agent runs, and the default sandbox wrapped around tool processes that don't declare their own.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `default_backend` | string |  | `none` (no default sandbox), `auto` (bubblewrap, else firejail), `bubblewrap` or `firejail`. `aivyx-pa init` writes `auto`. |
| `require_enforcement` | bool | `true` | Refuse to run a command when confinement can't be set up. On by default; off fails open. |
| `allow_unix_sockets` | bool | `false` | Let confined commands reach local daemons (Unix sockets). Any daemon that runs commands (D-Bus, docker) is then a way out of the sandbox, and so is pa's own daemon socket: the model could then approve field notes and change secrets as the operator (`docs/THREAT_MODEL.md` §5.11). |
| `allow_leaving_process_group` | bool | `false` | Allow `setsid`/`setpgid` (job control, some test runners). A process that leaves survives the call. |
| `share_system_tmp` | bool | `false` | Give confined commands read and write on the shared `/tmp`, including other programs' temp files. |

### `[git]`

The repositories the `git.*` tools may read. Empty means the git tools are not offered.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `repos` | list of string |  | Paths to the repositories the git tools may read. Each must exist and contain `.git`. |

### `[storage]`

Where the encrypted store lives, and its passphrase. Prefer the OS keyring (`aivyx-pa keyring set`) or `AIVYX_PA_PASSPHRASE` over writing the passphrase here.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `path` | path |  | Absolute path to the redb file. The parent directory must exist; `open` will not create parents. |
| `passphrase` | string |  | The store passphrase in plain text. Avoid this outside throwaway setups; it warns at startup. |

## Identity and roles

### `[profile]`

Who you are and how you like to work — the agent reads this every turn. See [Create your agent](../../guide/03-create-your-agent.md).

| Key | Type | Example | Meaning |
|---|---|---|---|
| `assistant_name` | string |  | What the operator calls this specific assistant. Distinct from the product name (*Aivyx*) and from role names. |
| `operator_profile` | string |  | Short description of who the operator is — role, expertise level, primary work context. Drives domain-specific language and assumed background knowledge in the assistant's responses. |
| `communication_style` | string |  | Operator preferences on verbosity, formality, citation frequency, source referencing, list-vs-prose, etc. Free text — the wizard offers presets but the TOML is unstructured. |
| `primary_use_cases` | list of string |  | The 1–3 use-case archetypes the assistant is being shaped around (e.g. *"Rust systems programming"*, *"personal-finance analysis"*). |
| `behavioral_preferences` | list of string |  | Non-capability defaults that flavor the agent's judgment (e.g. *"prefer integration tests over mocks"*, *"always cite sources when summarizing"*). |
| `behavioral_constraints` | list of string |  | Non-capability guardrails the agent should respect across every role (e.g. *"never autonomously commit code"*, *"always confirm destructive shell commands"*). |

### `[persona_seed]`

Facets the agent's Persona starts with on first launch.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `learned_context` | list of string |  | Seed `learned_context` facets — facts about the operator/domain the agent should start with. |
| `communication_adaptations` | list of string |  | Seed `communication_adaptations` — voice refinements beyond the Profile's declared `communication_style`. |
| `character_traits` | list of string |  | Seed `character_traits` — emergent voice properties to start with. |
| `relationship_milestones` | list of string |  | Seed `relationship_milestones` — continuity anchors ("genesis: first launch"). |

#### `[[persona_seed.skill]]`

| Key | Type | Example | Meaning |
|---|---|---|---|
| `name` | string |  | Stable kebab-case identifier (`rust-review`). |
| `trigger` | string |  | When the skill applies — the trigger the agent reads each turn. |
| `procedure` | string |  | The skill body — instructions / a tool sequence / an example. |

### `[[role]]`

Roles: named bundles of model, prompt and capabilities you can switch between (`--role`). With no `[[role]]` blocks, a single `default` role is made from `[agent]`.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `name` | string | `"default"` | The role's unique name. |
| `system_prompt` | string |  | The role's system prompt. Unset uses the built-in default prompt. |
| `tool_allowlist` | list of string |  | Tools this role may call. Leave it out to allow every tool; an empty list allows none. |
| `memory_topic_prefix` | string | `"coder/"` | Prefix added to every memory topic while this role is active (e.g. `coder/`), keeping roles' memories apart. |
| `capability_scopes` | list of string |  | Capability scopes this role adds to what it inherits from its parent. |
| `trust_ceiling` | `Untrusted` \| `SemiTrusted` \| `Trusted` \| `Kernel` | `"Trusted"` | The highest trust tier this role may run at. |
| `parent_role` | string | `"default"` | The role this one inherits from. Cycles and missing parents are rejected at load time. |

### `[team]`

A custom team for multi-agent missions. See [Teams](../../guide/07-teams.md).

| Key | Type | Example | Meaning |
|---|---|---|---|
| `roster_path` | string | `"team.toml"` | The team file to run instead of the built-in Nonagon. Unset means the built-in team. |

### `[pack]`

Publisher keys you trust for `aivyx-pa pack install`, on top of the built-in Aivyx key.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `trusted_publishers` | list of string |  | Base64 Ed25519 public keys of pack publishers you trust. |
| `source` | string |  | The config pack this assistant was installed from (`<name>@<version>`). Written by `aivyx-pa pack install`; shown by `aivyx-pa instances list`. |

## Memory and learning

### `[memory]`

Long-term memory: the profile, size caps and retention. See [Memory](../../guide/05-memory.md).

| Key | Type | Example | Meaning |
|---|---|---|---|
| `max_per_topic` | integer | `200` | Most entries kept per topic; past it, the least recently read entry is evicted. |
| `ttl_secs` | integer | `7776000` | Forget memory entries older than this many seconds. Unset keeps them. |
| `canonicalize_topics` | bool | `true` | Normalise topic names so near-identical topics merge. Off by default. |
| `profile` | string | `"smart"` | `lite` (smarter recall over existing memory, no model calls), `smart` (adds the wiki and knowledge graph, which cost model calls), or unset for neither. |

#### `[[memory.retention]]`

Each entry is a per-topic-glob retention rule (forever or N days). The loader compiles + validates each pattern and builds the `memory_retention: Vec<MemoryRetentionRule>` on the public type.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `topic_glob` | string | `"project/**"` | Topics this retention rule applies to (glob, e.g. `project/**`). |
| `retention` | string | `"forever"` | String discriminator. Today only `"forever"` is recognized; future variants land here. |
| `retention_days` | integer | `30` | Numeric retention period in days. Mutually exclusive with `retention`. |

### `[workspace]`

The agent's own workspace — a directory for its notes, plans and journal, separate from your files.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool | `true` | Turn the agent's workspace on or off. On by default. |
| `path` | path | `"~/.aivyx-pa/workspace"` | Where the workspace lives. Default `~/.aivyx-pa/workspace`. |

#### `[workspace.journaling]`

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool | `true` | Let the agent write in its journal on its own after recent activity. On by default. |
| `interval_secs` | integer | `21600` | Seconds between journaling passes. Default 21600 (6 hours). |

### `[recall_cluster]`

Recall memories that usually come up together. Off by default. Advanced: not covered by the 1.x compatibility promise, except `enabled`.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool | `true` | Master switch. Default `false`; even with the section present and a populated ledger, recall is unchanged until this is `true`. |
| `max_siblings` | integer | `3` | Most related memories added per turn. They come out of the `rag_top_k` allowance. |
| `min_affinity` | number | `1.0` | How often two memories must have come up together for one to bring in the other. Default 1.0. |

### `[wiki]`

Background synthesis of a knowledge wiki from memory. Off by default. Advanced: not covered by the 1.x compatibility promise, except `enabled`.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool | `true` | Master switch. Default `false` — no synthesis, no sweep. |
| `max_pages_per_sweep` | integer | `20` | Max pages (re)generated per sweep, bounding LLM calls per pass. |
| `interval_secs` | integer | `3600` | Seconds between sweeps. |

### `[graph]`

Background extraction of a typed knowledge graph from memory. Off by default. Advanced: not covered by the 1.x compatibility promise, except `enabled`.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool | `true` | Master switch. Default `false` — no extraction, no sweep. |
| `max_topics_per_sweep` | integer | `20` | Max topics (re)extracted per sweep, bounding LLM calls per pass. |
| `interval_secs` | integer | `3600` | Seconds between sweeps. |
| `vocabulary` | table of list of string |  | Canonical relation → extra synonym phrases. |

### `[recall_judgment]`

Let a model judge, during reflection, whether each recalled memory actually helped. Off by default; costs model calls. Advanced: not covered by the 1.x compatibility promise, except `enabled`.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool | `true` | Master switch. Default `false`. |
| `max_recalls_per_cycle` | integer | `30` | Most recalled memories judged per reflection pass. The rest wait for a later pass. Default 30. |

### `[recall_feedback]`

Use the model's judgments (above) instead of the built-in heuristic when scoring recall. Advanced: not covered by the 1.x compatibility promise, except `enabled`.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `use_judgment_signal` | bool | `true` | Master switch. Default `false`. |

### `[correction_judgment]`

Let a model classify your corrections during reflection. Off by default; costs model calls. Advanced: not covered by the 1.x compatibility promise, except `enabled`.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool |  | Master switch. Default `false`. |
| `max_corrections_per_cycle` | integer |  | Most corrections classified per reflection pass. The rest are counted the simpler way for that pass. |

### `[correction_signal]`

Also attribute your corrections to the tools the corrected turn used. Advanced: not covered by the 1.x compatibility promise, except `enabled`.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `attribute_tools` | bool |  | Count a correction against the tools the corrected turn used, too, not only the memories it recalled. |

### `[persona_lifecycle]`

Merge near-duplicate Persona facets and retire unhelpful ones over time. Advanced: not covered by the 1.x compatibility promise, except `enabled`.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool | `true` | Master switch. Default `false`; even with the section present the pass is a no-op until this is `true`. |
| `consolidation_similarity` | number | `0.92` | Cosine threshold above which two facets in the same soft list are treated as near-duplicates and a merge is proposed. In `(0.0, 1.0]`; high by design. |
| `decay_max_age_secs` | integer | `7776000` | A soft-list facet whose originating delta is older than this many seconds, with no later reinforcing delta in its category, is proposed for decay. |
| `min_soft_facets` | integer | `6` | Never act on a soft list with fewer than this many facets — a small Soul has nothing worth pruning. |
| `decay_unhelpful_threshold` | number | `-2.0` | A facet whose topic's helpfulness score is at or below this (a negative number) may be retired before it is old; a topic scoring at least as high the other way keeps its old facet. |
| `decay_min_samples` | integer | `3` | Use a topic's helpfulness only after this many observations. Default 3. |
| `decay_pair_below_affinity` | number | `1.0` | A facet made from two topics that no longer come up together this often may be retired early; a pair that still does keeps its facet. |
| `signal_consolidate` | bool | `true` | Merge near-duplicate Persona facets. |
| `signal_decay` | bool | `true` | Retire Persona facets that keep proving unhelpful. |

### `[persona_consolidation]`

Propose Persona updates from patterns in what you recall together. Advanced: not covered by the 1.x compatibility promise, except `enabled`.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool | `true` | Master switch. Default `false`; even with the section present and ledgers populated, no consolidation proposals are filed until this is `true`. |
| `min_affinity` | number | `1.0` | How often two topics must come up together before a Persona update is proposed from them. Default 1.0, as `recall_cluster.min_affinity`. |
| `min_samples` | integer | `3` | Observations of the pair needed before a proposal. Default 3. |
| `min_topic_helpfulness` | number | `0.0` | Both topics' helpfulness scores must be at least this. Default 0.0 (neither topic unhelpful). |
| `max_proposals_per_cycle` | integer | `3` | Most proposals filed per reflection pass. Default 3. |
| `enable_supersession` | bool | `true` | When a pair of topics has faded and one of them now comes up with a new topic, propose replacing the old facet with a new one, as one decision. |

### `[correction_consolidation]`

Propose Persona updates from topics you keep correcting. Advanced: not covered by the 1.x compatibility promise, except `enabled`.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool |  | Master switch. Default `false`; even with the section present and the ledger populated, no correction proposals are filed until this is `true`. |
| `min_corrections` | number |  | How many recent corrections a topic needs before a Persona update is proposed for it. Default 3.0. |
| `min_samples` | integer |  | Reflection passes that saw the topic before a proposal. A single pass is never enough. |
| `max_proposals_per_cycle` | integer |  | Most proposals filed per reflection pass. |

### `[skills]`

In aivyx-coder, `[skills]` is the shared `SKILL.md` library, which is `[skill_defaults]` here. Have the agent propose new skills from turns that went well. Proposals wait for your approval. See [Skills and persona](../../guide/06-skills-and-persona.md). `[skills.auto_propose]` is advanced: not covered by the 1.x compatibility promise, except `enabled`.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `starter` | bool |  | Give a fresh agent the built-in starter skills. On by default. |
| `trigger_injection` | bool |  | Each turn, add the procedure of the best-matching approved skill to the agent's context. On by default; off means the agent must look skills up itself. |

#### `[skills.auto_propose]`

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool |  | Turn this on or off. |
| `judge_model` | string |  | Model that judges candidate proposals. Unset means the agent's own model. |
| `judge_max_tokens` | integer |  | Most tokens the judge may write. Default 800. |
| `auto_accept_confidence_threshold` | number |  | Apply a proposal without asking when the judge's confidence is at least this (0–1). |
| `fuzzy_match_threshold` | number |  | Similarity (0–1) above which a candidate skill counts as a duplicate of an existing one. |

##### `[skills.auto_propose.heuristic]`

| Key | Type | Example | Meaning |
|---|---|---|---|
| `tool_call_count_min` | integer |  | A turn qualifies only with at least this many tool calls… |
| `distinct_tool_id_min` | integer |  | …and at least this many different tools… |
| `duration_ms_min` | integer |  | …and lasting at least this long, in milliseconds. |
| `require_gate_resolve` | bool |  | Also require that you approved a gated action during the turn. |
| `mode` | string |  | `any` (default) — one condition above is enough; `all` — every one must hold. |

### `[persona]`

In aivyx-coder, `[persona]` only lets the model propose additions to `AGENTS.md`; here it governs the learned Persona. Have the agent propose Persona and Profile updates, per category. Proposals wait for your approval. `[persona.auto_propose]` is advanced: not covered by the 1.x compatibility promise, except the `enabled` switches.


#### `[persona.auto_propose]`

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool |  | Turn proposals on. Defaults on once the section exists. |
| `judge_model` | string |  | Model that judges candidate proposals. Unset means the agent's own model. |
| `judge_max_tokens` | integer |  | Max tokens the judge may emit. Default 800. |
| `fuzzy_match_threshold` | number |  | Similarity (0–1) above which a candidate skill counts as a duplicate of an existing one. |
| `from_failed_turns` | bool |  | Also learn from turns that went wrong (see `failure_outcomes`). Off by default. |

##### `[persona.auto_propose.heuristic]`

| Key | Type | Example | Meaning |
|---|---|---|---|
| `tool_call_count_min` | integer |  | A turn qualifies only with at least this many tool calls… |
| `distinct_tool_id_min` | integer |  | …and at least this many different tools… |
| `duration_ms_min` | integer |  | …and lasting at least this long, in milliseconds. |
| `require_gate_resolve` | bool |  | Also require that you approved a gated action during the turn. |
| `mode` | string |  | `any` (default) — one condition above is enough; `all` — every one must hold. |

##### `[persona.auto_propose.failure_outcomes]`

| Key | Type | Example | Meaning |
|---|---|---|---|
| `failed` | bool |  | Learn from turns that failed. |
| `cancelled` | bool |  | Learn from turns you cancelled. |
| `timed_out` | bool |  | Learn from turns that timed out. |
| `escalated` | bool |  | Learn from turns that escalated to you. |

##### `[persona.auto_propose.<category>]`

One sub-table per category: `assistant_name`, `operator_profile`, `communication_style`, `primary_use_cases`, `behavioral_preferences`, `behavioral_constraints`, `learned_context`, `communication_adaptations`, `character_traits`, `relationship_milestones`, `learned_skill`, `profile_hint`, `role_definition_suggestion`.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool |  | Turn proposals on. Defaults on once the section exists. |
| `auto_accept_confidence_threshold` | number |  | Apply a proposal without asking when the judge's confidence is at least this (0–1). |

### `[skill_refinement]`

Propose improvements to skills that keep underperforming. Advanced: not covered by the 1.x compatibility promise, except `enabled`.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool | `true` | Master switch. Default `false`. |
| `floor` | number | `0.0` | A skill whose recent helpfulness score is below this is a candidate for improvement. Default 0.0. |
| `min_samples` | integer | `4` | Reflection passes that scored the skill before it is a candidate. Default 4. |
| `max_per_cycle` | integer | `2` | Most improvement proposals filed per reflection pass. Default 2. |

### `[skill_authoring]`

Propose new skills from well-developed wiki topics. Advanced: not covered by the 1.x compatibility promise, except `enabled`.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool | `true` | Master switch. Default `false`. |
| `min_summary_chars` | integer | `200` | A wiki topic's summary must be at least this many characters to become a skill. Default 200. |
| `min_edges` | integer | `2` | The topic must have at least this many knowledge-graph links. Default 2. |
| `max_per_cycle` | integer | `1` | Most new skills proposed per reflection pass. Default 1. |

### `[skill_defaults]`

Extra directories of `SKILL.md` capability packages, alongside the bundled defaults. aivyx-coder spells this section `[skills]`.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `project_dir` | string | `"/path/to/repo/.aivyx/skills"` | A directory holding one `<skill-name>/SKILL.md` per skill. A wrong layout gives zero skills, not an error. |
| `user_dir` | string | `"/home/you/.config/aivyx-pa/skills"` | A second such directory, e.g. under `~/.config/aivyx-pa/skills`. |

### `[tool_relevance]`

Track which tools and skills help for which kinds of request, and tell the model each turn. Advanced: not covered by the 1.x compatibility promise, except `enabled`.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool |  | Master switch. Default `false`. |
| `max_keywords` | integer |  | How many words of your message are used to look up which tools helped before. Default 5. |
| `min_outcomes_to_show` | integer |  | Show a tool only after it has been tried this many times for such requests. Default 2. |
| `top_k_per_section` | integer |  | Most tools (and skills) shown to the model each turn. Default 5. |

### `[[reflection_schedule]]`

When the agent reflects on recent turns — the pass that feeds the learning features above.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `name` | string | `"nightly-reflection"` | Operator-chosen name, unique across reflection schedules and across regular `[[schedule]]` entries. |
| `cron` | string | `"0 0 23 * * *"` | When it runs, as a cron pattern in your local time: 6 or 7 fields, seconds first. A 5-field pattern is rejected. |
| `lookback_window_secs` | integer | `86400` | How far back to look when summarizing turn outcomes for the reflection prompt. Minimum 60 seconds, maximum 30 days. |
| `role_override` | string |  | Run the reflection as this role instead of the built-in reflection setup. |
| `enabled` | bool |  | `true` when the entry is active; `false` keeps the entry in the config but skips scheduler registration. |
| `skip_when_idle` | bool | `true` | Skip a run when little has happened since the last one. Off by default. |
| `min_audit_entries_to_fire` | integer | `100` | With `skip_when_idle`, the fewest new audit entries that still count as activity. Default 1. |

## Chat apps and voice

### `[telegram]`

The Telegram bot channel. See [Chat apps and accounts](../../guide/13-chat-apps-and-accounts.md).

| Key | Type | Example | Meaning |
|---|---|---|---|
| `token` | string |  | The bot token from @BotFather. Prefer the encrypted store (`aivyx-pa connect`) over writing it here. |
| `chat_id` | integer |  | Your chat with the bot. When set, only messages from this chat are handled. Unset, any chat can talk to the bot, at the `Untrusted` tier (public memory only). |
| `team_run_channel` | bool |  | Operator opt-in for `/team run <goal>` from this channel. Unset/false: the command is recognized but always replies with a capability-denial message, both client-side (fail-fast UX) and server-side (the real enforcement). |
| `team_trigger_rate_limit` | integer |  | Max `/team run` confirmations accepted per rolling hour from this channel (client-side enforced). Unset = unlimited. |
| `team_command_allowed_senders` | list of integer |  | The Telegram user ids allowed to issue any `/team...` command (status/approve/ reject/pause/resume/abort/run), and to resolve a mission gate with a bare `/approve` or `/reject`, from this channel. |

### `[discord]`

The Discord bot channel. See [Chat apps and accounts](../../guide/13-chat-apps-and-accounts.md).

| Key | Type | Example | Meaning |
|---|---|---|---|
| `token` | string | `"your_bot_token_here"` | Bot token (Bot API token from the Discord developer portal; lands in the `Authorization: Bot <token>` header for REST and in the `Identify` payload for Gateway). |
| `application_id` | integer |  | Optional application_id. Reserved for future slash-command registration. |
| `channel_id` | integer |  | The one Discord channel (its snowflake id) the bot treats as yours. Unset = no channel allowlisted: every sender is untrusted. |
| `team_run_channel` | bool |  | Operator opt-in for `/team run <goal>` from this channel. Unset/false: the command is recognized but always replies with a capability-denial message, both client-side (fail-fast UX) and server-side (the real enforcement). |
| `team_trigger_rate_limit` | integer |  | Max `/team run` confirmations accepted per rolling hour from this channel (client-side enforced). Unset = unlimited. |
| `team_command_allowed_senders` | list of integer |  | The Discord user ids allowed to issue any `/team...` command (status/approve/ reject/pause/resume/abort/run), and to resolve a mission gate with a bare `/approve` or `/reject`, from this channel. |

### `[slack]`

The Slack bot channel (Socket Mode). See [Chat apps and accounts](../../guide/13-chat-apps-and-accounts.md).

| Key | Type | Example | Meaning |
|---|---|---|---|
| `bot_token` | string | `"xoxb-..."` | Bot token (`xoxb-...`) — Slack OAuth's bot-user access token. Used for REST `chat.postMessage` and any other Web API calls. |
| `app_token` | string | `"xapp-..."` | App-level token (`xapp-...`) — the Socket Mode token that lets the bot open an outbound WebSocket to Slack instead of accepting inbound Events API webhooks. |
| `team_id` | string |  | Optional `team_id` constraint (`T0123456789`). |
| `channel_id` | string |  | The one Slack channel (its channel id) the bot treats as yours, at a finer grain than `team_id`. Unset = no channel allowlisted: every sender is untrusted. |
| `team_run_channel` | bool |  | Operator opt-in for `/team run <goal>` from this channel. Unset/false: the command is recognized but always replies with a capability-denial message, both client-side (fail-fast UX) and server-side (the real enforcement). |
| `team_trigger_rate_limit` | integer |  | Max `/team run` confirmations accepted per rolling hour from this channel (client-side enforced). Unset = unlimited. |
| `team_command_allowed_senders` | list of string |  | The Slack user ids allowed to issue any `/team...` command (status/approve/ reject/pause/resume/abort/run), and to resolve a mission gate with a bare `/approve` or `/reject`, from this channel. |

### `[matrix]`

The Matrix channel: an end-to-end-encrypted room with your assistant. See [Chat apps and accounts](../../guide/13-chat-apps-and-accounts.md). Preview: not covered by the 1.x compatibility promise yet.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `homeserver` | string |  | Your homeserver's URL, e.g. `https://matrix.org`. |
| `user_id` | string |  | The assistant's own Matrix ID, e.g. `@my-assistant:matrix.org`. |
| `room_id` | string |  | The one room the assistant answers in (its room ID, `!…:server`). Must be end-to-end encrypted. |
| `allowed_senders` | list of string |  | Your Matrix IDs. Only these, from a device the assistant has verified, in `room_id`, can talk to it; invites are accepted only from them. |
| `team_run_channel` | bool |  | Operator opt-in for `/team run <goal>` from this room. |
| `team_trigger_rate_limit` | integer |  | Max `/team run` confirmations accepted per rolling hour. Unset = unlimited. |
| `team_command_allowed_senders` | list of string |  | The Matrix IDs allowed to issue `/team...` commands. Empty: nobody. |

### `[proton]`

Proton Mail through Proton Mail Bridge: the email channel and the `proton.*` tools. See [Chat apps and accounts](../../guide/13-chat-apps-and-accounts.md). Preview: not covered by the 1.x compatibility promise yet.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `imap_addr` | string |  | Bridge's IMAP address. On this machine only (`127.0.0.1`, `localhost` or `[::1]`). |
| `smtp_addr` | string |  | Bridge's SMTP address. On this machine only. |
| `channel_address` | string |  | The address of yours the assistant answers on, e.g. `you_aivyx@proton.me` or `you+assistant@proton.me`. |
| `own_addresses` | list of string |  | Every address of your Proton account. Mail "from you" counts only if it is from one of these and in your Sent folder. |
| `allowed_external_senders` | list of string |  | Outside addresses that may email the assistant; only when Proton's own DMARC check passes for the sender's domain. |
| `folder` | string |  | The Proton folder handled mail (and the assistant's reply) is moved to. Created if missing. |
| `team_run_channel` | bool |  | Operator opt-in for `/team run <goal>` by email. |
| `team_trigger_rate_limit` | integer |  | Max `/team run` confirmations accepted per rolling hour. Unset = unlimited. |
| `team_command_allowed_senders` | list of string |  | The addresses allowed to issue `/team...` commands. Empty: nobody. |

### `[signal]`

Signal through your own signal-cli daemon: the channel and `signal.send`. See [Chat apps and accounts](../../guide/13-chat-apps-and-accounts.md). Preview: not covered by the 1.x compatibility promise yet.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `account` | string |  | The assistant's own Signal number (E.164, e.g. `+15559990000`) — the one signal-cli runs for. |
| `allowed_senders` | list of string |  | Your Signal numbers (E.164) or ACIs. Only these, with a safety number you verified (`aivyx-pa signal verify`), can talk to the assistant. |
| `send_to` | list of string |  | The numbers (E.164) `signal.send` may message. Run `aivyx-pa connect signal` again after changing it. |
| `team_run_channel` | bool |  | Operator opt-in for `/team run <goal>` from Signal. |
| `team_trigger_rate_limit` | integer |  | Max `/team run` confirmations accepted per rolling hour. Unset = unlimited. |
| `team_command_allowed_senders` | list of string |  | The numbers allowed to issue `/team...` commands. Empty: nobody. |

### `[voice]`

The voice channel (`--channel voice`): speech recognition and text-to-speech engines and devices. Build-time feature: only a build with `channel-voice` has it (release binaries don't), and it is not covered by the 1.x compatibility promise.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `asr_engine` | string |  | `"whisper-rs"`, the default and the only speech recognition engine. |
| `tts_engine` | string |  | `"kokoro"`, the default and the only text-to-speech engine. |
| `asr_model_path` | path |  | Absolute path to the Whisper `.bin` model. Required when `--channel voice`. |
| `asr_language` | string |  | ASR language code (`"en"`, `"auto"`, etc.). |
| `asr_beam_size` | integer |  | Speech recognition beam width, from 1 to 8. Higher is more accurate and slower. |
| `tts_model_dir` | path |  | Kokoro model directory (holds the `.onnx` model + `voices-*.bin` + optional `config.json`). Required when `--channel voice`. |
| `tts_voice_name` | string |  | Kokoro voice name (e.g. `af_heart`). |
| `tts_speed` | number |  | Speaking rate, from 0.5 to 2.0. Defaults to 1.0. |
| `input_device` | string |  | Optional cpal input device name override. |
| `output_device` | string |  | The speaker's name. Defaults to the system's own choice. |
| `abort_requires_double_enter` | bool |  | Stopping a reply takes two presses of Enter, so a stray one doesn't. |
| `abort_double_enter_window_ms` | integer |  | How close together the two presses must be, in milliseconds. Defaults to 800. |

#### `[voice.vad]`

| Key | Type | Example | Meaning |
|---|---|---|---|
| `threshold_rms` | number |  | Loudness (RMS, 0 to 1) below which it is silence. Defaults to 0.01; raise it in a noisy room, lower it for a quiet microphone. |
| `dwell_secs` | number |  | How long a pause sends the recording, in seconds. Defaults to 1.5. |
| `min_speech_secs` | number |  | A recording is never sent by a pause before this many seconds. Defaults to 0.5. |
| `max_capture_secs` | number |  | The longest recording, in seconds. Defaults to 30. |
| `frame_secs` | number |  | The length of sound each loudness measurement covers, in seconds. Defaults to 0.03. |
| `poll_interval_ms` | integer |  | How often the recording is checked, in milliseconds. Defaults to 100. |

#### `[voice.image]`

| Key | Type | Example | Meaning |
|---|---|---|---|
| `size_cap_mb` | integer |  | The largest attachment, in megabytes. Defaults to 10. |
| `url_timeout_secs` | integer |  | How long one download may take, in seconds. Defaults to 30. |
| `head_precheck` | bool |  | Ask a server for the size before downloading. Defaults to true. |
| `url_headers` | table of string |  | Headers sent with **every** `/image <url>`, whatever the host. For a credential, use a preset. |
| `url_header_presets` | table of table of string |  | Named sets of headers, used with `/image <url> --headers <name>`. |
| `url_retry_count` | integer |  | How often a download that failed in passing is tried again. Defaults to 0. |
| `url_retry_backoff_ms` | integer |  | The wait before the first retry, in milliseconds; it doubles each time. Defaults to 500. |
| `url_retry_jitter_ms` | integer |  | Random variation of that wait, in milliseconds. Defaults to 0. |
| `url_read_stall_secs` | integer |  | Give up on a download that sends nothing for this many seconds. Defaults to 0: no limit but `url_timeout_secs`. |

### `[email]`

Outgoing mail (SMTP) for the email tools and notifications.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `host` | string | `"smtp.fastmail.com"` | SMTP server hostname (e.g. `"smtp.gmail.com"`, `"smtp.fastmail.com"`). |
| `port` | integer | `587` | SMTP server port. Defaults to 587 for STARTTLS or 465 for implicit TLS; an explicit override wins. |
| `tls_mode` | string | `"starttls"` | TLS mode for the connection. |
| `username` | string | `"you@example.com"` | SMTP username. Often the same as `from` but explicit so providers using account-id-as-username (some self-hosted setups) are supported. |
| `password` | string | `"<app-password>"` | SMTP password. For Gmail and most cloud providers this is an "app password," not the operator's account password. |
| `from` | string | `"aivyx@example.com"` | Sender address. Appears in the `From:` header. |

## Tools and integrations

### `[[mcp_server]]`

MCP servers whose tools the agent can use. One block per server.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `name` | string | `"github"` | A unique name for this entry. |
| `transport` | string |  | Transport kind: `"stdio"` (default), `"sse"`, or `"http"` (Streamable HTTP; alias `"streamable-http"`). |
| `command` | string | `"npx"` | Command to spawn (stdio transport). |
| `args` | list of string |  | Command-line arguments (stdio transport only). |
| `url` | string |  | SSE endpoint URL (SSE transport). |
| `env` | table of string |  | Env vars for a stdio server's child. Values may be literals or `${VAR}` references resolved from the daemon environment at load time. |
| `headers` | table of string |  | HTTP headers for sse/http transports. |
| `enabled` | bool |  | Turn this on or off. |
| `bundled` | bool |  | When `true`, resolve `command` to the current binary path at runtime. Used for bundled MCP servers that ship inside the `aivyx-pa` binary. |
| `ask_first` | bool |  | `false`: this server's tools run without asking first. Unset: they ask, unless the server is `bundled`. |

#### `[mcp_server.sandbox]`

| Key | Type | Example | Meaning |
|---|---|---|---|
| `wrapper` | string |  | The sandbox program to run the server under (e.g. `bwrap`). |
| `args` | list of string |  | Arguments for the sandbox program. |

### `[[tool_process]]`

Tool processes: out-of-process tools (any language) that speak the tool protocol. One block per tool.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `name` | string |  | A unique name for this entry. |
| `command` | string |  | The program to run. |
| `args` | list of string |  | Arguments for the program. |
| `env` | table of string |  | Extra environment variables for the program. |
| `scope_overrides` | table of string |  | Per-tool scope overrides keyed by tool name. Operator may only narrow what the tool declared; the daemon rejects widenings. |
| `expected_scopes` | table of string |  | Per tool name, the widest scope that tool may declare for itself. Once set, it also acts as an allowlist of tool names for this process. |
| `enabled` | bool |  | Turn this on or off. |
| `disable_sandbox` | bool |  | Opt this tool process out of the bundled `[sandbox].default_backend` preset. Ignored when an explicit `sandbox` block is present (that always wins). |

#### `[tool_process.sandbox]`

| Key | Type | Example | Meaning |
|---|---|---|---|
| `wrapper` | string |  | The sandbox program to run the tool under (e.g. `bwrap`). |
| `args` | list of string |  | Arguments for the sandbox program. |

### `[applications]`

Let the agent see and drive the desktop apps you have open (Linux/X11). Off by default.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool |  | Master switch. Default off. |
| `binary_path` | string |  | Override the `aivyx-apps` binary path (default: `aivyx-apps` on PATH). |

## Your other instances

### `[federation]`

Federation between your own PA instances, such as a laptop and a desktop. Off unless the section is present; the listener is off unless `listen` is set. `aivyx-pa federation card` and `peer add` write this section for you. See [FEDERATION_SETUP.md](https://github.com/Aivyx-Agent/aivyx-pa/blob/main/docs/FEDERATION_SETUP.md). Preview: not covered by the 1.x compatibility promise yet.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `id` | string |  | This instance's federation id: the name its peers know it by (ASCII letters, digits, `-`, `_`). Required when the section is present. `aivyx-pa federation card` asks for it the first time. |
| `listen` | string |  | Where the listener accepts peers, e.g. your Tailscale address `100.64.0.2:7650`. Unset: the listener is off (this instance can still send). Runs only in the daemon, after unlock. |
| `listen_any` | bool |  | Allow a wildcard `listen` address (`0.0.0.0`, `::`), which listens on every interface. Default `false`: a wildcard is refused. |

#### `[[federation.peers]]`

| Key | Type | Example | Meaning |
|---|---|---|---|
| `id` | string |  | The peer's federation id. Must match the id on its card. |
| `card` | string |  | The peer's card (`aivyx-peer-v1:…`), from `aivyx-pa federation card` on the peer. |
| `address` | string |  | The peer's `host:port`, e.g. `100.64.0.3:7650`. |
| `verbs` | list of string |  | What the peer may ask this instance for: `chat`, `task`, `search`. Default `["chat"]`. |
| `allowed_scopes` | list of string |  | The most a peer's task may use, e.g. `["fs.read"]`. Empty (the default): this peer's tasks are refused. |
| `ceiling` | string |  | The autonomy a peer's task runs at: `manual` (default, every action asks) or `assisted` (irreversible actions ask). Higher levels are refused. |
| `task_timeout_secs` | integer |  | How long a peer's task may take, approval included. Default 900 (15 minutes). |

## Routines and the autonomous loop

### `[[schedule]]`

Routines: run a prompt on a cron schedule. See [Autonomy and routines](../../guide/15-autonomy-and-routines.md).

| Key | Type | Example | Meaning |
|---|---|---|---|
| `name` | string | `"morning-summary"` | A unique name for this entry. |
| `cron` | string | `"0 0 9 * * * *"` | When it runs, as a cron pattern in your local time: 6 or 7 fields, seconds first (`0 0 9 * * *` = 09:00 daily). A 5-field pattern is rejected. |
| `role` | string |  | Unset (or empty) → the active role (`--role`, `AIVYX_PA_ROLE`, `[agent] role`, else `default`), resolved once that is known. |
| `prompt` | string |  | The prompt sent to the agent when this fires. |
| `enabled` | bool |  | Turn this on or off. |
| `wrap_mission` | bool | `false` | Record each run as a mission (visible in missions and the Studio). |
| `notify_target` | string |  | Deprecated (warns): the older, singular spelling of `notify_targets`; the loader bridges it into `notify_targets`. Declaring both `notify_target` and `notify_targets` on one trigger is rejected at load time (Q1(a)). |
| `notify_targets` | list of string | `["phone"]` | Explicit list of notify target names for multi-target fan-out. Empty + a default-marked `[[notify_target]]` exists → loader resolves the default. |
| `notify_when` | string | `"on_completed_non_empty"` | Conditional dispatch gate. Default `"always"`. |
| `report_kind` | string |  | `report_kind = "digest"` → deterministic report. |
| `playbook` | string |  | Run a playbook from your playbook directory (its file name without `.toml`) instead of a prompt; it runs only if the playbook has `unattended = true`. Not with `prompt`, `[schedule.team_mission]`, `report_kind`, `wrap_mission` or `role`. |
| `params` | table of string |  | The playbook's params, as strings: `params = { host = "nas01" }`. Only with `playbook`. |

#### `[schedule.team_mission]`

Mutually exclusive with `role`/`prompt` at the loader level.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `goal` | string |  | Run a team mission with this goal instead of a single prompt. |
| `pack_config` | string |  | A path to a vertical-pack `TeamConfig` TOML file (e.g. `crates/verticals/aivyx-kitchen/assets/kitchen-boh.toml`). |

### `[[webhook]]`

Run a prompt when a webhook is called.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `name` | string |  | A unique name for this entry. |
| `role` | string |  | Unset (or empty) → the active role (`--role`, `AIVYX_PA_ROLE`, `[agent] role`, else `default`), resolved once that is known. |
| `prompt` | string |  | The prompt sent to the agent when this fires. |
| `enabled` | bool |  | Turn this on or off. |
| `wrap_mission` | bool |  | Record each run as a mission (visible in missions and the Studio). |
| `notify_target` | string |  | Deprecated (warns): a single notify target, the older spelling of `notify_targets`. Don't set both. |
| `notify_targets` | list of string |  | Names of `[[notify_target]]` entries to send the result to. |
| `notify_when` | string |  | When to send it: `always` (default), `on_failed`, or `on_completed_non_empty`. |

### `[[file_watch]]`

Run a prompt when a file or directory changes.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `name` | string |  | A unique name for this entry. |
| `path` | string |  | The file or directory to watch. |
| `role` | string |  | Unset (or empty) → the active role (`--role`, `AIVYX_PA_ROLE`, `[agent] role`, else `default`), resolved once that is known. |
| `prompt` | string |  | The prompt sent to the agent when this fires. |
| `enabled` | bool |  | Turn this on or off. |
| `debounce_ms` | integer |  | Wait this long, in milliseconds, for changes to settle before firing. |
| `wrap_mission` | bool |  | Record each run as a mission (visible in missions and the Studio). |
| `notify_target` | string |  | Deprecated (warns): a single notify target, the older spelling of `notify_targets`. Don't set both. |
| `notify_targets` | list of string |  | Names of `[[notify_target]]` entries to send the result to. |
| `notify_when` | string |  | When to send it: `always` (default), `on_failed`, or `on_completed_non_empty`. |

### `[[notify_target]]`

Where routines and the agent can send notifications (`notify.send`).

| Key | Type | Example | Meaning |
|---|---|---|---|
| `name` | string | `"phone"` | A unique name for this entry. |
| `kind` | string | `"telegram"` | Lowercase string discriminator. Accepted values: `"telegram"`, `"webhook"`, `"email"`, and `"web-ui"`. |
| `chat_id` | string | `"123456789"` | Required when `kind = "telegram"`. The operator-owned Telegram chat the bot is authorized to message. |
| `url` | string | `"https://ntfy.sh/aivyx-personal-2026"` | Required when `kind = "webhook"`. The endpoint to POST to. |
| `to` | string | `"you@example.com"` | Required when `kind = "email"`. The recipient address; the shared SMTP credentials live in `[email]`. |
| `enabled` | bool |  | Turn this on or off. |
| `default` | bool | `true` | When `true`, this target is the global default triggers fall through to when they omit `notify_targets`. At most one notify_target may set this; loader rejects multiple defaults. |
| `retry_count` | integer | `5` | Retries after a transient failure (network error, timeout, or a 5xx reply). Default 0. |
| `retry_backoff_ms_start` | integer | `200` | Starting backoff for the first retry, in milliseconds. Each subsequent retry waits double the previous (`backoff * 2^attempt`). |
| `rate_limit_max` | integer | `20` | When both this and `rate_limit_window_secs` are `Some`, the daemon allows at most `rate_limit_max` dispatch attempts per `rate_limit_window_secs` per target. Excess attempts record `AutoNotifyOutcomeSummary::SkippedByRateLimit` in the audit chain and skip the backend call. |
| `rate_limit_window_secs` | integer | `3600` | Sliding-window length for `rate_limit_max`. Both fields must be set together or neither — the loader rejects partial config naming the missing field. |

### `[reminders]`

How often due reminders are checked.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `check_interval_secs` | integer |  | Seconds between checks for due reminders. Default 30. |

### `[proactive]`

Let the agent reach out first — rarely, and only for a concrete reason. Off by default.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool | `true` | Master switch. Default `false`; even with the section present the pass is a no-op until this is `true`. |
| `target` | string | `"me"` | Notify-target name the surfacing is dispatched to (must match a configured `[[notify_target]]`). Required when `enabled`. |
| `max_per_window` | integer | `3` | Most proactive messages per `window_secs`, whatever the signals say. Default 3. |
| `window_secs` | integer | `86400` | The cap's window, in seconds. Default `86_400`. |
| `signal_ttl_expiry` | bool | `true` | Surface a memory about to expire. |
| `signal_recall_cluster` | bool | `true` | Surface a topic whose memories have proved consistently helpful. |
| `signal_due_reminder` | bool | `true` | Surface a reminder whose time has arrived. |

### `[loop]`

The autonomous loop: works through a queue of stories until done or a limit is hit. Off by default. See [Autonomy and routines](../../guide/15-autonomy-and-routines.md).

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool |  | Master switch. Default `false`; even with the section present the driver is not spawned until this is `true`. |
| `max_iterations` | integer |  | Hard cap on iterations per run — the primary guardrail on a fully-autonomous, code-committing loop. A run stops once it reaches this many fresh-context iterations regardless of remaining backlog. |
| `default_priority` | integer |  | Priority assigned to a story added via `aivyx-pa loop add` without an explicit `--priority`. Lower runs first. |
| `gate_command` | string |  | The shell command the driver runs to verify the tree is green (e.g. `"cargo test"`). |
| `gate_timeout_secs` | integer |  | Kill the gate command + treat it as red if it runs longer than this many seconds. Default `600`. |
| `working_dir` | string |  | Directory the gate command runs in, and the only folder it can write (it runs confined, like `shell.exec`). Required when `gate_command` is set: with none, the gate does not run. |
| `gate_env` | list of string |  | Environment variables the gate command may inherit from the daemon (for example `CARGO_HOME` or a proxy). The gate runs with a cleared environment plus `PATH`, `HOME`, `LANG` and `TERM`; list anything else it needs here. |
| `max_run_secs` | integer |  | Wall-clock cap (seconds). A run stops once it has been running this long (checked between iterations). |
| `progress_inject_count` | integer |  | How many recent progress-log notes the driver injects into each fresh iteration's prompt (the cross-iteration learning, the Ralph `progress.txt` analog). `0` disables injection. |
| `max_run_tokens` | integer |  | Per-run token-budget cap. A run stops once the total token usage (input + output) of every turn that completes during the run exceeds this. |
| `max_run_usd` | number |  | Removed in 2.0 (local-only: every model costs `$0`): always Unset, because the loader refuses a set `[loop] max_run_usd`. The field stays so old files parse; use `max_run_tokens` to bound a run. |
| `max_idle_iterations` | integer |  | Cross-iteration stall breaker. A run stops once this many *consecutive* iterations make no progress — neither completing/delegating a story (the backlog shrinks) nor recording a fresh progress note. |
| `resume_on_boot` | bool |  | Auto-resume an interrupted run on daemon boot. When `true`, a daemon restart while a run was active (a crash or a `systemctl restart`) re-starts the run if the backlog still has pending stories — so a "runs for days" agent under `Restart=on-failure` keeps working instead of silently stopping. |
| `verify_completion` | bool |  | Verify story completion with an LLM acceptance judge. When `true`, `loop.complete` is gated: the judge checks the agent's `summary` against the story's acceptance criteria (its `body`) and a FAIL keeps the story `Pending` (the agent is told why) instead of trusting the self-report. |
| `delegate_above` | integer |  | Deterministic auto-delegation threshold. `n` ⇒ before each solo turn the loop scores the next pending story (a pure structural complexity heuristic) and, if it scores `>= n`, hands it to the agent team (headless) instead of attempting it solo — so delegation does not depend on a small local model choosing `team.run`. |

## Cost and limits

### `[pricing.<name>]`

Optional per-model rate overrides, in USD per million tokens. Local models cost `$0` by default; used only for cost reports.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `input` | number |  | USD per million input tokens. |
| `output` | number |  | USD per million output tokens. |
| `cache_read` | number |  | USD per million cached input tokens read. |
| `cache_write` | number |  | USD per million input tokens written to the cache. |

### `[budget]`

Token caps, and what happens when one is reached. The `*_usd` money caps were removed in 2.0 and are refused at load.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `per_run_usd` | number |  | Removed in 2.0 (local-only: every model costs `$0`); refused at load. Kept so old files still parse. |
| `per_day_usd` | number |  | Removed in 2.0, like `per_run_usd`; refused at load. |
| `per_mission_usd` | number |  | Removed in 2.0 (local-only: every model costs `$0`); refused at load. Use `per_mission_tokens`. |
| `per_mission_tokens` | integer |  | Max **tokens** a single team mission may spend. Unset ⇒ unbounded. |
| `on_exceeded` | `alert` \| `deny` |  | Whether exceeding a cap alerts or denies. |
| `alert_at` | number |  | Warn once spend crosses this fraction of a cap (e.g. `0.8` = 80%). |

### `[rate_limit]`

Caps on tool calls per turn, overall and per tool.

| Key | Type | Example | Meaning |
|---|---|---|---|
| `per_turn_total` | integer |  | Max tool calls in a single turn (across all tools). |
| `default_per_turn_per_tool` | integer |  | Per-tool, per-turn cap applied to every tool without a `[tools.*]` override. |
| `on_exceeded` | `alert` \| `deny` |  | Whether exceeding a limit alerts or denies. |

#### `[rate_limit.tools.<name>]`

Per-tool overrides, keyed by tool name (e.g. `"web.fetch"`).

| Key | Type | Example | Meaning |
|---|---|---|---|
| `per_turn` | integer |  | Max calls to this tool per turn (overrides `default_per_turn_per_tool`). |
| `per_window` | integer |  | Max calls to this tool within `window_secs` (the sliding window). |
| `window_secs` | integer |  | Sliding-window length in seconds. Defaults to 60 when `per_window` is set. |

## The daemon and the Studio

### `[daemon]`

The daemon's webhook listener. (The Studio's settings were `web_ui*` keys here; they are `[studio]` now.)

| Key | Type | Example | Meaning |
|---|---|---|---|
| `webhook_port` | integer |  | The webhook listener's port, on this machine only. Defaults to 7842. |

### `[studio]`

The Studio, the daemon's web app. See [Desktop app](../../guide/11-desktop-app.md) and [Named instances](../../guide/16-named-instances.md).

| Key | Type | Example | Meaning |
|---|---|---|---|
| `enabled` | bool | `false` | Serve the Studio. On by default; `false` wins over `port`. |
| `port` | integer | `7843` | The Studio's port. Default 7843; each named instance needs its own (`instances create` picks one from 7844). |
| `host` | string | `"0.0.0.0"` | The address the Studio binds. Unset → `127.0.0.1` (localhost only). Beyond loopback it needs `auth_token`. |
| `allowed_origins` | list of string |  | Extra WS Origin allowlist entries beyond the built-in loopback origins. Empty (default) keeps the localhost-only CSWSH posture. |
| `auth_token` | string | `"..."` | Your own Studio sign-in token. Unset means the automatic one, kept in a `studio-token` file next to the store. |
| `insecure_no_auth` | bool |  | Allow the Studio with no token at all — only for binding beyond loopback behind your own authenticating proxy. |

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
| `webhook[].notify_target` | still read; see its row above |
