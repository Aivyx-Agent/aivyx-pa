//! The Record place: what was done, who is connected, and what was sent where.
//! Files are in `documents_view`.

use std::collections::BTreeMap;

use aivyx_desk::record;
use aivyx_ipc::protocol::{
    AuditEntrySummary, EmailConfigView, FrontendMessage, NotificationHistoryEntry, NotifyTargetConfigView,
    QueryPayload, SessionSummary,
};
use aivyx_ipc::team_mission::TeamMissionView;
use chrono::Local;
use dioxus::prelude::*;

use crate::sessions;
use crate::slip::{Pairs, Slip, Tone, by_day, clock, in_sentence};
use crate::{Dashboard, NotificationsState, NotifyConfigUi, Sender, SessionsState, rel_time};

// ---- the audit trail -----------------------------------------------------

/// How many entries are asked for at a time.
const PAGE: u64 = 50;

/// What the page has of the audit trail: the newest entries, and as far back
/// as was asked for, without a gap.
#[derive(Clone, Default, PartialEq)]
pub struct AuditState {
    entries: BTreeMap<u64, AuditEntrySummary>,
    total: u64,
    /// The newest entries were asked for and haven't come.
    opening: bool,
    /// Entries to ask for; the app sends it, as this has no connection.
    pub ask: Option<(u64, u32)>,
}

impl AuditState {
    /// The page opens, or looks again. How long the trail is by now shows only
    /// in the answer, so this asks from where the end was.
    pub fn open(&mut self) {
        self.opening = true;
        self.ask = Some((self.total.saturating_sub(PAGE), 2 * PAGE as u32));
    }

    pub fn earlier(&mut self) {
        let Some(first) = self.first().filter(|f| *f > 0) else { return };
        let from = first.saturating_sub(PAGE);
        self.ask = Some((from, (first - from) as u32));
    }

    pub fn came(&mut self, entries: Vec<AuditEntrySummary>, total: u64) {
        self.total = total;
        if self.opening {
            let last = entries.last().map(|e| e.seq + 1).unwrap_or_default();
            if last < total {
                // The trail had grown past what was asked for.
                self.ask = Some((total.saturating_sub(PAGE), 2 * PAGE as u32));
                return;
            }
            self.opening = false;
            let from = entries.first().map(|e| e.seq).unwrap_or_default();
            if self.entries.last_key_value().is_some_and(|(seq, _)| seq + 1 < from) {
                self.entries.clear();
            }
        }
        self.entries.extend(entries.into_iter().map(|e| (e.seq, e)));
    }

    fn first(&self) -> Option<u64> {
        self.entries.keys().next().copied()
    }
}

#[component]
pub fn AuditPanel() -> Element {
    let ws = use_context::<Sender>();
    let mut audit = use_context::<Signal<AuditState>>();
    let mut dashboard = use_context::<Signal<Dashboard>>();
    let mut open = use_signal(|| None::<u64>);
    let mut all = use_signal(|| false);
    use_hook(|| audit.write().open());

    let state = audit.read();
    let rows: Vec<_> = state.entries.values().rev().map(|e| (e.clone(), record::entry(e))).collect();
    let hidden = if all() { 0 } else { rows.iter().filter(|(_, s)| s.minor).count() };
    let shown = rows.into_iter().filter(|(_, s)| all() || !s.minor).map(|(e, s)| (e.appended_at_unix_ms, (e, s)));
    let days = by_day(shown, Local::now());
    let more = state.first().filter(|f| *f > 0);

    rsx! {
        div { class: "place",
            div { class: "place-head",
                match dashboard().chain_ok {
                    Some(true) => rsx! { p { "The record is intact: {state.total} entries, each sealed to the one before it." } },
                    Some(false) => rsx! { p { class: "trouble", "The record was altered after it was written." } },
                    None => rsx! { p { "Checking the record." } },
                }
                button {
                    class: "btn",
                    onclick: move |_| {
                        dashboard.write().chain_ok = None;
                        audit.write().open();
                        ws.send(FrontendMessage::Query { id: "mc-verify".to_string(), payload: QueryPayload::VerifyAuditChain });
                    },
                    "Check again"
                }
                button {
                    class: "btn",
                    "aria-pressed": if all() { "true" } else { "false" },
                    onclick: move |_| all.toggle(),
                    if all() { "Hide the bookkeeping" } else { "Show everything" }
                }
            }
            if hidden > 0 {
                p { class: "place-note", if hidden == 1 { "1 bookkeeping entry isn't shown, " } else { "{hidden} bookkeeping entries aren't shown, " }
                    "such as tokens counted or a reply starting." }
            }
            for (day, rows) in days {
                h2 { class: "place-day", key: "{day}", "{day}" }
                ol { class: "strips", key: "{day} strips", "aria-label": "{day}",
                    for (e, s) in rows {
                        Slip {
                            key: "{e.seq}",
                            when: clock(e.appended_at_unix_ms),
                            kind: s.kind.word().to_string(),
                            title: s.title,
                            amount: s.amount,
                            status: if s.failed && s.status.is_empty() { "failed".to_string() } else { s.status },
                            tone: if s.failed { Tone::Failed } else { Tone::Done },
                            open: open() == Some(e.seq),
                            press: { let seq = e.seq; move |_| open.set((open() != Some(seq)).then_some(seq)) },
                            if open() == Some(e.seq) {
                                Pairs { pairs: record::details(&e) }
                            }
                        }
                    }
                }
            }
            if let Some(first) = more {
                button { class: "btn", onclick: move |_| audit.write().earlier(), "Show earlier ({first} more)" }
            } else if state.total == 0 && !state.opening {
                p { class: "place-note", "Nothing is on record yet." }
            }
        }
    }
}

// ---- who is connected ----------------------------------------------------

#[component]
pub fn SessionsPanel() -> Element {
    let ws = use_context::<Sender>();
    let sessions = use_context::<Signal<SessionsState>>();
    // This tab's own session (set from `SessionStarted`).
    let own_session = use_context::<Signal<Option<String>>>();
    let mut open = use_signal(|| None::<String>);
    let mut idle_shown = use_signal(|| false);
    use_future(move || async move {
        ws.send(FrontendMessage::Query { id: "sessions-page".to_string(), payload: QueryPayload::ListSessions });
    });

    let own = own_session();
    let (recent, idle) = sessions::split_idle(&sessions().sessions, js_sys::Date::now() as u64, own.as_deref());
    let quiet = idle.len();
    let mut rows = recent;
    if idle_shown() {
        rows.extend(idle);
    }
    rsx! {
        div { class: "place",
            div { class: "place-head",
                p { "Every Studio tab, terminal and chat app that is connected to your assistant now." }
            }
            ol { class: "strips", "aria-label": "Connected now",
                for s in rows {
                    SessionStrip {
                        key: "{s.session_id}",
                        own: own.as_deref() == Some(s.session_id.as_str()),
                        open: open().as_deref() == Some(s.session_id.as_str()),
                        press: {
                            let id = s.session_id.clone();
                            move |_| open.set((open().as_deref() != Some(id.as_str())).then(|| id.clone()))
                        },
                        entry: s.clone(),
                    }
                }
                if quiet > 0 {
                    Slip {
                        kind: "quiet",
                        title: format!("{quiet} without a message for 30 minutes or more"),
                        status: if idle_shown() { "hide them" } else { "show them" },
                        tone: Tone::Folded,
                        press: move |_| idle_shown.toggle(),
                    }
                }
            }
        }
    }
}

#[component]
fn SessionStrip(entry: SessionSummary, own: bool, open: bool, press: EventHandler<()>) -> Element {
    let trust = sessions::trust_label(&format!("{:?}", entry.trust_tier));
    let client = sessions::client_label(entry.frontend, entry.channel).to_string();
    let quiet = entry.last_active_at_ms <= entry.created_at_ms;
    let last = if quiet { "no message yet".to_string() } else { format!("last message {}", rel_time(entry.last_active_at_ms)) };
    rsx! {
        Slip {
            when: clock(entry.created_at_ms),
            kind: "open",
            title: if own { format!("{client}, this tab") } else { client },
            amount: trust.clone(),
            status: last.clone(),
            tone: Tone::There,
            open,
            press,
            Pairs { pairs: vec![
                ("connected".to_string(), rel_time(entry.created_at_ms)),
                ("activity".to_string(), last),
                ("trust".to_string(), trust),
                ("session".to_string(), entry.session_id.clone()),
            ] }
        }
    }
}

// ---- what was sent, and where to -----------------------------------------

/// Which strip of the notifications page is open.
#[derive(Clone, PartialEq)]
enum Opened {
    Sent(u64),
    Target(String),
    NewTarget,
    Channel(&'static str),
}

/// What a notification was about: a mission by its goal, a routine by its name.
fn about(e: &NotificationHistoryEntry, missions: &[TeamMissionView]) -> (&'static str, String) {
    match e.trigger_kind.as_str() {
        "Mission" => {
            let goal = missions.iter().find(|m| m.id == e.trigger_id).map(|m| m.goal.clone());
            ("mission", goal.unwrap_or_else(|| "A mission".into()))
        }
        "Loop" => ("loop", "Work from the backlog".into()),
        "Cron" => ("routine", e.trigger_id.clone()),
        "Webhook" => ("webhook", e.trigger_id.clone()),
        "FileWatch" => ("file", e.trigger_id.clone()),
        "Reflection" => ("reflect", "Looking back".into()),
        _ => ("other", e.trigger_id.clone()),
    }
}

fn kind_name(kind: &str) -> &'static str {
    match kind {
        "telegram" => "telegram",
        "webhook" => "webhook",
        "email" => "email",
        _ => "studio",
    }
}

#[component]
pub fn NotificationsPanel() -> Element {
    let ws = use_context::<Sender>();
    let notifications = use_context::<Signal<NotificationsState>>();
    let missions = use_context::<Signal<Vec<TeamMissionView>>>();
    let notify_config_ui = use_context::<Signal<NotifyConfigUi>>();
    let mut open = use_signal(|| None::<Opened>);
    use_future(move || async move {
        ws.send(FrontendMessage::Query { id: "mc-notify-targets".to_string(), payload: QueryPayload::GetNotifyTargets });
        ws.send(notify_target_configs_query());
        ws.send(get_email_config_query());
        ws.send(get_telegram_config_query());
        ws.send(get_discord_config_query());
        ws.send(get_slack_config_query());
    });
    let mut toggle = move |what: Opened| {
        let was = open.peek().as_ref() == Some(&what);
        open.set((!was).then_some(what));
    };
    let is = |what: &Opened| open.read().as_ref() == Some(what);

    let state = notifications.read();
    let days = by_day(state.history.iter().rev().map(|e| (e.dispatched_at_unix_ms, e.clone())), Local::now());
    // The daemon's own, which nobody set up and nobody can change.
    let built_in: Vec<_> = state.targets.iter().filter(|t| !state.configs.iter().any(|c| c.name == t.name)).cloned().collect();
    let set_up = |set: bool| if set { "set up" } else { "not set up" };

    rsx! {
        div { class: "place",
            if let Some((ok, text)) = notify_config_ui().notice {
                p { class: if ok { "notice ok" } else { "notice err" }, role: "status", "{text}" }
            }
            h2 { class: "place-day", "Where it can reach you" }
            p { class: "place-note", "A mission or routine that names no place uses the default one. Changes here count from the next restart." }
            ol { class: "strips", "aria-label": "Where it can reach you",
                for t in built_in {
                    Slip {
                        key: "{t.name}",
                        kind: kind_name(&t.kind),
                        title: t.name.clone(),
                        status: if t.is_default { "default" } else { "on" },
                        tone: Tone::There,
                        open: is(&Opened::Target(t.name.clone())),
                        press: { let name = t.name.clone(); move |_| toggle(Opened::Target(name.clone())) },
                        div { class: "page", div { class: "page-main", p { "Notifications show in this Studio while a tab is open. It is always there." } } }
                    }
                }
                for c in state.configs.clone() {
                    Slip {
                        key: "{c.name}",
                        kind: kind_name(&c.kind),
                        title: c.name.clone(),
                        status: match (c.enabled, c.is_default) { (false, _) => "off", (_, true) => "default", _ => "on" },
                        tone: Tone::There,
                        open: is(&Opened::Target(c.name.clone())),
                        press: { let name = c.name.clone(); move |_| toggle(Opened::Target(name.clone())) },
                        div { class: "page",
                            NotifyTargetForm {
                                // Fresh boxes for each place, and after a save.
                                key: "{c:?}",
                                initial: Some(c.clone()),
                                on_save: move |entry| { ws.send(set_notify_target_query(entry)); open.set(None); },
                                on_delete: { let name = c.name.clone(); move |_| { ws.send(delete_notify_target_query(name.clone())); open.set(None); } },
                            }
                        }
                    }
                }
                Slip {
                    kind: "new",
                    title: "Add a place",
                    tone: Tone::Folded,
                    open: is(&Opened::NewTarget),
                    press: move |_| toggle(Opened::NewTarget),
                    div { class: "page",
                        NotifyTargetForm {
                            initial: None,
                            taken: state.configs.iter().map(|c| c.name.clone()).chain(state.targets.iter().map(|t| t.name.clone())).collect::<Vec<_>>(),
                            on_save: move |entry| { ws.send(set_notify_target_query(entry)); open.set(None); },
                            on_delete: move |_| {},
                        }
                    }
                }
            }
            h2 { class: "place-day", "Accounts it sends from" }
            ol { class: "strips", "aria-label": "Accounts it sends from",
                if let Some(email) = state.email.clone() {
                    Slip {
                        kind: "email", title: "Email", status: set_up(email.host.is_some()), tone: Tone::There,
                        open: is(&Opened::Channel("email")), press: move |_| toggle(Opened::Channel("email")),
                        div { class: "page", EmailAdapterCard { key: "{email:?}", email } }
                    }
                }
                if let Some(t) = state.telegram.clone() {
                    Slip {
                        kind: "chat", title: "Telegram", status: set_up(t.token.configured), tone: Tone::There,
                        open: is(&Opened::Channel("telegram")), press: move |_| toggle(Opened::Channel("telegram")),
                        div { class: "page",
                            TokenForm {
                                tokens: vec![("Bot token", t.token.configured)],
                                on_save: move |v: Vec<Option<String>>| ws.send(set_telegram_config_query(v[0].clone(), None)),
                            }
                        }
                    }
                }
                if let Some(d) = state.discord.clone() {
                    Slip {
                        kind: "chat", title: "Discord", status: set_up(d.token.configured), tone: Tone::There,
                        open: is(&Opened::Channel("discord")), press: move |_| toggle(Opened::Channel("discord")),
                        div { class: "page",
                            TokenForm {
                                tokens: vec![("Bot token", d.token.configured)],
                                on_save: move |v: Vec<Option<String>>| ws.send(set_discord_config_query(v[0].clone(), None)),
                            }
                        }
                    }
                }
                if let Some(s) = state.slack.clone() {
                    Slip {
                        kind: "chat", title: "Slack", status: set_up(s.bot_token.configured && s.app_token.configured), tone: Tone::There,
                        open: is(&Opened::Channel("slack")), press: move |_| toggle(Opened::Channel("slack")),
                        div { class: "page",
                            TokenForm {
                                tokens: vec![("Bot token", s.bot_token.configured), ("App token", s.app_token.configured)],
                                on_save: move |v: Vec<Option<String>>| ws.send(set_slack_config_query(v[0].clone(), v[1].clone(), None)),
                            }
                        }
                    }
                }
            }
            if days.is_empty() {
                h2 { class: "place-day", "Sent" }
                p { class: "place-note", "Nothing was sent yet." }
            }
            for (day, rows) in days {
                h2 { class: "place-day", key: "{day}", "Sent {in_sentence(&day)}" }
                ol { class: "strips", key: "{day} strips", "aria-label": "Sent {day}",
                    for e in rows {
                        SentStrip {
                            key: "{e.seq}",
                            open: is(&Opened::Sent(e.seq)),
                            press: { let seq = e.seq; move |_| toggle(Opened::Sent(seq)) },
                            about: about(&e, &missions.read()),
                            entry: e.clone(),
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn SentStrip(entry: NotificationHistoryEntry, about: (&'static str, String), open: bool, press: EventHandler<()>) -> Element {
    let failed = entry.outcome_kind == "failed";
    let status = match entry.outcome_kind.as_str() {
        "delivered" => "sent",
        "failed" => "not sent",
        "skipped_empty_response" => "nothing to send",
        _ => "skipped",
    };
    let mut pairs = vec![("to".to_string(), entry.target_name.clone()), ("about".to_string(), about.1.clone())];
    if !entry.outcome_detail.is_empty() {
        pairs.push(("why".to_string(), entry.outcome_detail.clone()));
    }
    pairs.push(("from".to_string(), format!("{} {}", entry.trigger_kind, entry.trigger_id)));
    rsx! {
        Slip {
            when: clock(entry.dispatched_at_unix_ms),
            kind: about.0,
            title: about.1,
            amount: "to {entry.target_name}",
            status,
            tone: if failed { Tone::Failed } else { Tone::Done },
            open,
            press,
            Pairs { pairs }
        }
    }
}

/// A box for something secret: it says whether there is one, never what it is,
/// and left empty it changes nothing.
#[component]
fn SecretField(name: String, set: bool, value: Signal<String>) -> Element {
    let mut value = value;
    rsx! {
        div { class: "field-row",
            label { "{name}" }
            input {
                class: "input", r#type: "password", "aria-label": "{name}", autocomplete: "off",
                placeholder: if set { "There is one. Write here to replace it." } else { "Not set" },
                value: "{value}", oninput: move |e| value.set(e.value()),
            }
        }
    }
}

/// A chat app's tokens.
#[component]
fn TokenForm(tokens: Vec<(&'static str, bool)>, on_save: EventHandler<Vec<Option<String>>>) -> Element {
    let (first, second) = (use_signal(String::new), use_signal(String::new));
    let boxes = [first, second];
    let count = tokens.len();
    rsx! {
        div { class: "page-main form",
            for (i, (name, set)) in tokens.into_iter().enumerate() {
                SecretField { key: "{name}", name, set, value: boxes[i] }
            }
            div { class: "answers",
                button {
                    class: "answer first", disabled: boxes[..count].iter().all(|b| b().trim().is_empty()),
                    onclick: move |_| {
                        let written = |b: &Signal<String>| Some(b.peek().trim().to_string()).filter(|t| !t.is_empty());
                        on_save.call(boxes[..count].iter().map(written).collect());
                        for mut b in boxes {
                            b.set(String::new());
                        }
                    },
                    "Save"
                }
            }
        }
    }
}

pub fn notify_target_configs_query() -> FrontendMessage {
    FrontendMessage::Query {
        id: "mc-notify-configs".to_string(),
        payload: QueryPayload::GetNotifyTargetConfigs,
    }
}

fn set_notify_target_query(target: NotifyTargetConfigView) -> FrontendMessage {
    FrontendMessage::Query {
        id: "mc-notify-set".to_string(),
        payload: QueryPayload::SetNotifyTarget {
            name: target.name,
            kind: target.kind,
            chat_id: target.chat_id,
            url: target.url,
            to: target.to,
            enabled: target.enabled,
            is_default: target.is_default,
            retry_count: target.retry_count,
            retry_backoff_ms_start: target.retry_backoff_ms_start,
            rate_limit_max: target.rate_limit_max,
            rate_limit_window_secs: target.rate_limit_window_secs,
        },
    }
}

fn delete_notify_target_query(name: String) -> FrontendMessage {
    FrontendMessage::Query {
        id: "mc-notify-delete".to_string(),
        payload: QueryPayload::DeleteNotifyTarget { name },
    }
}

/// The channels' settings. All share the `mc-notify-channels` id, so a refused
/// save lands on this screen's notice.
fn get_email_config_query() -> FrontendMessage {
    FrontendMessage::Query { id: "mc-notify-channels".to_string(), payload: QueryPayload::GetEmailConfig }
}
fn set_email_config_query(
    host: Option<String>,
    port: Option<u16>,
    tls_mode: Option<String>,
    username: Option<String>,
    password: Option<String>,
    from: Option<String>,
) -> FrontendMessage {
    FrontendMessage::Query {
        id: "mc-notify-channels".to_string(),
        payload: QueryPayload::SetEmailConfig { host, port, tls_mode, username, password: password.map(Into::into), from },
    }
}
fn get_telegram_config_query() -> FrontendMessage {
    FrontendMessage::Query { id: "mc-notify-channels".to_string(), payload: QueryPayload::GetTelegramConfig }
}
fn set_telegram_config_query(token: Option<String>, chat_id: Option<i64>) -> FrontendMessage {
    FrontendMessage::Query {
        id: "mc-notify-channels".to_string(),
        payload: QueryPayload::SetTelegramConfig {
            token: token.map(Into::into),
            chat_id,
            team_run_channel: None,
            team_trigger_rate_limit: None,
            team_command_allowed_senders: None,
        },
    }
}
fn get_discord_config_query() -> FrontendMessage {
    FrontendMessage::Query { id: "mc-notify-channels".to_string(), payload: QueryPayload::GetDiscordConfig }
}
fn set_discord_config_query(token: Option<String>, application_id: Option<u64>) -> FrontendMessage {
    FrontendMessage::Query {
        id: "mc-notify-channels".to_string(),
        payload: QueryPayload::SetDiscordConfig {
            token: token.map(Into::into),
            application_id,
            team_run_channel: None,
            team_trigger_rate_limit: None,
            team_command_allowed_senders: None,
        },
    }
}
fn get_slack_config_query() -> FrontendMessage {
    FrontendMessage::Query { id: "mc-notify-channels".to_string(), payload: QueryPayload::GetSlackConfig }
}
fn set_slack_config_query(bot_token: Option<String>, app_token: Option<String>, team_id: Option<String>) -> FrontendMessage {
    FrontendMessage::Query {
        id: "mc-notify-channels".to_string(),
        payload: QueryPayload::SetSlackConfig {
            bot_token: bot_token.map(Into::into),
            app_token: app_token.map(Into::into),
            team_id,
            team_run_channel: None,
            team_trigger_rate_limit: None,
            team_command_allowed_senders: None,
        },
    }
}

/// Why a new place can't be saved under `name`. Saving under a name that is
/// taken would replace that place.
fn name_problem(name: &str, taken: &[String]) -> Option<&'static str> {
    let name = name.trim();
    if name.is_empty() {
        Some("Give it a name.")
    } else if taken.iter().any(|t| t == name) {
        Some("There is already a place with this name. Open that one to change it.")
    } else {
        None
    }
}

#[component]
fn NotifyTargetForm(
    initial: Option<NotifyTargetConfigView>,
    /// The names a new place can't have.
    #[props(default)]
    taken: Vec<String>,
    on_save: EventHandler<NotifyTargetConfigView>,
    on_delete: EventHandler<()>,
) -> Element {
    let seed = initial.clone().unwrap_or(NotifyTargetConfigView {
        name: String::new(),
        kind: "telegram".to_string(),
        chat_id: None,
        url: None,
        to: None,
        enabled: true,
        is_default: false,
        retry_count: 0,
        retry_backoff_ms_start: 500,
        rate_limit_max: None,
        rate_limit_window_secs: None,
    });
    let editing_existing = initial.is_some();
    let mut sure = use_signal(|| false);
    let mut name = use_signal(|| seed.name.clone());
    let mut kind = use_signal(|| seed.kind.clone());
    let mut chat_id = use_signal(|| seed.chat_id.clone().unwrap_or_default());
    let mut url = use_signal(|| seed.url.clone().unwrap_or_default());
    let mut to = use_signal(|| seed.to.clone().unwrap_or_default());
    let mut enabled = use_signal(|| seed.enabled);
    let mut is_default = use_signal(|| seed.is_default);
    let problem = (!editing_existing).then(|| name_problem(&name(), &taken)).flatten();

    rsx! {
        div { class: "page-main form",
            div { class: "field-row",
                label { "Name" }
                input { class: "input", value: "{name}", disabled: editing_existing, oninput: move |e| name.set(e.value()) }
            }
            if let Some(why) = problem.filter(|_| !name().is_empty()) {
                p { class: "warning", role: "status", "{why}" }
            }
            div { class: "field-row",
                label { "Kind" }
                select { class: "input", value: "{kind}", onchange: move |e| kind.set(e.value()),
                    option { value: "telegram", "Telegram" }
                    option { value: "webhook", "Webhook" }
                    option { value: "email", "Email" }
                    option { value: "web-ui", "This Studio" }
                }
            }
            if kind() == "telegram" {
                div { class: "field-row",
                    label { "Chat ID" }
                    input { class: "input", value: "{chat_id}", oninput: move |e| chat_id.set(e.value()) }
                }
            } else if kind() == "webhook" {
                div { class: "field-row",
                    label { "URL" }
                    input { class: "input", value: "{url}", oninput: move |e| url.set(e.value()) }
                }
            } else if kind() == "email" {
                div { class: "field-row",
                    label { "To" }
                    input { class: "input", value: "{to}", oninput: move |e| to.set(e.value()) }
                }
            }
            div { class: "field-row",
                label { "On" }
                input { r#type: "checkbox", checked: enabled(), onchange: move |e| enabled.set(e.checked()) }
            }
            div { class: "field-row",
                label { "Used by default" }
                input { r#type: "checkbox", checked: is_default(), onchange: move |e| is_default.set(e.checked()) }
            }
            div { class: "answers",
                button {
                    class: "answer first", disabled: problem.is_some(),
                    onclick: move |_| {
                        let k = kind();
                        let entry = NotifyTargetConfigView {
                            name: name().trim().to_string(),
                            kind: k.clone(),
                            chat_id: if k == "telegram" && !chat_id().trim().is_empty() { Some(chat_id().trim().to_string()) } else { None },
                            url: if k == "webhook" && !url().trim().is_empty() { Some(url().trim().to_string()) } else { None },
                            to: if k == "email" && !to().trim().is_empty() { Some(to().trim().to_string()) } else { None },
                            enabled: enabled(),
                            is_default: is_default(),
                            retry_count: seed.retry_count,
                            retry_backoff_ms_start: seed.retry_backoff_ms_start,
                            rate_limit_max: seed.rate_limit_max,
                            rate_limit_window_secs: seed.rate_limit_window_secs,
                        };
                        on_save.call(entry);
                    },
                    "Save"
                }
                if editing_existing {
                    button {
                        class: "answer",
                        onclick: move |_| if sure() { on_delete.call(()) } else { sure.set(true) },
                        if sure() { "Yes, remove it" } else { "Remove" }
                    }
                }
            }
        }
    }
}

/// Keyed on the settings themselves where it is used, so that fresh ones from the
/// daemon refill the boxes. A blank password means "keep the one there is".
#[component]
fn EmailAdapterCard(email: EmailConfigView) -> Element {
    let ws = use_context::<Sender>();
    let mut notify_config_ui = use_context::<Signal<NotifyConfigUi>>();
    let mut host = use_signal(|| email.host.clone().unwrap_or_default());
    let mut port = use_signal(|| email.port.map(|p| p.to_string()).unwrap_or_default());
    let mut username = use_signal(|| email.username.clone().unwrap_or_default());
    let mut from = use_signal(|| email.from.clone().unwrap_or_default());
    let password = use_signal(String::new);

    rsx! {
        div { class: "page-main form",
            div { class: "field-row",
                label { "Host" }
                input { class: "input", value: "{host}", oninput: move |e| host.set(e.value()) }
            }
            div { class: "field-row",
                label { "Port" }
                input { class: "input", value: "{port}", oninput: move |e| port.set(e.value()) }
            }
            div { class: "field-row",
                label { "Username" }
                input { class: "input", value: "{username}", oninput: move |e| username.set(e.value()) }
            }
            div { class: "field-row",
                label { "From" }
                input { class: "input", value: "{from}", oninput: move |e| from.set(e.value()) }
            }
            SecretField { name: "Password", set: email.password.configured, value: password }
            div { class: "answers",
                button {
                    class: "answer first",
                    onclick: move |_| {
                        let h = host();
                        let p = port().trim().to_string();
                        let u = username();
                        let f = from();
                        let pw = password();
                        // final-review finding #4: `.parse::<u16>().ok()` turns
                        // an unparseable or out-of-range port (e.g. "5877x",
                        // "99999") into `None`, which the write path reads as
                        // "don't touch this field" — Save then reports success
                        // while the port the operator actually typed was
                        // silently dropped. A non-empty field that fails to
                        // parse is refused client-side, before the query is
                        // even sent, rather than being treated as "unchanged".
                        let port_value = if p.is_empty() {
                            None
                        } else {
                            match p.parse::<u16>() {
                                Ok(n) => Some(n),
                                Err(_) => {
                                    notify_config_ui.write().notice = Some((
                                        false,
                                        format!(
                                            "Port {p:?} is not a valid port number (expected 1-65535) — nothing was saved."
                                        ),
                                    ));
                                    return;
                                }
                            }
                        };
                        ws.send(set_email_config_query(
                            if h.trim().is_empty() { None } else { Some(h.trim().to_string()) },
                            port_value,
                            None,
                            if u.trim().is_empty() { None } else { Some(u.trim().to_string()) },
                            if pw.trim().is_empty() { None } else { Some(pw.trim().to_string()) },
                            if f.trim().is_empty() { None } else { Some(f.trim().to_string()) },
                        ));
                        let mut password = password;
                        password.set(String::new());
                    },
                    "Save"
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entries(range: std::ops::Range<u64>) -> Vec<AuditEntrySummary> {
        range
            .map(|seq| AuditEntrySummary {
                seq,
                appended_at_unix_ms: 0,
                event_type: "TurnEnded".into(),
                event: serde_json::json!({}),
                mac_hex: String::new(),
            })
            .collect()
    }

    fn held(a: &AuditState) -> Vec<u64> {
        a.entries.keys().copied().collect()
    }

    #[test]
    fn the_first_look_finds_the_end_of_a_long_trail() {
        let mut a = AuditState::default();
        a.open();
        assert_eq!(a.ask.take(), Some((0, 100)));
        a.came(entries(0..100), 1_000);
        assert!(a.entries.is_empty(), "the oldest entries aren't what was asked for");
        assert_eq!(a.ask.take(), Some((950, 100)));
        // It grew while the answer was under way.
        a.came(entries(950..1_003), 1_003);
        assert_eq!(a.ask, None);
        assert_eq!(held(&a), (950..1_003).collect::<Vec<_>>());
    }

    #[test]
    fn earlier_entries_join_on_without_a_gap_until_there_are_none() {
        let mut a = AuditState::default();
        a.open();
        a.came(entries(0..60), 60);
        a.entries.retain(|seq, _| *seq >= 30);
        a.earlier();
        assert_eq!(a.ask.take(), Some((0, 30)));
        // More was recorded meanwhile; that doesn't start it over.
        a.came(entries(0..30), 75);
        assert_eq!(held(&a), (0..60).collect::<Vec<_>>());
        a.earlier();
        assert_eq!(a.ask, None);
    }

    #[test]
    fn looking_again_keeps_what_joins_on_and_drops_what_does_not() {
        let mut a = AuditState::default();
        a.open();
        a.came(entries(0..60), 60);
        a.open();
        assert_eq!(a.ask.take(), Some((10, 100)));
        a.came(entries(10..70), 70);
        assert_eq!(held(&a), (0..70).collect::<Vec<_>>());
        a.open();
        a.came(entries(20..120), 500);
        a.came(entries(450..500), 500);
        assert_eq!(held(&a), (450..500).collect::<Vec<_>>(), "no gap that looks like nothing happened");
    }

    #[test]
    fn a_new_place_needs_a_name_nobody_has() {
        let taken = ["phone".to_string(), "studio".to_string()];
        assert_eq!(name_problem("tablet", &taken), None);
        assert_eq!(name_problem(" phone ", &taken), Some("There is already a place with this name. Open that one to change it."));
        assert_eq!(name_problem("  ", &taken), Some("Give it a name."));
    }

    #[test]
    fn a_notification_is_named_after_what_it_was_about() {
        let e = NotificationHistoryEntry {
            seq: 1,
            dispatched_at_unix_ms: 0,
            session_id: String::new(),
            trigger_kind: "Cron".into(),
            trigger_id: "morning-summary".into(),
            target_name: "studio".into(),
            outcome_kind: "delivered".into(),
            outcome_detail: String::new(),
        };
        assert_eq!(about(&e, &[]), ("routine", "morning-summary".to_string()));
        let gone = NotificationHistoryEntry { trigger_kind: "Mission".into(), ..e };
        assert_eq!(about(&gone, &[]), ("mission", "A mission".to_string()));
    }
}
