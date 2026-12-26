//! The team: its lead and specialists, as strips. Changes are made to a copy
//! that stays until it is saved or put back, also over a look at another page.
//! The daemon checks a team again when it is saved, and uses it once restarted.

use std::collections::HashSet;

use aivyx_ipc::protocol::{FrontendMessage, QueryPayload};
use aivyx_ipc::{TeamConfig, TeamMember, TrustTier};
use aivyx_line::visible;
use dioxus::prelude::*;

use crate::slip::{Slip, Tone};
use crate::{Sender, get_team_roster_query, team_display_name, team_name_from_display, trust_from_label, trust_label};

/// Specialists beside the lead.
const MOST_SPECIALISTS: usize = 8;

/// What the lead may do. A specialist can't be given more.
fn lead_scopes(team: &TeamConfig) -> HashSet<String> {
    team.members.iter().find(|m| m.name == team.lead).map(|m| m.capability_scopes.iter().cloned().collect()).unwrap_or_default()
}

#[derive(Clone, Default, PartialEq)]
pub struct TeamsState {
    /// The team in the file.
    pub roster: Option<TeamConfig>,
    /// The team with changes that aren't saved.
    draft: Option<TeamConfig>,
    /// Goes up when the forms must read the team again.
    version: u32,
    pub notice: Option<(bool, String)>,
    /// A new team was saved, and is used once the daemon restarts.
    pub restart_required: bool,
    /// The model is writing a team.
    drafting: bool,
    saving: bool,
}

impl TeamsState {
    pub fn saved(&mut self, team: TeamConfig, restart_required: bool) {
        self.roster = Some(team);
        self.draft = None;
        self.version += 1;
        self.saving = false;
        self.restart_required |= restart_required;
        self.notice = None;
    }

    /// A team the model wrote. It is a change like any other until it is saved.
    pub fn written(&mut self, result: Result<TeamConfig, String>) {
        self.drafting = false;
        self.notice = Some(match result {
            Ok(team) => {
                self.draft = Some(team);
                self.version += 1;
                (true, "Here is a team for you. Read it, change what you like, and save it.".into())
            }
            Err(why) => (false, why),
        });
    }

    pub fn refused(&mut self, why: String) {
        self.saving = false;
        self.notice = Some((false, why));
    }

    /// The daemon is new or back: what it was sent before, it won't answer.
    pub fn connected(&mut self) {
        self.saving = false;
        self.drafting = false;
    }

    fn team(&self) -> Option<&TeamConfig> {
        self.draft.as_ref().or(self.roster.as_ref())
    }

    fn change(&mut self, with: impl FnOnce(&mut TeamConfig)) {
        let Some(mut team) = self.team().cloned() else { return };
        with(&mut team);
        self.draft = Some(team).filter(|t| Some(t) != self.roster.as_ref());
    }

    fn put_back(&mut self) {
        self.draft = None;
        self.version += 1;
        self.notice = None;
    }

    /// Whether a member is in the file as it is here.
    fn is_saved(&self, m: &TeamMember) -> bool {
        self.roster.as_ref().is_some_and(|t| t.members.contains(m))
    }
}

/// The lead stays the lead under another name.
fn rename(team: &mut TeamConfig, i: usize, name: String) {
    // Not when another member has that name: this one is only passing it.
    let others = team.members.iter().enumerate().any(|(j, m)| j != i && m.name == team.lead);
    if team.members[i].name == team.lead && !others {
        team.lead = name.clone();
    }
    team.members[i].name = name;
}

fn new_member(team: &TeamConfig) -> TeamMember {
    let taken: HashSet<&str> = team.members.iter().map(|m| m.name.as_str()).collect();
    let name = (1..).map(|n| format!("specialist-{n}")).find(|n| !taken.contains(n.as_str())).unwrap_or_default();
    TeamMember {
        name,
        role: "Specialist".into(),
        soul: String::new(),
        tool_allowlist: vec!["team.message".into()],
        capability_scopes: Vec::new(),
        trust_ceiling: TrustTier::SemiTrusted,
        model: None,
        base_url: None,
    }
}

/// What a specialist asks for and won't get, as its lead doesn't have it.
fn out_of_reach(m: &TeamMember, team: &TeamConfig) -> Vec<String> {
    let has = lead_scopes(team);
    m.capability_scopes.iter().filter(|s| m.name != team.lead && !has.contains(*s)).cloned().collect()
}

/// Its job, unless the strip says it already.
fn job(m: &TeamMember, lead: bool) -> String {
    let said = m.role.eq_ignore_ascii_case(&m.name) || lead && m.role.eq_ignore_ascii_case("lead");
    if said { String::new() } else { m.role.clone() }
}

/// Why the daemon wouldn't take this team.
fn problem(team: &TeamConfig) -> Option<String> {
    let bad = |name: &str| name.is_empty() || name.len() > 128 || !name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-');
    let name = std::iter::once(&team.name).chain(team.members.iter().map(|m| &m.name)).find(|n| bad(n));
    match name {
        Some(name) if name.is_empty() => Some("A name is empty.".into()),
        Some(name) => Some(format!("\"{name}\" can't be a name: use letters, digits, - and _ only.")),
        None => team.validate().err().map(|e| e.to_string()),
    }
}

fn words_of(text: &str) -> Vec<String> {
    text.split(|c: char| c == ',' || c.is_whitespace()).filter(|w| !w.is_empty()).map(String::from).collect()
}

fn lines(text: &str, least: usize) -> usize {
    (text.lines().count() + 1).clamp(least, 12)
}

fn save_query(team: &TeamConfig) -> FrontendMessage {
    FrontendMessage::Query { id: "mc-teams-set".into(), payload: QueryPayload::SetTeamRoster { roster: team.clone() } }
}

#[derive(Clone, Copy, PartialEq)]
enum Opened {
    Team,
    Member(usize),
    Write,
}

#[component]
pub fn TeamsPanel() -> Element {
    let ws = use_context::<Sender>();
    let connected = use_context::<Signal<bool>>();
    let mut teams = use_context::<Signal<TeamsState>>();
    let mut open = use_signal(|| None::<Opened>);
    let mut about = use_signal(String::new);
    use_hook(|| {
        teams.write().notice = None;
        ws.send(get_team_roster_query());
    });
    let mut toggle = move |what: Opened| {
        let next = if *open.peek() == Some(what) { None } else { Some(what) };
        open.set(next);
    };
    let st = teams.read().clone();
    let notice = rsx! {
        if st.restart_required {
            p { class: "notice", role: "status", "Saved. The new team works after a restart: aivyx-pa daemon stop, then aivyx-pa daemon run." }
        }
        if let Some((ok, text)) = st.notice.clone() {
            p { class: if ok { "notice" } else { "notice err" }, role: "status", {visible(&text).into_owned()} }
        }
    };
    let Some(team) = st.team().cloned() else {
        return rsx! { section { class: "place", {notice} p { class: "place-note", "Loading." } } };
    };
    let changed = st.draft.is_some();
    let wrong = problem(&team);
    let full = team.members.len() > MOST_SPECIALISTS;
    // The lead first, then the others in their order.
    let mut order: Vec<usize> = (0..team.members.len()).collect();
    order.sort_by_key(|&i| team.members[i].name != team.lead);
    rsx! {
        section { class: "place",
            {notice}
            if changed {
                div { class: "name-form", role: "region", "aria-label": "Changes",
                    span { class: "grow", "The team has changes that aren't saved." }
                    if let Some(why) = wrong.clone() {
                        span { class: "trouble", {visible(&why).into_owned()} }
                    }
                    button {
                        class: "answer first", disabled: wrong.is_some() || st.saving || !connected(),
                        onclick: move |_| {
                            let mut t = teams.write();
                            if let Some(team) = t.draft.clone() {
                                ws.send(save_query(&team));
                                t.saving = true;
                            }
                        },
                        "Save the team"
                    }
                    button { class: "answer", disabled: st.saving, onclick: move |_| { teams.write().put_back(); open.set(None); }, "Put it back" }
                }
            }
            ol { class: "strips", "aria-label": "The team",
                Slip {
                    kind: "team", title: team_display_name(&team.name), amount: format!("{} members", team.members.len()), tone: Tone::There,
                    open: open() == Some(Opened::Team), press: move |_| toggle(Opened::Team),
                    div { class: "page", div { class: "page-main", div { class: "form",
                        div { class: "field-row",
                            label { r#for: "team-name", "Name" }
                            input { id: "team-name", class: "input", value: "{team_display_name(&team.name)}",
                                oninput: move |e| teams.write().change(|t| t.name = team_name_from_display(&e.value())) }
                        }
                        div { class: "field-row",
                            label { r#for: "team-what", "What it is for" }
                            input { id: "team-what", class: "input", value: "{team.description}",
                                oninput: move |e| teams.write().change(|t| t.description = e.value()) }
                        }
                        div { class: "field-row",
                            label { r#for: "team-lead", "Lead" }
                            select { id: "team-lead", class: "input", value: "{team.lead}",
                                onchange: move |e| teams.write().change(|t| t.lead = e.value()),
                                for m in team.members.clone() {
                                    option { value: "{m.name}", selected: m.name == team.lead, "{m.name}" }
                                }
                            }
                        }
                        if full {
                            p { class: "remark", "A team has nine members at most, so take one off before you add another." }
                        }
                    } } }
                }
                for i in order {
                    {
                        let m = team.members[i].clone();
                        let lead = m.name == team.lead;
                        rsx! {
                            Slip {
                                key: "{i}", kind: if lead { "lead" } else { "member" }, title: m.name.clone(), amount: job(&m, lead),
                                status: if st.is_saved(&m) { "" } else { "Not saved" }, tone: Tone::There,
                                open: open() == Some(Opened::Member(i)), press: move |_| toggle(Opened::Member(i)),
                                MemberPage {
                                    key: "{st.version}", i, lead, out_of_reach: out_of_reach(&m, &team), m: m.clone(),
                                    on_gone: move |_| { open.set(None); teams.write().change(|t| { t.members.remove(i); }); },
                                }
                            }
                        }
                    }
                }
                if !full {
                    Slip {
                        kind: "new", title: "Add a specialist", tone: Tone::Folded,
                        press: move |_| {
                            let at = team.members.len();
                            teams.write().change(|t| { let m = new_member(t); t.members.push(m); });
                            open.set(Some(Opened::Member(at)));
                        },
                    }
                }
                Slip {
                    kind: "new", title: "Have a team written for you", status: if st.drafting { "Writing" } else { "" }, tone: Tone::Folded,
                    open: open() == Some(Opened::Write), press: move |_| toggle(Opened::Write),
                    div { class: "page", div { class: "page-main",
                        p { "The model writes all eight specialists from what you told your assistant about yourself. Nothing is saved until you save it." }
                        if changed {
                            p { class: "trouble", "It replaces the changes you haven't saved." }
                        }
                        div { class: "form",
                            div { class: "field-row",
                                label { r#for: "team-about", "Anything else it should know" }
                                textarea { id: "team-about", class: "input", rows: "3", placeholder: "We run 15 kitchens and care most about food safety and costs", value: "{about}", oninput: move |e| about.set(e.value()) }
                            }
                            div { class: "answers",
                                button {
                                    class: "answer first", disabled: st.drafting || !connected(),
                                    onclick: move |_| {
                                        teams.write().drafting = true;
                                        ws.send(FrontendMessage::DraftTeamTemplate { id: "mc-teams-draft".into(), description: about.peek().clone() });
                                    },
                                    if st.drafting { "Writing the team" } else { "Write a team" }
                                }
                            }
                        }
                    } }
                }
            }
        }
    }
}

/// One member's form. The lists keep what was typed, so that a new line isn't
/// tidied away while someone is still writing.
#[component]
fn MemberPage(i: usize, m: TeamMember, lead: bool, out_of_reach: Vec<String>, on_gone: EventHandler<()>) -> Element {
    let mut teams = use_context::<Signal<TeamsState>>();
    let mut may = use_signal(|| m.capability_scopes.join("\n"));
    let mut tools = use_signal(|| m.tool_allowlist.join("\n"));
    let own_model = [m.model.clone(), m.base_url.clone()].into_iter().flatten().collect::<Vec<_>>().join(" at ");
    rsx! {
        div { class: "page", div { class: "page-main", div { class: "form",
            div { class: "field-row",
                label { r#for: "m-name-{i}", "Name" }
                input { id: "m-name-{i}", class: "input", value: "{m.name}", oninput: move |e| teams.write().change(|t| rename(t, i, e.value())) }
            }
            div { class: "field-row",
                label { r#for: "m-role-{i}", "Job" }
                input { id: "m-role-{i}", class: "input", value: "{m.role}", oninput: move |e| teams.write().change(|t| t.members[i].role = e.value()) }
            }
            div { class: "field-row",
                label { r#for: "m-soul-{i}", "What it is told" }
                textarea { id: "m-soul-{i}", class: "input", rows: "{lines(&m.soul, 6)}", value: "{m.soul}", oninput: move |e| teams.write().change(|t| t.members[i].soul = e.value()) }
            }
            div { class: "field-row",
                label { r#for: "m-tools-{i}", "Tools it may use" }
                textarea { id: "m-tools-{i}", class: "input", rows: "{lines(&tools(), 3)}", placeholder: "fs.read", value: "{tools}",
                    oninput: move |e| { tools.set(e.value()); teams.write().change(|t| t.members[i].tool_allowlist = words_of(&e.value())); } }
            }
            div { class: "field-row",
                label { r#for: "m-may-{i}", "What it may reach" }
                textarea { id: "m-may-{i}", class: "input", rows: "{lines(&may(), 3)}", placeholder: "fs.read", value: "{may}",
                    oninput: move |e| { may.set(e.value()); teams.write().change(|t| t.members[i].capability_scopes = words_of(&e.value())); } }
            }
            div { class: "field-row",
                label { r#for: "m-trust-{i}", "Trust, at most" }
                select { id: "m-trust-{i}", class: "input", value: "{trust_label(m.trust_ceiling)}",
                    onchange: move |e| if let Some(tier) = trust_from_label(&e.value()) { teams.write().change(|t| t.members[i].trust_ceiling = tier) },
                    for tier in [TrustTier::Untrusted, TrustTier::SemiTrusted, TrustTier::Trusted, TrustTier::Kernel] {
                        option { value: "{trust_label(tier)}", selected: tier == m.trust_ceiling, "{trust_label(tier)}" }
                    }
                }
            }
            if !own_model.is_empty() {
                p { class: "remark", "Runs on a model of its own: {visible(&own_model)}. That is set in the team file." }
            }
            if !out_of_reach.is_empty() {
                p { class: "trouble", {format!("It won't get {}: a specialist never has more than its lead.", visible(&out_of_reach.join(", ")))} }
            }
            if !lead {
                div { class: "answers", button { class: "answer", onclick: move |_| on_gone.call(()), "Take it off the team" } }
            }
        } } }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn member(name: &str, scopes: &[&str]) -> TeamMember {
        TeamMember { capability_scopes: scopes.iter().map(|s| s.to_string()).collect(), name: name.into(), ..new_member(&team_of(vec![])) }
    }

    fn team_of(members: Vec<TeamMember>) -> TeamConfig {
        TeamConfig { name: "crew".into(), description: String::new(), lead: "boss".into(), members, dialogue: Default::default() }
    }

    fn state() -> TeamsState {
        TeamsState { roster: Some(team_of(vec![member("boss", &["fs.read"]), member("cook", &["fs.read", "net.fetch"])])), ..Default::default() }
    }

    #[test]
    fn a_renamed_lead_is_still_the_lead() {
        let mut s = state();
        s.change(|t| rename(t, 0, "chief".into()));
        assert_eq!(s.team().map(|t| t.lead.as_str()), Some("chief"));
        assert!(s.team().unwrap().validate().is_ok());
        s.change(|t| rename(t, 1, "chef".into()));
        assert_eq!(s.team().map(|t| t.lead.as_str()), Some("chief"));
    }

    #[test]
    fn a_name_that_wont_do_is_explained() {
        let mut t = team_of(vec![member("boss", &[]), member("cook", &[])]);
        assert_eq!(problem(&t), None);
        t.members[1].name = "head cook".into();
        assert!(problem(&t).is_some_and(|why| why.starts_with("\"head cook\" can't")));
        t.members[1].name = "boss".into();
        assert!(problem(&t).is_some_and(|why| why.contains("duplicate")));
        // What this lets through, the daemon's own check has let through as well.
        t.members[1].name = "a".repeat(129);
        assert!(problem(&t).is_some() && t.validate().is_err());
    }

    #[test]
    fn a_change_undone_by_hand_is_no_change() {
        let mut s = state();
        s.change(|t| t.description = "x".into());
        assert!(s.draft.is_some());
        s.change(|t| t.description = String::new());
        assert!(s.draft.is_none());
    }

    #[test]
    fn a_refused_save_keeps_the_changes_and_an_accepted_one_ends_them() {
        let mut s = state();
        s.change(|t| t.description = "x".into());
        s.saving = true;
        s.refused("no".into());
        assert!(s.draft.is_some() && !s.saving);
        assert!(s.is_saved(&s.team().unwrap().members[0]));
        s.saved(s.draft.clone().unwrap(), true);
        assert!(s.draft.is_none() && s.restart_required);
    }

    #[test]
    fn a_new_specialist_never_has_a_name_that_is_taken() {
        let mut t = team_of(vec![member("boss", &[]), member("specialist-1", &[])]);
        t.members.push(new_member(&t));
        assert_eq!(t.members[2].name, "specialist-2");
        assert!(t.validate().is_ok());
    }

    #[test]
    fn a_specialist_is_told_what_it_wont_get() {
        let t = team_of(vec![member("boss", &["fs.read"]), member("cook", &["fs.read", "net.fetch"])]);
        assert_eq!(out_of_reach(&t.members[1], &t), ["net.fetch"]);
        assert!(out_of_reach(&t.members[0], &t).is_empty());
        assert_eq!(words_of(" fs.read,\n net.fetch\n"), ["fs.read", "net.fetch"]);
    }

    #[test]
    fn typing_past_the_name_of_the_lead_does_not_take_the_lead() {
        let mut s = state();
        s.change(|t| rename(t, 1, "boss".into()));
        s.change(|t| rename(t, 1, "boss-2".into()));
        assert_eq!(s.team().map(|t| t.lead.as_str()), Some("boss"));
    }
}
