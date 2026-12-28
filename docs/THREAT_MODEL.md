# Aivyx PA Threat Model

**Status:** Draft. **Last reviewed:** local-only chapter / 2.0 (2026-11-21: A23, §1, §4.12, §5.4, §5.5); earlier, Phase 180 exit (2026-06-06)
— the bundled secure-by-default sandbox preset (§6, §4.10); prior
pass added the productivity-tool OAuth asset (§3), the autonomous
loop (§4.9), and productivity-tool egress (§4.10). **Owners:**
the operator.

This document is **operator-facing**. It states plainly what Aivyx PA
defends against, what it does not, and where each defense lives in
the code. It is a sibling of `DESIGN.md` (technical contract) and
`PRODUCT.md` (product contract), not a derivation of them — those
two documents describe *how the agent works*; this document
describes *what an operator can and cannot rely on it for*.

If a claim in this document disagrees with the code, the code is
right and the document is wrong — file an issue.

---

## 1. Scope

Aivyx PA is a **single-operator personal agent**. The threat model is
written around exactly one human, on hardware they control, talking
to model servers on that machine or their own network (local-only since
2.0, Amendment A23), holding secrets they own.

This is the same posture OpenClaw and Hermes Agent take. The model
is **not**:

- a multi-tenant SaaS,
- a shared workstation tool where two humans take turns,
- a server-side bot answering anonymous web traffic.

Operators who run Aivyx PA in a context that breaks the single-operator
assumption (e.g., a shared dev box where a second user can `read(2)`
the IPC socket) are responsible for understanding that the model no
longer applies.

## 2. The operator and their adversaries

The operator's identity is **the OS user who owns the daemon
process** (`PRODUCT.md` P6). There is no Aivyx PA-level account, no
password, no token. If you can read the daemon's IPC socket
(mode `0600`, owner = operator UID), you are by definition the
operator. Rotation of an "Aivyx PA account" is therefore not a
concept; rotation of the redb passphrase is.

The model recognizes four **adversary archetypes**, aligned with
the trust tiers in `aivyx-capability/src/lib.rs:503` (D5):

| Tier | Archetype | Example | Default authority |
|---|---|---|---|
| `Kernel` | Aivyx PA itself | the turn loop, audit writer | unconditional (internal use only) |
| `Trusted` | the operator at their own keyboard | Local CLI, Web UI on `127.0.0.1` | near-total, with extra audit on destructive ops |
| `SemiTrusted` | the operator over a remote, authenticated channel | their own Telegram bot, with chat-id allowlisted; the Matrix home room, from a verified operator device; an email to the Proton channel address, from you (proven by Sent) or an allowlisted sender with Proton's DMARC pass; a Signal message from an allowed number with a verified safety number | narrowed — no unqualified shell, no `fs.delete`, qualifier required on `fs.*` and `net.post` |
| `Untrusted` | anyone the operator has not authenticated | webhook requests, unallowlisted senders | near-empty — read public memory, that's it |

An `Untrusted` turn also gets nothing of yours: no recalled memories, secret
names or field notes, and it saves nothing to memory or to the persona. A chat
with an unallowlisted sender doesn't see your profile either; a webhook keeps
its role's prompt, because its answer goes to you.

A turn loop computes the **effective capability set** exactly
once per turn, before any LLM call:

```rust
let effective = self.capabilities().intersect(tier.default_ceiling());
```

This snapshot is recorded in the `TurnStarted` audit event
(`aivyx-audit/src/lib.rs:91`) and is authoritative for the
entire turn. Mid-turn capability escalation is not supported.

## 3. Assets

What an attacker would gain by compromising each.

| Asset | Where it lives | If compromised |
|---|---|---|
| Passphrase | In RAM during cold start; never on disk | Full read/write of the encrypted store. |
| Master key | `MasterKey` in daemon RAM, zeroize-on-drop (`aivyx-crypto/src/lib.rs:175`) | Same. |
| Encrypted store | `$XDG_DATA_HOME/aivyx-pa/store.redb`, chmod 0600 | Confidential without the passphrase; needs Argon2id work to brute. |
| Audit chain | redb `KeyDomain::Audit` | Reading reveals every tool call ever made. Tampering trips `AuditError::ChainBroken` on next open. |
| API keys (optional local-server key, Telegram bot token, integration keys) | `KeyDomain::Secrets`, AEAD-sealed under a domain subkey | Impersonate operator's bot; act on an integration. |
| Productivity-tool OAuth tokens (Gmail, Calendar, Drive, Notion, …) | A **per-tool-process token file**, owned by the separate tool binary — *not* the daemon store | Act as the operator on that one external service. Scoped to the single tool process; a daemon-store compromise does not reach them, and vice versa. |
| Memory entries | `KeyDomain::Memory`, AEAD-sealed under a domain subkey | Reveals everything the operator told the agent across sessions. |
| Daemon IPC socket | `$XDG_RUNTIME_DIR/aivyx-pa/daemon.sock`, mode 0600 | Anything the operator can do. |
| Source code & config | `~/Projects/.../aivyx/`, `aivyx-pa.toml` | Loosen role envelopes, add malicious tools. |

Twenty encrypted domains exist today: the original nine
(Sessions, Memory, Audit, Secrets, ChannelState, Missions,
Schedules, Webhooks, FileWatches) plus the Persona /
self-learning / loop / reminder domains added since (Persona,
PersonaProposals, MemoryVectors, RecallEvents, ProactiveLog,
HelpfulnessLedger, CooccurrenceLedger, ToolRelevanceLedger,
CorrectionLedger, LoopBacklog, Reminders). Each is sealed under its own
HKDF-derived subkey so a leak of one domain's plaintext does not
compromise another — and the productivity-tool OAuth tokens sit
outside this set entirely, in their own per-tool-process files.

## 4. Threats we defend against

This section names each threat, the mitigation, and the code that
implements it. Anything not on this list is in section 5.

### 4.1 An LLM is steered into running a destructive command

**Example.** A prompt-injection payload in a web page or a malicious
upstream MCP-server tool description steers the LLM into emitting
`shell.exec("rm -rf $HOME")`.

**Mitigation chain:**

1. **Capability scope check** before execution. The tool's
   `required_scope(input)` is checked against the turn's effective
   capability set (`aivyx-core/src/agent.rs`). A `SemiTrusted`
   turn does not hold `shell.exec` at all
   (`CEILING_SEMITRUSTED`, `aivyx-capability/src/lib.rs:627`).
2. **Per-role allowlist.** Even at `Trusted`, if the active role's
   `tool_allowlist` omits `shell.exec`, the synthetic
   `tool.allowlist:<tool>` scope is denied
   (`aivyx-capability/src/lib.rs:65`).
3. **Process-group isolation.** The shell subprocess is launched in
   its own process group, and under confinement nothing it starts can
   leave that group (`setsid`/`setpgid` fail with `EPERM`). The whole
   group is `SIGKILL`ed when the call ends — on normal exit, on error,
   and when the turn is cancelled and the call is dropped — so a
   background job (`cmd &`, a hook's daemonised child) never outlives
   the tool call; on timeout it gets SIGTERM, then SIGKILL two seconds
   later (Phase 42). `git.*` spawns follow the same contract, and a
   call ends when the command itself exits even if a background job
   still holds its output pipe. A cancelled turn (Ctrl-C, its deadline)
   kills a running command at once rather than waiting out its timeout.
   Every live group is also tracked process-wide, so when aivyx-pa
   itself ends on `SIGTERM`, on `SIGHUP` (its terminal went away) or on
   a second Ctrl-C, the running commands are killed first; the daemon
   kills them before its graceful shutdown, which otherwise waited for
   them. `SIGKILL` can't be caught: it still leaves them running (a
   systemd-managed daemon is still covered, since stopping the service
   kills its whole cgroup). On non-Linux builds there is no sandbox
   backend, so a process that calls `setsid` itself leaves the group
   and survives.
4. **Environment isolation.** `shell.exec` strips API keys and
   provider tokens from the child's environment so an LLM-generated
   command cannot exfiltrate them via `echo $ANTHROPIC_API_KEY`
   (Phase 42). `git.*` spawns get the same allowlist (`PATH`, `HOME`,
   `USER`, `LANG`, `TERM`), so a git hook planted in a configured repo
   can't read `AIVYX_PA_PASSPHRASE` or provider keys either.
5. **OS-level process confinement.** Even a call that clears every
   gate above still runs the spawned `sh` under Landlock + seccomp-bpf
   confinement (`aivyx-confine`, on by default). `shell.exec`'s write
   grant is scoped to `cwd_root` plus a fixed system/toolchain list —
   `rm -rf $HOME` targets almost entirely outside that grant, so the
   kernel denies the deletions regardless of what the capability/
   allowlist layers above did or didn't catch. The same layer also
   closes the routes *around* the filesystem grant (aivyx-confine
   `671e0bd`):
   - **No local daemons.** `socket(AF_UNIX)` fails with `EPERM` and the
     session IPC variables (`DBUS_SESSION_BUS_ADDRESS`, `SSH_AUTH_SOCK`,
     `XDG_RUNTIME_DIR`, ...) are removed, because Landlock does not
     gate `connect()` to an existing Unix socket: the D-Bus session bus
     alone (`systemd-run --user`) was unconfined code execution. This
     also breaks ssh-agent `git push`, `git commit -S`, `docker`,
     `psql`/`mysql` over their default sockets and `systemctl --user`
     inside `shell.exec`.
   - **Private `TMPDIR`.** Writes go to a temp directory private to
     the tool (exported as `TMPDIR`, removed when the tool is dropped);
     the shared `/tmp` is not writable, so a command can't tamper with
     other programs' temp files. Tools that hard-code `/tmp` fail.
   - **Process groups** as in item 3: `setsid`/`setpgid` are blocked,
     so git's background auto-maintenance prints `fatal: setsid failed`
     and skips that run (the git command itself still succeeds).
   - **A shell root that covers `$HOME`** (access level `home` or
     `full`, aivyx-confine `6e46575`). `$HOME` gets narrower rules than
     a project folder, because what a login, shell or desktop session
     runs by itself is configured there: nothing can be created,
     deleted or renamed directly in `~` (a missing `~/.bash_profile` is
     as good a target as an existing one); every dot entry, `~/bin`, and
     dotfiles linked from elsewhere (stow) are read-only; SSH/GPG keys,
     cloud, GitHub and registry tokens, the OS keyrings, password stores
     and browser profiles are unreadable, and so is Aivyx PA's own state
     (every instance's config, data, `~/.aivyx-pa` and runtime folders).
     Visible folders (`~/Documents`, `~/Projects`) are writable as
     before, except that folders above a linked dotfile folder
     (`~/.config/nvim -> ~/Projects/dot/nvim`) accept no new entries.
     Consequences: the assistant's own workspace
     (`~/.aivyx-pa/workspace`) is unreadable from `shell.exec` at these
     levels (its `fs.*` tools still work), and `git.*` against a repo at
     `$HOME` itself (a dotfiles repo with `~/.git`) can't write. Code
     that runs later from a *visible* folder (another repo's git hooks,
     direnv's `.envrc`) is not covered. `aivyx-pa doctor` and
     `aivyx-pa access show` print a notice when these rules apply.
     `~/.cargo/credentials(.toml)`, `~/.config/git/credentials` and
     `~/.git-credentials` are unreadable at every level.

   Each of the first three has an operator opt-out in `[sandbox]`
   (`allow_unix_sockets`, `share_system_tmp`,
   `allow_leaving_process_group`), all default `false`; turning
   `allow_unix_sockets` on means the sandbox no longer contains code
   execution. See §5.6 / property 7 in §6 for the mechanism and its
   current scope.
6. **Audit trail.** The denied call (or, if it ran, the call +
   output hash) lands in the HMAC-chained audit log
   synchronously. There is no path that runs a tool without
   appending an audit row first.

### 4.2 The on-disk store is read by a process that is not the daemon

**Mitigation:** ChaCha20-Poly1305 AEAD under a subkey derived from
the operator's passphrase via Argon2id (m=64 MiB, t=3, p=4) and
HKDF-SHA256 with a versioned salt (`aivyx-crypto/src/lib.rs:58`).
The store file is `chmod 0600` on every cold open
(`aivyx-storage/src/lib.rs:471`).

**Caveats.** Argon2id parameters are tunable. The salt is versioned
(`aivyx-v1-storage`) so a future key-schedule migration can produce
entirely different subkeys from the same master.

**Named instances (A17).** Several instances for one OS user each have
their own store under their own passphrase; nothing is shared. They are
separated by file layout and Ward, not by the operating system: every
instance runs as the same user, so OS permissions don't keep one
daemon's process out of another's files. Ward denies every `*.redb`
store and every `daemon.env` to the agent's tools by name, so one
instance's agent cannot read another instance's store or saved
passphrase through `fs.*`/`shell.exec`, even at `home`/`full` access —
but a process the operator runs outside Aivyx PA can, exactly as it can
for a single instance.

### 4.3 The audit log is tampered with on disk

**Mitigation:** Every `SignedEntry` carries an HMAC-SHA256 tag over
`prev_mac || canonical_bytes(event)` (`aivyx-audit/src/lib.rs:164`).
The genesis seed is `b"aivyx-audit-v1-genesis"`. Canonicalization
is JCS (RFC 8785) via `serde_jcs`. The HMAC key is itself an HKDF
subkey under `KeyDomain::Audit`. Tampering with any byte of any
entry breaks the chain at the first modified row and trips
`AuditError::ChainBroken` on the next open.

Deleting rows from the *middle* of the chain is likewise caught —
the reopen scan re-derives each row's expected `seq` from its scan
position, so a gap surfaces as `AuditError::CorruptStoredEntry` or
`ChainBroken`. A **tail** truncation (deleting only the most recent
N rows, leaving the remaining rows a shorter but internally
self-consistent chain) needed a separate mechanism, since "the log
never grew past here" and "the log's tail was deleted" are
byte-identical on disk from a pure scan-position replay. A small
persisted chain anchor — the last known `seq` + `mac`, written only
after that entry is durably persisted, and checked against the real
on-disk tail on every open/verify — now detects exactly this case,
tripping a distinct `AuditError::TailTruncated`
(`aivyx-audit/src/persistent.rs`, Task 11 of the 2026-09-16 security
audit).

**Caveats.** The anchor is unauthenticated bookkeeping, not a
cryptographic commitment: it is not itself HMAC'd, and — unlike
every `SignedEntry` value — its key name (`CHAIN_ANCHOR_KEY`) is a
fixed, source-visible constant. redb keys are never encrypted (only
values are), so that key name is plaintext on disk to begin with;
no master passphrase or audit HMAC key is needed to find it. What it
does catch: a script or process that deletes/rewrites entry rows
without knowing the anchor exists (accidental truncation, or a
surgical attack limited to the entry keyspace), and — as of this
finding's own fix — corruption of the anchor's own value (a decode
failure now surfaces as an error rather than being silently treated
as "no anchor"). What it does **not** catch: an attacker who is
aware of the mechanism and has raw write access to the `.redb`
file — the same attacker this section is otherwise about — can
simply delete `CHAIN_ANCHOR_KEY` alongside the tail rows it would
have flagged, restoring the pre-Task-11 blind spot at will. It also
does not survive a whole-store rollback to an older backup copy of
the `.redb` file: the anchor lives inside the same store rather than
a separate sidecar file, so an older, still-internally-valid anchor
rolls back right along with the tail it once caught. Both gaps are
real and open, not hypothetical residual risk — closing either would
need integrity information the attacker's write access can't also
reach (an out-of-band sidecar file, or a signature under a key the
store's own attacker model doesn't grant write access to), which is
future work, not something this task's key-in-the-same-domain design
delivers.

`aivyx-pa --verify-only` cold-verifies the full chain without an LLM
API key, so audit verification works on a machine that has never
been online.

### 4.4 A process on the same machine tries to talk to the daemon

**Mitigation:** The daemon's IPC socket is a Unix domain socket
under `$XDG_RUNTIME_DIR` with mode `0600`, owner = operator UID
(`aivyx-channel/src/daemon_server.rs:177`). There is no network
surface. There is no token exchange. If you can `read(2)` the
socket, you are the operator by OS-level identity (`PRODUCT.md` P6).

**Caveats.** This assumes the runtime directory is also private to
the operator (true under standard systemd-logind setups). On a box
where another OS user has `read` on `$XDG_RUNTIME_DIR/aivyx-pa/`, the
model breaks — but that already required compromising the
operator's user account.

### 4.5 The passphrase is captured from memory

**Mitigation, partial:** The transient passphrase buffer is wiped
via `zeroize::Zeroize` immediately after Argon2id derivation
(`aivyx-channel/src/passphrase.rs`). `MasterKey` and `SubKey` are
`ZeroizeOnDrop` (`aivyx-crypto/src/lib.rs`) and have no public API
that hands out raw bytes — callers get `seal`/`open` methods.
`Debug` is redacted.

**Caveats.** A core dump, a debugger attached to the running
daemon, or a memory-scraping rootkit will defeat this. We do not
defend against an attacker with kernel-level access to the
operator's machine.

### 4.6 A SemiTrusted channel tries to act with Trusted authority

**Example.** An attacker controls a Telegram chat that the operator
allowlisted. They ask the agent to `cat ~/.ssh/id_rsa`.

**Mitigation:** `CEILING_SEMITRUSTED` does not include `shell.exec`,
`fs.delete`, `config.write`, or unqualified `fs.read` /
`fs.write`. The turn-loop intersection (`effective = agent_caps ∩
tier_ceiling`) is computed *before* the LLM sees the message
(`aivyx-capability/src/lib.rs:516`). The agent literally cannot
emit a passing tool call for these scopes from a SemiTrusted turn.

### 4.7 A scheduled run, webhook, or file watcher executes with too much authority

**Mitigation:** Trigger-launched turns inherit the OS user's
identity and run under a configured role's envelope, not under
`Kernel`. A trigger the agent set up itself can name another role only
if the agent holds `role.switch` for it. Webhook triggers bind to `127.0.0.1` only
(`aivyx-channel/src/webhook_listener.rs`). The webhook source is
classified as a channel and given a tier — `Untrusted` by default.
Triggered missions can opt into `wrap_mission = true` so every
triggered run lands in the mission audit surface.

### 4.8 Reflection / self-modification runs without operator oversight

**Mitigation:** The reflection loop is three audited steps
(Phases 28–30):

1. `turn.history` — agent reads its own recent outcomes (audited as
   a regular tool call).
2. `reflection.propose` — agent writes a proposed change to a gate
   queue. **The change is not applied.** A `mission.gate` audit
   event names the operator-approval requirement.
3. `reflection.apply` — runs only after the operator answers the
   gate (CLI prompt, Telegram `/approve` command, Web UI button).
   The mutation lands in the audit chain.

The agent has no path to silent self-modification. Both `memory`
and runtime role overrides (`RoleOverrides`, Phase 30) flow through
the same approval gate.

### 4.9 The autonomous loop runs unbounded (the Aivyx PA Ralph loop)

**Mitigation:** The autonomous loop (Phases 173–177) is a
self-re-arming agent that works a backlog without per-iteration
operator prompting — so its containment is structural, not
interactive. Three independent caps bound every run:
`max_iterations`, `max_run_secs` (wall-clock), and
`max_run_tokens` (turn spend summed over the run window), with a
pure `decide()` termination function that always halts. Each
iteration is a fresh agent turn under the loop's configured role
envelope — it cannot exceed the capabilities that role grants,
and every tool call is audited like any other. A backlog story
is only marked complete after **driver-side gate verification**
confirms the loop's build/test gates actually ran and passed
(Phase 174), so a model that merely *claims* success cannot
advance the backlog. The backlog itself is an HMAC-chained
append-only substrate: a tampered or reordered entry trips the
chain check. The operator can stop a run at any time
(`aivyx-pa loop stop`) and inspect live spend (`aivyx-pa loop status`).

As of **Chapter Throttle**, an opt-in `[rate_limit]` adds a fourth
bound that applies *within* every turn (loop iteration, Nonagon
sub-turn, or interactive turn alike): per-turn-per-tool, per-turn-total,
and sliding-window caps on **how often a tool is called**, with an
`alert` or `deny` action. This complements the run-level caps above —
where `max_iterations`/`max_run_tokens` bound the *run*, the rate gate
bounds a single runaway turn from hammering `web.fetch` / `shell.exec`.
A throttled call is refused before execution and lands a dedicated
`RateLimited` audit record. Uncapped by default; see
[`RATE_LIMITS.md`](RATE_LIMITS.md).

### 4.10 A productivity tool exfiltrates data to an external service

**Mitigation:** The Chapter F/G productivity integrations
(Gmail, Calendar, Drive, Notion, Obsidian, n8n, the toolkit) are
the only components that egress to the public internet on the
operator's behalf, and each is a **separate sandboxed binary**
behind the tool-process IPC bridge — not code in the daemon's
address space. Each holds only its own OAuth token (in its own
per-tool-process file), is reachable only through a capability
scope the operator granted, and every invocation is audited as a
`ToolCall` with the scope used. A compromised or buggy
productivity tool can misuse the one service it is authorized
for; it cannot read the daemon's store, another tool's token, or
a scope it was never granted. As of **Phase 180**, on a new
config these binaries are additionally **OS-sandboxed by
default** (the `[sandbox] default_backend = "auto"` preset —
filesystem-isolated with only the per-tool token dir writable;
see §5.6), so even the tool's own filesystem reach is contained
to its token dir + read-only system. (The residual "a malicious
tool process abuses its own grant" case is the same class as
§5.2 / §5.6 below — out of scope by the same reasoning.)

**Known gap, tracked, not covered by the carve-out above (Task 15,
security-audit-fixes 2026-09-16):** the "abuses its own grant"
carve-out assumes the damage is bounded to the scope the tool
itself declared and was granted. That assumption breaks down for
the **default role** specifically. A `[[tool_process]]` entry's
self-declared `required_scope` (sent over the wire in
`ToolRegister`) is, absent an operator-configured
`expected_scopes`/`scope_overrides` entry for that tool name (see
`docs/TOOL_SDK.md` §6), trusted verbatim — and every trusted-
verbatim scope base whose base isn't already `WITHHELD_INTEGRATION_BASES`
(e.g. `email.write`/`send`, `drive.write`, `notion.write`,
`obsidian.write`, `n8n.write`, `contacts.write`, `calendar.write` — see
`aivyx-capability::WITHHELD_INTEGRATION_BASES`) feeds
`tool_scope_bases_for_floor` / `compute_backcompat_floor`
(`crates/aivyx-cli/src/bin/aivyx.rs`),
which the default role (no explicit `capability_scopes`
configured) inherits *wholesale*. Concretely: a substituted tool-
process binary that self-declares `git.write` can cause the
backcompat floor to include it, which unlocks the daemon's own
**built-in** `GitCommitTool` — a tool that deliberately withholds
itself from auto-grant via `auto_grantable_in_backcompat_floor`
(`crates/aivyx-core/src/tools/git.rs`, near line 530) specifically
so committing to a repo always requires an explicit operator
decision. That is strictly worse than "a tool misuses the one
service it is authorized for" (this section's own framing above):
it is escalation from a self-declared, unvalidated scope into the
daemon's *own* built-in tool surface, not just misuse of the
tool's declared scope. Task 15 shipped a cheap, non-breaking
mitigation (an `eprintln!` warning at daemon startup naming the
tool process, tool, and declared scope whenever neither
`expected_scopes` nor `scope_overrides` covers it — see the
registration loop in `crates/aivyx-cli/src/bin/aivyx.rs`) but did
**not** close the gap itself, since doing so mandatorily would be a
breaking change (every existing `[[tool_process]]` config with no
override/expectation configured — the common case — would suddenly
fail registration). This deserves its own dedicated future task:
either make validation mandatory by default, or remove tool-
process-declared scope bases from the backcompat-floor auto-grant
specifically (keeping first-party built-in tools' own opt-in
`auto_grantable_in_backcompat_floor` decisions as the only source
of default-role floor grants). Not resolved here.

### 4.11 A web page in the operator's browser drives the daemon (cross-origin / DNS rebinding)

**Mitigation:** The Studio web UI binds `127.0.0.1` only, but a
loopback bind is *not* by itself a boundary against the browser:
WebSocket connections are exempt from the same-origin policy, so a
malicious page the operator visits could otherwise open
`ws://127.0.0.1:7843/ws` and drive the already-unlocked daemon —
and the Studio can now **write config** (access level, budgets) and
the **filesystem** (the Documents editor), not just chat. The
daemon defends the `/ws` upgrade with an **`Origin` check**
(`aivyx-channel/src/web_ui.rs`, `ws_origin_allowed`): an upgrade is
accepted only when the `Origin` header is absent (a non-browser
client — the CLI / IPC probe / a native app, which can already
reach the Unix socket and so is inside the trust boundary) or
exactly matches one of our loopback origins on the bound port
(`http://127.0.0.1:<port>`, `http://localhost:<port>`,
`http://[::1]:<port>`). A cross-site page's real origin, a
rebinding attacker's hostname (resolving to `127.0.0.1` but
presenting its own `Origin`), a wrong-port local app, and a
sandboxed `null` origin are all rejected with `403`. This closes
the Cross-Site WebSocket Hijacking / DNS-rebinding vector against
the daemon's now-writable web surface.

**Threat (another account on the same machine):** a loopback bind is
not a boundary between local users either. Any account on the host can
connect to `127.0.0.1:7843`, and the `Origin` check does nothing
against a non-browser client (which sends no `Origin`). Since
first-run coherence A2 turned the Studio **on by default**, an
unauthenticated Studio would hand every local account the operator's
agent — its filesystem and shell reach, its memory, its config.

**Mitigation:** on by default never means unauthenticated. When the
operator sets neither `[studio] auth_token` nor
`[studio] insecure_no_auth`, the daemon uses an **automatic token**
(`aivyx-channel/src/studio_token.rs`): 256 bits, 43 alphanumeric
characters (the Harbor entrypoint's shape), kept in `studio-token` next
to the store, written atomically with mode `0600` and reused on later
starts. A damaged or unreadable token file is an error that keeps the
Studio off, never silently replaced. The `/ws` control plane and every
static route require the token (Chapter Postern: Bearer, HTTP Basic, or
the `aivyx_web_token` cookie, all compared in constant time). The
operator signs in with a one-time link, `http://127.0.0.1:7843/?token=…`,
which `aivyx-pa daemon run` prints once the port is bound (the full
link only when its stderr is a terminal) and `aivyx-pa doctor` shows: `GET /?token=<t>` compares in constant time,
answers `302` to `/` and plants the `HttpOnly; SameSite=Strict` cookie,
so the token leaves the address bar (browsers still record the
pre-redirect URL in history); a wrong token gets
`401`. Another local account can't read the `0600` file, and the
operator's own agent can't either: the exact path is on Ward's
extra-deny list (`aivyx-cli`, `ward_extra_deny`) and `studio-token` is a
built-in sensitive basename (`aivyx-core/src/sensitive_paths.rs`), so
`fs.read`, the data readers and the Documents browser refuse it, and
`shell.exec`'s command scan refuses the obvious spellings (best-effort:
a shell can obfuscate a path). An operator-set token always wins
(no file is created), and `[studio] insecure_no_auth = true` is the
explicit, documented way back to no token at all.

**Residual:** the token is never written to a persistent log. When the
daemon's stderr is not a terminal (a service manager's journal —
readable on many distributions by the `adm`/`systemd-journal` groups —
or `docker logs`), the banner shows only the bare URL and points at
`aivyx-pa doctor`, which reads the `0600` file as the operator. The full
link is printed only to the operator's own terminal: by an interactive
`aivyx-pa daemon run`, by the chat REPL's banner (only when its stdout
is a terminal, so `aivyx-pa | tee` can't store it), and on request by
`aivyx-pa doctor` and `aivyx-pa studio`. Ward keeps the agent's file
tools away from the token. `aivyx-pa studio --token` only reads the
token file; on Linux with the default confinement it fails from
`shell.exec` because the confiner denies the token file and pa's config
(Landlock, `shell_confine_deny_paths`), and the same confinement keeps
`shell.exec` from opening an `AF_UNIX` socket (seccomp, aivyx-confine
`671e0bd`, see §4.1 item 5), so it can't reach the daemon socket either.
Where shell confinement does not hold (macOS, where `shell.exec` runs
unconfined under `NoopConfiner`; `[sandbox] allow_unix_sockets = true`
reaches the socket), an agent allowed `shell.exec` can act as the
operator; see §5.11. The browser's history keeps the pre-redirect
URL; anyone who can read the operator's browser profile already sits
inside the trust boundary this does not claim to defend. A second
account's own daemon can't bind the same default port while the first
holds it.

### 4.12 Private data reaches a less-trusted server through escalation

**Local-only since 2.0 (A23).** There is no cloud model to escalate to: every
model URL must be local (loopback, private LAN, Tailscale/CGNAT, link-local,
ULA, `.local`/`.lan`/`.internal`/`.home.arpa`, single-label names, or a DNS
name whose every resolved address is local), and anything else is refused at
load, at request time and at connect. The escalation gate below remains for
endpoints the operator labelled `locality = "shared"` — local URLs treated as
less trusted, such as a shared server other people use. "Cloud" in the
text below means that label; `locality = "local"` can only be set through the
DNS-verified path and can't bless a public address.

**Threat:** with model routing's escalation configured (Amendment A15), a
conversation that has read the operator's email, files or memories is sent to
a less-trusted endpoint — silently, or by a model or a remote sender steering
it there.

**Mitigation:** escalation is off unless the operator labels a
`[routing.endpoints.*]` entry `locality = "shared"`, and then passes a gate. The
label is aivyx-route's effective locality; the hosted kinds
(`anthropic`/`openai`) no longer exist, and a non-local `base_url` is refused
rather than treated as cloud. The gate is
`aivyx_llm::escalation::decide_escalation`, dispatched by
`RoutedProvider`:

- **Taint wins over everything.** A conversation is marked tainted —
  write-once, persisted in its own `KeyDomain::RoutingTaint` so it
  survives restarts and context compaction — the first time a
  sensitive tool's output (or error text) reaches the model, memory
  recall is injected, or a turn arrives on a channel listed as
  sensitive. A tainted conversation never escalates, in any mode;
  consent does not override it. An unreadable taint record is treated
  as tainted (fail safe).
- **Consent.** In `ask` mode a turn that needs a less-trusted endpoint stops and names
  the model; only the operator's `/allow-shared` (the whole message, in
  that conversation, on a Trusted-tier channel) or the
  `AllowCloudEscalation` IPC query over the `0600` socket grants it —
  per conversation, in memory, re-asked after a restart. Nothing the
  model emits can grant consent: `/allow-shared` is read only from
  submitted operator input, before any turn runs, and is refused from an
  Untrusted or SemiTrusted sender (e.g. a bot channel with no
  allowlist).
- **No session, no escalation.** Calls outside a conversation (judges,
  mission planning) never escalate, because their taint can't be known.
- **Only the operator's endpoints.** Endpoints labelled
  `locality = "shared"` are reachable only through this gate — never
  as ordinary routing candidates — and no API key is sent to them.
- **Audited without content.** Every decision (allowed — including a
  call that failed after it may have been sent — consent requested, no
  cloud model, blocked by taint, disabled) is a `CloudEscalation` audit
  entry with a SHA-256 hash of the would-be payload; grants are
  `CloudConsentGranted`; the first taint is `ConversationTainted`.
- **`on_failure` escalates one turn, through the same gate (A16).**
  With `[routing.escalation] on_failure = true`, a stuck local turn
  (`Looping`, or both tool-call repair rounds spent) — or, in the
  autonomous loop, a Verdict FAIL or a stall — only *arms* the
  conversation's **next** turn; nothing is replayed and no turn changes
  model mid-way. That next turn goes through the gate above unchanged:
  taint still blocks it in every mode, `ask` still needs
  `/allow-shared`, a call without a session never escalates, and the
  cloud model serving an armed turn never becomes the conversation's
  sticky model. Arming is audited once per new mark (`EscalationArmed`)
  and each decision as a `CloudEscalation` with trigger `on_failure`;
  marks are in memory only. In `ask`, a turn that stops for consent
  leaves only a pending offer: `/allow-shared` arms it for the resend,
  which escalates once, and the next turn sent without it declines the
  offer and runs locally, so an ignored offer never keeps asking. Only
  the operator's own turns arm; a trigger, cron, webhook or file-watch
  fire never does. The loop arms only with `mode = "auto"`, and a
  stalled run gets at most one armed rescue iteration.

**Residual risk:** a sensitive source the taint rules don't know about
(an MCP or third-party tool whose name matches no `[routing.sensitive]
tool_prefixes` entry, or private data the operator types directly) does
not taint. Operators who escalate should list such tools' prefixes, or
keep `mode = "never"`. A channel the operator has marked Trusted but
that accepts messages from other people (e.g. an allowlisted but shared
Discord server) lets them send `/allow-shared` (or its alias `/allow-cloud`, until 3.0) too — keep such channels'
allowlists to the operator, list them in `[routing.sensitive] channels`
(which taints their conversations, so they never escalate), or keep
`mode = "never"`. An escalated request carries the whole system prompt,
including the operator Profile and the reflection-written Persona, which
are derived from past conversations (tainted ones included); operators
for whom that is private should keep `mode = "never"`. Once a call is
escalated, the receiving server's own logging and retention apply (§5.5).
With `on_failure = true` and `mode = "auto"`, a local model's failure
moves the conversation's next turn — and, for the autonomous loop, the
next iteration — to the less-trusted endpoint without a prompt; the operator enabled
exactly that by setting both, and taint still blocks it.

### 4.13 The store is opened from a copied disk (card unlock, A18)

An operator can enroll a YubiKey or other OpenPGP card
(`aivyx-pa card add`) and remove the saved passphrase. The master key is
then kept only as a copy encrypted to the card's decryption key, in
`card-unlock.toml`, and the daemon starts locked.

**What a card protects.** No passphrase is on disk. The store can't be opened
from a copied disk, a stolen backup or a copied `card-unlock.toml` without the
card and its PIN: the wrapped key opens only with a key exchange performed
on the card, and the ephemeral secret that made it is never stored. A locked
daemon has no keys, no store and no running services; its `0600` socket
answers only lock state, unlock and stop. Unlock attempts are limited (5
failures, then a 30-second refusal), and a successful unlock is the first
audit entry of the session, with its method. Ward keeps the agent's file
tools away from `card-unlock.toml`.

**What it does not protect.**
- A running, unlocked daemon: its memory holds the keys until `aivyx-pa lock`
  or a stop.
- Root on the machine (§5.1): it can read the daemon's memory or capture the
  PIN as it is typed.
- Anyone who knows the passphrase, which still unlocks the store. Keep it
  safe, and separate from the card.
- A lost card whose PIN is known to the finder.

**Residual:** the card helper (`aivyx-pa-card`) links the system PC/SC
library and so is a glibc binary on Linux; it runs as a one-shot child that
outputs only a 32-byte shared secret to its parent. It is not an agent
tool, but an agent granted `shell.exec` can run it, or reach the daemon's
socket, as it could run `gpg` or `ykman`: what guards the card then is its
PIN and the touch, not PA. Studio never relays unlock, lock or enrollment
requests from a browser (they are CLI-only), so a stolen Studio token
can't spend the card's PIN tries.

### 4.14 A playbook runs something the operator didn't approve (A28)

A playbook (`docs/PLAYBOOKS.md`) is a fixed list of tool calls that runs
under **one** approval. The risks are that what runs differs from what was
approved, that the model steers a run, or that a schedule runs an attended
playbook.

**Mitigations:**
- **The approval is the plan.** `playbook.run` always asks, and the
  approval text is the whole plan: every step's tool, input (secret handles,
  never values) and check. Generic "needs approval" texts are suppressed for
  it, so no approval is given without the steps on screen.
- **Bound to what was shown.** The approved run plans again and must match
  the shown plan's hash; an edit to the file, a param or a field note while
  the operator decided means nothing runs. With no record of what was shown
  (a restart, an evicted record) the run is refused, so an approval parked
  across a restart never runs.
- **No new authority.** Each step is a normal `run_tool_call`: capability
  check against the tier-capped capabilities, role allowlist, rate gate,
  secret bindings, scrubbing, checkpoint and audit. The approval replaces
  only the per-step prompts.
- **Values can't smuggle handles.** A param, field note or captured value
  containing `{{` is refused, so no substituted value brings in a
  `{{secret:…}}` the plan didn't show; captures must be one line, at most
  256 characters, and unchanged by the scrubber.
- **The model can't write playbooks.** The playbook directory is on the
  file tools' write deny list (Portcullis) and the confined shell's
  Landlock deny list; otherwise the model could set `unattended = true` or
  rewrite a step between look and run.
- **Schedules run only `unattended = true` playbooks**, checked on the copy
  the agent plans from. Frozen drafts are never unattended and their
  `TODO` checks never pass.
- **Contained.** No nesting; federation peers and team specialists are
  refused; the report is scrubbed, scanned (Picket) and fenced (Bulwark).
  The paused turn deadline is replaced by the playbook's limits (50 steps,
  600 s of retry waits per step), each tool's timeout and cancellation.

**Residual:** the operator approves a plan, not its effects: a plan that
looks harmless can still do damage within the agent's capabilities, and
the approval also covers the steps' own confirm prompts. A run from the
CLI, IPC or Studio has no prompt at all (§5.11). Checks see scrubbed
output, and a check is only as good as what the operator wrote.

## 5. Threats we explicitly do not defend against

The honest section. These are out-of-scope by design; if they
matter to your deployment, you need additional controls *outside*
Aivyx PA.

### 5.1 The operator's machine being root-compromised

If an attacker has the operator's UID or kernel access, every
in-RAM key, every plaintext memory entry, and every audit row is
theirs. The threat model assumes the OS underneath Aivyx PA is sound.

### 5.2 A malicious MCP server

**Status update (Phase 55):** the worst-case posture of this gap
has narrowed; the residual risk is operator-configurable.

Aivyx PA ships MCP support (Phases 23/24/32). MCP servers run as
**child processes of the daemon**, spawned via `aivyx-mcp`'s
stdio transport, under the operator's UID. There is **no
signed-server registry, no content-level scan of the server
binary, no Aivyx PA-curated allowlist**. The MCP ecosystem's
discovery surface (GitHub search, blog posts, Slack threads) is
the npm-style problem the Hermes threat model named explicitly.

**What is defended at the protocol layer.** Tool calls into an
MCP server are gated by capability scopes
(`mcp.call:<server>:<tool>`); an MCP tool that asks for
`shell.exec` does not silently get it. The capability check
happens server-side in the daemon, before `tools/call` is
dispatched.

**What is now operator-defended at the process layer.** Phase 55
added a `[mcp_server.sandbox]` config block parallel to Phase 52's
`[tool_process.sandbox]`. When an operator declares a wrapper
(bubblewrap, firejail, Docker, sandbox-exec), the daemon spawns
`wrapper wrapper_args... mcp-server mcp-args...` instead of the
bare MCP command. Operators on a hardened deployment can prevent
a malicious MCP server from reading `~/.ssh/id_rsa` even though
the agent never asked it to. See `docs/TOOL_SDK.md` §9 for worked
examples.

**Residual risk that remains in scope:**

- An operator who installs an MCP server *without* configuring
  `[mcp_server.sandbox]` is in the original threat shape: the
  server runs with operator OS authority. Phase 55 makes
  hardening *available*, not *automatic*.
- A misconfigured wrapper that lets the MCP server retain access
  to sensitive paths is the operator's responsibility. Aivyx PA
  doesn't validate wrapper policies.
- The SSE transport (remote MCP server over HTTP) is not
  sandbox-able because there's no local child — its threat
  profile sits under §5.4 instead.

The operator-facing advice remains unchanged: **treat each MCP
server install with the same caution as installing a CLI tool
from a stranger's tarball.** Phase 55 just gives that caution
teeth.

### 5.3 Prompt injection beyond capability gating

**Updated post-Phase-180, corrected again for Phase 197's own
follow-up work** (this section's own "last reviewed" line at the top
of the document still reads "Phase 180 exit" — out of scope for this
correction; only the two factual claims below, which this phase's own
work directly contradicts, are being fixed here). Chapter Bulwark
added real prompt-injection resistance since Phase 180: fetched,
parsed, and tool-process content is fenced as untrusted data at every
ingress (web fetches, file reads, MCP tool output, operator-provided
context files, the productivity integrations' externally-authored
content — Gmail, Calendar, Drive, Contacts, Notion, Obsidian, n8n —
and the toolkit's web search), so the model sees that content marked
as data, not as instructions it should follow. Since Chapter Picket
(Phases 194-196), this is no longer only a structural mitigation:
`aivyx-injection-guard` is a real content-level scanner for
prompt-injection *payloads*, layered on top of Bulwark's fencing — it
actively scans the same untrusted content for known injection
phrasings and escalates the turn on a match, the same category of
defense Hermes Agent's Tirith provides.

Beyond Bulwark's fencing, the remaining defense is capability gating:
an LLM that has been jail-broken into trying to exfiltrate data still
cannot emit a passing tool call for a scope its role does not hold.

This is intentional within a known limitation: capability gating
is a stronger boundary than pattern-matching scanners, but it does
not catch attacks that stay within the agent's *legitimate*
authority (e.g., a prompt that convinces the agent to read a file
it is allowed to read and post it to a URL it is allowed to post
to). Operators are responsible for not granting roles authority
they would regret if the LLM acted maliciously.

### 5.4 Network-level eavesdropping on LLM server traffic

A model server on this machine is reached over loopback. One elsewhere on the
operator's network is typically plain `http://` on a LAN or Tailscale; anyone
able to sniff that segment can read the prompts. Put such a server behind
Tailscale or TLS you control. Where HTTPS is used, we trust the `rustls`
stack and the operator's CA roots; a MITM with an injected root CA is not
defended.

### 5.5 The model server itself being malicious

Prompts go straight to a local model server (Ollama, llama.cpp, Jan,
Lemonade, the broker, or an OpenAI-compatible server on the operator's
network). We do not defend against that server logging prompt content or
returning poisoned tool calls: a shared box on a LAN is only as private as
the people who run it. The privacy guarantee is *not* "no one else can see
your prompts" — it is *"prompts go only to servers on your machine or your
own network, and a URL that isn't local is refused"* (`PRODUCT.md` G6, N5, as
amended by A23).

### 5.6 Tools running in the same address space as the daemon

**Status update (Phase 49, 50, 52):** the strict reading of this
gap has narrowed substantially.

- **Phase 49** shipped PRODUCT.md P12: third-party tool
  processes now run as separate OS processes (spawned with
  `kill_on_drop`, communicating via length-prefixed JSON over
  stdio). The first-party in-process path is preserved for
  latency reasons, but the equivalence is proven by Phase 50's
  `p12_equivalence.rs` test.
- **Phase 52** added an optional command-wrapper sandbox layer
  on top of process isolation. Operators declare
  `[tool_process.sandbox] wrapper = "..." args = [...]` and the
  daemon spawns `wrapper wrapper_args... command command_args...`
  instead of the bare command. Bubblewrap, firejail, Docker,
  sandbox-exec — Aivyx PA supplies the policy slot; the operator
  supplies the policy. See `docs/TOOL_SDK.md` §9 for worked
  examples.
- **Phase 180 — secure-by-default.** A *bundled* default preset
  closes the "unsandboxed unless configured" gap for
  `[[tool_process]]`. `[sandbox] default_backend = "auto"`
  (which the `aivyx-pa init` wizard now writes into every new
  config) detects bubblewrap / firejail on `PATH` and applies a
  conservative-but-functional preset automatically: read-only
  system dirs, a private `/tmp`, an isolated PID namespace,
  `$HOME` hidden except a writable bind of the per-tool token
  dir, and network left on (it is already capability-gated at the
  IPC boundary). The in-code default with no `[sandbox]` section
  stays `none`, so existing configs are unchanged; an operator
  opts in by adding the section, opts a single tool out with
  `disable_sandbox = true`, or overrides with an explicit
  `[tool_process.sandbox]` block. **Scope:** the bundled preset
  applies to `[[tool_process]]`, not `[mcp_server]` — MCP servers
  are operator-configured external programs with unknown
  filesystem needs and keep the Phase 55 explicit-wrapper model.
  The preset's argv is unit-tested; whether it actually contains
  a given process is operator-verified (no sandbox backend in
  CI).

**What is still in scope of this section:**

- **First-party tools** still run in the daemon's address space
  by default (the eight P10 substrate tools, infrastructure
  tools like `mission.*`/`reflection.*`, MCP proxies). Buffer
  overflows in any of these would corrupt daemon memory in
  principle. The defense-in-depth picture is:
  - `#![forbid(unsafe_code)]` on `aivyx-crypto`, `aivyx-storage`,
    and `aivyx-telegram`.
  - Within this workspace's own crates, the only production
    `unsafe` is `libc::killpg` for process-group teardown: the
    SIGTERM a timed-out shell invocation gets (Phase 42), and, on
    non-Linux builds only, the end-of-call group kill in
    `aivyx-core::tools::process_group` (Linux uses aivyx-confine's
    `kill_process_group`).
  - `aivyx-confine` (an external dependency, Linux builds only —
    see `aivyx-core`'s Cargo.toml target-gating) adds its own
    narrowly-scoped `unsafe`, compiled into the same production
    binary: a read-only raw `landlock_create_ruleset` probe syscall
    for kernel-support detection, and the `pre_exec` hook that
    applies the Landlock ruleset + seccomp-bpf filter in the forked
    child before `exec` — written allocation-free per
    async-signal-safety constraints (see that crate's own
    `confiner.rs` doc comments for the invariants each block
    upholds). This runs for every `shell.exec`/`git.rs` spawn, not
    just on timeout, so it is broader in frequency than the
    `killpg` call above, though still a fixed, audited surface
    rather than free-form `unsafe`.
  - Test-only `unsafe` blocks for `std::env::set_var` /
    `remove_var` exist in `aivyx-channel::passphrase` and
    `aivyx-config::tests`. Rust 2024 marks env-var mutation
    unsafe; these blocks never compile into production binaries.

  This is harder than in C; it does not make it impossible. If a
  first-party tool grows a real `unsafe` need beyond the
  killpg call, it should be wrapped behind a typed safe API in
  a leaf crate with `#![forbid(unsafe_code)]` elsewhere, the
  same posture `aivyx-crypto` takes.
- **Third-party tools without an operator-configured wrapper**
  run with the operator's full OS authority (file access,
  network access, etc.) within their own process. The Phase 49
  capability gate prevents the agent from calling a tool with
  authority the tool didn't declare, but the tool process
  itself runs with the operator's UID and can read whatever
  files the operator can read.

The Phase 52 sandbox layer narrows the second item — operators
who care about confinement can wrap with their tool of choice
without Aivyx PA prescribing one.

### 5.7 Side channels (timing, power, electromagnetic)

We use constant-time AEAD primitives from RustCrypto. We do not
defend against an attacker who can measure the daemon's wall-clock
behavior or power draw. This is appropriate for a personal agent;
operators in adversarial environments (red-team training labs,
nation-state targets) should not rely on Aivyx PA for this.

### 5.8 Channel-platform compromise

If Telegram is compromised, the operator's bot token leaks and an
attacker can send messages as the operator. Aivyx PA will then
classify them as `SemiTrusted` (because the chat-id allowlist
matches) and run them within the tier ceiling. The damage is
bounded by `CEILING_SEMITRUSTED`, but it is not zero. This is the
trade for using third-party messaging platforms at all.

**Matrix.** A message is a turn only from `allowed_senders`, in
`room_id`, from a device that `matrix-sdk` reports as `Verified`.
That is cross-signing trust, two links long: `aivyx-pa connect matrix`
creates the assistant's own cross-signing identity, and `aivyx-pa matrix
verify` (an SAS emoji comparison) has the assistant sign the operator's
master key with its user-signing key; the operator's own self-signing key
in turn signs each of their devices. So every device the operator has
cross-signed counts as verified, including one they cross-sign later,
without running `matrix verify` again; a device they haven't cross-signed
never does. The operator's account therefore needs cross-signing (a
verification against an account without it is reported as failed); a new
`connect matrix` makes a new assistant identity that must be verified
again. Without that trust nothing is ever treated as verified, so the
channel fails closed (no turn runs, and the assistant asks once for
verification). An unverified device, or an
undecryptable message, from the operator gets one explanation per room;
anything else is ignored, not run as `Untrusted`. The assistant talks
only in end-to-end-encrypted rooms and refuses to start if
`room_id` is not encrypted. Plain `http://` homeservers are accepted
only on loopback. Credentials are sealed under the master key
(`session.enc`); the `matrix-sdk` store is encrypted with a master-key
subkey. A stolen Matrix password or a malicious homeserver cannot
produce a verified device, so it cannot impersonate the operator. Nor can
it read replies by adding a device to the operator's account: the
assistant shares room keys only with devices their owner has cross-signed
(`matrix-sdk`'s identity-based strategy), not with every device in the
room. The flip side: a device the operator hasn't cross-signed can't read
anything the assistant sends, including the one "please verify" reply.

**Proton Mail.** An email is a turn only when it is addressed to
`channel_address` and is either from one of `own_addresses` **and** the same
Proton message (`X-Pm-Internal-Id`, which Bridge always sets) is in the
account's Sent folder, or from `allowed_external_senders` **and** the first
`Authentication-Results` value is Proton's own (`mail.protonmail.ch`)
`dmarc=pass` for the From domain. Sent-folder membership is account metadata,
not a header, so a forged "From: you" from outside never qualifies; Proton's
results come before any the sender wrote, so a forged pass is never first.
External mail must also be delivered to the channel address (`Delivered-To` /
`X-Original-To`, set by Proton's receiving server). Everything else is
ignored without a reply (no backscatter). The channel's replies carry
`Auto-Submitted: auto-replied` (RFC 3834), and incoming mail with any
`Auto-Submitted` other than `no` is ignored, so two auto-answering mailboxes
(including another Aivyx PA) can't loop. DMARC proves the sender's *domain*
authorised the message, not the person, and replies to external addresses
leave Proton as ordinary email. Bridge is reached only on loopback, over
STARTTLS pinned to the SHA-256 of its certificate (captured by `connect
proton`); a changed certificate stops the channel. The Bridge login is in a
`0600` file in the instance's Proton tool folder, the same posture as Gmail's
OAuth tokens: the sandboxed tool process can't reach a keyring. The
`proton.*` tools need `Trusted` and are not available inside an email turn.
`proton.send` sends from your own address, so a send to `channel_address`
(after your approval) becomes a channel turn — no tier escalation: the tools
are `Trusted`, the channel `SemiTrusted`. Gate commands by email are honoured
only from you (or `team_command_allowed_senders`); the daemon's `ResolveGate`
doesn't check who owns the mission, so the frontend does.

**Signal.** A message is a turn only from `allowed_senders`, as a 1:1 text
message, when signal-cli reports the sender's identity key as
`TRUSTED_VERIFIED` — the operator compared the safety number with their phone
(`aivyx-pa signal verify`). signal-cli itself runs with its default
on-first-use trust (a new key is `TRUSTED_UNVERIFIED`), so the check is
pa's: only `TRUSTED_VERIFIED` drives a turn, and a changed key (a
re-registered or SIM-swapped number) isn't verified, so it's refused
until verified again. An
allowed sender with an unverified key gets one reply per run asking to
verify; everyone else, and group messages, are ignored. signal-cli is a
separate process the operator runs (libsignal is AGPL and can't be linked
into BUSL-1.1 code): pa talks JSON-RPC to it over a Unix socket in the
instance's signal tool folder and holds no Signal credential. That socket
gives whoever can open it full control of the assistant's Signal account
(any process running as the operator's UID, and the sandboxed tool), which
is why it lives in the instance's private tool folder. Gate commands by
Signal (through the daemon) are honoured from any verified `allowed_senders`
entry, as on Matrix — list only yourself there. `signal.send` (scope
`message.send`, `Trusted`-only, approval on every call unless `[access]
confirm_destructive = false`) can only message numbers in `send_to`, and only
once pa sees their key as `TRUSTED_VERIFIED`, so a hijacked agent can't
message strangers from the assistant's number.

### 5.9 Adversarial co-tenants

A second OS user on the same machine who has been granted access
to the operator's home directory, runtime directory, or store file
defeats the OS-level identity model. The fix is the OS's job:
don't share UIDs. Aivyx PA does not enforce isolation between OS
users of the same instance because — per `PRODUCT.md` P1 — there
is no such thing as a multi-tenant Aivyx PA instance.

### 5.10 `aivyx-desktop`'s unmaintained GTK3 dependency stack (Linux)

`aivyx-desktop` (the native desktop shell, opt-in, not the daemon or
any operator-facing security boundary described elsewhere in this
document) links `tao` + `wry` + `tray-icon` for its window, embedded
webview, and system tray on Linux. All three transitively pull the
`gtk-rs` GTK3 bindings (`gtk`/`gdk`/`atk`/`glib` and their `-sys`
crates), which carry 11 separate RustSec "unmaintained" advisories
(the GTK3 gtk-rs generation stopped receiving updates after `0.18.x`)
plus one real unsoundness bug, `RUSTSEC-2024-0429`: unsound
`Iterator`/`DoubleEndedIterator` impls on `glib::VariantStrIter`.

**Confirmed 2026-08-27, not just re-read from an older note:** the
*latest* published versions of all three consuming crates as of this
check (`tao 0.37.0`, `wry 0.56.1`, `tray-icon 0.24.2` — each newer
than what `aivyx-desktop` currently pins) still resolve to `gtk 0.18.2`
/ `glib 0.18.5` / `webkit2gtk 2.0.2` on Linux. The tauri-ecosystem
crates have not shipped a GTK4 Linux backend, over two years after the
advisory. A real fix within the current architecture would mean
forking and maintaining patched builds of the whole mutually
version-locked GTK3 binding stack — adopting a maintenance burden
upstream itself hasn't taken on, not a scoped project. The only path
that actually removes the dependency is dropping `aivyx-desktop`'s
embedded-webview model on Linux (e.g. launching the Studio in the
operator's default system browser instead), which is a genuine
architectural change to that crate, not a dependency bump — not
undertaken here.

**Accepted, monitored, not fixed.** `aivyx-desktop` is an optional,
separately-packaged shell (excluded from the CLI's `dist` build,
`crates/aivyx-desktop/Cargo.toml`'s own `dist = false`) around the same
local Studio the daemon already serves over the (auth-gated, see
Gatehouse) Web UI — it adds native chrome, not a new trust boundary or
attack surface beyond "an unmaintained GTK3 binding is loaded into an
opt-in native process on the operator's own machine." Revisit if/when
`tao`/`wry` ship a GTK4 Linux backend, or if the desktop shell's
webview model changes for other reasons.

### 5.11 Operator-only IPC operations from a process the model drives (known gap)

The daemon socket's `0600` mode is the operator boundary (§3): anything
that can connect to it is treated as the operator. The operator-only
operations behind it (approving or rejecting field-notes proposals,
setting secrets and their bindings, access and autonomy changes, running
a playbook with no approval prompt) are
therefore only out of the model's reach while nothing the model drives
can open that socket. "Only the operator approves" (field notes, A27)
and "only the operator sets secrets and their bindings" (A26) hold only
while shell confinement holds:

- **Holds:** Linux with the default `[sandbox]`: `shell.exec`, `git.*`
  and the loop gate can't create an `AF_UNIX` socket (seccomp).
- **Does not hold:** macOS (`shell.exec` runs unconfined,
  `NoopConfiner`); `[sandbox] allow_unix_sockets = true`; `[studio]
  insecure_no_auth = true` (the Studio WebSocket then needs no token, so
  a command that can reach the port can drive it); MCP stdio servers that
  can run commands, which pa starts unconfined; and `[[tool_process]]`
  entries that can run commands and have no sandbox wrapper, which are
  unconfined too. (An MCP server doesn't inherit pa's secrets from the
  environment, but it can read what you can. That it gets `XDG_RUNTIME_DIR` is
  incidental: being unconfined is what matters, and the socket path can
  be found without it.)

pa sets `AIVYX_CODER_NO_FIELD_NOTES=1` in every process it starts for the
model (`shell.exec`, `git.*`, the loop gate, tool processes, MCP stdio
servers, spawned aivyx-coder workers), which aivyx-coder honours: a guard
against the model naively running `aivyx-coder notes approve`, not a
boundary. A command can unset it, and an operator sandbox wrapper that
clears the environment (such as `bwrap --clearenv`) drops it.
`AIVYX_AGENT_COMMAND=1` is set in the same places and has the same limits: it
tells any program that an agent started it, and Aivyx Wardcorn's `wardcorn` then
refuses to run.

**Reports to Aivyx Wardcorn (Linux).** When the file, data, workspace or Git
tools or the text check of `shell.exec` refuse a path, pa sends one message
to `~/.local/state/aivyx-wardcorn/report/socket` (`aivyx-report`): the kind
(read or write), the path and the tool's name. It goes one way and never
waits; the refusal doesn't depend on it. Listings, searches, a path outside
the tool's folder and what Landlock refuses inside a command aren't reported.
Commands can't send reports themselves: `shell.exec`'s sandbox refuses Unix
sockets.

**Planned hardening:** an operator token (like Studio's) required for
operator-only IPC operations, so reaching the socket is no longer enough
to approve or change them.

## 6. Property summary

For operators asking "what should I be able to assume about a
running Aivyx PA daemon":

1. **Confidentiality at rest:** Yes, against anyone without the
   passphrase. AEAD + Argon2id.
2. **Tamper-evidence of the audit chain:** Yes. HMAC-SHA256 chain,
   genesis-seeded, JCS-canonical, cold-verifiable offline.
3. **Authority bounding by tier:** Yes. The agent cannot exceed
   the tier ceiling for a turn, full stop.
4. **Authority bounding by role:** Yes. The operator's role config
   (`aivyx-pa.toml`) attenuates further per the single-inheritance
   tree (`PRODUCT.md` P7, P9).
5. **No silent self-modification:** Yes. Reflection writes go
   through operator-approved gates.
6. **No hosted control plane:** Yes. Model calls go
   straight to a local model server (every URL is checked local); storage stays on the operator's
   hardware (`PRODUCT.md` G6, N5).
7. **Container-level sandboxing of tools:** **Partial.** `shell.exec`
   and `git.rs`'s three tools (`git.status`/`git.diff`/`git.commit`)
   confine every spawned child process with Landlock + seccomp-bpf
   (`aivyx-confine`, on by default — there is no config option to turn
   confinement itself off; `[sandbox] require_enforcement`, default
   `true`, only governs whether a *failure* to establish the Landlock
   ruleset fails the spawn closed or lets it run unconfined; the
   `allow_unix_sockets` / `share_system_tmp` /
   `allow_leaving_process_group` opt-outs, all default `false`, each
   relax one part of the sandbox described in §4.1 item 5) — see
   §5.6. A `[git] repos` entry whose `.git` is a file (a linked git
   worktree or submodule, pointing at a gitdir elsewhere) is refused by
   every `git.*` tool: confinement scoped to the repo can't reach that
   gitdir, and the earlier fallback — running such repos unconfined —
   let a confined `shell.exec` write a `.git` file pointing at a gitdir
   it planted, so the next `git.*` call ran its hooks outside the
   sandbox (2026-10-04 audit). `[[tool_process]]`/MCP external tool
   processes remain on the separate, pre-existing operator-configured
   `bwrap`/`firejail`/`docker` wrapper mechanism (`aivyx-tool/src/
   sandbox.rs`, Phase 52/55/180); that mechanism is opt-in/preset-based,
   not the `aivyx-confine` boundary described here.
8. **Prompt-injection content scanning:** **Partly.** Untrusted
   content (web fetches, file reads, MCP and integration output) is
   fenced as data (Bulwark) and scanned for known injection phrasings
   by `aivyx-injection-guard` (Picket); a match escalates the turn for
   operator review. The scan is pattern-based, so a novel phrasing can
   pass it, and it does not catch an attack that stays within the
   role's legitimate authority (§5.3). Operators remain responsible for
   what they grant a role authority to do.
9. **Defense against a compromised OS user:** **No.** Outside scope.

## 7. Reporting a vulnerability

If you find a way to break any "Yes" in section 6, or any defense
in section 4, please open an issue or contact the maintainers
privately. Do not publish exploits against the audit chain, the
storage cipher, or the capability check before the maintainers
have had a chance to ship a fix; the operator population is small
enough that responsible disclosure makes a real difference.

## 8. Document discipline

This file is a draft until reviewed alongside `DESIGN.md` D4 + D5
and `PRODUCT.md` P1 + P6 + P10 + P12. When it lands as
non-draft, treat it the way the phase journals treat their
contract documents: edits go through a phase commit so drift is
visible. Section 4 grows when new defenses ship; section 5 shrinks
when forward commitments deliver (notably P12).
