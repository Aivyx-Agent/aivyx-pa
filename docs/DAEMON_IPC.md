## Aivyx PA Daemon IPC Protocol — Phase 16

A cross-phase reference document specifying the IPC protocol shape
that the daemon (Phase 16+) and all frontends communicate over.
Settled during Phase 16 (Daemon Migration phase 1 of N). Future
daemon phases inherit these decisions as givens; changes require a
protocol-version bump and a documented migration path.

For the product commitment this protocol delivers against, see
[`../PRODUCT.md` P4](../PRODUCT.md) (Daemon-Default Architecture).
For the phase journal, see [`PHASE_16.md`](archive/phases/PHASE_16.md).

---

### Transport

**Unix domain socket** at a well-known path:

```text
$XDG_RUNTIME_DIR/aivyx-pa/daemon.sock      (preferred)
$HOME/.local/share/aivyx-pa/daemon.sock     (fallback when XDG_RUNTIME_DIR is unset)
```

The daemon creates the socket file with mode `0600`, owned by the
daemon's effective UID. Per P4.4, any process that can read the
socket file is by definition the operator. The daemon verifies
peer identity via `SO_PEERCRED` on Linux (UID match); other
platforms are deferred to their respective porting phases.

The daemon removes (unlinks) any stale socket file at startup
before binding. A frontend that finds no socket file (or gets
`ECONNREFUSED`) knows no daemon is running.

---

### Wire format

**Length-prefixed JSON frames.** Each frame is:

```text
┌──────────────────┬──────────────────────────────────────┐
│ 4 bytes          │ N bytes                              │
│ big-endian u32   │ UTF-8 JSON payload                   │
│ (payload length) │                                      │
└──────────────────┴──────────────────────────────────────┘
```

- **Max payload size:** 16 MiB (16,777,216 bytes). A frame whose
  length prefix exceeds this limit is a protocol error; the
  receiver closes the connection.
- **No trailer, no compression, no TLS.** The socket is local-only
  and OS-permission-protected; encryption is unnecessary. Compression
  is unnecessary at LLM-token-rate throughput.
- **`serde_json`** is the serialization library (already in the
  workspace). Zero new dependencies.

The choice of JSON over a binary format is deliberate for Phase 16:
the PoC's primary value is debuggability (inspect frames with a hex
dump or `socat`), not throughput. A future phase may upgrade to a
binary format by bumping the protocol version; the transport and
framing decisions survive that swap.

---

### Message types

Three top-level message envelopes flow over the socket. Each is a
JSON object with a `"type"` discriminator field.

#### `FrontendMessage` (frontend → daemon)

| Variant          | Payload fields                  | Semantics                                                |
|------------------|---------------------------------|----------------------------------------------------------|
| `StartSession`   | `role: Option<String>`          | Request a new session under the named role (or default).  |
| `SubmitInput`    | `session_id: String`, `text: String`, `mission_id: Option<String>` | Send one user input line. When `mission_id` is set and the turn escalates, the daemon creates a gate on that mission and emits `ApprovalGate`. |
| `CancelTurn`     | `session_id: String`            | Request cancellation of the in-flight turn.              |
| `ResolveGate`    | `mission_id: String`, `gate_id: String`, `approved: bool` | Operator resolves a pending mission approval gate. |
| `Disconnect`     | *(none)*                        | Graceful frontend disconnect. Daemon may keep the session alive. |

#### `DaemonMessage` (daemon → frontend)

| Variant           | Payload fields                        | Semantics                                                    |
|-------------------|---------------------------------------|--------------------------------------------------------------|
| `SessionStarted`  | `session_id: String`                  | Acknowledges `StartSession`; the session is ready for input. |
| `StreamEvent`     | `session_id: String`, `event: StreamEventPayload` | One streamed event from the turn loop.          |
| `TurnComplete`    | `session_id: String`, `outcome: String` | Terminal frame for a turn. `outcome` is human-readable, and is **authoritative** — the turn loop's own post-processing (a final-message floor, Candor's claim-check, an identifier-fidelity check) only ever touches `outcome`'s underlying `final_message`, never the raw `StreamEvent::Text` chunks a frontend may have already displayed. An adapter that renders the streamed text directly (POLISH_WAVES.md sub-project 4's own finding — 6 first-party surfaces did exactly this) can silently show a *pre-correction* answer. Reconcile the two with `turn_outcome_correction`/`concat_text_events` in `aivyx-ipc`'s `protocol.rs` — every first-party frontend now does. |
| `Error`           | `code: String`, `message: String`     | Protocol-level or session-level error.                       |
| `MissionCreated`  | `mission_id: String`                  | Acknowledges mission creation.                               |
| `MissionStateChanged` | `mission_id: String`, `state: String` | Mission transitioned to a new state.                      |
| `GateResolved`    | `mission_id: String`, `gate_id: String`, `approved: bool` | Gate resolution confirmed. When `approved`, the mission goes on with a turn: `StreamEvent`s and a `TurnComplete` follow. |

#### `DaemonLifecycleEvent` (daemon → frontend, separate from `DaemonMessage`)

| Variant           | Payload fields                  | Semantics                                             |
|-------------------|---------------------------------|-------------------------------------------------------|
| `DaemonReady`     | `version: String`               | Sent once after the frontend connects.                |
| `ShuttingDown`    | `reason: String`                | Daemon is shutting down; frontend should disconnect.  |

Per Phase 16 Q4 resolution (a): lifecycle events are a **separate
message type** from `DaemonMessage`. The frontend's IPC receive
loop demuxes on the `"type"` discriminator into three categories
(`FrontendMessage`, `DaemonMessage`, `DaemonLifecycleEvent`). This
keeps `StreamEvent` in `aivyx-core/src/lib.rs` untouched and
preserves the production-core streak.

---

### `StreamEventPayload`

The `StreamEventPayload` carried inside `DaemonMessage::StreamEvent`
is a JSON-serializable mirror of `aivyx_core::StreamEvent<'a>`. The
core enum uses borrowed references (`&str`, `&[u8]`) and is not
`Serialize`; the IPC layer defines an owned, serializable counterpart
that converts to/from the core type at the process boundary.

| Variant              | Fields                                                 |
|----------------------|--------------------------------------------------------|
| `Text`               | `text: String`                                         |
| `Status`             | `status: String`                                       |
| `ToolCallStarted`    | `tool_id: String`, `tool_name: String`, `input: Value` |
| `ToolCallFinished`   | `tool_id: String`, `tool_name: String`, `outcome_summary: String` |
| `ToolOutput`         | `tool_id: String`, `tool_name: String`, `chunk: String` |
| `ApprovalGate`       | `mission_id: String`, `gate_id: String`, `reason: String`, `scope: Option<String>` |
| `ModelRouted`        | `model: String`, `task: String`, `reason: String` — daemon-only; see the routing visibility addendum |
| `CloudConsentRequested` | `model: String`, `endpoint: String`, `why: String`, `estimated_tokens: u32`, `can_allow_here: bool` — daemon-only; see the routing visibility addendum |

`Attachment` is excluded from the Phase 16 PoC. Binary payloads
over JSON require base64 encoding; the complexity is deferred to a
phase that actually exercises attachments over IPC.

---

### Error model

Every `FrontendMessage` that expects a response gets exactly one
terminal frame (`SessionStarted`, `TurnComplete`, or `Error`) plus
zero or more intermediate `StreamEvent` frames between
`SubmitInput` and `TurnComplete`. A frontend that receives `Error`
in response to `StartSession` knows the session was not created.

While a turn runs the daemon also reads `CancelTurn`, `ResolveApproval` and
`Query`, and answers a query at once (so between two `StreamEvent`s) unless a
change sent before it is still waiting. Every other message waits for the end
of the turn, in order.

Error codes are short string tags, not numeric. Phase 16 defines:

- `"invalid_message"` — the daemon could not parse the frame.
- `"unknown_session"` — `session_id` does not match a live session.
- `"no_mission_store"` — `ResolveGate` received but no mission store configured.
- `"gate_create_failed"` — escalation→gate creation failed (missing mission, wrong state).
- `"gate_resolve_failed"` — gate resolution failed (missing mission/gate, wrong state).
- `"internal"` — catch-all for unexpected daemon-side failures.

### Escalation→gate turn-loop wiring (Phase 23)

When a `SubmitInput` carries a `mission_id` and the agent's turn returns
`TurnOutcome::Escalated`, the daemon:

1. Loads the mission from redb.
2. Creates a `GateRecord` via `mission::add_gate`, transitioning the
   mission to `GatePending`.
3. Emits `StreamEventPayload::ApprovalGate` to the frontend.
4. Sends `TurnComplete` with outcome `"escalated: <reason>"`.

When the frontend sends `ResolveGate` with `approved: true`, the daemon:

1. Resolves the gate, transitioning the mission back to `Running`.
2. Sends `GateResolved`.
3. Starts a new turn with the approval context as input, streaming
   events and ending with a second `TurnComplete`.

When rejected, the mission transitions to `Failed` and no resume turn
occurs.

---

### Auth model

**OS-user ownership per P4.4.** The daemon sets the socket file to
mode `0600`. On Linux, the daemon additionally verifies via
`SO_PEERCRED` that the connecting process's effective UID matches the
daemon's own UID. A UID mismatch is a hard `Error` and the
connection is closed immediately.

There is no Aivyx PA-level password, token, or challenge-response
handshake. Per P6, identity equals OS user.

---

### Protocol versioning

The `DaemonReady` lifecycle event carries a `version` string. Phase
16 defines version `"0.1"`. The frontend checks the version on
connect; a version mismatch is a warning (not a hard error) in
Phase 16, becoming a hard error once the protocol stabilizes in a
future SDK phase.

---

### Decisions record (for PHASE_16.md cross-reference)

| Question | Resolution | Rationale |
|----------|------------|-----------|
| **Q3** — Wire format | **(a)** Hand-rolled length-prefixed JSON | Debuggability over throughput for the PoC phase. `serde_json` already in tree. Zero new deps. |
| **Q4** — Daemon lifecycle shape | **(a)** Separate message type, never crosses `StreamEvent` | Preserves production-core streak. Frontend demuxes on `"type"` discriminator. |

---

## Phase 47 addendum — Query/QueryResponse envelope

> *Section added at Phase 54 to document the Phase 47 protocol
> extension. The Phase 47 changes are additive — any Phase 16
> frontend that didn't ask Query questions continued to work
> unchanged.*

Phase 47 added a **read-only inspection-query layer** on top of
the existing event-stream IPC. The daemon's state — active
sessions, persisted missions, the audit chain — became
introspectable from any connected frontend without going
through the turn loop.

### Wire shape

Two new variants on the existing envelopes:

```rust
// Frontend → Daemon
FrontendMessage::Query { id: String, payload: QueryPayload }

// Daemon → Frontend
DaemonMessage::QueryResponse { id: String, payload: QueryResponsePayload }
```

`id` is a caller-supplied correlation string. The daemon echoes it
verbatim in the response so concurrent queries can be
demultiplexed.

### `QueryPayload` variants

| Variant | Returns | Notes |
|---|---|---|
| `ListSessions` | `Vec<SessionSummary>` from in-memory `DaemonState.sessions` | One entry per session started on a live connection: id, channel, trust tier, created / last-active (ms) and `frontend` (the client's `FrontendType`, `None` from older daemons). A connection's sessions are removed however it ends, `Disconnect` included. |
| `ListMissions` | `Vec<MissionSummary>` from `KeyDomain::Missions` | Walks the redb scan; cheap at typical operator scales. |
| `GetMission { mission_id }` | `Option<MissionDetail>` | `None` is not an error — it means the id is absent. |
| `ListAuditEntries { from_seq, limit }` | `(Vec<AuditEntrySummary>, total_len)` | Server caps `limit` at 500 (Phase 47 Q3). `total_len` lets the frontend show "showing N..M of T." |
| `VerifyAuditChain` | `{ ok: bool, entries_verified: u64, error: Option<String> }` | Runs `HmacChainLog::verify`. Tamper detection by walking the chain offline. |

### Authorization

**No capability check at the query layer.** The IPC socket is
`mode 0600` owned by the operator UID; anyone who can `read(2)`
the socket *is* the operator by definition (P6 +
`THREAT_MODEL.md` §4.4). Gating queries against `audit.read`
would only check the operator's own role envelope against their
own inspection — not the threat model.

This is the **Q2 resolution** from Phase 47's open doc and is
documented inline at `aivyx-channel::daemon_server::handle_query`.

### Audit entry projection

`AuditEntrySummary` is a flattened view of `SignedEntry`:

```rust
pub struct AuditEntrySummary {
    pub seq: u64,
    pub appended_at_unix_ms: u64,        // SystemTime → millis at the IPC boundary
    pub event_type: String,              // "ToolCall" / "ScopeDenied" / etc.
    pub event: serde_json::Value,        // the structured event body
    pub mac_hex: String,                 // hex-encoded HMAC tag for display
}
```

The wire schema deliberately holds the event body as
`serde_json::Value` so new `AuditEvent` variants land additively
without bumping the protocol version. Frontends that don't
recognize an event type can render `event_type` + the raw JSON.

### Frontend perspective

The Web UI (Phase 47) uses these queries to render the Missions,
Audit, and Sessions tabs. Third-party frontends — including the
Phase 48 Python channel reference — get the same surface via
the same wire format. See `CHANNEL_SDK.md` §4 (the message
envelope cheatsheet has `Query` and `QueryResponse` listed
alongside the event-stream variants).

### Forward compatibility

New `QueryPayload` and `QueryResponsePayload` variants land
additively. The recommended posture for frontends is the same
as for `DaemonMessage` and `StreamEventPayload`: decode by tag,
skip unknown variants gracefully. The Phase 48
`examples/python-channel/` reference adapter demonstrates the
pattern.

## Phase 102 addendum — `GetToolStats` tool-observability query

`QueryPayload::GetToolStats { window_secs: Option<u64> }` is a
read-only query backing the `aivyx-pa tools` CLI subcommand.
`window_secs = None` scopes the answer to the whole audit
chain; `Some(n)` to `ToolCall` events from the last `n`
seconds.

The daemon answers with `QueryResponsePayload::ToolStats {
tools: Vec<ToolStat> }`. It joins two sources: the registered
tool set, snapshotted from the `ToolRegistry` at daemon
construction, and the audit chain, walked and folded over
`AuditEvent::ToolCall` events keyed by `scope_used.base()` —
the stable capability base (`fs.read`, `net.fetch`), not the
per-process `tool_id`. Each `ToolStat` row carries `name`,
`description`, `scope_base`, `registered` (false = a base with
call history but no currently registered tool), `calls`, a
per-outcome `outcomes` map (`completed` / `failed` / `denied`
/ `not_in_role` / `requires_escalation`), and
`total_duration_ms`. Rows are ordered by call count
descending, then name ascending.

The query returns `QueryError { code: "no_audit_log" }` on a
daemon with no audit log configured — the same posture as the
audit-entry queries.

## Sub-project 8 addendum — `GetMcpServerCallStats` per-MCP-server query

`QueryPayload::GetMcpServerCallStats { window_secs: Option<u64> }` is a
read-only query backing the Studio MCP panel's rolling health chip.
`window_secs = None` scopes the answer to the whole audit chain;
`Some(n)` to `ToolCall` events from the last `n` seconds — same
convention as `GetToolStats`.

The daemon answers with `QueryResponsePayload::McpServerCallStats {
servers: Vec<McpServerCallStats> }`. Unlike `GetToolStats` (which
groups by `scope_used.base()`, the stable capability base — `"mcp.call"`
for every MCP-bridged tool call regardless of server), this query
groups by the MCP server name recovered from the scope's qualifier
(`mcp.call:<server>:<tool>`, split from the left) — closing the gap
where `GetToolStats` alone can't distinguish one configured
`[[mcp_server]]`'s health from another's. Each `McpServerCallStats` row
carries `server_name`, `calls`, a per-outcome `outcomes` map (only
`completed`/`failed` are reachable for `mcp.call`-scoped entries — see
`McpServerCallStats`'s own doc comment in `aivyx-ipc`), and
`total_duration_ms`. No registry join: a server with zero calls in the
window has no row at all — the caller (Studio's `McpPanel`) joins this
against its own `GetMcpStatus` server list client-side to render a
"no recent activity" state for a configured-but-unused server.

The query returns `QueryError { code: "no_audit_log" }` on a daemon
with no audit log configured — the same posture as `GetToolStats`.

## Routing visibility addendum (B1) — routed-model and cloud-consent events; routing queries

Additive: adapters skip stream-event kinds they don't know (the Channel
SDK contract), so older front ends are unaffected.

### Stream events

Both are daemon-only — there is no core `StreamEvent` counterpart — and
both are sent after the turn's own events, before `TurnComplete`.

**`ModelRouted { model, task, reason }`** — the model routing last chose
for this conversation (`Router::last_decision`), sent after every turn
once the conversation has a routed call. `model` is `id@endpoint`,
`task` the routed call's kind (`chat`, `plan`, …), `reason` the router's
human sentence. Never sent with `[routing]` off, or before the
conversation's first routed call.

```json
{"kind": "ModelRouted", "model": "qwen3:8b@default", "task": "chat",
 "reason": "…"}
```

**`CloudConsentRequested { model, endpoint, why, estimated_tokens,
can_allow_here }`** — the turn stopped to ask for consent to use an endpoint labelled
`locality = "shared"` (A15 `ask` mode; since 2.0 that is a server the
operator marked less trusted, never a hosted provider; the wording
below says "less trusted". The wire names keep their 2.0 spelling in 2.1: `CloudConsentRequested`, `cloud_allowed`, `AllowCloudEscalation`; a 2.1 daemon also accepts the `Shared…` spellings, and 3.0 switches the names). `model` is the model id, `endpoint` the
`[routing.endpoints.*]` name, `why` plain words (`no local model can
handle this request`, `this kind of request is set to use a less-trusted endpoint`,
`the local model got stuck`), `estimated_tokens` what would be sent.
`can_allow_here` is `true` when the session's channel is Trusted or
Kernel — the channels `/allow-shared` accepts consent from.

```json
{"kind": "CloudConsentRequested", "model": "big-local-model",
 "endpoint": "shared", "why": "no local model can handle this request",
 "estimated_tokens": 12578, "can_allow_here": true}
```

When the event is sent, the `TurnComplete` outcome text is replaced by
the same request worded for the channel (no `LLM error:` framing), so a
front end that ignores the event still shows it:

- `can_allow_here`: "This would use `<model>` on the `<endpoint>` endpoint, which you
  marked less trusted (`locality = "shared"`), because `<why>`. About
  `<N>` tokens — this conversation plus the assistant's instructions —
  would be sent there. Send /allow-shared to allow it for this
  conversation, then resend your message."
- otherwise: the same first two sentences, then "Only the operator can
  allow a less-trusted endpoint — from the terminal (`/allow-shared`) or
  the Studio."

A consent request never outlives its turn: the daemon drops any request
left for the conversation before the turn runs, and takes it after. It
is shown only when the turn's outcome actually carries it — a routed
side call that stopped for consent while the turn still answered never
replaces the answer.

### Queries

**`GetRoutingStatus { session_id: Option<String> }`** →
`RoutingStatus(RoutingStatusView)`. Built by the same function as the
`routing.status` tool. Fields: `enabled`, `default_model`
(`id@endpoint`), `candidates` (each `model`, `tier`, `capabilities`,
`unknown_capabilities`, `context_window`, `availability`, `residency`:
`loaded` / `needs_load` / `wont_fit` / `null`), `vram_total_bytes`,
`vram_available_bytes`, `escalation_mode` (`off` / `ask` / `auto` /
`never`), `classifier_enabled`, and — for the given session — `session`
(`session_id`, `current_model`, `pinned`, `last_model`, `last_reason`,
`tainted`, `cloud_allowed`). With routing off the answer is `enabled:
false` with empty lists and `escalation_mode: "off"`, never an error. A
`session_id` that isn't a session UUID is `QueryError { code:
"invalid_session" }`.

**`SetRoutingPin { session_id: String, model: Option<String> }`** →
`RoutingPinned { model: Option<String> }` (the resolved `id@endpoint`,
or `None` after unpinning). `model` is `id@endpoint`, or a bare id
served by exactly one endpoint — resolved like `aivyx-coder`'s `/model`.
Errors (`QueryError`):

| `code` | `message` |
|---|---|
| `routing_disabled` | "Model routing commands are not available here — they need `[routing] enabled = true`." |
| `unknown_model` | "No model `<arg>` — see /models." or "`<id>` is served by several endpoints (a@x, b@y) — use id@endpoint." |
| `invalid_session` | "`<id>` is not a session id" |
| `unknown_session` | "no session `<id>` is active on this daemon" |

Trust: the same as the other Studio settings queries — the socket's
`0600` mode is the auth boundary. A pin changes which local model a
conversation uses; it never grants escalation to a shared endpoint (A15 unchanged).

## Chat approvals addendum — pause, ask, continue

A chat tool call that needs the operator's approval (a delete or overwrite, a
`git.commit`, a confirm-first tool such as `kitchen.order.send`, or a withheld
integration write) can pause the turn and ask, instead of ending it
`Escalated`. A connection opts in; nothing changes for one that doesn't.

| Direction | Message | Fields | Meaning |
|---|---|---|---|
| frontend → daemon | `SetApprovals` | `enabled: bool` | This connection can show approval prompts. Off unless sent. The terminal chat, the terminal UI and the Studio's web server send it; the chat-app frontends don't. |
| daemon → frontend | `StreamEvent` › `ApprovalRequest` | `request_id`, `tool`, `summary`, `input`, `reason`, `expires_in_secs` | A call is paused. `summary` is one line (`fs.delete todo.md`), `input` the exact arguments that will run. |
| frontend → daemon | `ResolveApproval` | `request_id: String`, `approved: bool`, `note: Option<String>` | The answer. `note` says why not, and the model is told it (at most 2,000 characters; ignored on a yes; an older daemon ignores it). An unknown or already-expired `request_id` is ignored. |

While a turn runs, the daemon keeps reading the connection: `CancelTurn` and
`ResolveApproval` take effect immediately; any other frame is handled after the
turn, in order. No answer within `expires_in_secs` (600) denies the call; a
cancelled turn or a closed connection denies it at once. On approval the exact
paused call runs and the turn continues; on denial the model is told the
operator declined (and the note, when there is one) and the turn continues. Both are recorded on the audit chain
(`ApprovalRequested`, `ApprovalResolved`).

## Command Center addendum — reminders and the briefing

Phase 186 added `QueryPayload::GetReminders` (no fields) →
`QueryResponsePayload::Reminders { reminders: Vec<ReminderView> }`, the
read-only reminders list behind the TUI Dashboard and the Studio Reminders
screen, but never got a `DAEMON_IPC.md` entry of its own. It's documented
here alongside the two mutations and the query that built on it.

**`GetReminders`** → `Reminders { reminders }`. Each `ReminderView` carries
`id`, `due_unix`, `message`, `notify_targets` (channel/target strings the
reminder also notifies, may be empty) and `created_unix`. The daemon
returns them soonest first (`ReminderStore::list` sorts by `due_unix`, then
`id`).

**`CompleteReminder { id: String }`** and **`SnoozeReminder { id: String,
secs: u64 }`** → both answered by `ReminderUpdated { id, ok, due_unix }`.
`CompleteReminder` cancels the reminder (`due_unix: None` on success);
`SnoozeReminder` cancels it and re-sets it with the same message and
targets, due `secs` seconds after its due time — or after now, if it is
already due — so a snooze never brings it earlier (`due_unix: Some(new_time)`). An
unknown `id` gives `ok: false` for either. Both are **operator activity**
(see below).

**`GetBriefing`** (no fields) → `QueryResponsePayload::Briefing { briefing
}`, the Command Center logbook's one query. `Briefing` (`aivyx-ipc/src/
briefing.rs`):

| Field | Meaning |
|---|---|
| `last_active_unix` | End of the operator's *previous* visit; `None` before any activity has ever been recorded. |
| `window_start_unix` | Where the log below starts. |
| `window_capped` | `true` when the window was cut back to 7 days. |
| `spend_24h_usd` | Rolling 24 h `LlmCost` spend; `None` if the audit chain couldn't be read. |
| `spend_untracked` | `true` when some model priced into `spend_24h_usd` has no known rate (`Pricing::cost_of`'s `priced: false`), so the total is a lower bound, not the real spend. A genuinely free local model (`priced: true, usd: 0.0`) does not set this. |
| `memory_topics` | Operator-visible memory topic count; `None` without a memory substrate. |
| `needs_you` | `Vec<NeedsYouItem>` — approvals, proposals, failures (a routine that failed several times is one item, "failed N times") and reminders coming up in the next 2 hours (plus any already due the reminder driver hasn't fired yet; soonest first, `detail` = "due in 25 min" / "due in 1 h 10 min" / "due now"), each with a `NeedsYouAction` (`MissionGate`, `TeamGate`, `ParkedStep { id, preview }`, `Review`, `Reminder`, or `Look`) and a `link` to the screen that owns it. |
| `log` | `Vec<LogEntry>`, oldest first, capped at 12 (`briefing::LOG_CAP`). Each has `at_unix`, a first-person `sentence`, `warn` (show the time in the warn colour), and a `link`. |
| `log_more` | Older log lines left out of `log`; 0 when nothing was cut. |
| `coming_up` | `Vec<UpcomingItem>` — `at_unix: Option<i64>` (`None` for work already in progress), `sentence`, `link`. |

`GetBriefing` is answered by the per-connection loop (`handle_connection`),
which is also the one place that holds the operator-activity clock — not by
the shared `handle_query` dispatcher the other `QueryPayload` variants go
through. It is **read-only** and does not itself count as activity.

**`GetParkedSteps`** (no fields) → `ParkedSteps { steps }`: every step an
unattended run parked for review (its area is `supervised`), newest first,
as `aivyx_ipc::parked::ParkedStep` — `id`, `tool`, `input` (the exact
arguments), `summary`, `reason`, `area`, `origin` (the run that parked it),
`trust_tier`, `parked_at`, `state` (`pending` | `approved` | `denied` |
`lapsed` | `failed`), `resolved_at`, `result`, and for pending steps a fresh
`preview` of what the step touches now. Pending steps older than
`[autonomy] review_expiry_days` lapse when read.

**`ResolveParkedStep { id, approve }`** → `ParkedStepResolved { step }`.
Approve runs the step once, exactly as parked, at its original trust tier
(`Agent::run_approved_call`, no model); the result lands in `state`
(`approved` or `failed`) and `result`. Deny marks it `denied`. A step that
isn't pending (or doesn't exist) gives `QueryError { code:
"resolve_parked_step_failed" }`; with no area supervised both queries give
`QueryError { code: "parked_steps_unavailable" }`. Both are answered by the
connection loop, like `GetBriefing`; `ResolveParkedStep` is **operator
activity**.

### The work board (A20, preview)

Eighteen queries over `aivyx_ipc::board` types, answered by the connection loop
before `handle_query` (like the parked steps). Reads: **`BoardSnapshot`** →
`Board { snapshot }` (goals, projects and tasks) and **`BoardTask { task_id }`**
→ `BoardTask { task }`. Creates: **`BoardCreateGoal { title, description }`**,
**`BoardCreateProject { goal_id, title, description }`** and
**`BoardCreateTask { task }`** (`NewTask`; `review_required` defaults to
`true`) → `BoardCreated { id }`. Changes: **`BoardAssign { task_id, owner }`**
(`owner` is `Role { name }`, `Team`, `Agent { id }` or `null`), **`BoardApprove`**,
**`BoardSendBack { task_id, why }`**, **`BoardCancel`** and
**`BoardComment { task_id, text }`** → `BoardAck`; **`BoardStart { task_id }`**
→ `BoardStarted { mission_id }`. Errors are `QueryError` with `code`
`board_unavailable` (no board service: the daemon has no storage),
`board_not_found`, `board_not_allowed`, `board_bad_state`, `board_empty` or
`board_storage`. The CLI is `aivyx-pa board`.

Standing agents (A21): **`BoardAgents`** → `BoardAgents { agents }` (the
snapshot carries them too); **`BoardCreateAgent { agent }`** (`NewAgent`) →
`BoardCreated { id }`; **`BoardEditAgent { name, agent }`** (`None` keeps a
field; `clear_heartbeat` / `clear_reports_to` clear it; `agent.name` renames),
**`BoardPauseAgent { name }`**, **`BoardResumeAgent { name }`** and
**`BoardRemoveAgent { name }`** → `BoardAck`; **`BoardWakeAgent { name }`** →
`BoardWoke { started }`. A wake runs the agent's tasks one after another, so
the daemon starts it in the background and answers at once with
`started: 0`. `reports_to` and `Owner::Agent { id }` carry ids; the agent
queries find agents by name. `BoardWakeAgent` answers `board_unavailable` when
the daemon runs no heartbeat, and `board_not_allowed` for a paused agent.

Coder workspaces: **`BoardWorkspaces`** → `BoardWorkspaces { workspaces }`
(the snapshot carries them too); **`BoardAddWorkspace { name, path }`** →
`BoardCreated { id }` (the daemon canonicalizes and validates the path and
refuses relative paths); **`BoardRemoveWorkspace { name }`** → `BoardAck`.
`Owner::Coder { workspace }` and `WorksAs::Coder { workspace }` carry the
workspace id; the CLI resolves `coder:<name>` through `BoardWorkspaces`.
Errors use the same `board_*` codes.

### Secret handles

The operator's named secrets (`KeyDomain::UserSecrets`), referenced in tool
input as `{{secret:NAME}}`. Four queries, answered by the connection loop
before `handle_query`, and **operator-only**: no tool can reach them, only
this socket (and the CLI / Studio over it). Set, bind and remove count as
**operator activity**.

- **`SecretList`** -> `Secrets { secrets }`: `SecretInfoWire { name, binding,
  created_at, last_used }` per secret. Never a value.
- **`SecretSet { name, value, binding }`** -> `SecretAck`. Creates or replaces
  a secret. `binding` is `SecretBindingWire { tools, hosts, url_prefixes,
  paths }`; `tools` is required and non-empty. `value` (at least 6
  characters) is write-only: it is redacted in `Debug`, and appears in no
  response, error, audit record or log line.
- **`SecretBind { name, binding }`** -> `SecretAck`. Replaces the binding.
- **`SecretRemove { name }`** -> `SecretAck`.

Errors are `QueryError` with `code` `secret_invalid` (bad name, short value,
bad binding), `secret_not_found`, or `secret_unavailable` (no store, or the
store failed). Every successful change appends `SecretChanged { op, name }`
to the audit chain (the name, never the value) and refreshes the catalog the
planner's system-prompt block reads, so a change shows up on the next turn.

### Field notes

The operator's approved facts about named targets (`KeyDomain::FieldNotes`),
proposed by the model through `field_notes.propose` and approved here. Four
queries, answered by the connection loop before `handle_query`, and
**operator-only**: no tool can reach them. Values are shown to the operator
(they own them) but never appear in an audit record or log line.

- **`NotesList`** -> `Notes { notebook }`: the whole `aivyx_fieldnotes::
  Notebook`, targets, facts and the pending proposal queue included.
- **`NotesOp { op }`** -> `NotesOpResult { result }`. `op` is an
  `aivyx_fieldnotes::Op` (tagged `"op"`): `approve`, `reject`, `set_fact`,
  `remove_fact`, `set_expiry`, `upsert_target`, `remove_target`, `import`.
  `propose` is refused (`Err("the operator channel doesn't propose")`):
  proposals come only from the model's tool. `result` is `Ok(OpResult)` or an
  `Err` string with the refusal text. A conflict (the fact changed after the
  proposal was queued) reads `changed: current value is <current>` and changes
  nothing; send `approve` with `"force": true` to approve over the changed
  fact (`force` defaults to false). An `import` label is reduced to the file's
  basename, at most 200 characters, before it is applied and audited. Every success refreshes the prompt index the
  planner reads.
- **`NotesImportPreview { toml }`** -> `NotesImportDiff { added, changed,
  unchanged, new_targets }`: what importing an export would do against the
  current notebook; changes nothing. `new_targets` is `NewTargetWire { name,
  kind, description, default_ttl_days }`. Apply with `NotesOp` and
  `Op::Import { toml, file }`.
- **`NotesExport`** -> `NotesExported { toml }`.

Errors are `QueryError` with `code` `notes_unavailable` (no store, or the
store failed; the message is generic) or `notes_refused` (a bad import file).
`NotesOp` counts as **operator activity**. Audit events (names only, never a
value): `FieldNoteApproved { target, key, edited }`, `FieldNoteRejected
{ target, key }` and `FieldNoteChanged { op, target, key }` (`op` is `set`,
`remove`, `expiry`, `target`, `remove_target` or `import`; an import's
`target` is the file name). The model-side events `FieldNoteProposed` and
`FieldNoteRead` sit beside them, next to `SecretChanged`.

Playbook audit events (names only: never a step's input, output or a
secret value): a run the agent makes after its one approval records
`PlaybookRunStarted { turn_id, name, run_id, steps }`, one `PlaybookStep
{ turn_id, run_id, n, tool, check, attempts }` per step (`check` is
`passed`, `failed` or `none`) and `PlaybookRunFinished { turn_id, run_id,
outcome }`. A run the operator or a schedule starts records the operator
event `PlaybookRun { name, run_id, outcome, by }` (`by` is `operator` or
`schedule`; a schedule that names a playbook without `unattended = true`
records `outcome` `refused: not unattended`, whether the scheduler or the
agent (checking the copy it plans from) caught it; a run that can't start,
from either, records `refused: couldn't start`, with the reason left out of
the chain, and a schedule's notify targets and log get only a fixed notice
pointing at `aivyx-pa playbook check <name>`).

### Playbooks

The operator's playbooks (A28): `<name>.toml` files in the instance's
playbooks directory. Four queries, answered by the connection loop before
`handle_query`, and **operator-only**: no tool reaches them (the model has
`playbook.list` and `playbook.run`, whose run waits for the operator's
approval of its plan).

- **`PlaybookList`** -> `Playbooks { playbooks }`, sorted by name. Each is a
  `PlaybookEntryWire { name, description, unattended, params, problems }`;
  `params` is `PlaybookParamWire { name, pattern }` (`pattern` may be
  null); `problems` lists, as text, everything that stops it from running:
  a parse error, the validation problems (`check = "TODO"` included), a tool
  this daemon doesn't have, and a step that would start another playbook.
  Empty means ready to run.
- **`PlaybookShow { name }`** -> `PlaybookText { text }`. The file's text as
  written, for a read-only view (the CLI's `show`; the client neutralises
  disguising characters before display). A bad or unknown name is a
  `QueryError` with `code` `playbook_show_refused`. A read, not an operator
  action.
- **`PlaybookRun { name, params }`** -> `PlaybookReport { text, outcome }`.
  `params` is an object of strings (defaults to empty). Asking is the
  approval: nothing is asked, and every step still goes through the normal
  per-call path (capability check, audit, secret substitution and
  scrubbing). The response comes when the run ends; `text` is the scrubbed
  report and `outcome` is `succeeded`, `failed at step N` or `cancelled at
  step N`. A run that can't start (unknown playbook, problems, a missing,
  unknown or bad param, a field note that is missing) is a `QueryError`
  with `code` `playbook_refused` and the reason as `message`; no step ran.
  The run stops between steps (`cancelled at step N`) when the client's
  connection closes (Ctrl-C in `aivyx-pa playbook run`) or the daemon shuts
  down: its cancellation token is a child of the connection's, which the
  connection's reader cancels when it sees EOF (or the connection loop
  ends for any reason). So a client that half-closes its write side
  (`shutdown(SHUT_WR)`) to wait for the response cancels its own run: keep
  the write side open until the `PlaybookReport` arrives. The run doesn't hold up its connection: it runs on
  its own task and its response is written when it ends, so chat, other
  queries and approvals on the same connection are answered meanwhile (a
  run that ends during a chat turn on the same connection is answered when
  that turn ends).
  One run per connection at a time: a second `PlaybookRun` on a connection
  whose run hasn't answered yet is a `QueryError` with `code`
  `playbook_run_busy`, and no step runs.
- **`PlaybookFreeze { session, range, name }`** -> `PlaybookDraft { toml }`.
  Drafts playbook `name` from `session`'s recorded tool calls. The daemon
  agent records, per session and in memory only (lost on restart), the last
  50 calls that completed, each as `{ tool, input }` with the input as the
  model wrote it: before the loop's own keys and before secret resolution,
  so `{{secret:NAME}}` stays a handle. A peer's calls, a playbook's steps
  and `playbook.run` itself are never recorded (freezing a run never gives a
  nested playbook). `range` is `{ "by": "last", "n": N }` or `{ "by": "span",
  "from": I, "to": J }`: calls are numbered from 1, oldest first, both ends
  included. The draft (`aivyx_playbooks::freeze`) has every check `TODO`
  and is never `unattended`. Every input is scrubbed against the operator's
  secret store first, so a secret's value the model typed becomes its
  `{{secret:NAME}}` handle; a store that can't be read refuses the freeze
  (`playbook_freeze_refused`, nothing drafted). The daemon writes nothing; the CLI saves the
  draft and never over an existing file. A bad name, an unknown session or
  a range outside the recorded calls is a `QueryError` with `code`
  `playbook_freeze_refused`; `playbook_freeze_unavailable` means the daemon
  records no calls.

Errors are `QueryError` with `code` `playbooks_unavailable` (no library on
this daemon), `playbook_show_refused`, `playbook_refused`, `playbook_run_busy`,
`playbook_freeze_refused` or `playbook_freeze_unavailable`. `PlaybookRun` and
`PlaybookFreeze` count as **operator activity**; `PlaybookList` and
`PlaybookShow` don't. Each run records the step loop's
`PlaybookRunStarted`, `PlaybookStep` and `PlaybookRunFinished`, then the
operator event `PlaybookRun { name, run_id, outcome, by: "operator" }`.

### Operator activity

The daemon tracks one clock per process (`aivyx-channel::activity::
ActivityClock`), touched whenever a frame decoded off the daemon socket is
one of the things the operator actually *does* — `is_operator_action`'s
list: `SubmitInput` (unless `headless: true` — an automated submit isn't the
operator), `ResolveApproval`, `ResolveGate`,
`ResolvePersonaProposal`, and the `Query` variants `ResolveTeamGate`,
`ResolveParkedStep`, `CompleteReminder`, `SnoozeReminder`, and the board's
decisions `BoardStart`, `BoardApprove`, `BoardSendBack` and `BoardCancel`,
and its agent changes `BoardCreateAgent`, `BoardEditAgent`, `BoardPauseAgent`,
`BoardResumeAgent`, `BoardRemoveAgent` and `BoardWakeAgent`, and its
workspace changes `BoardAddWorkspace` and `BoardRemoveWorkspace`, and the
secret changes `SecretSet`, `SecretBind` and `SecretRemove`, the field-note
changes `NotesOp`, and `PlaybookRun` and `PlaybookFreeze`.
Everything else, `GetBriefing`, `GetReminders`, the board's reads and its
task creates, assigns and comments included, never touches the clock.

- **Visits.** Actions less than 30 minutes apart (`activity::
  VISIT_GAP_SECS`) are one visit. "Last here" is the end of the
  **previous** visit, not the newest action — so approving a card on the
  Command Center never empties its own log out from under the operator.
- **24 h fallback and 7-day cap.** Before any activity has ever been
  recorded, the log window is the last 24 hours. Once there's a previous
  visit, the window starts at its end, but never further back than 7 days
  (`briefing::window`); a capped window changes the log's heading to "In
  the last 7 days".
- **Persistence.** The clock is stored in the encrypted `KeyDomain::
  ChannelState` domain, so "last here" survives a daemon restart.
- **What doesn't count yet.** Only frames arriving over the daemon Unix
  socket are seen by this clock — the CLI chat, the TUI, and the Studio.
  Telegram, Discord and Slack run inside the daemon on a different path and
  don't call into it, so operator turns taken through those channels don't
  register as activity in this version.
