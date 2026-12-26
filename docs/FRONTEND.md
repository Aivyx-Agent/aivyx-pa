# The Studio's design

> **Status:** sections 0 to 5 describe the Studio as it is. Sections 6 and
> later are the contracts of the individual screens, written chapter by
> chapter; where they name the sidebar, the Command Center, the status bar or
> `stitch.css`, read the places, the Line and `studio.css`.

## 0. The idea in one paragraph

Work is a set of paper strips on a dark desk, and a red line across it is
*now*. What's to come is above the line, what's running or done is below, and
what needs a person is pulled out to the right on the line itself, in yellow.
Opening a strip shows the work. The same strips are drawn in the terminal UI,
from the same crate (`aivyx-desk`).

The rules that keep it so:

- **Yellow means "needs you"**, and nothing else is yellow.
- **Red is the now line.** A failure is a darker red, as text. There is no
  colour for success: done is simply done.
- **One shadow**, under the open strip.
- **No text under 16 px**, except labels inside scaled drawings.
- Below 720 px, a strip loses its kind field.

Type is Barlow Semi Condensed, with IBM Plex Mono for code. Both are in the
bundle.

---

## 1. Surface = the Agent (Studio). What's in scope.

The Aivyx PA ecosystem has several surfaces. This contract — and Chapter R — cover
**only the Studio (the agent app)**, the Dioxus→WASM client served by the daemon
at `:7843`.

| Surface | What it is | In this chapter? |
|---|---|---|
| **Studio** | The agent app (chat, missions, dashboard, settings) | ✅ Yes |
| **Genesis** | First-run setup wizard (`aivyx-pa init`) | Roadmap (informs the look) |
| **Unlock** | Vault passphrase screen | Roadmap |
| **TUI** | The ratatui terminal interface | ❌ Later pass |
| **Creator** | Node-based visual flow / agent builder | ❌ Separate product |
| **Nexus** | The agent social network | ❌ Separate product |
| **Marketing** | The public website | ❌ Out of scope |

Delivery is **web-first**: the existing `aivyx-web` bundle, embedded into the
daemon and served on localhost. A Tauri/desktop shell can wrap the *same* app
later; it is not built here.

---

## 2. Layout

```
┌───────────────────────────────────────────────────────────┐
│ mark  Saturday 26 December     Line Memory Team Record …  │
│ Today  Missions  Board  …                    Search  Help │
├───────────────────────────────────────────────────────────┤
│  strips still to come                                     │
│            ┌─ a strip that needs you ─────────────────────┤
│━━ 09:41, now ━━━━━━━━━━━━━━━━━━━━━━━━━━━━ 1 waiting ━━━━━━│
│  strips running, then done                                │
├───────────────────────────────────────────────────────────┤
│ Write a strip  [                    ] Give to team  Send  │
└───────────────────────────────────────────────────────────┘
```

- `places.rs`: the five places, which screens each holds, and the header.
- `line_state.rs`: what the Line knows, and the messages it sends. No
  rendering, so its tests run on the host.
- `line_view.rs`: the Line's strips, pages, answers and the box.
- `slip.rs`: the strip the other places use, and headings by day.
- `record_view.rs`, `documents_view.rs`: the pages of Record. What an audit
  entry says is in `aivyx-desk`'s `record.rs`; a new audit event needs words
  there, and a test fails until it has them.
- `memory_view.rs`, `field_notes_view.rs`: the pages of Memory. The check for
  memories that disagree asks the model, so the daemon answers it beside the
  connection (`spawn_conflict_check`) and the page works on meanwhile.
- `character_view.rs`, `skills_view.rs`, `teams_view.rs`, `playbooks_view.rs`:
  the pages of Team. A suggested change to the character has its words in
  `character_view.rs`; a new `PersonaDeltaCategory` needs some there.
- `settings_view.rs`, `models_view.rs`, `mcp_view.rs`, `tools_view.rs`,
  `secrets_view.rs`, `voice_view.rs`, `guide_view.rs`: the pages of Settings.
  A setting's strip has its value, in words, as its title.
- `setup_view.rs`: Create, and the form for a first character.
- `form.rs`: the rows, choices and Save bar those pages share. What was typed
  stays in the page's state until the daemon has accepted it. A choice that
  widens what the assistant may do asks once more (`SaveFoot`'s `sure`).
- `missions_view.rs`, `board_view.rs`, `schedules_view.rs`,
  `reminders_view.rs`, `loop_view.rs`: the Line's other pages. What is typed
  there is in `Forms` (`form.rs`); a message sent with `send_form` is answered
  in one place, `form::answer`, on the strip that sent it.
- `steps_view.rs`: a mission's steps as a drawing. `when.rs`: a cron pattern
  as a few choices, and back.
- `map_view.rs`: the map of dots and lines that Memory and Graph draw.
- `crates/aivyx-desk`: turns stream events and the briefing into strips; shared
  with `aivyx-tui`. It must compile for wasm32.

An answer button takes a click only once the whole step has been shown and
0.6 s have passed, so a click meant for something else can't sign it.

---

## 3. Studio screen inventory (mapped to daemon capabilities)

| Group | Nav item | Maps to | State |
|---|---|---|---|
| Line | **Today** | the briefing, the conversation, missions and approvals as strips | ✅ Live (the landing view; replaced Command and Chat) |
| Line | **Missions** | `team.run` goal→plan→gated execution (Nonagon, Ch. L), a strip per mission that opens to its steps, a drawing of what waits for what, and pause/go on/stop; a gate is answered on the Line. `#mission-control` opens it too | ✅ Live |
| Line | **Board** | the work board (A20): tasks as strips by state, agents and workspaces — see `BOARD.md` | ✅ Live |
| Line | **Schedules** | routines from the config, the operator and the assistant: change, pause, remove, and let a suggested one run; times to look back (`[[reflection_schedule]]`) | ✅ Live (Ch. Chime) |
| Knowledge | **Memory** | topics and the newest entries as strips, search, contradicting memories to decide on, and a map of topics — see §13 | ✅ Live (Ch. T + MG) |
| Knowledge | **Wiki** | synthesized per-topic pages, each a strip (LLM summary + co-occurrence backlinks + source-entry count) over read-only IPC | ✅ Live (Ch. Codex) |
| Knowledge | **Graph** | typed knowledge-graph view, with every entity as a strip under it: entity nodes + directed, predicate-labeled relation edges (force-laid-out) over read-only IPC; distinct from the Memory co-occurrence graph | ✅ Live (Ch. Lattice) |
| Agent | **Create**\* | the guided agent-creation flow (profile, character, team, access), a strip per step; first-run lands here when the Profile isn't yet declared | ✅ Live (Ch. Genesis) |
| Agent | **Agents** | the profile field by field, what was learned, suggested changes, and the approved ones by day, each a strip — see §9 | ✅ Live (Ch. V) |
| Agent | **Skills** | every skill as a strip with its use and effectiveness; opens to the procedure and lineage; teach, forget, and answer suggested ones | ✅ Live (Ch. Repertoire) |
| Agent | **Teams** | the Nonagon roster, a strip per member that opens to its form; unsaved changes outlive a look at another page — see §10 | ✅ Live (Ch. Y) |
| System | **Documents** | the agent workspace + the access-scoped fs_root as strips; a file opens, and is edited, on its own strip — see §11, §14 | ✅ Live (Ch. Z + DW) |
| System | **Audit** | the audit trail as strips, newest first, 50 entries at a time; opens to every field; bookkeeping entries are counted and left out until asked for | ✅ Live (`/classic` retirement) |
| System | **Sessions** | every active daemon session (channel, trust tier, created/last-active), replacing `/classic`'s own sessions pane | ✅ Live (`/classic` retirement) |
| System | **Gallery** | recent images generated via the configured `comfyui` `[[mcp_server]]`, read from ComfyUI's own `/history` API | ✅ Live (Studio Gallery) |
| System | **Notifications** | notify targets and channel accounts (editable) + dispatch history, for missions/schedules that notify outside the Studio | ✅ Live (Ch. Herald) |
| Line | **Loop** | the autonomous loop: start and stop it, its list of tasks (`LoopList`, `LoopAdd`, `LoopSkip`), and its notes (`LoopLog`) | ✅ Live |
| Line | **Reminders** | pending reminders by day: done, or put off (`CompleteReminder`, `SnoozeReminder`); a new one is asked for in the conversation | ✅ Live |
| System | **MCP** | each configured MCP server's last-start health (connected + tool count, or failed + reason), a strip each; add, try, change and remove them | ✅ Live (Ch. Lantern) |
| System | **Tools** | a read-only, searchable catalog of every registered tool (name, capability base, minimum trust tier, description), folded by family | ✅ Live (Ch. Almanac) |
| System | **Voice** | `[voice]` config editor + readiness check + launch command (audio runs host-side) — see §12 | ✅ Live (Ch. Voice) |
| System | **Settings** | the first config **write** surface: access level + autonomy level (both confirm-first), recall, embedding, proactive messages; provider/model read-only — see §8 | ✅ Live (Ch. U, + Reins) |
| System | **Guide** | the in-app end-user guide — the `docs/guide/*.md` pages rendered in the Studio, a strip per chapter (see `guide.rs`, `guide_view.rs`); pure static content, no daemon IPC | ✅ Live |

\* **Create** only appears pre-genesis — before an agent Profile is
declared. Once a Profile exists, the entry is hidden (`Facts::not_set_up`
in `places.rs`); editing then lives in
Agents/Settings instead.

The "Group" column is the older grouping; `Place::views` in `places.rs` is
where each screen is now.

---

## 4. How it lands in the bundle

1. **Tokens.** `crates/aivyx-web/assets/studio.css` starts with every colour as
   a custom property, dark first, then `[data-theme="light"]`. Rules use the
   properties, never a colour of their own.
2. **Fonts.** `assets/fonts/*.woff2` with local `@font-face`. No font CDN.
3. **Wiring.** `asset!()` in the rsx head. `just build-web` (`dx bundle`) emits
   the files into `dist/`, `aivyx-channel/build.rs` embeds them and `web_ui.rs`
   serves them.

---

## 5. Invariants

- **Local-first / offline.** The served app makes **zero external requests**. A
  reply's pictures aren't loaded, and its links open only when clicked.
- **What a model wrote is shown as it is.** Hidden characters are made visible
  on every strip and page.
- **The page never says a step was signed before the daemon does.**
- **One connection.** `ws_task` connects again by itself; screens don't open
  sockets.

---

## 6. Phase plan

| Phase | Deliverable |
|---|---|
| **R.0** | This design contract. |
| **R.1** | Stitch asset layer — `stitch.css` tokens, self-hosted fonts, brand icons/logos, wired via `asset!()`. |
| **R.2** | App-shell — Sidebar + Topbar + StatusBar from the layout tokens. |
| **R.3** | Component kit — Button / Card / Input / Chip / LabelTech / StatCard / StatusDot. |
| **R.4** | Reskin Missions (orchestration look) + Chat (terminal look). |
| **R.5** | Build the bundle, live-verify at `:7843`, docs/screens, memory. |

**Status: R.0–R.5 complete and verified served.** The Studio app renders the
Stitch shell (Sidebar + Topbar + StatusBar), the reskinned Missions + Chat
views, self-hosted fonts and brand icons — all from the daemon's embedded
bundle with **zero external requests** (verified: the WASM requests the hashed
asset paths, the daemon serves each `200`, the served CSS carries the full token
set in both themes). The built bundle is committed at `crates/aivyx-web/dist/`
so a plain `cargo build` and the release embed it without a wasm toolchain;
**regenerate it with `just build-web` after any frontend change** (needs a
prebuilt `dx` 0.6.x binary — building dioxus-cli from source currently fails on
a pinned `swc`/`serde::__private` conflict). A future `dx bundle` step in the
release CI would remove the need to commit the artifact.

---

## 7. Out of scope (the follow-ons)

The **Memory graph** *visualization*, **Teams/Agents** screens, the
**Genesis wizard** + **Unlock** screens, the **TUI** Stitch reskin, and a
**Tauri/desktop** shell are all future work — they build on this foundation.
(The **Command-Center dashboard** landed in Chapter S; the **Memory browser** —
topics/entries/search — in Chapter T; the **Settings** write surface is Chapter
U, scoped in §8.) **Creator** and **Nexus** are separate ecosystem products with
their own contracts.

---

## 8. Settings — the first config write surface (Chapter U)

Chapters R/S/T were **read-only** and added **no daemon API** — they painted
existing IPC. **Settings is the first screen that writes.** It lets the operator
read and change a deliberate, safe subset of `aivyx-pa.toml` from the Studio. This
section is the contract Chapter U builds from; it intentionally breaks the
"no new daemon API / read-only" invariant (that is the point of the chapter)
while holding every safety invariant Aivyx PA already guarantees.

### 8.1 Three hard facts that shape the screen

1. **The daemon does not hot-reload config.** Access level, budgets, provider,
   model — all are parsed **once at launch** (access level is load-time;
   `aivyx-pa access`: "takes effect on the next daemon start"). A write from the web
   UI therefore **cannot apply live**. The screen is honest about this: every
   successful write returns `restart_required` and the UI shows a persistent
   banner — *"Saved to aivyx-pa.toml — restart the daemon to apply:
   `aivyx-pa daemon stop && aivyx-pa daemon run`."* No self-restart (too invasive).
2. **The daemon doesn't retain the config-file path.** `DaemonConfig` holds
   parsed sub-structs, not the path to `aivyx-pa.toml`. The write path adds a
   `config_toml_path` to `DaemonConfig`, threaded from `aivyx-pa daemon run`, so the
   daemon can both **re-read** the on-disk values (to populate the form) and
   **rewrite** the right file.
3. **The write logic already exists** in `aivyx-pa access set` (a `toml_edit`
   section-rewrite that preserves every other section, sets `0600`, drops a stale
   `[access] root`, and confirms expanded levels). Chapter U **factors it into a
   shared `aivyx-config` helper** so the CLI and the daemon write config
   identically — never two divergent writers.

### 8.2 Editable scope (v1)

| Section | v1 | Why |
|---|---|---|
| **Access level + root** | ✅ Editable, **confirm-first** on expansion | The flagship; security-sensitive (Ch. N). Mirrors `aivyx-pa access set`. |
| **Autonomy level** | ✅ Editable, **confirm-first** on `autonomous`/`unleashed` | The autonomy dial (Ch. Reins). Level picker; mirrors `aivyx-pa autonomy set`. Per-domain overrides + allowlist stay CLI/hand-edit. |
| **Budgets** (`on_exceeded`, `alert_at`; token caps) | ✅ Editable | Low-risk numeric caps (Ch. K). The `*_usd` money caps were removed in 2.0 and are refused at load, by the Studio and by IPC. |
| **Provider / model / num_ctx** | 👁 **Read-only** + "change via `aivyx-pa init`" | Editing risks a daemon that won't start (bad model) and touches API keys in the encrypted store/env — out of v1. |
| **Profile** | ❌ A future Agents/Persona screen | Already served read-only by `GetProfile`; editing is its own surface. |

### 8.3 New IPC (request/response — fits the existing query pattern)

- **`GetSettings`** → `SettingsSnapshot { access_level, fs_root,
  confirm_destructive, provider, model, num_ctx, budget{…}, embeddings_available,
  cycle_detection, autonomy_level }` — populates the form (none of this is
  queryable today).
- **`SetAccessLevel { level, root, confirm }`** — the daemon enforces
  `is_expanded() ⇒ confirm == true` **server-side** (the confirm-first gate is not
  just a UI nicety), applies the same root rules as the CLI.
- **`SetAutonomyLevel { level, confirm }`** (Ch. Reins) — same shape; the daemon
  enforces `autonomous`/`unleashed` ⇒ `confirm == true` **server-side**, writes
  only `[autonomy] level` (overrides + allowlist preserved).
- **`SetBudget { on_exceeded, alert_at, … }`** — the `per_run_usd` / `per_day_usd` money caps were removed in 2.0 and are refused.
- Both writes: rewrite the toml section via the §8.1(3) helper → append a new
  **`ConfigChanged`** audit event → respond with the fresh snapshot +
  `restart_required: true`.

### 8.4 Invariants

- **Localhost trust boundary.** The Studio is served on localhost only — the same
  boundary the CLI already writes config from — so this adds no new attack
  surface. It is *not* a remote admin panel.
- **Confirm-first survives.** Chapter N's confirm-before-expanding-access posture
  is preserved as a **UI confirm modal _and_ a server-side `confirm` flag** the
  daemon refuses to bypass.
- **Every change is audited.** Writes append a signed `ConfigChanged` entry to the
  HMAC audit chain — the same chain the Command Center's feed renders.
- **Writes preserve the file.** Section-scoped `toml_edit` rewrites at `0600`;
  comments and unrelated sections (secrets, providers, triggers) are untouched.
- **Studio only / local-first.** Same scope boundary and Stitch/offline rules as
  R–T; `/classic` stays intact.

### 8.5 Phase plan

| Phase | Deliverable |
|---|---|
| **U.0** | This contract (§8). |
| **U.1** | Shared `aivyx-config` write helpers + `config_toml_path` on `DaemonConfig` (threaded from `aivyx-pa daemon run`); CLI refactored onto the helper (no behavior change). |
| **U.2** | `aivyx-ipc`: `GetSettings` + `SetAccessLevel` + `SetBudget` + `SettingsSnapshot`, with wire-compat round-trip tests. |
| **U.3** | Daemon handlers: snapshot read; validate → rewrite → **`ConfigChanged`** audit → respond with `restart_required`. (Adds an `AuditEvent` variant → updates the e2e event-count assertions; full suite.) |
| **U.4** | Web UI: `View::Settings` live — access selector + confirm modal, budget inputs, read-only provider/model card, restart banner; `ws_task` arms; `stitch.css`. |
| **U.5** | Build the bundle, live-verify in a real browser (read settings, set a budget, change access via the modal, see the restart banner, confirm the toml is rewritten with other sections preserved + an audit entry), docs + memory, push. **Done:** wasm serves byte-identical/untruncated; IPC probe proved `GetSettings`→`SetBudget`→`SetAccessLevel` (confirm-first refusal then apply), toml rewritten preserving all sections, two `ConfigChanged` audit entries, chain intact. |

---

## 9. Agents — the identity editor (Chapter V)

Settings (Ch. U) opened the first config-write surface. **Agents** is the
second, and the one that touches the product's core identity: the operator's
**Profile** and the agent's self-learned **Persona**. It is deliberately *two
different write models stitched into one screen*, because the two halves are
governed differently and that difference is a feature, not an accident.

### 9.1 The three layers (what is editable, and how)

| Layer | What it is | Edit model | Liveness |
|---|---|---|---|
| **Profile** | operator-**declared** identity — the `[profile]` table in `aivyx-pa.toml` (`assistant_name`, `operator_profile`, `communication_style`, `primary_use_cases[]`, `behavioral_preferences[]`, `behavioral_constraints[]`) | **direct write** — surgical `toml_edit` rewrite of `[profile]`, exactly the Ch. U pattern (`aivyx-pa profile edit` is the CLI twin) | **load-time** → `restart_required` (same as Settings; Profile shapes `assemble_session_prompt` at startup) |
| **Persona** | the agent's **self-learned** adaptations — an append-only, HMAC-signed **delta chain** (behavioral prefs, learned context, communication adaptations, character traits, relationship milestones) | **never free-edited.** The operator *governs* it: resolve agent **proposals** (approve / approve-with-edit / reject) and **revert** deltas. The chain's integrity is the point. | **live** — the daemon recomputes shared runtime state on resolve/revert, so the next turn picks it up (no restart) |
| **Soul / Identity** | the combined Profile+Persona **export bundle** (`aivyx-pa identity export`) | portability, not editing | n/a — **deferred** (a later read-only export button) |

The screen never lets the operator hand-write persona deltas. That asymmetry —
**you declare your Profile; the agent proposes its Persona and you gate it** — is
the self-learning contract (PRODUCT.md P13/P14) made visible.

### 9.2 What already exists (reuse, do not rebuild)

Persona is a mature, gated subsystem; **almost all of its write IPC already
ships** and is daemon-tested (the `aivyx-pa persona` CLI + `/classic` use it):

- **Read:** `GetProfile` → `ProfileSummary`; `GetEffectivePersona` →
  `EffectivePersonaSummary`; `ListPersonaDeltas` → `[PersonaDeltaSummary]`;
  `ListPersonaProposals` / `GetPersonaProposal` → `[PersonaProposalSummary]`.
- **Write (existing `FrontendMessage`):** `ResolvePersonaProposal { proposal_id,
  resolution: Approve | ApproveWithEdit { edited_op } | Reject { reason } }` →
  `PersonaProposalResolved`; `RevertPersonaDelta { target_delta_id }` →
  `PersonaRevertResolved`. Both recompute runtime state (live).

So the **only new daemon API this chapter adds is the Profile direct-write
path** — `SetProfile` + a `write_profile_section` helper in `config_write.rs`
(joining `write_access_section` / `write_budget_section` from U.1). Everything
persona is wiring existing IPC into the Studio, the way Chat wired the existing
turn loop.

### 9.3 New IPC (the Profile half only)

- **`SetProfile`** `{ assistant_name?, operator_profile?, communication_style?,
  primary_use_cases?: Vec<String>, behavioral_preferences?: Vec<String>,
  behavioral_constraints?: Vec<String> }` → `ProfileApplied { profile:
  ProfileSummary, restart_required: true }`. Absent scalars clear the key;
  absent lists leave them untouched vs. an explicit `[]` that clears — TBD in
  V.2, matched to `write_budget_section`'s clear-on-None convention.
- Reuses `config_toml_path` (added in U.1) and `ConfigWriteError` → stable
  `QueryError` codes (`map_config_write_error`).
- Writes append an `AuditEvent::ConfigChanged { section: "profile", summary }`
  (the U.3 variant — no new audit variant, no new count-assertion churn).
- **Active vs on-disk (post-V audit).** The daemon holds the Profile as an
  immutable boot-time `Arc<Profile>` — it is **load-time**, so the running agent
  keeps using the boot values until a restart (the Persona, by contrast, is a
  live `Arc<RwLock>` and updates next-turn). `GetProfile` therefore carries a
  `from_disk` flag: the editor seeds with `from_disk = true` (the on-disk
  `[profile]`, i.e. *what it writes*) so a save-before-restart then reload shows
  the pending values and never clobbers them; the Command-Center name chip uses
  `from_disk = false` (the running snapshot). The flag is `#[serde(default)]`
  (false), so the running-state meaning is wire-unchanged for older clients.

### 9.4 Invariants

- **Profile writes preserve the file.** Section-scoped `toml_edit` at `0600`;
  `[agent]`/`[fs]`/`[access]`/`[budget]`/secrets untouched — same guarantee as U.
- **Persona integrity is never bypassed.** The web UI cannot append a raw delta;
  it can only resolve a proposal or revert via the existing signed-chain paths.
  Approve-with-edit carries an `edited_op` the daemon re-validates and re-signs.
- **Honest liveness.** Profile edits show the restart banner; persona
  resolve/revert show "applied — effective next turn" (no banner).
- **Every change is audited.** Profile → `ConfigChanged`; persona → the existing
  `PersonaProposalResolved` / `PersonaRevertResolved` audit entries.
- **Studio only / local-first / Stitch.** Same scope + offline + token rules as
  R–U; `/classic` intact.

### 9.5 Phase plan

| Phase | Deliverable |
|---|---|
| **V.0** | This contract (§9). |
| **V.1** | `write_profile_section` in `aivyx-config/config_write.rs` (validate + `[profile]` toml_edit rewrite, 0600); unit tests alongside the U.1 helpers. |
| **V.2** | `aivyx-ipc`: `SetProfile` + `ProfileApplied` (round-trip tests); daemon handler (validate → rewrite → `ConfigChanged` audit → `restart_required`). Confirm the existing persona read+resolve+revert handlers cover what the web screen needs. |
| **V.3** | Web UI part 1 — `View::Agents` + the **Profile editor** (form over the six `[profile]` fields, list add/remove, save → confirm → `ProfileApplied`, restart banner); `ws_task` arms; `stitch.css`. |
| **V.4** | Web UI part 2 — the **Persona governance** panel: Effective Persona viewer + pending **proposals** (approve / edit / reject) + **delta chain** with revert, over the existing IPC. "Effective next turn" notices. |
| **V.5** | Build the bundle, live-verify in a real browser (edit Profile → restart banner + toml rewritten + audit; resolve a seeded proposal → persona updates live; revert a delta), docs + memory, push. **Done:** wasm serves byte-identical/untruncated; IPC probe proved `GetProfile`→`SetProfile`→`ProfileApplied` (six fields, `restart_required`), `[profile]` rewritten **in-place** preserving all sections, a shape-only `ConfigChanged` audit entry, the persona read path (effective/proposals/deltas) returns well-formed empty states on a fresh daemon, and the resolve/revert write path is wired (typed `ok:false` on bogus ids). Seeding a real proposal needs LLM reflection turns, so the resolve/revert *UI* actions are verified against the live error path rather than an approved delta. |

---

## 10. Teams — the Nonagon roster (Chapter Y)

The Studio's window into **who the agent's team is**: the daemon's active
`TeamConfig` (the 9-role Nonagon today; a vertical pack's roster later) — the
lead + specialists, each with their role, trust ceiling, capability scopes,
tool allowlist, and soul (system prompt). The live team *missions* already live
on the Command Center + Missions screens; **Teams is the composition view**, the
read-only counterpart to `aivyx-pa team roster`.

### 10.1 What's reused (almost everything)

- **`TeamConfig` / `TeamMember`** already live in the **wasm-clean**
  `aivyx-team-types` crate and `aivyx-ipc` already depends on it (it carries
  `Option<TeamConfig>` on `TeamRun`/`TeamRunGoal`). So the web renders the **real
  type** — no mirror struct, no new daemon data. The daemon already holds the
  active roster in `TeamMissionService` (`default_nonagon()`).
- The render mirrors the CLI `team::render_roster`: lead vs specialist, the
  `TrustTier` label, scopes-or-`(none)`.

### 10.2 The one new IPC

- **`GetTeamRoster`** → `QueryResponsePayload::GetTeamRoster { roster: TeamConfig }`.
  Read-only. The daemon answers from `TeamMissionService`'s config via a new
  `team_config()` accessor; `None` service ⇒ a `QueryError` (`no_team`).

### 10.3 Web

`View::Teams` (the sidebar item leaves the roadmap). `TeamsPanel`: a header
(team name + description + lead + specialist count + a small "N active team
missions" stat reusing the already-polled `missions` signal), then a roster grid
of **member cards** — lead badged, role, `TrustTier` chip, scopes, tool count —
each expandable to show the full tool allowlist + the member's soul. Empty/loading
states for a daemon without a team service.

### 10.4 Invariants

- **Read-only / no behavior change** — Teams only *renders* the active roster;
  swapping teams (vertical packs) + per-member editing are later, separate work.
  The daemon's `default_nonagon()` is unchanged.
- **Real shared type** — `TeamConfig` over the wire, not a re-mirrored struct.
- **Studio only / local-first / Stitch** — same rules as R–X.

### 10.5 Phase plan

| Phase | Deliverable |
|---|---|
| **Y.0** | This contract. |
| **Y.1** | `GetTeamRoster` IPC + `TeamMissionService::team_config()` accessor + daemon handler; round-trip + handler tests. |
| **Y.2** | Web: `View::Teams` + `TeamsPanel` (header + member cards + expand-to-soul); `ws_task` arm; `stitch.css`. |
| **Y.3** | Finalize: bundle, live-verify (roster renders, member detail, offline), docs, memory, push. |

**Status: Y.0–Y.3 COMPLETE + live-verified.** `GetTeamRoster` returns the
daemon's active `TeamConfig`; the Studio's Teams screen renders the **9-member
Nonagon** (lead `coordinator` + 8 specialists), each with role, trust tier, tool
count, and an expand-to-soul. Live run: served wasm byte-identical/untruncated;
the IPC probe returned all 9 members with their souls. No mirror type — the web
renders the real `aivyx_team_types::TeamConfig`. Deferred: vertical-pack swapping
+ per-member editing.

---

## 11. Documents — the file browser (Chapter Z)

A **read-only** browser over the two document-shaped places Aivyx PA already knows:
the agent's always-on **workspace** (`~/.aivyx-pa/workspace`, Chapter O — its own
thoughts/plans/projects) and the operator's **`fs_root`** (the access-scoped
shared work, Chapter N). The Studio counterpart to `fs.read` / `fs.metadata` /
`workspace.read` — but for a human, not the agent.

### 11.1 Security model (reused, not reinvented)

Browsing the filesystem over IPC is the most safety-sensitive screen yet, so it
**reuses the exact guard the fs/workspace tools use**: every request is
lexically resolved against a pre-canonicalized root, then `std::fs::canonicalize`
resolves all symlinks, then the result must still `starts_with(root)` — `..` and
symlink escapes are rejected. Two roots only:

- **`workspace`** — the agent's workspace root (always-on; `None`/typed error
  when the workspace is disabled).
- **`fs`** — the operator's `fs_root`, i.e. **the access level's reach**. At
  `sandbox` that's `~/aivyx-pa-sandbox`; at `home`/`full` it's broader **because the
  operator granted it** (via Settings, confirm-first). Documents never reaches
  past `fs_root` — expanding it is the same operator-controlled lever the agent
  already obeys.

Plus: **read-only** (list + read; no write/delete/rename from the web), file
reads are **size-capped** (large/binary files return metadata, not bytes), and
the screen is **localhost-only** like the rest of the Studio.

### 11.2 New IPC

- **`ListDir { root, path }`** → `{ entries: Vec<DocEntry>, path }` —
  `DocEntry { name, kind: dir|file|symlink|other, size_bytes }`, sorted dirs-first
  then name.
- **`ReadFile { root, path }`** → `{ file: DocFile }` —
  `DocFile { path, size_bytes, content: Option<String>, truncated, binary }`
  (`content = None` when binary or over the cap).
- `root` is `"workspace" | "fs"`; an unknown root / disabled workspace / escape
  attempt → `QueryError` (`bad_root` / `no_workspace` / `path_escape`).

### 11.3 The browse primitive

`aivyx-channel::document_browse` — `list_dir(root, rel)` + `read_file(root, rel,
cap)` returning the wire types, reusing `aivyx_core::tools::fs::lexical_resolve`
(promoted to `pub`) + the canonicalize-`starts_with` check. The daemon threads
`DocumentRoots { fs_root, workspace_root: Option }` (both canonicalized) through
`DaemonConfig → ConnectionContext → handle_query` (the Chapter-U pattern).

### 11.4 Web

`View::Documents` (the sidebar item leaves the roadmap). `DocumentsPanel`: a root
switcher (Workspace / Files), a **breadcrumb** path, a directory listing (folders
first, click to descend, `..` to ascend), and a **file viewer** pane (text in a
mono `<pre>`; binary/oversize → a "N KB — not shown" note). Empty/loading states.

### 11.5 Invariants

- **Read-only** — Documents never mutates the filesystem.
- **Never escapes a root** — canonicalize-`starts_with`, the same guard the tools
  use; the two roots are the only reach.
- **Reach == access level** — `fs` browsing is exactly `fs_root`; no new grant,
  no bypass of the Chapter-N model.
- **Studio only / local-first** — same scope + offline rules as R–Y.

### 11.6 Phase plan

| Phase | Deliverable |
|---|---|
| **Z.0** | This contract. |
| **Z.1** | `DocEntry`/`DocFile` wire types (`aivyx-ipc`) + `document_browse` primitive (`aivyx-channel`, reusing the fs guard); unit tests incl. escape/binary/cap. |
| **Z.2** | `ListDir`/`ReadFile` IPC + thread `DocumentRoots` into the daemon + handlers (resolve root → primitive → typed errors); round-trip + handler tests. |
| **Z.3** | Web: `View::Documents` + `DocumentsPanel` (root switcher + breadcrumb + listing + file viewer); `ws_task` arms; `stitch.css`. |
| **Z.4** | Finalize: bundle, live-verify (browse workspace + fs_root, read a file, escape blocked, offline), docs, memory, push. |

**Status: Z.0–Z.4 COMPLETE + live-verified.** `ListDir`/`ReadFile` browse the
two roots; the Studio's Documents screen renders the listing + a file viewer.
Live run: served wasm byte-identical/untruncated; `ListDir fs` returned the
seeded sandbox (dirs first), descended into a subdir, `ReadFile` returned text
for `plan.md` and **withheld** the binary `data.bin` (`binary: true`), `ListDir
workspace` returned the agent's own dir, and **`../../../etc` was rejected**
(`path_escape`) — the canonicalize-`starts_with` guard holds over IPC. Deferred:
write/rename, a tree pane, syntax highlighting.

---

## 12. Voice — the host voice channel, configured (Chapter Voice)

The final roadmap screen — and a deliberately **honest** one. Aivyx PA's voice is a
**host-local CLI loop**: `aivyx-pa --channel voice` runs an in-process
mic → Whisper ASR → agent turn → Kokoro TTS → speakers loop on the operator's
machine (`cpal`/`rodio`), configured by a `[voice]` TOML section. *"The audio
loop never leaves the host."* The daemon doesn't run it and the browser can't
reach the host microphone — so the Studio's Voice screen is **not** a live voice
loop. It is the **configuration + readiness + launch** surface: edit `[voice]`,
see whether the model files are actually present, and copy the command to start
voice. (Browser-native voice — streaming the mic to the daemon's Whisper — is a
larger, separate effort, deliberately out of scope.)

### 12.1 What it edits (the `[voice]` section)

`aivyx_config::VoiceOptions` is the direct `[voice]` parse target — all keys
optional: `asr_engine` (`whisper-rs`), `tts_engine` (`kokoro`), `asr_model_path`
(the Whisper `.bin`), `asr_language`, `asr_beam_size`, `tts_model_dir` (the
Kokoro model directory — holds the `.onnx` + `voices-*.bin`), `tts_voice_name`
(e.g. `af_heart`), `tts_speed`, `input_device` / `output_device` (cpal/rodio
overrides). The Whisper model + the Kokoro model dir are what make-or-break a
launch. *(Chapter Timbre replaced the GPL Piper engine — and its `voice_path` +
`espeak_data_path` keys — with the permissive Kokoro stack.)*

### 12.2 Readiness (computed daemon-side)

The screen's value beyond an editor: a **readiness check**. The daemon checks
the filesystem prerequisites — `asr_model_path` (a file), plus a `*.onnx` and a
`voices-*.bin` **inside** `tts_model_dir` — and reports each
`present | missing | unset`, so the operator sees *"✓ Whisper model, ✗ Kokoro
voices (.bin) (none in the model dir)"* before they ever run the command.
Read-only inspection; the daemon never loads the audio stack.

### 12.3 New IPC (mirrors Settings, Chapter U)

- **`GetVoiceSettings`** → `VoiceSettingsSnapshot` (the nine `[voice]` fields +
  the three readiness flags). Re-reads `aivyx-pa.toml` from disk (the U on-disk
  convention), so the editor edits what it shows.
- **`SetVoice { …nine fields… }`** → `VoiceApplied { settings, restart_required:
  true }`. Section-scoped `toml_edit` rewrite of `[voice]` via a new
  `write_voice_section` helper (joining access/budget/profile in
  `config_write.rs`); `ConfigChanged { section: "voice" }` audit; load-time, so
  the running voice process (if any) must be restarted to apply.

### 12.4 Web

`View::Voice` + `VoicePanel`: the `[voice]` form (engine selects, path inputs,
language, beam, devices), a **readiness panel** (a chip per prerequisite), the
**launch command** (`aivyx-pa --channel voice`, copy-able) with a one-line note
that audio runs on the host, and the restart banner after a write. No audio APIs
touched.

### 12.5 Invariants

- **Honest about the architecture** — the screen configures + checks; it never
  pretends the browser does audio. The voice loop stays a host process.
- **Read-only inspection / single write surface** — `GetVoiceSettings` only
  stats paths; `SetVoice` only rewrites the `[voice]` section (preserving the
  rest), audited, load-time. Same guarantees as Settings (U).
- **Studio only / local-first / Stitch** — same rules as R–Z.

### 12.6 Phase plan

| Phase | Deliverable |
|---|---|
| **Voice.0** | This contract. |
| **Voice.1** | `write_voice_section` + a `VoiceWrite` carrier in `aivyx-config/config_write.rs` (clear-on-None section rewrite); unit tests. |
| **Voice.2** | `GetVoiceSettings`/`SetVoice` IPC + `VoiceSettingsSnapshot` (fields + readiness) + daemon handlers (re-read + stat readiness; write + `ConfigChanged` audit; reuse `config_toml_path`); round-trip + handler tests. |
| **Voice.3** | Web: `View::Voice` + `VoicePanel` (form + readiness chips + launch command + restart banner); `ws_task` arms; `stitch.css`. |
| **Voice.4** | Finalize: bundle, live-verify (read/write `[voice]`, readiness reflects a missing vs present model file), docs, memory, push. |

---

## 13. Memory — the knowledge graph (Chapter MG)

Chapter T shipped the Memory **browser** (topic rail + entry cards + search) and
deliberately deferred the **graph** — the `aivyx_neural_memory_graph` mockup's
node-and-edge view of how topics relate. This chapter adds it, and it is a
**real** graph, not hub-and-spoke: the daemon already learns *which topics get
recalled together in turns that go well* (the Phase-83 co-occurrence ledger,
`PersistentCooccurrenceLedger`), giving genuine weighted edges.

### 13.1 The data (already there)

- **Nodes** — memory topics (`Memory::list_topics`), each sized by its entry
  count.
- **Edges** — `top_affinities` from the co-occurrence ledger →
  `CooccurrencePatterns { top_pairs: Vec<PairScore> }`, where
  `PairScore { a, b, score, samples }` is a decayed joint-helpfulness weight
  between two topics. **Already wasm-clean** in `aivyx-ipc/ledgers.rs` — reused
  as-is for the edges, no mirror type.

Both `Memory` and the co-occurrence ledger are already reachable in
`handle_query` (the ledger is `Option` — absent when co-occurrence isn't armed,
in which case the graph degrades to nodes only). **No new daemon threading.**

### 13.2 The one new IPC

- **`GetMemoryGraph { limit }`** → `{ nodes: Vec<MemoryGraphNode>, edges:
  Vec<PairScore> }`. `MemoryGraphNode { topic, entry_count }`. Read-only; the
  daemon lists topics (counting entries, capped), and folds the top-`limit`
  affinity pairs. Empty edges ⇒ a topic cloud (still useful).

### 13.3 Web

The Memory screen gains a **List ⇄ Graph** toggle (since the strips: **Map**,
drawn by `map_view.rs`). The graph view renders an SVG
force-directed layout computed in-WASM (a small deterministic Fruchterman–
Reingold sim run for a fixed number of iterations in a `use_memo`, seeded from a
stable topic hash so it doesn't jitter on re-render): **nodes** as circles sized
by `entry_count`, **edges** as lines whose width/opacity scale with `score`.
Clicking a node selects that topic (reusing T's `GetMemoryTopicEntries` — drops
back to the list, scoped to the topic). Empty-memory and ledger-absent states
render cleanly.

### 13.4 Invariants

- **Read-only / real edges** — the graph only *renders* existing memory + the
  co-occurrence ledger; it never mutates memory and synthesizes no fake edges
  (no co-occurrence data ⇒ an honest topic cloud).
- **Deterministic layout** — the force sim is seeded + fixed-iteration, so the
  graph is stable across re-renders (no continuous animation loop).
- **Studio only / local-first / Stitch** — same rules as R–Voice.

### 13.5 Phase plan

| Phase | Deliverable |
|---|---|
| **MG.0** | This contract. |
| **MG.1** | `GetMemoryGraph` IPC + `MemoryGraphNode` (reusing `PairScore` for edges) + daemon handler (topics + counts + `top_affinities`); round-trip + handler tests. |
| **MG.2** | Web: a List⇄Graph toggle in the Memory screen + the in-WASM force layout + SVG render + node-click → topic select; `ws_task` arm; `stitch.css`. |
| **MG.3** | Finalize: bundle, live-verify (graph renders over seeded memory + a co-occurrence pair; node click filters; ledger-absent = topic cloud), docs, memory, push. |

---

## 14. Documents — editable (Chapter DW)

Chapter Z shipped the read-only browser. This chapter makes it **editable** —
edit a file's text and save, create files/folders, rename, delete — deliberately
crossing Z's read-only invariant. It is the Studio's second filesystem write
surface (after the access scope itself), and the most safety-sensitive, so the
guards are explicit.

### 14.1 Safety model (the rules)

- **Never escapes a root.** Writes reuse the read guard — but a *new* path can't
  be canonicalized, so the write primitive canonicalizes the **parent** dir
  (which must exist + `starts_with(root)`) then joins the leaf, exactly as
  `FsWriteTool` does. The two roots (`workspace`, `fs` = the access level) are
  the only reach — unchanged from Z.
- **No accidental clobber.** `WriteFile` carries an explicit **`overwrite`**
  flag: the editor's *save* sets it (the file exists, the operator is editing
  it); *new file* sends `false` and the daemon refuses an existing path
  (`exists`). `RenamePath` / `MakeDir` refuse when the target already exists.
- **Delete is hard-gated.** `DeleteFile` removes a **file or an *empty*
  directory** only — never recursive (a non-empty dir errors). It **always**
  requires `confirm: true` (the web shows a confirm modal); the daemon refuses
  without it. This is stricter than `[access] confirm_destructive` on purpose —
  delete is the one no-undo action over this surface.
- **Atomic writes.** `WriteFile` writes via temp-file + rename (the `FsWriteTool`
  pattern) so a crash mid-write never truncates the target. 0644.
- **Audited.** Each successful mutation appends an `AuditEvent` so the Command
  Center feed + forensic walk see web-initiated filesystem changes.

### 14.2 New IPC

All read-write, mirroring the Z `root`/`path` shape:
- **`WriteFile { root, path, content, overwrite }`** → `FsMutation`.
- **`DeleteFile { root, path, confirm }`** → `FsMutation`.
- **`RenamePath { root, path, new_path }`** → `FsMutation`.
- **`MakeDir { root, path }`** → `FsMutation`.
- `FsMutation { ok, error }` — one shared response; the web re-`ListDir`s the
  affected directory on success (and re-`ReadFile`s after a save). Errors map to
  stable codes (`path_escape` / `exists` / `not_empty` / `confirm_required` /
  `io_error`, plus Z's `bad_root` / `no_workspace`).

### 14.3 Web

The Documents file viewer becomes an **editor**: a textarea over the file's text
with **Save** (→ `WriteFile { overwrite: true }`); for binary/oversize files the
viewer stays read-only. The toolbar gains **New file**, **New folder**, and per-
entry **Rename** / **Delete** (delete behind a confirm modal). Notices report each
outcome; the listing refreshes from the daemon's response. Read-only roots/states
degrade cleanly.

### 14.4 Invariants

- **Same reach as Z** — writes never leave the two roots; the canonicalize-
  `starts_with` guard is shared with reads.
- **No silent data loss** — `overwrite` is explicit, rename/mkdir refuse to
  clobber, delete is empty-only + always-confirmed.
- **Every write is audited** — a signed `AuditEvent` per mutation.
- **Studio only / local-first / Stitch** — same rules as R–MG.

### 14.5 Phase plan

| Phase | Deliverable |
|---|---|
| **DW.0** | This contract. |
| **DW.1** | `document_write` primitive in `aivyx-channel` (write/delete/rename/mkdir) reusing the Z guard + a parent-canonicalizing resolve; unit tests incl. escape, clobber-refusal, non-empty-dir, atomic save. |
| **DW.2** | `WriteFile`/`DeleteFile`/`RenamePath`/`MakeDir` IPC + `FsMutation` + daemon handlers (confirm + overwrite enforcement + an `AuditEvent`); round-trip + handler tests. |
| **DW.3** | Web: editor (textarea + Save) + New file/folder + Rename/Delete (confirm modal) + notices + refresh; `ws_task` arms; `stitch.css`. |
| **DW.4** | Finalize: bundle, live-verify (edit+save, create, rename refuses clobber, delete confirms, escape blocked, audited), docs, memory, push. |

> **Status:** ✅ Live (Chapter DW complete). Write loop verified end-to-end via
> the IPC probe — create (`overwrite=false`), save (`overwrite=true`), mkdir,
> rename (clobber refused), delete (confirm gate enforced, then removed), escape
> blocked (`path escapes the allowed root`), and **5 `DocumentMutated` audit
> entries** recorded — plus the rebuilt bundle served byte-identical at `:7843`.
