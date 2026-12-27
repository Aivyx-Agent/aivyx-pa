//! Aivyx Studio: a Dioxus (Rust to WASM) browser client.
//!
//! It speaks the daemon's protocol over the `/ws` bridge through the shared
//! [`aivyx_ipc`] types: the browser sends `serde_json(FrontendMessage)` and
//! receives `serde_json(DaemonEnvelope)`, which `web_ui.rs` relays.
//!
//! The Studio opens on the **Line** (`line_view`, `line_state`): the
//! conversation, and everything that is to come, that needs the operator, or
//! that was done, as strips around a line that means now. The rules for
//! strips are the terminal's, shared through `aivyx-desk`. The other screens
//! belong to four more places (`places`). See `docs/FRONTEND.md`.

use aivyx_ipc::protocol::{
    DaemonEnvelope, DiscordConfigView, DocEntry, DocFile, EmailConfigView, FrontendMessage,
    GalleryImage, NotificationHistoryEntry, NotifyTargetConfigView, NotifyTargetView,
    QueryPayload, QueryResponsePayload, ReflectionScheduleConfigView,
    RoutingStatusView, ScheduleView, SessionSummary, SlackConfigView, StreamEventPayload,
    TelegramConfigView,
};
use aivyx_ipc::{
    TeamMissionView, TrustTier,
};
use std::collections::{HashMap, HashSet};
use character_view::AgentsState;
use mcp_view::McpState;
use settings_view::SettingsState;
use skills_view::SkillsState;
use tools_view::ToolsState;
use voice_view::VoiceState;
use teams_view::TeamsState;

mod board_view;
mod character_view;
mod documents_view;
mod field_notes_view;
mod form;
mod playbooks_view;
mod record_view;
mod secrets_view;
mod cron_text;
/// End-user guide content + markdown rendering for the Guide screen.
mod guide;
mod guide_view;
mod line_state;
mod line_view;
mod loop_view;
mod map_view;
mod missions_view;
mod reminders_view;
mod schedules_view;
mod steps_view;
mod when;
mod mcp_view;
mod memory_view;
mod models_view;
mod places;
/// Pure helpers for the Models screen, the model's name in Record and
/// Settings, and the shared-consent card.
mod routing;
mod sessions;
mod settings_view;
mod setup_view;
mod skills_view;
mod slip;
mod teams_view;
mod tool_text;
mod tools_view;
mod voice_view;

/// Chapter Herald — how many recent notification-history entries the
/// poll keeps in view (mirrors the audit feed's self-correcting window).
const NOTIFICATION_FEED_N: u32 = 50;

use dioxus::prelude::*;
use futures_util::future::Either;
use futures_util::{SinkExt, StreamExt};
use gloo_net::websocket::{futures::WebSocket, Message};
use gloo_timers::future::TimeoutFuture;

const POLL_INTERVAL_MS: u32 = 1500;

// ── Bundled assets (every asset goes through `asset!()` so it lands in the
//    bundle and is served offline by the daemon — no CDN). ──────────────────
const STUDIO_CSS: Asset = asset!("/assets/studio.css");
const FAVICON: Asset = asset!("/assets/logos/aivyx-favicon.svg");
const LOGOMARK: Asset = asset!("/assets/logos/aivyx-logomark.svg");
const FONT_TEXT: Asset = asset!("/assets/fonts/barlow-semi-condensed-medium.woff2");
const FONT_SEMIBOLD: Asset = asset!("/assets/fonts/barlow-semi-condensed-semibold.woff2");
const FONT_BOLD: Asset = asset!("/assets/fonts/barlow-semi-condensed-bold.woff2");
const FONT_CODE: Asset = asset!("/assets/fonts/ibm-plex-mono-var.woff2");
// POLISH_WAVES.md sub-project 6, item D — vendored, not referenced from
// the base app shell (see FileViewer's mermaid loader below): loading it
// eagerly on every Studio boot would cost every operator a few hundred
// KB of transfer for a screen most sessions never open. `with_minify
// (false)` because the file is already minified upstream — running it
// through the bundler's own minifier again is redundant risk for zero
// benefit.
const MERMAID_JS: Asset = asset!(
    "/assets/vendor/mermaid.min.js",
    JsAssetOptions::new().with_minify(false)
);

/// The shared WebSocket-sender handle (poll loop + UI handlers send to it).
type Sender = Coroutine<FrontendMessage>;

/// Top-level view.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum View {
    Command,
    Missions,
    /// Chapter Chime — cron routines: config/operator/agent-created
    /// schedules, with create/toggle/delete + the agent-proposal
    /// approval flow.
    Schedules,
    /// Chapter Herald — configured notify targets (read-only) +
    /// dispatch history, for missions/schedules that notify outside
    /// the Studio.
    Notifications,
    Loop,
    Reminders,
    /// A20 — the Factory work board: goals, projects and tasks in four columns.
    Board,
    /// Secret handles: names and bindings, never values.
    Secrets,
    /// Field notes — operator-approved facts about named targets.
    FieldNotes,
    /// Playbooks — frozen, checked tool-call sequences the operator runs.
    Playbooks,
    Chat,
    Memory,
    /// Chapter Codex — the knowledge-wiki: synthesized per-topic pages.
    Wiki,
    /// Chapter Lattice — the typed knowledge graph: entities + directed
    /// typed relations.
    Lattice,
    /// Chapter Repertoire — the Skills library: every skill + its
    /// effectiveness + provenance/lineage.
    Skills,
    Settings,
    Agents,
    Teams,
    Documents,
    /// Chapter Lantern — the MCP screen: each configured MCP server's
    /// last-start health (connected + tool count, or failed + reason).
    Mcp,
    /// Chapter Almanac — the Tools screen: a read-only, searchable
    /// catalog of every registered tool (name, capability base, minimum
    /// trust tier, description).
    Tools,
    /// Routing visibility B4 — the model router's state: candidates,
    /// residency, VRAM, escalation, and this conversation's model + pin.
    Models,
    Voice,
    /// The in-app end-user guide — the `docs/guide/*.md` pages rendered in the
    /// Studio (see `guide.rs`). Pure static content, no daemon IPC.
    Guide,
    /// Chapter Genesis — the guided agent-creation flow (Profile → Persona seed
    /// → access). First-run lands here when the Profile isn't yet declared.
    Onboarding,
    /// Studio Gallery — recent images generated via the configured
    /// `comfyui` `[[mcp_server]]`, read from ComfyUI's own `/history` API.
    Gallery,
    Audit,
    /// `/classic` retirement — every active daemon session (channel, trust
    /// tier, created/last-active), replacing `/classic`'s own sessions pane.
    Sessions,
}

impl View {
    /// Every view — drives the command palette + slug lookup. NOT the
    /// header's order: `Audit`/`Sessions` (`/classic` retirement) are appended here
    /// in no particular order; `places` says where each is shown.
    const ALL: [View; 28] = [
        View::Command,
        View::Chat,
        View::Missions,
        View::Schedules,
        View::Notifications,
        View::Memory,
        View::Wiki,
        View::Lattice,
        View::Onboarding,
        View::Agents,
        View::Skills,
        View::Teams,
        View::Documents,
        View::Gallery,
        View::Mcp,
        View::Tools,
        View::Voice,
        View::Settings,
        View::Guide,
        View::Audit,
        View::Sessions,
        View::Loop,
        View::Reminders,
        View::Models,
        View::Board,
        View::Secrets,
        View::FieldNotes,
        View::Playbooks,
    ];

    /// The URL-hash slug for this view (deep-linking: `…/#memory`).
    fn slug(self) -> &'static str {
        match self {
            View::Command => "line",
            View::Missions => "missions",
            View::Schedules => "schedules",
            View::Notifications => "notifications",
            View::Chat => "chat",
            View::Memory => "memory",
            View::Wiki => "wiki",
            View::Lattice => "graph",
            View::Skills => "skills",
            View::Settings => "settings",
            View::Agents => "agents",
            View::Teams => "teams",
            View::Documents => "documents",
            View::Gallery => "gallery",
            View::Mcp => "mcp",
            View::Tools => "tools",
            View::Models => "models",
            View::Voice => "voice",
            View::Guide => "guide",
            View::Onboarding => "create",
            View::Audit => "audit",
            View::Sessions => "sessions",
            View::Loop => "loop",
            View::Reminders => "reminders",
            View::Board => "board",
            View::Secrets => "secrets",
            View::FieldNotes => "field-notes",
            View::Playbooks => "playbooks",
        }
    }

    /// Parse a slug back to a view (for reading the URL hash on load / back).
    fn from_slug(s: &str) -> Option<View> {
        // The Line's address before 2.6, kept for bookmarks.
        if s == "command" {
            return Some(View::Command);
        }
        // Its graph is on a mission's own page now.
        if s == "mission-control" {
            return Some(View::Missions);
        }
        View::ALL.into_iter().find(|v| v.slug() == s)
    }

    /// The screen's name, in the header and when searching.
    fn label(self) -> &'static str {
        match self {
            View::Command => "Today",
            View::Missions => "Missions",
            View::Schedules => "Schedules",
            View::Notifications => "Notifications",
            View::Chat => "Write a strip",
            View::Memory => "Memory",
            View::Wiki => "Wiki",
            View::Lattice => "Graph",
            View::Skills => "Skills",
            View::Settings => "Settings",
            View::Agents => "Agents",
            View::Teams => "Teams",
            View::Documents => "Documents",
            View::Gallery => "Gallery",
            View::Mcp => "MCP",
            View::Tools => "Tools",
            View::Models => "Models",
            View::Voice => "Voice",
            View::Guide => "Guide",
            View::Onboarding => "Create",
            View::Audit => "Audit",
            View::Sessions => "Sessions",
            View::Loop => "Loop",
            View::Reminders => "Reminders",
            View::Board => "Board",
            View::Secrets => "Secrets",
            View::FieldNotes => "Field notes",
            View::Playbooks => "Playbooks",
        }
    }
}

/// Routing visibility B4 — the model router as the Studio sees it: the
/// latest `GetRoutingStatus` answer (the Models screen + whether the header
/// says "routing off"), the latest `ModelRouted` for the Studio's own
/// conversation (the header), the pin selector's last outcome, and the
/// Line's shared-consent card. A dedicated struct so its context
/// can't collide by type with any other signal.
#[derive(Clone, Default, PartialEq)]
struct RoutingUi {
    /// `None` until the first `RoutingStatus` answer arrives.
    status: Option<RoutingStatusView>,
    /// The latest `ModelRouted` for this conversation: (`id@endpoint`,
    /// the router's reason). Cleared when a new session starts.
    routed: Option<(String, String)>,
    /// The pin selector's last outcome: (ok, message).
    pin_notice: Option<(bool, String)>,
    /// Bumped on every `RoutingPinned` and every `routing-pin` `QueryError`
    /// — used as the pin `<select>`'s `key` so a failed pin (which the
    /// browser's native select otherwise keeps showing, since the app's
    /// computed `value` reverts to the same string it started at) is
    /// forced to re-render to the actual pinned value.
    pin_key: u64,
    /// The last request to use a less trusted endpoint, until the operator
    /// sends another message.
    consent: Option<(ConsentInfo, ConsentState)>,
}

impl RoutingUi {
    /// Where the request to use a less trusted endpoint stands.
    fn consent_now(&mut self, state: ConsentState) {
        if let Some((_, was)) = &mut self.consent {
            *was = state;
        }
    }
}

/// The live consent card's "Allow for this conversation" state.
#[derive(Clone, Default, PartialEq)]
enum ConsentState {
    #[default]
    Asking,
    /// `AllowSharedEscalation` sent, no answer yet.
    Allowing,
    /// `SharedEscalationAllowed` — shows "Allowed until the daemon
    /// restarts." and the Resend button.
    Allowed,
    /// `SharedEscalationNotEnabled`, or a `QueryError`.
    Failed(String),
}

/// One shared-consent request, as the Chat card shows it.
#[derive(Clone, PartialEq)]
struct ConsentInfo {
    model: String,
    endpoint: String,
    /// Plain words (`no local model can handle this request`, …).
    why: String,
    estimated_tokens: u32,
    can_allow_here: bool,
}

/// Studio Gallery state — recent images generated via the `comfyui`
/// `[[mcp_server]]`, read from ComfyUI's own `/history` API (not the MCP
/// tool surface). Read-only snapshot fanned in by `ws_task`. `available`
/// is `false` when no `comfyui` server is configured at all (distinct from
/// "configured but zero generations yet").
#[derive(Clone, Default, PartialEq)]
struct GalleryState {
    available: bool,
    images: Vec<GalleryImage>,
    loaded: bool,
}

/// Documents browser state — Chapter Z. The active root + path + the current
/// directory listing, the open file (if any), and the last error notice. All
/// read-only; the data is fanned in by `ws_task`.
#[derive(Clone, Default, PartialEq)]
struct DocumentsState {
    /// `"workspace"` | `"fs"` — empty until the first load (then `"workspace"`).
    root: String,
    /// Current directory, relative to `root`.
    path: String,
    /// The current directory's listing (dirs first).
    entries: Vec<DocEntry>,
    /// The open file in the viewer, or `None` when showing the listing.
    file: Option<DocFile>,
    /// Last outcome `(ok, message)` (a denied path / read failure / DW write).
    notice: Option<(bool, String)>,
    /// `false` until the first directory listing arrives (the `root` field is
    /// set client-side immediately, so it can't signal load) — drives the
    /// listing skeleton.
    loaded: bool,
}

impl DocumentsState {
    /// Look at another place. What was listed goes at once: its names would
    /// be opened, or deleted, in the new place.
    fn go_to(&mut self, root: &str) {
        *self = DocumentsState { root: root.to_string(), ..Default::default() };
    }

    /// How a change to a file or folder went.
    fn settle(&mut self, id: &str, ok: bool, error: Option<String>) {
        self.notice = Some(if ok {
            let what = if id.contains("delete") {
                "Deleted."
            } else if id.contains("rename") {
                "Renamed."
            } else if id.contains("mkdir") {
                "Folder created."
            } else {
                "Saved."
            };
            (true, what.to_string())
        } else {
            (false, error.unwrap_or_else(|| "Operation failed.".to_string()))
        });
        // Until then it stays open, with the name that was typed.
        if ok && (id.contains("rename") || id.contains("delete")) {
            self.file = None;
        }
    }
}

/// Read-only snapshots fanned in by `ws_task`.
#[derive(Clone, Default, PartialEq)]
struct Dashboard {
    chain_ok: Option<bool>,
    assistant_name: Option<String>,
    /// The assistant was never named, so nobody has set it up yet.
    not_set_up: bool,
    /// The agent's scheduled background routines (`GetSchedules`) — read by
    /// the Schedules screen.
    schedules: Vec<ScheduleView>,
    /// POLISH_WAVES.md sub-project 7 plan 3 — the editable
    /// `[[reflection_schedule]]` list, distinct from `schedules` above
    /// (regular `[[schedule]]` entries). Populated by
    /// `GetReflectionScheduleConfigs`/`ReflectionScheduleConfigApplied`.
    reflection_schedules: Vec<ReflectionScheduleConfigView>,
    /// `/classic` retirement — the self-learning digest (VITRINE.md's
    /// Learning pane), shown as the Learning section of the Memory screen.
    /// `None` until the first response arrives.
    learning: Option<aivyx_ipc::insights::LearningDigest>,
}

/// Chapter Herald — Notifications screen + header-bell state. Targets
/// and history are both polled every 5 s (the same cadence Schedules
/// uses); `last_seen_seq` is purely client-side (never persisted) —
/// visiting the Notifications screen clears the header badge by
/// bumping it to the newest seq seen.
#[derive(Clone, Default, PartialEq)]
struct NotificationsState {
    targets: Vec<NotifyTargetView>,
    history: Vec<NotificationHistoryEntry>,
    total_len: u64,
    last_seen_seq: u64,
    /// POLISH_WAVES.md sub-project 7 plan 2 — the editable notify-target
    /// list (distinct from `targets`, the read-only status view above),
    /// mirroring how `McpState` carries both `servers` and `configs`.
    configs: Vec<NotifyTargetConfigView>,
    /// POLISH_WAVES.md sub-project 7 plan 2 (Task 7) — the 4 channel-
    /// adapter singleton configs feeding the "Channel adapters" section.
    /// Each carries only `RedactedSecret`s for its token/password fields —
    /// never a real value — so this state is safe to hold in the client.
    email: Option<EmailConfigView>,
    telegram: Option<TelegramConfigView>,
    discord: Option<DiscordConfigView>,
    slack: Option<SlackConfigView>,
}

/// `/classic` retirement — the Sessions screen's state. Loaded fresh
/// each time the view opens (sessions are short-lived and this isn't
/// a background-poll surface like Missions/Notifications).
#[derive(Clone, Default, PartialEq)]
struct SessionsState {
    sessions: Vec<SessionSummary>,
}

/// POLISH_WAVES.md sub-project 7 plan 2 — notify-target/channel-adapter
/// config-write UI state, mirroring `McpConfigUi`'s own minimal shape.
#[derive(Clone, Default, PartialEq)]
struct NotifyConfigUi {
    notice: Option<(bool, String)>,
}

/// POLISH_WAVES.md sub-project 6, item B — tracks the most recent
/// `DaemonEnvelope::ServerInfo.boot_id` Studio has seen, and whether a
/// *different* one has arrived since (meaning the daemon this tab now
/// talks to isn't the one it started against).
#[derive(Clone, Default, PartialEq)]
struct ServerInfoUi {
    boot_id: Option<String>,
    update_available: bool,
    /// The named instance this daemon serves; `None` for the default one.
    instance: Option<String>,
}

/// The browser tab's title: plain for the default instance, with the
/// instance name for a named one so two Studio tabs are never confused.
fn studio_title(instance: Option<&str>) -> String {
    match instance {
        Some(name) if name != "default" => format!("Aivyx PA Studio — {name}"),
        _ => "Aivyx PA Studio".to_string(),
    }
}

/// The state transition `ServerInfoUi` takes on receiving a `boot_id`:
/// the first one seen this session is just recorded (no banner); any
/// later one that *differs* latches `update_available` on. It stays on
/// once set — a flapping reconnect landing back on the same new boot_id
/// doesn't clear it, and a manual dismiss (not modeled here; see the
/// render step) is the only way off, so a real update can't be hidden by
/// a lucky match.
fn apply_server_info(
    current: &ServerInfoUi,
    boot_id: String,
    instance: Option<String>,
) -> ServerInfoUi {
    let next = match &current.boot_id {
        None => ServerInfoUi { boot_id: Some(boot_id), update_available: false, instance: None },
        Some(seen) if *seen == boot_id => current.clone(),
        Some(_) => ServerInfoUi { boot_id: Some(boot_id), update_available: true, instance: None },
    };
    ServerInfoUi { instance, ..next }
}

#[cfg(test)]
mod server_info_tests {
    use super::*;

    #[test]
    fn studio_title_names_only_a_named_instance() {
        assert_eq!(studio_title(None), "Aivyx PA Studio");
        assert_eq!(studio_title(Some("default")), "Aivyx PA Studio");
        assert_eq!(studio_title(Some("research")), "Aivyx PA Studio — research");
    }

    #[test]
    fn server_info_records_the_instance() {
        let next = apply_server_info(&ServerInfoUi::default(), "a".to_string(), Some("research".to_string()));
        assert_eq!(next.instance.as_deref(), Some("research"));
        assert!(!next.update_available);
    }

    #[test]
    fn first_boot_id_is_recorded_without_a_banner() {
        let next = apply_server_info(&ServerInfoUi::default(), "a".to_string(), None);
        assert_eq!(next.boot_id, Some("a".to_string()));
        assert!(!next.update_available);
    }

    #[test]
    fn same_boot_id_again_does_not_trigger_the_banner() {
        let seen = ServerInfoUi { boot_id: Some("a".to_string()), update_available: false, instance: None };
        let next = apply_server_info(&seen, "a".to_string(), None);
        assert!(!next.update_available);
    }

    #[test]
    fn a_different_boot_id_triggers_the_banner() {
        let seen = ServerInfoUi { boot_id: Some("a".to_string()), update_available: false, instance: None };
        let next = apply_server_info(&seen, "b".to_string(), None);
        assert_eq!(next.boot_id, Some("b".to_string()));
        assert!(next.update_available);
    }

    #[test]
    fn banner_stays_on_across_a_further_reconnect_to_the_same_new_id() {
        let updated = ServerInfoUi { boot_id: Some("b".to_string()), update_available: true, instance: None };
        let next = apply_server_info(&updated, "b".to_string(), None);
        assert!(next.update_available);
    }
}

fn main() {
    console_error_panic_hook::set_once();
    dioxus::launch(App);
}

/// Set `data-theme` on `<html>` so the `[data-theme="light"]` token overrides
/// cascade to `:root` + `body` (dark is the default — no attribute).
fn apply_theme(light: bool) {
    if let Some(el) = web_sys::window()
        .and_then(|w| w.document())
        .and_then(|d| d.document_element())
    {
        let _ = el.set_attribute("data-theme", if light { "light" } else { "dark" });
    }
}

/// `@font-face` rules built from the hashed asset paths (so the fonts always
/// resolve to the bundled, offline woff2 — not a CDN).
fn font_faces() -> String {
    let face = |family: &str, file: Asset, weight: &str| {
        format!("@font-face{{font-family:'{family}';src:url('{file}') format('woff2');font-weight:{weight};font-display:swap;}}")
    };
    [
        face("Barlow Semi Condensed", FONT_TEXT, "500"),
        face("Barlow Semi Condensed", FONT_SEMIBOLD, "600"),
        face("Barlow Semi Condensed", FONT_BOLD, "700"),
        face("IBM Plex Mono", FONT_CODE, "100 700"),
    ]
    .concat()
}

/// The view named by the current URL hash (`…/#memory`), if it's a known slug.
fn hash_view() -> Option<View> {
    let h = web_sys::window()?.location().hash().ok()?;
    View::from_slug(h.trim_start_matches('#'))
}

/// The view to start on: the URL hash if it names a real screen, else the Line.
fn initial_view() -> View {
    hash_view().unwrap_or(View::Command)
}

#[component]
fn App() -> Element {
    // Deep-linking: the active view is mirrored in the URL hash, so screens are
    // bookmarkable/shareable and survive a reload, and back/forward navigate.
    let view = use_signal(initial_view);
    // view -> URL hash.
    use_effect(move || {
        let slug = view().slug();
        if let Some(loc) = web_sys::window().map(|w| w.location()) {
            if loc.hash().unwrap_or_default().trim_start_matches('#') != slug {
                let _ = loc.set_hash(slug);
            }
        }
    });
    // URL hash -> view (back/forward, manual edits). Registered once.
    use_hook(|| {
        use wasm_bindgen::JsCast;
        let mut view = view;
        let cb = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
            if let Some(v) = hash_view() {
                if view.peek().slug() != v.slug() {
                    view.set(v);
                }
            }
        });
        if let Some(w) = web_sys::window() {
            let _ = w
                .add_event_listener_with_callback("hashchange", cb.as_ref().unchecked_ref());
        }
        cb.forget();
    });

    // Command palette (Ctrl/Cmd-K) — a global keydown listener toggles it.
    let palette_open = use_signal(|| false);
    use_hook(|| {
        use wasm_bindgen::JsCast;
        let mut palette_open = palette_open;
        let cb = wasm_bindgen::closure::Closure::<dyn FnMut(web_sys::Event)>::new(
            move |e: web_sys::Event| {
                let Some(ke) = e.dyn_ref::<web_sys::KeyboardEvent>() else {
                    return;
                };
                if (ke.ctrl_key() || ke.meta_key()) && ke.key() == "k" {
                    e.prevent_default();
                    let now = *palette_open.peek();
                    palette_open.set(!now);
                } else if ke.key() == "Escape" && *palette_open.peek() {
                    palette_open.set(false);
                }
            },
        );
        if let Some(w) = web_sys::window() {
            let _ = w.add_event_listener_with_callback("keydown", cb.as_ref().unchecked_ref());
        }
        cb.forget();
    });

    let connected = use_signal(|| false);
    let light = use_signal(places::chose_light);
    // The Guide's current page — App-owned so Help can open the page for a screen.
    let missions = use_signal(Vec::<TeamMissionView>::new);
    // Chapter Mission Control — see `apply_running_overlay`'s own doc
    // comment: the poll's `to_view()` projection can never produce
    // `Running` on its own, so this overlay is what keeps a live
    // `TeamMissionUpdated`'s Running marker from being erased by the next
    // poll tick.
    let running_overlay = use_signal(HashMap::<String, HashSet<usize>>::new);
    let dashboard = use_signal(Dashboard::default);
    let line = use_signal(line_state::LineUi::default);
    use_context_provider(|| line);
    let memory = use_signal(memory_view::MemoryState::default);
    let wiki = use_signal(memory_view::WikiState::default);
    let lattice = use_signal(memory_view::GraphKnowledgeState::default);
    let settings = use_signal(SettingsState::default);
    let agents = use_signal(AgentsState::default);
    let teams = use_signal(TeamsState::default);
    let documents = use_signal(DocumentsState::default);
    let voice = use_signal(VoiceState::default);
    let skills = use_signal(SkillsState::default);
    let server_info = use_signal(ServerInfoUi::default);
    let mcp = use_signal(McpState::default);
    let tools = use_signal(ToolsState::default);
    let gallery = use_signal(GalleryState::default);
    let forms = use_signal(form::Forms::default);
    let notifications = use_signal(NotificationsState::default);
    let loop_ui = use_signal(loop_view::LoopUiState::default);
    let reminders_ui = use_signal(reminders_view::RemindersState::default);
    let board_ui = use_signal(board_view::BoardUi::default);
    let secrets_ui = use_signal(secrets_view::SecretsUi::default);
    let field_notes_ui = use_signal(field_notes_view::FieldNotesUi::default);
    let playbooks_ui = use_signal(playbooks_view::PlaybooksUi::default);
    let notify_config_ui = use_signal(NotifyConfigUi::default);
    let audit_page = use_signal(record_view::AuditState::default);
    let sessions_page = use_signal(SessionsState::default);
    let session = use_signal(|| None::<String>);
    // Routing visibility B4 — the router's state for the header, the
    // Models screen and the Line's consent card.
    let routing = use_signal(RoutingUi::default);

    let ws: Sender = use_coroutine(move |rx| {
        ws_task(
            rx, missions, running_overlay, dashboard, memory, wiki, lattice, settings, agents,
            teams, documents, voice, skills, mcp, tools, gallery, forms,
            notifications, loop_ui, reminders_ui, board_ui, secrets_ui, field_notes_ui, playbooks_ui, notify_config_ui, audit_page, sessions_page, connected, session,
            server_info, routing, line,
        )
    });
    use_context_provider(|| ws);
    // Connection state, so action surfaces (mission bar, roster save) can
    // gate on a live socket instead of sending into a zombie page.
    use_context_provider(|| connected);
    use_context_provider(|| memory);
    use_context_provider(|| wiki);
    use_context_provider(|| lattice);
    use_context_provider(|| settings);
    use_context_provider(|| agents);
    use_context_provider(|| teams);
    use_context_provider(|| documents);
    use_context_provider(|| voice);
    use_context_provider(|| skills);
    use_context_provider(|| mcp);
    use_context_provider(|| tools);
    use_context_provider(|| gallery);
    use_context_provider(|| forms);
    use_context_provider(|| notifications);
    use_context_provider(|| loop_ui);
    use_context_provider(|| reminders_ui);
    // A20 — the Board screen and the header's count read this; a
    // missing provider panics at runtime.
    use_context_provider(|| board_ui);
    use_context_provider(|| secrets_ui);
    use_context_provider(|| field_notes_ui);
    use_context_provider(|| playbooks_ui);
    use_context_provider(|| notify_config_ui);
    use_context_provider(|| audit_page);
    use_context_provider(|| sessions_page);
    // Chapter Chime — the Schedules screen reads the routine list from
    // the dashboard snapshot (already polled every 5 s). Dashboard had
    // only ever been passed as a prop; the missing provider panicked
    // the whole app on first navigate (operator-found, 2026-07-06).
    use_context_provider(|| dashboard);
    // Chapter Repertoire — the Skills screen's "review in Agents" pointer
    // switches the active view.
    use_context_provider(|| view);
    use_context_provider(|| missions);
    // Out here so that a look at another page doesn't lose what was typed.
    use_context_provider(|| Signal::new(documents_view::Draft::default()));
    use_context_provider(|| session);
    use_context_provider(|| routing);
    // The Guide's page, so an empty screen can link straight to its page
    // (`SetupHint`). The only `Signal<usize>` context.

    // Reflect the theme signal onto `<html data-theme>`.
    use_effect(move || apply_theme(light()));

    // What the audit trail's state wants asked, as it has no connection.
    use_effect(move || {
        let Some((from_seq, limit)) = audit_page.read().ask else { return };
        let mut audit_page = audit_page;
        audit_page.write().ask = None;
        ws.send(FrontendMessage::Query {
            id: "audit-page".to_string(),
            payload: QueryPayload::ListAuditEntries { from_seq, limit },
        });
    });

    // Live poll: missions, routines and notifications, every interval.
    use_future(move || async move {
        loop {
            // Nothing piles up for a connection that isn't there.
            if !connected() {
                TimeoutFuture::new(200).await;
                continue;
            }
            ws.send(FrontendMessage::Query {
                id: "mc-poll".to_string(),
                payload: QueryPayload::TeamMissionList,
            });
            // Vitrine final sweep — routines have live-changing fields
            // (last-fired / next-fire move as crons tick), so the
            // Routines panel polls with the missions + audit feed
            // instead of staying a page-load snapshot. The schedule
            // list is tiny; the query is cheap.
            ws.send(FrontendMessage::Query {
                id: "mc-schedules".to_string(),
                payload: QueryPayload::GetSchedules,
            });
            // Chapter Herald — the notify-target list rarely changes (TOML-
            // managed) but is cheap; history grows, so the header bell's
            // unseen count stays live the same way the routines panel does.
            ws.send(FrontendMessage::Query {
                id: "mc-notify-targets".to_string(),
                payload: QueryPayload::GetNotifyTargets,
            });
            ws.send(FrontendMessage::Query {
                id: "mc-notify-history".to_string(),
                payload: QueryPayload::ListNotificationHistory {
                    from_seq: 0,
                    limit: NOTIFICATION_FEED_N,
                    target_filter: None,
                },
            });
            TimeoutFuture::new(POLL_INTERVAL_MS).await;
        }
    });

    // The Line looks around every 3 s, on every screen: the header counts
    // what waits there.
    use_future(move || async move {
        let mut line = line;
        loop {
            for q in line.write().look(web_time::Instant::now()) {
                ws.send(q);
            }
            TimeoutFuture::new(3_000).await;
        }
    });
    // The now line's clock, and how long things have been running.
    use_future(move || async move {
        let mut line = line;
        loop {
            line.write().tick(&clock(), web_time::Instant::now());
            TimeoutFuture::new(1_000).await;
        }
    });
    // Looking at the notifications is what makes them seen.
    use_effect(move || {
        let mut notifications = notifications;
        let newest = notifications().history.iter().map(|e| e.seq).max().unwrap_or(0);
        if view() == View::Notifications && notifications.peek().last_seen_seq < newest {
            notifications.write().last_seen_seq = newest;
        }
    });
    // A20 — the Board refreshes every 5 s while open; elsewhere every 30 s so
    // the header's count stays roughly current.
    use_future(move || async move {
        let mut tick: u32 = 0;
        loop {
            if connected() && (view() == View::Board || tick % 6 == 0) {
                ws.send(board_view::snapshot_query());
            }
            // Field notes: the header's count reads the queue.
            if connected() && (view() == View::FieldNotes || tick % 6 == 0) {
                ws.send(field_notes_view::list_query());
            }
            tick = tick.wrapping_add(1);
            TimeoutFuture::new(5_000).await;
        }
    });
    // One-shot: the agent profile + a chain integrity check for the dashboard.
    use_future(move || async move {
        ws.send(FrontendMessage::Query {
            id: "mc-profile".to_string(),
            // Dashboard shows the *running* agent's name — the active snapshot.
            payload: QueryPayload::GetProfile { from_disk: false },
        });
        ws.send(FrontendMessage::Query {
            id: "mc-verify".to_string(),
            payload: QueryPayload::VerifyAuditChain,
        });
        // Agent vitals (model / provider / context / autonomy / access) +
        // the scheduled background routines — the "live, working agent" panels.
        ws.send(FrontendMessage::Query {
            id: "mc-settings".to_string(),
            payload: QueryPayload::GetSettings,
        });
        ws.send(FrontendMessage::Query {
            id: "mc-schedules".to_string(),
            payload: QueryPayload::GetSchedules,
        });
        // `/classic` retirement — the self-learning digest, shown on the
        // Memory screen's Learning section.
        ws.send(FrontendMessage::Query {
            id: "mc-learning".to_string(),
            payload: QueryPayload::GetLearningInsights { window_secs: None },
        });
        // Routing visibility B4 — whether routing is on, for the header.
        ws.send(routing_status_query(None));
    });

    let waiting = places::Waiting {
        line: line.read().desk.board.line.held().len(),
        board: board_view::review_count(&board_ui().snapshot),
        routines: schedules_view::waiting(&dashboard.read().schedules),
        notes: field_notes_view::queue_count(&field_notes_ui().notebook),
        unseen: {
            let n = notifications();
            n.history.iter().filter(|e| e.seq > n.last_seen_seq).count()
        },
    };
    let facts = places::Facts {
        model: routing::StatusModel::from_state(
            routing().routed.as_ref(),
            routing().status.as_ref().map(|s| s.enabled),
        ),
        chain_ok: dashboard().chain_ok,
        instance: server_info().instance.clone(),
        not_set_up: dashboard().not_set_up,
    };
    let on_the_line = matches!(view(), View::Command | View::Chat);

    rsx! {
        document::Title { {studio_title(server_info().instance.as_deref())} }
        document::Link { rel: "icon", href: FAVICON }
        document::Stylesheet { href: STUDIO_CSS }
        style { {font_faces()} }
        div { class: if on_the_line { "app on-line" } else { "app" },
            // The first thing the keyboard reaches jumps past the header.
            a { class: "skip-link", href: "#main-content",
                onclick: move |e: MouseEvent| {
                    // The address names the screen, so move there by hand.
                    e.prevent_default();
                    use wasm_bindgen::JsCast;
                    if let Some(main) = web_sys::window()
                        .and_then(|w| w.document())
                        .and_then(|d| d.get_element_by_id("main-content"))
                        .and_then(|m| m.dyn_into::<web_sys::HtmlElement>().ok())
                    {
                        let _ = main.focus();
                    }
                },
                "Skip to content"
            }
            places::Header { view, light, today: today(), waiting, facts,
                help: move |_| {
                    let mut view = view;
                    *guide_view::CHAPTER.write() = Some(guide_page_for(view()));
                    view.set(View::Guide);
                },
                search: move |_| {
                    let mut palette_open = palette_open;
                    palette_open.set(true);
                },
            }
            div { class: "main",
                if !connected() {
                    p { class: "shell-notice bad", role: "alert",
                        "The connection to Aivyx PA is lost. Trying again."
                    }
                }
                if dashboard().chain_ok == Some(false) {
                    p { class: "shell-notice bad", role: "alert",
                        "The record of what was done was altered outside Aivyx PA. "
                        a { href: "#audit", "Look at the record" }
                    }
                }
                if server_info().update_available {
                    div { class: "shell-notice", role: "status",
                        // POLISH_WAVES.md sub-project 6 Minor follow-up:
                        // `boot_id` (a fresh random value minted once per
                        // daemon process, compared across reconnects — see
                        // `apply_server_info`'s own doc comment above)
                        // detects "the daemon restarted," not "a new bundle
                        // shipped" — a plain `aivyx-pa daemon stop && aivyx-pa
                        // daemon run` with no code change still changes
                        // `boot_id`. The copy below says what's actually
                        // known, not what's merely likely.
                        "Aivyx PA has restarted since this page was loaded. Load it again to have \
                         the version that is running. "
                        button {
                            class: "btn btn-primary btn-xs",
                            onclick: move |_| {
                                if let Some(w) = web_sys::window() {
                                    let _ = w.location().reload();
                                }
                            },
                            "Load again"
                        }
                        button {
                            class: "btn btn-xs",
                            onclick: move |_| {
                                // `server_info` is passed PLAIN (non-`mut`) into `App`'s
                                // `use_coroutine` call per this file's established
                                // convention (see `memory_ui`); shadow it with a local
                                // `mut` binding here to call `.set()`, mirroring the
                                // `view`/`palette_open` pattern above.
                                let mut server_info = server_info;
                                let mut cur = server_info();
                                cur.update_available = false;
                                server_info.set(cur);
                            },
                            "Dismiss"
                        }
                    }
                }
                main { class: "view", id: "main-content", tabindex: "-1",
                    match view() {
                        View::Command | View::Chat => rsx! { line_view::LinePanel {} },
                        View::Missions => rsx! { missions_view::MissionsPanel { missions: missions() } },
                        View::Schedules => rsx! { schedules_view::SchedulesPanel {} },
                        View::Notifications => rsx! { record_view::NotificationsPanel {} },
                        View::Memory => rsx! { memory_view::MemoryPanel {} },
                        View::Wiki => rsx! { memory_view::WikiPanel {} },
                        View::Lattice => rsx! { memory_view::GraphPanel {} },
                        View::Skills => rsx! { skills_view::SkillsPanel {} },
                        View::Loop => rsx! { loop_view::LoopPanel {} },
                        View::Reminders => rsx! { reminders_view::RemindersPanel {} },
                        View::Board => rsx! { board_view::BoardPanel {} },
                        View::Secrets => rsx! { secrets_view::SecretsPanel {} },
                        View::FieldNotes => rsx! { field_notes_view::FieldNotesPanel {} },
                        View::Playbooks => rsx! { playbooks_view::PlaybooksPanel {} },
                        View::Settings => rsx! { settings_view::SettingsPanel {} },
                        View::Agents => rsx! { character_view::AgentsPanel {} },
                        View::Teams => rsx! { teams_view::TeamsPanel {} },
                        View::Documents => rsx! { documents_view::DocumentsPanel {} },
                        View::Gallery => rsx! { GalleryPanel {} },
                        View::Mcp => rsx! { mcp_view::McpPanel {} },
                        View::Tools => rsx! { tools_view::ToolsPanel {} },
                        View::Models => rsx! { models_view::ModelsPanel {} },
                        View::Voice => rsx! { voice_view::VoicePanel {} },
                        View::Guide => rsx! { guide_view::GuidePanel {} },
                        View::Onboarding => rsx! { setup_view::SetupPanel {} },
                        View::Audit => rsx! { record_view::AuditPanel {} },
                        View::Sessions => rsx! { record_view::SessionsPanel {} },
                    }
                }
            }
            if palette_open() {
                CommandPalette { view, open: palette_open }
            }
        }
    }
}

/// Ctrl/Cmd-K command palette — fuzzy-jump to any screen. Type to filter,
/// arrows to move, Enter to go, Esc/backdrop to dismiss.
#[component]
fn CommandPalette(view: Signal<View>, open: Signal<bool>) -> Element {
    let mut query = use_signal(String::new);
    let mut selected = use_signal(|| 0usize);
    // The Create wizard is only offered until the assistant has a name.
    let set_up = !use_context::<Signal<Dashboard>>()().not_set_up;

    // The filtered screen list (case-insensitive label contains).
    let q = query().to_lowercase();
    let results: Vec<View> = View::ALL
        .into_iter()
        .filter(|v| !(set_up && *v == View::Onboarding))
        .filter(|v| q.is_empty() || v.label().to_lowercase().contains(&q))
        .collect();
    let sel = selected().min(results.len().saturating_sub(1));
    let kb = results.clone(); // snapshot moved into the keydown handler

    rsx! {
        div { class: "palette-backdrop", onclick: move |_| open.set(false),
            div { class: "palette", onclick: move |e| e.stop_propagation(),
                input {
                    class: "palette-input",
                    r#type: "text",
                    autofocus: true,
                    "aria-label": "Jump to a screen",
                    placeholder: "Jump to a screen…",
                    value: "{query}",
                    oninput: move |e| { query.set(e.value()); selected.set(0); },
                    onkeydown: move |e| {
                        let n = kb.len();
                        match e.key() {
                            Key::ArrowDown => { e.prevent_default(); if n > 0 { selected.set((sel + 1) % n); } }
                            Key::ArrowUp => { e.prevent_default(); if n > 0 { selected.set((sel + n - 1) % n); } }
                            Key::Enter => {
                                if let Some(v) = kb.get(sel).copied() { view.set(v); open.set(false); }
                            }
                            Key::Escape => open.set(false),
                            _ => {}
                        }
                    },
                }
                div { class: "palette-list",
                    if results.is_empty() {
                        div { class: "palette-empty label-tech", "No matching screen" }
                    } else {
                        for (i, v) in results.iter().copied().enumerate() {
                            button {
                                key: "{v.slug()}",
                                class: if i == sel { "palette-item active" } else { "palette-item" },
                                onmouseenter: move |_| selected.set(i),
                                onclick: move |_| { view.set(v); open.set(false); },
                                span { class: "palette-item-label", "{v.label()}" }
                                span { class: "palette-item-slug label-tech", "/#{v.slug()}" }
                            }
                        }
                    }
                }
                div { class: "palette-hint label-tech", "↑↓ navigate · ↵ open · esc close" }
            }
        }
    }
}

/// "10:42", in this browser's time.
fn clock() -> String {
    let now = js_sys::Date::new_0();
    format!("{:02}:{:02}", now.get_hours(), now.get_minutes())
}

/// "Saturday 26 December".
fn today() -> String {
    const DAYS: [&str; 7] = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"];
    const MONTHS: [&str; 12] = [
        "January", "February", "March", "April", "May", "June", "July", "August", "September",
        "October", "November", "December",
    ];
    let now = js_sys::Date::new_0();
    let day = DAYS[now.get_day() as usize % 7];
    format!("{day} {} {}", now.get_date(), MONTHS[now.get_month() as usize % 12])
}

/// Map a screen to the most relevant end-user guide page (index into
/// [`guide::PAGES`]) for Help.
fn guide_page_for(v: View) -> usize {
    let id = match v {
        View::Command | View::Chat | View::Missions => "chat-and-missions",
        View::Board => "board",
        View::Secrets => "secret-handles",
        View::FieldNotes => "field-notes",
        View::Playbooks => "playbooks",
        View::Memory | View::Wiki | View::Lattice => "memory",
        View::Skills | View::Agents => "skills-and-persona",
        View::Teams => "teams",
        View::Settings => "access-and-settings",
        View::Models => "models-and-routing",
        View::Schedules | View::Loop | View::Reminders | View::Notifications => "autonomy-and-routines",
        View::Onboarding => "create-your-agent",
        View::Guide => "welcome",
        // Command / Documents / Mcp / Voice → the screens overview.
        _ => "screens",
    };
    guide::PAGES.iter().position(|p| p.id == id).unwrap_or(0)
}

#[cfg(test)]
mod guide_page_tests {
    use super::*;

    #[test]
    fn the_board_opens_its_own_guide_page() {
        assert_eq!(guide::PAGES[guide_page_for(View::Board)].id, "board");
        assert_eq!(guide::PAGES[guide_page_for(View::Missions)].id, "chat-and-missions");
        assert_eq!(guide::PAGES[guide_page_for(View::Playbooks)].id, "playbooks");
        assert_eq!(guide::PAGES[guide_page_for(View::Secrets)].id, "secret-handles");
        assert_eq!(guide::PAGES[guide_page_for(View::FieldNotes)].id, "field-notes");
    }
}

/// The index of a Guide page by its id (`"memory"`), or the first page.
fn guide_index(id: &str) -> usize {
    guide::PAGES.iter().position(|p| p.id == id).unwrap_or(0)
}

/// UX audit S2 — an empty screen whose feature is switched off: one
/// sentence on what it does, how to switch it on (`children`: the steps,
/// with any config keys as a code line), a button where the Studio can
/// take you to the setting, and the Guide page about it.
#[component]
fn SetupHint(
    title: &'static str,
    what: &'static str,
    /// `(label, screen)` — only where the switch is already in the Studio.
    action: Option<(&'static str, View)>,
    /// The Guide page id (see `guide::PAGES`).
    guide_id: &'static str,
    children: Element,
) -> Element {
    let mut view = use_context::<Signal<View>>();
    let guide_title = guide::PAGES[guide_index(guide_id)].title;
    rsx! {
        div { class: "glass-card empty setup-hint",
            h3 { "{title}" }
            p { class: "help", "{what}" }
            {children}
            div { class: "setup-actions",
                if let Some((label, target)) = action {
                    button { class: "btn btn-primary btn-xs", onclick: move |_| view.set(target), "{label}" }
                }
                button {
                    class: "btn btn-xs",
                    onclick: move |_| {
                        guide_view::go_to(guide_id);
                        view.set(View::Guide);
                    },
                    "Guide: {guide_title}"
                }
            }
        }
    }
}

/// Relative time from a unix-ms timestamp, using the browser clock.
fn rel_time(ms: u64) -> String {
    let now = js_sys::Date::now() as u64;
    if ms == 0 || ms >= now {
        return "now".to_string();
    }
    let secs = (now - ms) / 1000;
    if secs < 60 {
        format!("{secs}s ago")
    } else if secs < 3600 {
        format!("{}m ago", secs / 60)
    } else if secs < 86_400 {
        format!("{}h ago", secs / 3600)
    } else {
        format!("{}d ago", secs / 86_400)
    }
}

// ---------------------------------------------------------------------------
// Mission Control view — one active mission's LEAD/specialist graph
// (selector only in this task; the real graph is a later chapter task).
// ---------------------------------------------------------------------------

/// A reply that needs a less trusted endpoint: the model, why and how much
/// it would send, with a button to allow it and one to send the message
/// again.
#[component]
fn ConsentCard(info: ConsentInfo, state: ConsentState) -> Element {
    let ws = use_context::<Sender>();
    let session = use_context::<Signal<Option<String>>>();
    let mut line = use_context::<Signal<line_state::LineUi>>();
    let mut routing = use_context::<Signal<RoutingUi>>();
    let asked = info.clone();
    let allow = move |_| {
        if let Some(sid) = session() {
            routing.write().consent = Some((asked.clone(), ConsentState::Allowing));
            ws.send(allow_shared_query(sid));
        }
    };
    let parts = routing::consent_parts(&info.model, &info.endpoint, &info.why, info.estimated_tokens);
    rsx! {
        div { class: "line-notice consent", role: "status",
            p {
                for part in parts {
                    match part {
                        routing::ConsentPart::Text(t) => rsx! { "{t}" },
                        routing::ConsentPart::Code(c) => rsx! { code { "{c}" } },
                    }
                }
            }
            if !info.can_allow_here {
                p { "Only you can allow that, from the terminal or the Studio." }
            } else {
                div { class: "answers",
                    match state {
                        ConsentState::Asking => rsx! {
                            button { class: "answer first", onclick: allow, "Allow for this conversation" }
                        },
                        ConsentState::Allowing => rsx! {
                            button { class: "answer first", disabled: true, "Allowing" }
                        },
                        ConsentState::Allowed => rsx! {
                            span { "Allowed until the page is loaded again or Aivyx PA restarts." }
                            button {
                                class: "answer first",
                                onclick: move |_| {
                                    routing.write().consent = None;
                                    for message in line.write().send_again() {
                                        ws.send(message);
                                    }
                                },
                                "Send the message again"
                            }
                        },
                        ConsentState::Failed(why) => rsx! {
                            span { class: "trouble", "{why}" }
                            button { class: "answer first", onclick: allow, "Try again" }
                        },
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Studio Gallery — recent images generated via the `comfyui` `[[mcp_server]]`.
// The daemon reads ComfyUI's own `/history` API directly (not the MCP tool
// surface — see memory `comfyui-mcp-integration`) and this screen renders
// each result's bytes through the authenticated `/studio-asset` proxy route,
// never reaching ComfyUI's own (loopback-only) port from the browser.
// ---------------------------------------------------------------------------

fn gallery_query() -> FrontendMessage {
    FrontendMessage::Query {
        id: "mc-gallery".to_string(),
        payload: QueryPayload::GetGallery,
    }
}

/// `/studio-asset` URL for one gallery image — the same query params
/// `serve_comfy_asset` expects on the daemon side.
fn gallery_asset_url(img: &GalleryImage) -> String {
    format!(
        "/studio-asset?filename={}&subfolder={}&type={}",
        js_encode_uri(&img.filename),
        js_encode_uri(&img.subfolder),
        js_encode_uri(&img.folder_type),
    )
}

/// Percent-encode a query value client-side. Mirrors the daemon's own
/// encoder (`percent_encode` in `web_ui.rs`) closely enough that filenames
/// with the odd space/unicode character still round-trip.
fn js_encode_uri(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[component]
fn GalleryPanel() -> Element {
    let ws = use_context::<Sender>();
    let gallery = use_context::<Signal<GalleryState>>();
    // Which image (by index) is open in the lightbox, if any.
    let mut open_index = use_signal(|| None::<usize>);

    // Same "load on open + manual refresh" cadence as the MCP screen — a
    // ComfyUI generation only happens on an explicit tool call, so there's
    // nothing to poll for between opens.
    use_future(move || async move {
        ws.send(gallery_query());
    });

    let g = gallery();
    rsx! {
        section { class: "place",
            div { class: "place-head",
                h2 { class: "place-day", match (g.loaded && g.available, g.images.len()) {
                    (false, _) | (_, 0) => "Gallery".to_string(),
                    (_, 1) => "1 picture".into(),
                    (_, n) => format!("{n} pictures"),
                } }
                button { class: "btn", onclick: move |_| ws.send(gallery_query()), "Look again" }
            }
            if !g.loaded {
                p { class: "place-note", "Loading." }
            } else if !g.available {
                SetupHint {
                    title: "The gallery is off",
                    what: "The gallery shows the images your assistant makes with a ComfyUI server on your computer.",
                    action: Some(("Open MCP", View::Mcp)),
                    guide_id: "screens",
                    p { class: "help",
                        "To turn it on, add ComfyUI's MCP server on the MCP screen with the name "
                        code { "comfyui" }
                        ", then restart the daemon."
                    }
                }
            } else if g.images.is_empty() {
                p { class: "place-note", "None yet. Ask your assistant to make one." }
            } else {
                div { class: "gallery-grid",
                    for (i , img) in g.images.iter().enumerate() {
                        button {
                            key: "{img.prompt_id}",
                            class: "gallery-card",
                            onclick: move |_| open_index.set(Some(i)),
                            img { class: "gallery-thumb", src: gallery_asset_url(img), loading: "lazy", alt: if img.caption.is_some() { "" } else { "A picture without a description" } }
                            if let Some(caption) = img.caption.as_ref() {
                                span { class: "gallery-caption", "{caption}" }
                            }
                            if let Some(ts) = img.created_unix {
                                span { "{rel_time_secs(ts)}" }
                            }
                        }
                    }
                }
            }
        }

        if let Some(i) = open_index() {
            if let Some(img) = g.images.get(i) {
                div { class: "modal-scrim", onclick: move |_| open_index.set(None),
                    div {
                        class: "glass-card modal gallery-lightbox", role: "dialog", "aria-modal": "true", "aria-label": "Picture",
                        onclick: move |e| e.stop_propagation(),
                        img { class: "gallery-full", src: gallery_asset_url(img), alt: img.caption.clone().unwrap_or_else(|| "A picture without a description".into()) }
                        if let Some(caption) = img.caption.as_ref() {
                            p { "{caption}" }
                        }
                        div { class: "actions",
                            button { class: "btn", autofocus: true, onclick: move |_| open_index.set(None), "Close" }
                        }
                    }
                }
            }
        }
    }
}

// ---------------------------------------------------------------------------
// Models — the model router's state (routing visibility B4)
// ---------------------------------------------------------------------------

/// `rel_time` for a unix-**seconds** timestamp (memory entries store seconds).
fn rel_time_secs(secs: u64) -> String {
    rel_time(secs.saturating_mul(1000))
}

/// Relative time to a FUTURE unix-ms timestamp ("in 6h", "in 2d"); past/now →
/// "due". Used for a routine's next scheduled fire.
fn until_time(ms: u64) -> String {
    let now = js_sys::Date::now() as u64;
    if ms == 0 || ms <= now {
        return "due".to_string();
    }
    let secs = (ms - now) / 1000;
    if secs < 60 {
        format!("in {secs}s")
    } else if secs < 3600 {
        format!("in {}m", secs / 60)
    } else if secs < 86_400 {
        format!("in {}h", secs / 3600)
    } else {
        format!("in {}d", secs / 86_400)
    }
}

// ---------------------------------------------------------------------------
// Agents — the identity editor (Chapter V)
//
// V.3 ships the **Profile editor** half: the operator-declared `[profile]`
// layer (assistant name, operator context, communication style, and three
// declared lists). A save round-trips through `SetProfile`, the daemon rewrites
// `[profile]` in `aivyx-pa.toml`, and — because Profile is read at startup — the
// screen shows the same "restart to apply" banner the Settings writes do. The
// agent's self-learned *Persona* governance panel is V.4.
// ---------------------------------------------------------------------------

fn get_profile_query() -> FrontendMessage {
    FrontendMessage::Query {
        id: "mc-agents-get".to_string(),
        // The editor seeds from the **on-disk** profile (what it writes), so a
        // save-before-restart followed by a reload shows the pending values —
        // not the stale running snapshot — and never clobbers a pending edit.
        payload: QueryPayload::GetProfile { from_disk: true },
    }
}

#[allow(clippy::too_many_arguments)]
fn set_profile_query(
    assistant_name: Option<String>,
    operator_profile: Option<String>,
    communication_style: Option<String>,
    primary_use_cases: Option<Vec<String>>,
    behavioral_preferences: Option<Vec<String>>,
    behavioral_constraints: Option<Vec<String>>,
) -> FrontendMessage {
    FrontendMessage::Query {
        id: "mc-agents-profile".to_string(),
        payload: QueryPayload::SetProfile {
            assistant_name,
            operator_profile,
            communication_style,
            primary_use_cases,
            behavioral_preferences,
            behavioral_constraints,
        },
    }
}

/// A scalar form field → `Some(trimmed)` or `None` when blank (clear the key).
fn opt_str(s: &str) -> Option<String> {
    let t = s.trim();
    if t.is_empty() {
        None
    } else {
        Some(t.to_string())
    }
}

/// A list field → `Some(cleaned)` of trimmed non-empty entries, or `None` when
/// empty (clear the key — "no declared entries", distinct from `[]`).
fn opt_list(v: &[String]) -> Option<Vec<String>> {
    let cleaned: Vec<String> = v
        .iter()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    if cleaned.is_empty() {
        None
    } else {
        Some(cleaned)
    }
}

// ---------------------------------------------------------------------------
// Wire helpers + the WebSocket task (unchanged from Chapter M)
// ---------------------------------------------------------------------------

/// Routing visibility B4 — the router's state, with this conversation's
/// model and pin when `session_id` is given.
fn routing_status_query(session_id: Option<String>) -> FrontendMessage {
    FrontendMessage::Query {
        id: "routing-status".to_string(),
        payload: QueryPayload::GetRoutingStatus { session_id },
    }
}

/// Routing visibility B4 — pin this conversation (`None` = Auto).
fn set_routing_pin_query(session_id: String, model: Option<String>) -> FrontendMessage {
    FrontendMessage::Query {
        id: "routing-pin".to_string(),
        payload: QueryPayload::SetRoutingPin { session_id, model },
    }
}

/// Routing visibility B4 — the consent card's "Allow for this
/// conversation".
fn allow_shared_query(session_id: String) -> FrontendMessage {
    FrontendMessage::Query {
        id: "routing-allow-shared".to_string(),
        payload: QueryPayload::AllowSharedEscalation { session_id },
    }
}

// ---------------------------------------------------------------------------
// Teams — the Nonagon roster (Chapters Y read + Roster RO.3 edit). Renders the
// daemon's active TeamConfig as an editable form: team name/description, the
// lead pick, and per-member role / trust / scopes / tools / soul, with
// add/remove specialist (≤9) and Save → SetTeamRoster (server-validated; the
// team is adopted on the next daemon restart). NT-02 is unchanged — a member
// scope the lead lacks is flagged inert, never granted.
// ---------------------------------------------------------------------------

/// What to ask again once something was done on a page.
fn look_again(form: &str) -> Vec<FrontendMessage> {
    match form.split('/').next().unwrap_or_default() {
        "board" => vec![board_view::snapshot_query()],
        "routines" => vec![schedules_view::schedules_query(), schedules_view::look_backs_query()],
        "reminders" => vec![reminders_view::reminders_query()],
        "missions" => vec![FrontendMessage::Query { id: "missions".into(), payload: QueryPayload::TeamMissionList }],
        "loop" => loop_view::list_queries().into_iter().chain([loop_view::status_query()]).collect(),
        _ => vec![],
    }
}

fn get_team_roster_query() -> FrontendMessage {
    FrontendMessage::Query {
        id: "mc-teams".to_string(),
        payload: QueryPayload::GetTeamRoster,
    }
}

/// The built-in default team's identifier (`aivyx_team::default_roster`).
/// It is a config key, not a name a person should have to read.
const DEFAULT_TEAM_ID: &str = "default-nonagon";
/// What the Studio calls the built-in default team.
const DEFAULT_TEAM_LABEL: &str = "Default team";

/// The team name as shown in the Studio: the built-in default team reads
/// "Default team"; any other name is shown as written.
fn team_display_name(name: &str) -> String {
    if name == DEFAULT_TEAM_ID {
        DEFAULT_TEAM_LABEL.to_string()
    } else {
        name.to_string()
    }
}

/// Inverse of [`team_display_name`] for the Teams editor's name field, so an
/// untouched (or re-typed) "Default team" keeps the default team's id.
fn team_name_from_display(input: &str) -> String {
    if input.trim() == DEFAULT_TEAM_LABEL {
        DEFAULT_TEAM_ID.to_string()
    } else {
        input.to_string()
    }
}

#[cfg(test)]
mod team_name_tests {
    use super::*;

    #[test]
    fn the_default_team_reads_as_default_team() {
        assert_eq!(team_display_name("default-nonagon"), "Default team");
        assert_eq!(team_display_name("kitchen-brigade"), "kitchen-brigade");
    }

    #[test]
    fn an_untouched_default_team_name_keeps_its_id() {
        assert_eq!(team_name_from_display("Default team"), "default-nonagon");
        assert_eq!(team_name_from_display(" Default team "), "default-nonagon");
        assert_eq!(team_name_from_display("My crew"), "My crew");
        assert_eq!(team_name_from_display(&team_display_name("ops")), "ops");
    }
}

/// Inverse of [`trust_label`] — parse a trust tier from the editor's `<select>`.
fn trust_from_label(s: &str) -> Option<TrustTier> {
    match s {
        "untrusted" => Some(TrustTier::Untrusted),
        "semi-trusted" => Some(TrustTier::SemiTrusted),
        "trusted" => Some(TrustTier::Trusted),
        "kernel" => Some(TrustTier::Kernel),
        _ => None,
    }
}

fn trust_label(t: TrustTier) -> &'static str {
    match t {
        TrustTier::Untrusted => "untrusted",
        TrustTier::SemiTrusted => "semi-trusted",
        TrustTier::Trusted => "trusted",
        TrustTier::Kernel => "kernel",
    }
}

// ---------------------------------------------------------------------------
// Documents — the read-only file browser (Chapter Z). Two roots (workspace +
// the access-scoped fs_root); list + read, escape-guarded daemon-side.
// ---------------------------------------------------------------------------

#[wasm_bindgen::prelude::wasm_bindgen(inline_js = "
export function mermaid_run() {
    if (window.mermaid) {
        window.mermaid.run();
    }
}
")]
extern "C" {
    fn mermaid_run();
}

/// Load the vendored mermaid.js exactly once per page session (checking
/// `window.mermaid` first so a second `.md` file with a mermaid fence
/// doesn't re-inject the `<script>` tag), then call `mermaid.run()` once
/// it's loaded — or immediately if it was already loaded by an earlier
/// call. `dangerous_inner_html`-injected `<script>` tags never execute
/// per the HTML spec, so this creates a real, appended `<script>` element
/// via `web_sys` instead.
fn ensure_mermaid_loaded_then_run() {
    use wasm_bindgen::JsCast;
    let Some(window) = web_sys::window() else { return };
    let Some(document) = window.document() else { return };
    let already_loaded = js_sys::Reflect::has(&window, &"mermaid".into()).unwrap_or(false);
    if already_loaded {
        mermaid_run();
        return;
    }
    let Ok(script) = document.create_element("script") else { return };
    script.set_attribute("src", &MERMAID_JS.to_string()).ok();
    let onload = wasm_bindgen::closure::Closure::<dyn FnMut()>::new(move || {
        mermaid_run();
    });
    if let Some(el) = script.dyn_ref::<web_sys::HtmlScriptElement>() {
        el.set_onload(Some(onload.as_ref().unchecked_ref()));
    }
    onload.forget();
    if let Some(head) = document.head() {
        let _ = head.append_child(&script);
    }
}

/// Switch the Documents browser to `to` ("workspace" | "fs"), reset to that
/// root's top, and re-list. A free fn so both toolbar buttons can call it
/// (a shared closure can't be moved into two handlers).
fn switch_doc_root(mut documents: Signal<DocumentsState>, ws: Sender, to: &'static str) {
    documents.write().go_to(to);
    ws.send(list_dir_query(to, ""));
}

fn list_dir_query(root: &str, path: &str) -> FrontendMessage {
    FrontendMessage::Query {
        id: "mc-docs-list".to_string(),
        payload: QueryPayload::ListDir { root: root.to_string(), path: path.to_string() },
    }
}

/// Re-list after a mutation — a distinct id so the ws_task keeps the outcome
/// notice (a navigation list clears it).
fn list_dir_refresh_query(root: &str, path: &str) -> FrontendMessage {
    FrontendMessage::Query {
        id: "mc-docs-refresh".to_string(),
        payload: QueryPayload::ListDir { root: root.to_string(), path: path.to_string() },
    }
}

// ── DW — the Documents write queries. ──

fn write_file_query(root: &str, path: &str, content: String, overwrite: bool) -> FrontendMessage {
    FrontendMessage::Query {
        id: "mc-docs-write".to_string(),
        payload: QueryPayload::WriteFile {
            root: root.to_string(),
            path: path.to_string(),
            content,
            overwrite,
        },
    }
}

fn delete_file_query(root: &str, path: &str) -> FrontendMessage {
    FrontendMessage::Query {
        id: "mc-docs-delete".to_string(),
        payload: QueryPayload::DeleteFile {
            root: root.to_string(),
            path: path.to_string(),
            confirm: true,
        },
    }
}

fn rename_path_query(root: &str, path: &str, new_path: &str) -> FrontendMessage {
    FrontendMessage::Query {
        id: "mc-docs-rename".to_string(),
        payload: QueryPayload::RenamePath {
            root: root.to_string(),
            path: path.to_string(),
            new_path: new_path.to_string(),
        },
    }
}

fn make_dir_query(root: &str, path: &str) -> FrontendMessage {
    FrontendMessage::Query {
        id: "mc-docs-mkdir".to_string(),
        payload: QueryPayload::MakeDir { root: root.to_string(), path: path.to_string() },
    }
}

fn read_file_query(root: &str, path: &str) -> FrontendMessage {
    read_file_as("mc-docs-read", root, path)
}

/// Reads a file that was just saved, and leaves what was said about the save.
fn read_saved_query(root: &str, path: &str) -> FrontendMessage {
    read_file_as("mc-docs-saved", root, path)
}

fn read_file_as(id: &str, root: &str, path: &str) -> FrontendMessage {
    FrontendMessage::Query {
        id: id.to_string(),
        payload: QueryPayload::ReadFile { root: root.to_string(), path: path.to_string() },
    }
}

/// Join a relative dir `base` with an entry `name` (slash-separated).
fn join_doc_path(base: &str, name: &str) -> String {
    if base.is_empty() {
        name.to_string()
    } else {
        format!("{base}/{name}")
    }
}

/// `(label, cumulative-prefix)` for each segment of `path`, for the breadcrumb.
fn breadcrumb_segments(path: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    let mut prefix = String::new();
    for seg in path.split('/').filter(|s| !s.is_empty()) {
        if prefix.is_empty() {
            prefix = seg.to_string();
        } else {
            prefix = format!("{prefix}/{seg}");
        }
        out.push((seg.to_string(), prefix.clone()));
    }
    out
}

/// Human-readable byte size (B / KB / MB).
fn fmt_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// The single WebSocket task: open `/ws`, run the read loop (fans inbound
/// envelopes into the view signals), and drain outbound `FrontendMessage`s.
#[allow(clippy::too_many_arguments)]
async fn ws_task(
    mut rx: UnboundedReceiver<FrontendMessage>,
    missions: Signal<Vec<TeamMissionView>>,
    running_overlay: Signal<HashMap<String, HashSet<usize>>>,
    dashboard: Signal<Dashboard>,
    memory: Signal<memory_view::MemoryState>,
    wiki: Signal<memory_view::WikiState>,
    lattice: Signal<memory_view::GraphKnowledgeState>,
    settings: Signal<SettingsState>,
    agents: Signal<AgentsState>,
    teams: Signal<TeamsState>,
    documents: Signal<DocumentsState>,
    voice: Signal<VoiceState>,
    skills: Signal<SkillsState>,
    mcp: Signal<McpState>,
    tools: Signal<ToolsState>,
    gallery: Signal<GalleryState>,
    forms: Signal<form::Forms>,
    notifications: Signal<NotificationsState>,
    loop_ui: Signal<loop_view::LoopUiState>,
    reminders_ui: Signal<reminders_view::RemindersState>,
    board_ui: Signal<board_view::BoardUi>,
    secrets_ui: Signal<secrets_view::SecretsUi>,
    field_notes_ui: Signal<field_notes_view::FieldNotesUi>,
    mut playbooks_ui: Signal<playbooks_view::PlaybooksUi>,
    notify_config_ui: Signal<NotifyConfigUi>,
    audit_page: Signal<record_view::AuditState>,
    sessions_page: Signal<SessionsState>,
    mut connected: Signal<bool>,
    session: Signal<Option<String>>,
    server_info: Signal<ServerInfoUi>,
    routing: Signal<RoutingUi>,
    line: Signal<line_state::LineUi>,
) {
    // A restart of the daemon must not end this task, or every later send
    // from every screen would go nowhere. So: connect, relay until the
    // connection closes, wait a little, connect again.
    //
    // The reading side says when it closed. The writing side can't: a
    // browser drops what is sent on a closed connection without an error.
    let mut attempt: u32 = 0;
    // The message a dying socket refused — re-sent first on reconnect so
    // an operator action that raced the disconnect still lands.
    let mut unsent: Option<String> = None;
    loop {
        let ws = match WebSocket::open(&ws_url()) {
            Ok(ws) => ws,
            Err(_) => {
                connected.set(false);
                attempt = attempt.saturating_add(1);
                TimeoutFuture::new(reconnect_backoff_ms(attempt)).await;
                continue;
            }
        };
        let (mut write, read) = ws.split();
        let (closed, mut closing) = futures_channel::oneshot::channel::<()>();

        // A playbook run waiting on the old connection was cancelled with
        // it (no report will come), unless its send failed and it goes out
        // again below.
        let resending = unsent
            .as_deref()
            .and_then(|j| serde_json::from_str::<FrontendMessage>(j).ok())
            .and_then(|m| match m {
                FrontendMessage::Query { id, .. } => Some(id),
                _ => None,
            });
        playbooks_ui.write().on_reconnect(resending.as_deref());

        spawn(read_task(
            read, missions, running_overlay, dashboard, memory, wiki, lattice, settings, agents,
            teams, documents, voice, skills, mcp, tools, gallery, forms,
            notifications, loop_ui, reminders_ui, board_ui, secrets_ui, field_notes_ui, playbooks_ui, notify_config_ui, audit_page, sessions_page, connected, session,
            server_info, routing, line, closed,
        ));

        // (Re)hydrate the dashboard one-shots — on a fresh page load this
        // duplicates the boot `use_future` harmlessly; on a reconnect it is
        // what refreshes the stale screens.
        for q in reconnect_boot_queries() {
            if let Ok(json) = serde_json::to_string(&q) {
                let _ = write.send(Message::Text(json)).await;
            }
        }
        if let Some(json) = unsent.take() {
            if write.send(Message::Text(json.clone())).await.is_err() {
                // This socket is already dead — stash the message back
                // and go straight to the next reconnect attempt.
                unsent = Some(json);
                connected.set(false);
                attempt = attempt.saturating_add(1);
                TimeoutFuture::new(reconnect_backoff_ms(attempt)).await;
                continue;
            }
        }

        // Relay until the connection closes or the page goes away.
        let mut was_up = false;
        loop {
            match futures_util::future::select(rx.next(), &mut closing).await {
                Either::Left((Some(msg), _)) => {
                    was_up |= *connected.peek();
                    let Ok(json) = serde_json::to_string(&msg) else {
                        continue;
                    };
                    if write.send(Message::Text(json.clone())).await.is_err() {
                        unsent = Some(json);
                        break;
                    }
                }
                Either::Left((None, _)) => return,
                Either::Right(_) => break,
            }
        }
        connected.set(false);
        attempt = if was_up { 1 } else { attempt.saturating_add(1) };
        TimeoutFuture::new(reconnect_backoff_ms(attempt)).await;
    }
}

/// Reconnect backoff: 1s, 2s, 4s, then 8s forever. Fast enough that a
/// deploy restart heals in seconds; slow enough not to hammer a daemon
/// that is genuinely down.
fn reconnect_backoff_ms(attempt: u32) -> u32 {
    match attempt {
        0 | 1 => 1_000,
        2 => 2_000,
        3 => 4_000,
        _ => 8_000,
    }
}

/// The dashboard's boot queries, re-sent on every (re)connect so a
/// reconnected page refreshes without navigation. Mission list + audit
/// refresh via the standing poll; screen-local data refreshes on view
/// switch.
fn reconnect_boot_queries() -> Vec<FrontendMessage> {
    let q = |id: &str, payload: QueryPayload| FrontendMessage::Query {
        id: id.to_string(),
        payload,
    };
    vec![
        q("mc-profile", QueryPayload::GetProfile { from_disk: false }),
        q("mc-verify", QueryPayload::VerifyAuditChain),
        q("mc-settings", QueryPayload::GetSettings),
        q("mc-schedules", QueryPayload::GetSchedules),
        q("mc-teams-roster", QueryPayload::GetTeamRoster),
        q("mc-learning", QueryPayload::GetLearningInsights { window_secs: None }),
        // Routing visibility B4 — whether routing is on, for the status
        // bar's model segment (the Models screen polls it further).
        q("routing-status", QueryPayload::GetRoutingStatus { session_id: None }),
    ]
}

#[allow(clippy::too_many_arguments)]
async fn read_task(
    mut read: futures_util::stream::SplitStream<WebSocket>,
    mut missions: Signal<Vec<TeamMissionView>>,
    mut running_overlay: Signal<HashMap<String, HashSet<usize>>>,
    mut dashboard: Signal<Dashboard>,
    mut memory: Signal<memory_view::MemoryState>,
    mut wiki: Signal<memory_view::WikiState>,
    mut lattice: Signal<memory_view::GraphKnowledgeState>,
    mut settings: Signal<SettingsState>,
    mut agents: Signal<AgentsState>,
    mut teams: Signal<TeamsState>,
    mut documents: Signal<DocumentsState>,
    mut voice: Signal<VoiceState>,
    mut skills: Signal<SkillsState>,
    mut mcp: Signal<McpState>,
    mut tools: Signal<ToolsState>,
    mut gallery: Signal<GalleryState>,
    mut forms: Signal<form::Forms>,
    mut notifications: Signal<NotificationsState>,
    mut loop_ui: Signal<loop_view::LoopUiState>,
    mut reminders_ui: Signal<reminders_view::RemindersState>,
    mut board_ui: Signal<board_view::BoardUi>,
    mut secrets_ui: Signal<secrets_view::SecretsUi>,
    mut field_notes_ui: Signal<field_notes_view::FieldNotesUi>,
    mut playbooks_ui: Signal<playbooks_view::PlaybooksUi>,
    mut notify_config_ui: Signal<NotifyConfigUi>,
    mut audit_page: Signal<record_view::AuditState>,
    mut sessions_page: Signal<SessionsState>,
    mut connected: Signal<bool>,
    mut session: Signal<Option<String>>,
    mut server_info: Signal<ServerInfoUi>,
    mut routing: Signal<RoutingUi>,
    mut line: Signal<line_state::LineUi>,
    // Dropped with this task, which tells `ws_task` the connection closed.
    _closed: futures_channel::oneshot::Sender<()>,
) {
    // POLISH_WAVES.md sub-project 5, item E — the conflict resolve/dismiss
    // acks below need to re-issue `mem_conflicts_query()` after a
    // successful mutation. `read_task` is a spawned task (not a
    // component), so it can't take `Sender` as an explicit prop the way
    // components grab it via `use_context::<Sender>()` — but this task IS
    // scope-bound to `App` (spawned by `ws_task`, itself the body of
    // `App`'s own `use_coroutine`), and `use_coroutine` auto-registers its
    // returned handle as context on that same scope, so consume_context()
    // is the non-hook equivalent, avoiding a rules-of-hooks violation from
    // calling a hook outside a render pass, while resolving the same
    // context.
    let ws = consume_context::<Sender>();
    {
        while let Some(Ok(Message::Text(text))) = read.next().await {
            let Ok(env) = serde_json::from_str::<DaemonEnvelope>(&text) else {
                continue;
            };
            if line.peek().takes(&env) {
                // The model is named in Record and Settings, too.
                if let DaemonEnvelope::StreamEvent {
                    event: StreamEventPayload::ModelRouted { model, reason, .. }, ..
                } = &env
                {
                    routing.write().routed = Some((model.clone(), reason.clone()));
                }
                let more = line.write().message(env, web_time::Instant::now());
                for message in more {
                    ws.send(message);
                }
                continue;
            }
            if let Some(answer) = form::answer(&env) {
                if let Some(mission) = answer.mission {
                    *missions_view::OPEN.write() = Some(mission);
                }
                let mut f = forms.write();
                f.restart_required |= answer.restart;
                f.answered(&answer.form, answer.result);
                for q in look_again(&answer.form) {
                    ws.send(q);
                }
                continue;
            }
            match env {
                DaemonEnvelope::SessionStarted { session_id } => {
                    connected.set(true);
                    memory.write().connected();
                    agents.write().connected();
                    skills.write().connected();
                    teams.write().connected();
                    settings.write().connected();
                    mcp.write().connected();
                    voice.write().connected();
                    forms.write().connected();
                    line.write().session_started(session_id.clone());
                    let first = line.write().look(web_time::Instant::now());
                    for query in first {
                        ws.send(query);
                    }
                    session.set(Some(session_id));
                    // Routing visibility B4 — a new conversation: no routed
                    // model yet, and an old consent card can't be allowed
                    // for it.
                    let mut r = routing.write();
                    r.routed = None;
                    r.consent = None;
                    // The pin note now says a reload/reconnect/restart all
                    // start a new conversation without it — a stale notice
                    // from the old one shouldn't linger into this one.
                    r.pin_notice = None;
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::TeamMissionList { missions: mut records },
                    ..
                } => {
                    records.sort_by_key(|r| std::cmp::Reverse(r.started_at_unix_ms));
                    let mut views: Vec<TeamMissionView> =
                        records.iter().map(|r| r.to_view()).collect();
                    let mut overlay = running_overlay();
                    missions_view::apply_running_overlay(&mut views, &mut overlay);
                    running_overlay.set(overlay);
                    missions.set(views);
                }
                // Chapter Mission Control — a live push: apply it in place
                // rather than waiting for the next poll. The poll above
                // stays as-is (a reconnect/missed-broadcast reconciliation
                // fallback), not removed.
                DaemonEnvelope::TeamMissionUpdated { view } => {
                    let indices = missions_view::running_step_indices(&view);
                    let mut overlay = running_overlay();
                    if indices.is_empty() {
                        overlay.remove(&view.id);
                    } else {
                        overlay.insert(view.id.clone(), indices);
                    }
                    running_overlay.set(overlay);
                    let mut current = missions();
                    missions_view::upsert_mission_view(&mut current, view);
                    missions.set(current);
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::GetTeamRoster { roster: cfg },
                    ..
                } => {
                    teams.write().roster = Some(cfg);
                }
                // Chapter Roster (RO.3) — a SetTeamRoster save was accepted: the
                // daemon echoes the validated, re-read roster + restart flag.
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::TeamRosterApplied { roster: cfg, restart_required },
                    ..
                } => {
                    teams.write().saved(cfg, restart_required);
                }
                // Chapter Z — Documents browser: a directory listing arrived;
                // the echoed `path` is authoritative. A *refresh* re-list (after
                // a DW mutation) keeps the outcome notice; a *navigation* re-list
                // clears it.
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::ListDir { entries, path },
                } => {
                    let mut d = documents.write();
                    d.entries = entries;
                    d.path = path;
                    d.loaded = true;
                    // A *refresh* re-list (after a DW mutation) keeps the
                    // outcome notice AND the open file — Vitrine §8: closing
                    // the viewer out from under an edit read as data loss. A
                    // navigation re-list clears both.
                    if !id.starts_with("mc-docs-refresh") {
                        d.file = None;
                        d.notice = None;
                    }
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::ReadFile { file },
                } => {
                    let mut d = documents.write();
                    d.file = Some(file);
                    // Read again after a save: how the save went stays.
                    if id != "mc-docs-saved" {
                        d.notice = None;
                    }
                }
                // DW — a write mutation acked: set the outcome notice + bump the
                // refresh tick so the panel re-lists the directory.
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::FsMutation { ok, error },
                } if id.starts_with("mc-docs") => {
                    documents.write().settle(&id, ok, error);
                }
                // A denied path / read failure on the Documents screen (ids
                // prefixed `mc-docs`) → a notice, leaving the listing intact.
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::QueryError { message, .. },
                } if id.starts_with("mc-docs") => {
                    documents.write().notice = Some((false, message));
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::ListAuditEntries { entries, total_len },
                } if id == "audit-page" => audit_page.write().came(entries, total_len),
                // `/classic` retirement — the Sessions screen: no id-guard
                // needed, `ListSessions` has no other consumer today.
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::ListSessions { sessions },
                    ..
                } => {
                    sessions_page.write().sessions = sessions;
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::VerifyAuditChain { ok, .. },
                    ..
                } => {
                    dashboard.write().chain_ok = Some(ok);
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::GetProfile { profile },
                } => {
                    // Route by query id: the editor's request (`mc-agents-get`,
                    // from_disk) seeds the editor's on-disk view; every other
                    // GetProfile is the dashboard's active/running snapshot for
                    // the name chip. They carry different data now, so they must
                    // not cross-populate.
                    if id == "mc-agents-get" {
                        agents.write().profile = Some(profile);
                    } else {
                        let mut d = dashboard.write();
                        d.not_set_up = !profile.assistant_name_source.eq_ignore_ascii_case("toml");
                        d.assistant_name = Some(profile.assistant_name);
                    }
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::ListMemoryTopics { topics },
                    ..
                } => {
                    memory.write().topics = topics;
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::GetMemoryGraph { nodes, edges },
                    ..
                } => {
                    let mut m = memory.write();
                    m.graph_nodes = nodes;
                    m.graph_edges = edges;
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::GetMemoryTopicEntries { entries },
                    ..
                } => {
                    memory.write().topic_entries = entries;
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::SearchMemory { matches, fell_back_to_keyword },
                    ..
                } => {
                    let mut m = memory.write();
                    m.entries = matches;
                    m.fell_back = fell_back_to_keyword;
                    m.loaded = true;
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::MemoryConflicts { conflicts },
                    ..
                } => {
                    memory.write().checked(conflicts);
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::QueryError { message, .. },
                } if id.starts_with("mc-mem-") => {
                    memory.write().failed(&id, message);
                }
                DaemonEnvelope::MemoryConflictResolved { ok, removed, error, .. } => {
                    let done = if removed { "Done. The other one is forgotten." } else { "The other one was gone already." };
                    let asks = {
                        let mut m = memory.write();
                        m.decision(if ok { Ok(done) } else { Err(error.unwrap_or_else(|| "That didn't work.".to_string())) });
                        if ok { m.reload() } else { Vec::new() }
                    };
                    asks.into_iter().for_each(|q| ws.send(q));
                }
                DaemonEnvelope::MemoryConflictDismissed { ok, error, .. } => {
                    memory.write().decision(if ok {
                        Ok("Both are kept.")
                    } else {
                        Err(error.unwrap_or_else(|| "That didn't work.".to_string()))
                    });
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::ListWikiPages { pages },
                    ..
                } => {
                    wiki.write().pages = pages;
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::GetSkills { skills: sk, .. },
                    ..
                } => {
                    let mut s = skills.write();
                    s.skills = sk;
                    s.loaded = true;
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::GetMcpStatus { servers, .. },
                    ..
                } => {
                    mcp.write().on_status(servers);
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::McpServerCallStats { servers },
                    ..
                } => {
                    mcp.write().on_calls(servers);
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::GetMcpServerConfigs { servers },
                    ..
                } => {
                    mcp.write().on_configs(servers);
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::LoopStatus { state, armed, max_run_secs, max_run_tokens, .. },
                    ..
                } => {
                    let mut l = loop_ui.write();
                    l.state = state;
                    l.armed = armed;
                    l.max_run_secs = max_run_secs;
                    l.max_run_tokens = max_run_tokens;
                    l.loaded = true;
                }
                DaemonEnvelope::QueryResponse { payload: QueryResponsePayload::LoopBacklog { stories }, .. } => loop_ui.write().stories = stories,
                DaemonEnvelope::QueryResponse { payload: QueryResponsePayload::LoopProgressLog { notes }, .. } => loop_ui.write().notes = notes,
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::Board { snapshot },
                    ..
                } => {
                    board_ui.write().on_snapshot(snapshot);
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::QueryError { message, .. },
                } if id.starts_with("board-") => {
                    board_ui.write().missing = Some(message);
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::Secrets { secrets },
                    ..
                } => {
                    secrets_ui.write().on_list(secrets);
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::SecretAck,
                } => {
                    secrets_ui.write().on_ack(&id);
                    ws.send(secrets_view::list_query());
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::QueryError { message, .. },
                } if id.starts_with("secret-") => {
                    secrets_ui.write().on_error(message);
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::Notes { notebook },
                    ..
                } => {
                    field_notes_ui.write().on_notes(notebook);
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::NotesOpResult { result },
                } => {
                    field_notes_ui.write().on_op_result(&id, result);
                    ws.send(field_notes_view::list_query());
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::NotesImportDiff { added, changed, unchanged, new_targets },
                    ..
                } => {
                    field_notes_ui.write().on_diff(field_notes_view::ImportDiff { added, changed, unchanged, new_targets });
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::NotesExported { toml },
                    ..
                } => {
                    field_notes_ui.write().on_exported(toml);
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::QueryError { message, .. },
                } if id == "notes-list" => {
                    field_notes_ui.write().on_list_error(message);
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::QueryError { message, .. },
                } if id.starts_with("notes-") => {
                    field_notes_ui.write().on_error(message);
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::Playbooks { playbooks },
                } if id == "playbook-list" => {
                    playbooks_ui.write().on_list(playbooks);
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::PlaybookText { text },
                } => {
                    playbooks_ui.write().on_text(&id, text);
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::PlaybookReport { text, outcome },
                } => {
                    playbooks_ui.write().on_report(&id, text, outcome);
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::QueryError { message, .. },
                } if id == "playbook-list" => {
                    playbooks_ui.write().on_list_error(message);
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::QueryError { message, .. },
                } if id.starts_with("playbook-") => {
                    playbooks_ui.write().on_error(&id, message);
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::Reminders { reminders },
                    ..
                } => {
                    let mut r = reminders_ui.write();
                    r.reminders = reminders;
                    r.loaded = true;
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::McpServersApplied { servers, .. },
                    ..
                } => {
                    mcp.write().saved(servers);
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::McpServerTestResult { ok, tool_count, error },
                    ..
                } => {
                    mcp.write().on_try(ok, tool_count, error);
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::Gallery { available, images },
                    ..
                } => {
                    // Studio Gallery — recent ComfyUI generations.
                    let mut g = gallery.write();
                    g.available = available;
                    g.images = images;
                    g.loaded = true;
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::GetToolCatalog { tools: entries },
                    ..
                } => {
                    // Chapter Almanac — the Tools screen's registry snapshot.
                    let mut t = tools.write();
                    t.tools = entries;
                    t.loaded = true;
                }
                DaemonEnvelope::SkillForgotten { ok, removed, name, error, .. } => {
                    skills.write().forgotten(&name, if ok { Ok(removed) } else { Err(error.unwrap_or_else(|| "It couldn't be forgotten.".into())) });
                }
                DaemonEnvelope::SkillAuthored { ok, error, .. } => {
                    skills.write().taught(if ok { Ok(()) } else { Err(error.unwrap_or_else(|| "The skill couldn't be saved.".into())) });
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::GetWikiPage { page },
                    ..
                } => {
                    wiki.write().selected = page;
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::GetKnowledgeGraph { entities, edges },
                    ..
                } => {
                    let mut l = lattice.write();
                    l.entities = entities;
                    l.edges = edges;
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::GetSettings { settings: snap },
                    ..
                } => {
                    settings.write().snapshot = Some(snap);
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::Schedules { schedules },
                    ..
                } => {
                    dashboard.write().schedules = schedules;
                }
                // POLISH_WAVES.md sub-project 7 plan 3 — the editable
                // reflection-schedule list, mirroring the notify-target
                // list's own two handlers.
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::GetReflectionScheduleConfigs { schedules },
                    ..
                } => {
                    dashboard.write().reflection_schedules = schedules;
                }
                // `/classic` retirement — the self-learning digest. `proposals`
                // and `persona_selection` are intentionally dropped here: this
                // panel surfaces the digest only, matching the legacy pane's
                // own primary content.
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::LearningInsights { digest, .. },
                    ..
                } => {
                    dashboard.write().learning = Some(digest);
                }
                // Chapter Chime — schedule mutation acks. The list itself
                // refreshes via the GetSchedules chase the sender fired
                // right behind the mutation (the Documents write→read
                // bridge pattern) plus the 5 s poll.
                // Chapter Herald — notify targets + history feed the
                // Notifications screen and the header bell's badge.
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::GetNotifyTargets { targets },
                    ..
                } => {
                    notifications.write().targets = targets;
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::ListNotificationHistory { entries, total_len },
                    ..
                } => {
                    let mut n = notifications.write();
                    n.history = entries;
                    n.total_len = total_len;
                }
                // POLISH_WAVES.md sub-project 7 plan 2 — the editable
                // notify-target list feeding the Notifications screen's
                // "Configure targets" section, mirroring the MCP config
                // list's own two handlers.
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::GetNotifyTargetConfigs { targets },
                    ..
                } => {
                    notifications.write().configs = targets;
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::NotifyTargetsApplied { targets, .. },
                    ..
                } => {
                    notifications.write().configs = targets;
                    notify_config_ui.write().notice = Some((true, "Saved — restart the daemon to apply.".to_string()));
                }
                // POLISH_WAVES.md sub-project 7 plan 2 (Task 7) — the 4
                // channel-adapter configs feeding the "Channel adapters"
                // section. Get* (on screen mount) just seeds the panel
                // silently; *ConfigApplied (after a Save) also sets the
                // same restart-required notice the notify-target form uses
                // (final-review finding #3 — Save used to give zero
                // visible confirmation).
                DaemonEnvelope::QueryResponse { payload: QueryResponsePayload::GetEmailConfig { config }, .. } => {
                    notifications.write().email = Some(config);
                }
                DaemonEnvelope::QueryResponse { payload: QueryResponsePayload::EmailConfigApplied { config, .. }, .. } => {
                    notifications.write().email = Some(config);
                    notify_config_ui.write().notice = Some((true, "Saved — restart the daemon to apply.".to_string()));
                }
                DaemonEnvelope::QueryResponse { payload: QueryResponsePayload::GetTelegramConfig { config }, .. } => {
                    notifications.write().telegram = Some(config);
                }
                DaemonEnvelope::QueryResponse { payload: QueryResponsePayload::TelegramConfigApplied { config, .. }, .. } => {
                    notifications.write().telegram = Some(config);
                    notify_config_ui.write().notice = Some((true, "Saved — restart the daemon to apply.".to_string()));
                }
                DaemonEnvelope::QueryResponse { payload: QueryResponsePayload::GetDiscordConfig { config }, .. } => {
                    notifications.write().discord = Some(config);
                }
                DaemonEnvelope::QueryResponse { payload: QueryResponsePayload::DiscordConfigApplied { config, .. }, .. } => {
                    notifications.write().discord = Some(config);
                    notify_config_ui.write().notice = Some((true, "Saved — restart the daemon to apply.".to_string()));
                }
                DaemonEnvelope::QueryResponse { payload: QueryResponsePayload::GetSlackConfig { config }, .. } => {
                    notifications.write().slack = Some(config);
                }
                DaemonEnvelope::QueryResponse { payload: QueryResponsePayload::SlackConfigApplied { config, .. }, .. } => {
                    notifications.write().slack = Some(config);
                    notify_config_ui.write().notice = Some((true, "Saved — restart the daemon to apply.".to_string()));
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::SettingsApplied { settings: snap, .. },
                } => {
                    let mut s = settings.write();
                    s.snapshot = Some(snap);
                    s.saved(&id);
                }
                // POLISH_WAVES.md sub-project 7 plan 3 — the 3
                // Settings-coverage sections. Get* (on screen mount)
                // seeds the panel silently; *ConfigApplied (after a
                // Save) also sets the restart-required notice, matching
                // the channel-adapter cards' own convention.
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::GetMemoryProfileConfig { config },
                    ..
                } => {
                    settings.write().memory_profile = Some(config);
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::MemoryProfileConfigApplied { config, .. },
                } => {
                    let mut s = settings.write();
                    s.memory_profile = Some(config);
                    s.saved(&id);
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::GetEmbeddingConfig { config },
                    ..
                } => {
                    settings.write().embedding = Some(config);
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::EmbeddingConfigApplied { config, .. },
                } => {
                    let mut s = settings.write();
                    s.embedding = Some(config);
                    s.saved(&id);
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::GetProactiveConfig { config },
                    ..
                } => {
                    settings.write().proactive = Some(config);
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::ProactiveConfigApplied { config, .. },
                } => {
                    let mut s = settings.write();
                    s.proactive = Some(config);
                    s.saved(&id);
                }
                // Chapter Voice — the [voice] config + readiness.
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::GetVoiceSettings { settings: snap },
                    ..
                } => {
                    voice.write().on_settings(snap);
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::VoiceApplied { settings: snap, .. },
                    ..
                } => {
                    voice.write().on_saved(snap);
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::ProfileApplied { profile, restart_required },
                    ..
                } => {
                    agents.write().profile_saved(profile, restart_required);
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::GetEffectivePersona { persona },
                    ..
                } => {
                    agents.write().persona = Some(persona);
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::ListPersonaProposals { proposals, .. },
                    ..
                } => {
                    agents.write().proposals = proposals;
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::ListPersonaDeltas { entries, total_len },
                } => {
                    let next = character_view::on_history(&mut agents.write(), &id, entries, total_len);
                    if let Some(query) = next {
                        ws.send(query);
                    }
                }
                // Persona governance acks (live — the daemon has already
                // recomputed runtime state). Bump the refresh tick so the panel
                // re-queries proposals + deltas + the folded persona.
                DaemonEnvelope::PersonaProposalResolved { ok, success, error, .. } => {
                    let mut a = agents.write();
                    a.refresh_tick += 1;
                    a.notice = Some(if ok {
                        let approved = success.as_ref().is_some_and(|s| s.proposal_status.eq_ignore_ascii_case("approved"));
                        let mut said = if approved { "Approved. It holds from the next reply." } else { "Turned down." }.to_string();
                        if let Some(note) = success.and_then(|s| s.note) {
                            said.push_str(&format!(" Note: {note}."));
                        }
                        (true, said)
                    } else {
                        (false, error.unwrap_or_else(|| "resolve failed".to_string()))
                    });
                }
                DaemonEnvelope::PersonaRevertResolved { ok, error, .. } => {
                    let mut a = agents.write();
                    a.refresh_tick += 1;
                    a.notice = Some(if ok {
                        (true, "Taken back. It holds from the next reply.".to_string())
                    } else {
                        (false, error.unwrap_or_else(|| "revert failed".to_string()))
                    });
                }
                // X.3 — LLM seed draft arrived (or failed). The onboarding card
                // watches `seed_draft_resp` to clear its spinner + re-seed its
                // form from `seed_draft`.
                // Chapter Nonagon Templates — role-tailored roster draft
                // arrived (or failed). The Teams panel's effect watches
                // draft_resp to pick up drafted_roster into its local edit
                // state exactly once per response.
                DaemonEnvelope::TeamTemplateDrafted { draft, error, .. } => {
                    teams.write().written(draft.ok_or_else(|| error.unwrap_or_else(|| "The model couldn't write a team.".into())));
                }
                DaemonEnvelope::PersonaSeedDrafted { draft, error, .. } => {
                    agents.write().seed_written(draft.ok_or_else(|| error.unwrap_or_else(|| "The model couldn't write a character.".into())));
                }
                // GE.3 — LLM Profile draft arrived (or failed). The onboarding
                // flow's step 1 watches `profile_draft_resp` to clear its
                // spinner + fill its six fields from `profile_draft`.
                DaemonEnvelope::ProfileDrafted { draft, error, .. } => {
                    agents.write().profile_written(draft.ok_or_else(|| error.unwrap_or_else(|| "The model couldn't write a profile.".into())));
                }
                DaemonEnvelope::PersonaSeedResolved { ok, error, .. } => {
                    agents.write().seeded(if ok { Ok(()) } else { Err(error.unwrap_or_else(|| "It couldn't be given this character.".into())) });
                }
                // Route a Settings write/read failure to its panel (the query
                // ids are prefixed so other QueryErrors don't hijack the banner).
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::QueryError { message, .. },
                } if id.starts_with("mc-settings") => {
                    settings.write().failed(&id, message);
                }
                // Same routing for a Profile write/read failure on the Agents
                // screen (ids prefixed `mc-agents`).
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::QueryError { message, .. },
                } if id.starts_with("mc-agents") => {
                    agents.write().refused(message);
                }
                // And a [voice] write/read failure (ids prefixed `mc-voice`).
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::QueryError { message, .. },
                } if id.starts_with("mc-voice") => {
                    voice.write().failed(message);
                }
                // Chapter Roster (RO.3) — a team save/read failure (e.g. the
                // server-side `TeamConfig::validate` rejected the roster). Ids
                // are prefixed `mc-teams` so it lands on the Teams banner.
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::QueryError { message, .. },
                } if id.starts_with("mc-teams") => {
                    teams.write().refused(message);
                }
                // Chapter Lantern — an MCP server config save/delete failure
                // (e.g. `"stdio transport requires command"`). Ids are
                // prefixed `mc-mcp` (covers both `mc-mcp-set` and
                // `mc-mcp-delete`) so it lands on the MCP config banner.
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::QueryError { message, .. },
                } if id.starts_with("mc-mcp") => {
                    mcp.write().failed(&id, message);
                }
                // POLISH_WAVES.md sub-project 7 plan 2 — a notify-target
                // config save/delete failure. Ids are prefixed `mc-notify`
                // so it lands on the notify-target config banner (also
                // covers the pre-existing `mc-notify-targets`/`mc-notify-
                // history` poll ids, which are query-error-safe in
                // practice — same tradeoff `mc-mcp` already makes for
                // `mc-mcp-status`).
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::QueryError { message, .. },
                } if id.starts_with("mc-notify") => {
                    notify_config_ui.write().notice = Some((false, message));
                }
                // The reply stopped to ask whether it may use a less trusted
                // endpoint: `ConsentCard`.
                DaemonEnvelope::StreamEvent {
                    session_id: of,
                    event: StreamEventPayload::SharedConsentRequested { model, endpoint, why, estimated_tokens, can_allow_here },
                } if session.peek().as_deref() == Some(of.as_str()) => {
                    let info = ConsentInfo { model, endpoint, why, estimated_tokens, can_allow_here };
                    routing.write().consent = Some((info, ConsentState::Asking));
                    line.write().consent_asked = true;
                }
                // Routing visibility B4 — the router's state (the status
                // bar's "routing off", and the Models screen).
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::RoutingStatus(view),
                    ..
                } => {
                    routing.write().status = Some(view);
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::RoutingPinned { model },
                    ..
                } => {
                    let mut r = routing.write();
                    r.pin_notice = Some((
                        true,
                        match model {
                            Some(m) => format!("This conversation is pinned to {m}."),
                            None => "Routing picks the model again (Auto).".to_string(),
                        },
                    ));
                    r.pin_key += 1;
                    drop(r);
                    ws.send(routing_status_query(session.peek().clone()));
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::QueryError { message, .. },
                } if id == "routing-pin" => {
                    // A failed pin must not leave the select showing the
                    // choice the operator picked but that didn't take —
                    // bumping the key forces a fresh <select> bound to the
                    // still-accurate `selected` (the status never changed).
                    let mut r = routing.write();
                    r.pin_notice = Some((false, message));
                    r.pin_key += 1;
                }
                // The consent card's "Allow for this conversation".
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::SharedEscalationAllowed { .. },
                    ..
                } => {
                    routing.write().consent_now(ConsentState::Allowed);
                }
                DaemonEnvelope::QueryResponse {
                    payload: QueryResponsePayload::SharedEscalationNotEnabled,
                    ..
                } => {
                    routing.write().consent_now(ConsentState::Failed(
                        "Escalation to a less-trusted endpoint isn't configured on this daemon.".to_string(),
                    ));
                }
                DaemonEnvelope::QueryResponse {
                    id,
                    payload: QueryResponsePayload::QueryError { message, .. },
                } if id == "routing-allow-shared" => {
                    routing.write().consent_now(ConsentState::Failed(message));
                }
                DaemonEnvelope::ServerInfo { boot_id, instance } => {
                    let current = server_info();
                    // It has restarted, so it uses what was saved.
                    if current.boot_id.as_ref().is_some_and(|b| *b != boot_id) {
                        agents.write().restart_required = false;
                        teams.write().restart_required = false;
                        settings.write().restart_required = false;
                        mcp.write().restart_required = false;
                        forms.write().restart_required = false;
                    }
                    server_info.set(apply_server_info(&current, boot_id, instance));
                }
                _ => {}
            }
        }
        // Socket died: flip the banner on immediately and clear the chat
        // session — the ws bridge mints a fresh one on reconnect.
        connected.set(false);
        session.set(None);
        line.write().lost();
    }
}

/// Build the `ws[s]://<host>/ws` URL from the page's location.
fn ws_url() -> String {
    let location = web_sys::window().expect("window").location();
    let scheme = match location.protocol().as_deref() {
        Ok("https:") => "wss",
        _ => "ws",
    };
    let host = location.host().unwrap_or_else(|_| "127.0.0.1".to_string());
    format!("{scheme}://{host}/ws")
}

/// The `<option>` value standing for "unset" (no notify target, the
/// engine's default). Dioxus drops a `value: ""` attribute, and an option
/// without one reads back as its label — so an empty value can't be used.
/// `-` is never a target name or an engine id.
const UNSET_OPTION: &str = "-";

/// A stored setting as a `<select>` value: empty becomes [`UNSET_OPTION`].
fn select_value(stored: &str) -> String {
    if stored.is_empty() { UNSET_OPTION.to_string() } else { stored.to_string() }
}

/// A `<select>` value back as a stored setting: [`UNSET_OPTION`] is empty.
fn stored_value(selected: String) -> String {
    if selected == UNSET_OPTION { String::new() } else { selected }
}

#[cfg(test)]
mod select_tests {
    use super::{select_value, stored_value, UNSET_OPTION};

    #[test]
    fn an_unset_select_round_trips_through_the_sentinel() {
        // Dioxus drops `value: ""`, so an option's empty value reads back
        // as its label — "default (whisper-rs)" would be saved as the
        // engine name. The sentinel keeps "unset" unset.
        assert_eq!(select_value(""), UNSET_OPTION);
        assert_eq!(select_value("whisper-rs"), "whisper-rs");
        assert_eq!(stored_value(UNSET_OPTION.to_string()), "");
        assert_eq!(stored_value("kokoro".to_string()), "kokoro");
    }

}
