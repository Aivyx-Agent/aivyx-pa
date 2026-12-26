//! The work board: tasks as strips under how they are, the agents that take
//! them, and the folders the coder works in.

use aivyx_ipc::board::{
    Agent, Author, BoardSnapshot, EntryKind, NewAgent, NewTask, Owner as TaskOwner, RunOutcome, Task,
    TaskState, WorksAs, Workspace,
};
use aivyx_ipc::protocol::{FrontendMessage, QueryPayload};
use dioxus::prelude::*;

use crate::form::{Act, FormCheck, FormFoot, FormPick, FormText, Forms, Trouble, filled, is_yes, send_form};
use crate::routing::with_thousands;
use crate::slip::{PairRows, Slip, Tone, clock, day, in_sentence, sentence, shown};
use crate::when::{When, WhenRows, words};
use crate::{Sender, rel_time};
use aivyx_line::visible;
use chrono::Local;

pub fn state_words(s: TaskState) -> &'static str {
    match s {
        TaskState::Todo => "to do",
        TaskState::Running => "working",
        TaskState::Review => "waits for you",
        TaskState::Done => "done",
        TaskState::Cancelled => "cancelled",
    }
}

/// Tasks in `state`, filtered by goal and/or project, newest first.
pub fn tasks_in<'a>(
    snap: &'a BoardSnapshot,
    state: TaskState,
    goal: Option<&str>,
    project: Option<&str>,
) -> Vec<&'a Task> {
    let mut v: Vec<&Task> = snap
        .tasks
        .iter()
        .filter(|t| t.state == state)
        .filter(|t| project.is_none_or(|p| t.project_id == p))
        .filter(|t| {
            goal.is_none_or(|g| {
                snap.projects
                    .iter()
                    .any(|p| p.id == t.project_id && p.goal_id == g)
            })
        })
        .collect();
    v.sort_by_key(|t| std::cmp::Reverse(t.updated_at));
    v
}

pub fn review_count(snap: &BoardSnapshot) -> usize {
    snap.tasks
        .iter()
        .filter(|t| t.state == TaskState::Review)
        .count()
}

pub fn owner_label(o: Option<&TaskOwner>, agents: &[Agent], workspaces: &[Workspace]) -> String {
    match o {
        None => "Nobody yet".into(),
        Some(TaskOwner::Role { name }) => format!("The role {name}"),
        Some(TaskOwner::Team) => "The team".into(),
        Some(TaskOwner::Coder { workspace }) => sentence(&coder_label(workspaces, workspace)),
        Some(TaskOwner::Agent { id }) => agent_name(agents, id),
    }
}

/// A workspace's name by id; a removed workspace shows as its id.
pub fn workspace_name(workspaces: &[Workspace], id: &str) -> String {
    workspaces
        .iter()
        .find(|w| w.id == id)
        .map_or_else(|| id.to_string(), |w| w.name.clone())
}

/// The workspace id a `coder:<id>` choice names when no such workspace is
/// listed any more, so the picker can still show (and keep) it.
pub fn gone_workspace<'a>(choice: &'a str, workspaces: &[Workspace]) -> Option<&'a str> {
    choice
        .strip_prefix("coder:")
        .filter(|id| !id.is_empty() && !workspaces.iter().any(|w| w.id == *id))
}

/// The agent id an `agent:<id>` choice names when no such agent is listed
/// any more, so the picker shows "(removed)" instead of "unassigned".
pub fn gone_agent<'a>(choice: &'a str, agents: &[Agent]) -> Option<&'a str> {
    choice
        .strip_prefix("agent:")
        .filter(|id| !id.is_empty() && !agents.iter().any(|a| a.id == *id))
}

/// One row of the read-only Workspaces list.
#[derive(Debug, PartialEq)]
pub struct WorkspaceRow {
    pub name: String,
    pub path: String,
    pub busy: bool,
    pub open: usize,
}

/// The Workspaces list, in name order. Mirrors the CLI's `render_workspaces`:
/// busy means a running task is owned by the workspace; `open` counts the
/// open tasks owned by it, directly or through an agent that works as it.
pub fn workspace_rows(
    workspaces: &[Workspace],
    tasks: &[Task],
    agents: &[Agent],
) -> Vec<WorkspaceRow> {
    let mut sorted: Vec<&Workspace> = workspaces.iter().collect();
    sorted.sort_by(|a, b| a.name.cmp(&b.name));
    let owned_by = |t: &Task, ws: &Workspace| match &t.owner {
        Some(TaskOwner::Coder { workspace }) => *workspace == ws.id,
        Some(TaskOwner::Agent { id }) => agents.iter().any(|a| {
            a.id == *id
                && matches!(&a.works_as, WorksAs::Coder { workspace } if *workspace == ws.id)
        }),
        _ => false,
    };
    sorted
        .into_iter()
        .map(|ws| {
            let mine = || tasks.iter().filter(|t| owned_by(t, ws));
            WorkspaceRow {
                name: ws.name.clone(),
                path: ws.path.clone(),
                busy: mine().any(|t| t.state == TaskState::Running),
                open: mine()
                    .filter(|t| {
                        matches!(
                            t.state,
                            TaskState::Todo | TaskState::Running | TaskState::Review
                        )
                    })
                    .count(),
            }
        })
        .collect()
}

/// "the coder in <name>", the way owners and works-as show a workspace.
pub fn coder_label(workspaces: &[Workspace], id: &str) -> String {
    format!("the coder in {}", workspace_name(workspaces, id))
}

/// An agent's name by id; an unknown id shows as itself.
pub fn agent_name(agents: &[Agent], id: &str) -> String {
    agents
        .iter()
        .find(|a| a.id == id)
        .map_or_else(|| id.to_string(), |a| a.name.clone())
}

/// Tasks an agent still has to work on: To do, Running or Review.
pub fn open_count(tasks: &[Task], agent_id: &str) -> usize {
    tasks
        .iter()
        .filter(|t| matches!(&t.owner, Some(TaskOwner::Agent { id }) if id == agent_id))
        .filter(|t| {
            matches!(
                t.state,
                TaskState::Todo | TaskState::Running | TaskState::Review
            )
        })
        .count()
}

/// The org chart, depth first: `(depth, agent, in_loop)`. Roots (no
/// reports-to, or one that names no agent) and children are in name order.
/// Every agent shows once, so a stored reports-to loop cannot recurse; the
/// agents a loop leaves unreached follow as extra roots with `in_loop` set.
pub fn agent_tree(agents: &[Agent]) -> Vec<(usize, &Agent, bool)> {
    fn walk<'a>(
        agent: &'a Agent,
        agents: &'a [Agent],
        depth: usize,
        in_loop: bool,
        seen: &mut Vec<&'a str>,
        out: &mut Vec<(usize, &'a Agent, bool)>,
    ) {
        if seen.contains(&agent.id.as_str()) {
            return;
        }
        seen.push(&agent.id);
        out.push((depth, agent, in_loop));
        let mut kids: Vec<&Agent> = agents
            .iter()
            .filter(|a| a.reports_to.as_deref() == Some(agent.id.as_str()))
            .collect();
        kids.sort_by(|a, b| a.name.cmp(&b.name));
        for k in kids {
            walk(k, agents, depth + 1, in_loop, seen, out);
        }
    }
    let mut seen: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    let mut roots: Vec<&Agent> = agents
        .iter()
        .filter(|a| {
            !a.reports_to
                .as_ref()
                .is_some_and(|b| agents.iter().any(|x| x.id == *b))
        })
        .collect();
    roots.sort_by(|a, b| a.name.cmp(&b.name));
    for r in roots {
        walk(r, agents, 0, false, &mut seen, &mut out);
    }
    let mut rest: Vec<&Agent> = agents
        .iter()
        .filter(|a| !seen.contains(&a.id.as_str()))
        .collect();
    rest.sort_by(|a, b| a.name.cmp(&b.name));
    for a in rest {
        walk(a, agents, 0, true, &mut seen, &mut out);
    }
    out
}

/// "the role coder" or "the team".
pub fn works_as_label(w: &WorksAs, workspaces: &[Workspace]) -> String {
    match w {
        WorksAs::Role { name } => format!("the role {name}"),
        WorksAs::Team => "the team".into(),
        WorksAs::Coder { workspace } => coder_label(workspaces, workspace),
    }
}

/// The agent form's works-as choice for a `WorksAs`: `"team"`, `"role"` or
/// `"coder:<workspace id>"`.
pub fn works_choice(w: &WorksAs) -> String {
    match w {
        WorksAs::Team => "team".into(),
        WorksAs::Role { .. } => "role".into(),
        WorksAs::Coder { workspace } => format!("coder:{workspace}"),
    }
}

/// Builds a `WorksAs` from the form's choice and the typed role name; an
/// unknown choice (or a coder with no workspace) is team.
pub fn works_from_choice(choice: &str, role_name: &str) -> WorksAs {
    match choice {
        "role" => WorksAs::Role {
            name: role_name.trim().into(),
        },
        other => match other.strip_prefix("coder:").filter(|id| !id.is_empty()) {
            Some(id) => WorksAs::Coder {
                workspace: id.into(),
            },
            None => WorksAs::Team,
        },
    }
}

/// The agent form's payload. On an edit an empty heartbeat or reports-to
/// clears the field; on a create it is just left out.
#[allow(clippy::too_many_arguments)]
pub fn agent_payload(
    name: &str,
    title: &str,
    works: &str,
    role_name: &str,
    reports_to: &str,
    heartbeat: &str,
    wake_on_assign: bool,
    editing: bool,
) -> NewAgent {
    let works_as = works_from_choice(works, role_name);
    let heartbeat = heartbeat.trim();
    NewAgent {
        name: Some(name.trim().into()),
        title: Some(title.trim().into()),
        reports_to: (!reports_to.is_empty()).then(|| reports_to.to_string()),
        clear_reports_to: editing && reports_to.is_empty(),
        works_as: Some(works_as),
        heartbeat: (!heartbeat.is_empty()).then(|| heartbeat.to_string()),
        clear_heartbeat: editing && heartbeat.is_empty(),
        wake_on_assign: Some(wake_on_assign),
    }
}

/// A thread entry in words. A run's answer is what the operator reviews, so
/// it is all there.
pub fn entry_line(e: &EntryKind) -> String {
    match e {
        EntryKind::Comment { text } => text.clone(),
        EntryKind::StateChange { from, to } => format!("From {} to {}.", state_words(*from), state_words(*to)),
        EntryKind::Run { outcome, answer, tokens, cost_usd, .. } => {
            let outcome = match outcome {
                RunOutcome::Succeeded => "Done".to_string(),
                RunOutcome::Failed { reason } => format!("It failed: {reason}"),
                RunOutcome::Cancelled => "Cancelled".into(),
                RunOutcome::Interrupted => "Interrupted".into(),
            };
            // No tokens and no cost: nobody counted them.
            let spend = match (tokens, cost_usd) {
                (0, None) => String::new(),
                (n, None) => format!(", {} tokens", with_thousands(*n)),
                (n, Some(c)) => format!(", {} tokens, ${c:.2}", with_thousands(*n)),
            };
            let answer = if answer.is_empty() { String::new() } else { format!("\n{answer}") };
            format!("{outcome}{spend}.{answer}")
        }
    }
}

/// "you" for the operator, "worker" for a run.
pub fn author_label(a: &Author) -> &'static str {
    match a {
        Author::Operator => "you",
        Author::Agent { .. } => "worker",
    }
}

/// The owner picker's choice for an owner: `""`, `"team"`, `"role"` or
/// `"agent:<id>"`.
pub fn owner_choice(o: Option<&TaskOwner>) -> String {
    match o {
        None => String::new(),
        Some(TaskOwner::Team) => "team".into(),
        Some(TaskOwner::Role { .. }) => "role".into(),
        Some(TaskOwner::Coder { workspace }) => format!("coder:{workspace}"),
        Some(TaskOwner::Agent { id }) => format!("agent:{id}"),
    }
}

/// Builds an owner from the picker's choice and the typed role name. A role
/// choice with an empty name is no owner.
pub fn owner_from_choice(choice: &str, role_name: &str) -> Option<TaskOwner> {
    match choice {
        "team" => Some(TaskOwner::Team),
        "role" => {
            let name = role_name.trim();
            (!name.is_empty()).then(|| TaskOwner::Role { name: name.into() })
        }
        other => match other.split_once(':') {
            Some(("coder", id)) if !id.is_empty() => Some(TaskOwner::Coder {
                workspace: id.into(),
            }),
            Some(("agent", id)) if !id.is_empty() => Some(TaskOwner::Agent { id: id.into() }),
            _ => None,
        },
    }
}

/// Start: Todo with an owner.
pub fn can_start(t: &Task) -> bool {
    t.state == TaskState::Todo && t.owner.is_some()
}

/// Approve and Send back: Review.
pub fn can_review(t: &Task) -> bool {
    t.state == TaskState::Review
}

/// Cancel: not terminal.
pub fn can_cancel(t: &Task) -> bool {
    !t.state.is_terminal()
}

/// The Board screen's state: the last snapshot, and what it is narrowed to.
#[derive(Default, Clone, PartialEq)]
pub struct BoardUi {
    pub snapshot: BoardSnapshot,
    pub loaded: bool,
    /// Why there is no board.
    pub missing: Option<String>,
    goal: Option<String>,
    project: Option<String>,
}

impl BoardUi {
    pub fn on_snapshot(&mut self, snapshot: BoardSnapshot) {
        // What it was narrowed to may be gone.
        self.goal.take_if(|g| !snapshot.goals.iter().any(|x| x.id == *g));
        self.project.take_if(|p| !snapshot.projects.iter().any(|x| x.id == *p));
        self.snapshot = snapshot;
        self.loaded = true;
    }
}

pub fn snapshot_query() -> FrontendMessage {
    FrontendMessage::Query { id: "board-snapshot".into(), payload: QueryPayload::BoardSnapshot }
}

const NEW_TASK: &str = "board/new-task";
const NEW_PROJECT: &str = "board/new-project";
const NEW_GOAL: &str = "board/new-goal";
const NEW_AGENT: &str = "board/new-agent";
/// Ended tasks shown before "more".
const ENDED_FEW: usize = 15;

fn opt(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

/// Who a task can go to, as the values of [`owner_choice`]. `now` is kept
/// even when it was removed.
fn owners(snap: &BoardSnapshot, now: &str) -> Vec<(String, String)> {
    let mut v = vec![(String::new(), "Nobody yet".to_string())];
    v.extend(workers(snap, now));
    v.extend(snap.agents.iter().map(|a| (format!("agent:{}", a.id), a.name.clone())));
    if let Some(gone) = gone_agent(now, &snap.agents) {
        v.push((now.into(), format!("{gone} (removed)")));
    }
    v
}

/// What an agent can work as, as the values of [`works_choice`].
fn workers(snap: &BoardSnapshot, now: &str) -> Vec<(String, String)> {
    let mut v = vec![("team".to_string(), "The team".to_string()), ("role".into(), "A role".into())];
    v.extend(snap.workspaces.iter().map(|w| (format!("coder:{}", w.id), format!("The coder in {}", w.name))));
    if let Some(gone) = gone_workspace(now, &snap.workspaces) {
        v.push((now.into(), format!("The coder in {gone} (removed)")));
    }
    v
}

#[component]
pub fn BoardPanel() -> Element {
    let ws = use_context::<Sender>();
    let mut ui = use_context::<Signal<BoardUi>>();
    let forms = use_context::<Signal<Forms>>();
    let mut open = use_signal(|| None::<String>);
    let mut all = use_signal(|| false);
    use_hook(|| ws.send(snapshot_query()));
    let mut toggle = move |id: String| {
        let next = if open.peek().as_deref() == Some(id.as_str()) { None } else { Some(id) };
        open.set(next);
    };
    let is = move |id: &str| open.read().as_deref() == Some(id);
    let s = ui.read().clone();
    if !s.loaded {
        return rsx! { section { class: "place",
            p { class: "place-note", if let Some(why) = &s.missing { {visible(why).into_owned()} } else { "Loading." } }
        } };
    }
    let snap = &s.snapshot;
    let (goal, project) = (s.goal.clone(), s.project.clone());
    let of = |state| tasks_in(snap, state, goal.as_deref(), project.as_deref()).into_iter().cloned().collect::<Vec<_>>();
    let groups: Vec<_> = [("Waits for you", TaskState::Review), ("Under way", TaskState::Running), ("To do", TaskState::Todo)].map(|(name, state)| (name, of(state))).into();
    let mut ended = of(TaskState::Done);
    ended.extend(of(TaskState::Cancelled));
    ended.sort_by_key(|t| std::cmp::Reverse(t.updated_at));
    let more = if all() { 0 } else { ended.len().saturating_sub(ENDED_FEW) };
    let nothing = groups.iter().all(|(_, t)| t.is_empty()) && ended.is_empty();
    let agents: Vec<_> = agent_tree(&snap.agents).into_iter().map(|(_, a, in_loop)| (a.clone(), in_loop)).collect();
    let spaces = workspace_rows(&snap.workspaces, &snap.tasks, &snap.agents);
    let projects: Vec<_> = snap.projects.iter().filter(|p| goal.as_deref().is_none_or(|g| p.goal_id == g)).cloned().collect();
    rsx! {
        section { class: "place",
            if let Some(words) = forms.read().notice("board") {
                p { class: "notice", role: "status", "{words}" }
            }
            if snap.projects.len() > 1 {
                div { class: "narrow",
                    label { r#for: "board-goal", "Goal" }
                    select {
                        id: "board-goal", class: "input",
                        onchange: move |e| { let mut u = ui.write(); u.goal = opt(e.value()); u.project = None; },
                        option { value: "", selected: goal.is_none(), "All goals" }
                        for g in snap.goals.iter() {
                            option { key: "{g.id}", value: "{g.id}", selected: goal.as_ref() == Some(&g.id), {visible(&g.title).into_owned()} }
                        }
                    }
                    label { r#for: "board-project", "Project" }
                    select {
                        id: "board-project", class: "input", onchange: move |e| ui.write().project = opt(e.value()),
                        option { value: "", selected: project.is_none(), "All projects" }
                        for p in projects {
                            option { key: "{p.id}", value: "{p.id}", selected: project.as_ref() == Some(&p.id), {visible(&p.title).into_owned()} }
                        }
                    }
                }
            }
            if nothing {
                p { class: "place-note", if snap.projects.is_empty() { "The board holds work that goes on for longer. Start with a goal, then a project under it, then its tasks." } else { "No tasks yet." } }
            }
            for (name, tasks) in groups.into_iter().filter(|(_, t)| !t.is_empty()) {
                h2 { key: "{name}", class: "place-day", "{name}" }
                ol { class: if name == "Waits for you" { "strips held" } else { "strips" }, "aria-label": "{name}",
                    for t in tasks {
                        TaskStrip { key: "{t.id}", task: t.clone(), open: is(&t.id), press: toggle }
                    }
                }
            }
            h2 { class: "place-day", "Add to the board" }
            ol { class: "strips", "aria-label": "Add to the board",
                if !snap.projects.is_empty() {
                    Slip { kind: "new", title: "Add a task", tone: Tone::Folded, open: is(NEW_TASK), press: move |_| toggle(NEW_TASK.into()), NewTaskPage {} }
                }
                if !snap.goals.is_empty() {
                    Slip { kind: "new", title: "Add a project", tone: Tone::Folded, open: is(NEW_PROJECT), press: move |_| toggle(NEW_PROJECT.into()), NewProjectPage {} }
                }
                Slip { kind: "new", title: "Add a goal", tone: Tone::Folded, open: is(NEW_GOAL), press: move |_| toggle(NEW_GOAL.into()), NewGoalPage {} }
            }
            if !ended.is_empty() {
                h2 { class: "place-day", "Ended" }
                ol { class: "strips", "aria-label": "Ended",
                    for t in ended.iter().take(ended.len() - more).cloned() {
                        TaskStrip { key: "{t.id}", task: t.clone(), open: is(&t.id), press: toggle }
                    }
                    if more > 0 {
                        Slip { kind: "tasks", title: "{more} more", tone: Tone::Folded, press: move |_| all.set(true) }
                    }
                }
            }
            h2 { class: "place-day", "Agents" }
            p { class: "place-note", "An agent takes tasks from the board. It wakes at set times, or when it gets a task." }
            ol { class: "strips", "aria-label": "Agents",
                for (a, in_loop) in agents {
                    AgentStrip { key: "{a.id}", agent: a.clone(), in_loop, open: is(&a.id), press: toggle }
                }
                Slip { kind: "new", title: "Add an agent", tone: Tone::Folded, open: is(NEW_AGENT), press: move |_| toggle(NEW_AGENT.into()), AgentForm {} }
            }
            h2 { class: "place-day", "Workspaces" }
            p { class: "place-note", "Folders the coder works in. Add or remove one in a terminal: aivyx-pa board workspace." }
            ol { class: "strips", "aria-label": "Workspaces",
                for w in spaces {
                    Slip {
                        key: "{w.name}", kind: "workspace", title: w.name.clone(), amount: sentence(&open_words(w.open)), status: if w.busy { "working" } else { "free" }, tone: Tone::There,
                        open: is(&format!("workspace {}", w.name)), press: { let name = w.name.clone(); move |_| toggle(format!("workspace {name}")) },
                        div { class: "page", div { class: "page-main", PairRows { pairs: vec![("folder".into(), w.path.clone())] } } }
                    }
                }
            }
        }
    }
}

fn open_words(n: usize) -> String {
    match n {
        0 => "no tasks".into(),
        1 => "1 task".into(),
        n => format!("{n} tasks"),
    }
}

/// A role is typed next to the choice of one.
#[component]
fn RoleName(form: String, field: String, now: String, saved: String) -> Element {
    rsx! {
        if now == "role" {
            FormText { form, field, label: "Role", saved, example: "writer" }
        }
    }
}

#[component]
fn TaskStrip(task: Task, open: bool, press: EventHandler<String>) -> Element {
    let ws = use_context::<Sender>();
    let ui = use_context::<Signal<BoardUi>>();
    let mut forms = use_context::<Signal<Forms>>();
    let snap = ui.read().snapshot.clone();
    let form = format!("board/{}", task.id);
    let (owner_form, note_form) = (format!("{form}/owner"), format!("{form}/note"));
    let f = forms.read().clone();
    let saved = owner_choice(task.owner.as_ref());
    let saved_role = match &task.owner {
        Some(TaskOwner::Role { name }) => name.clone(),
        _ => String::new(),
    };
    let who = f.text(&owner_form, "who", &saved);
    let role = f.text(&owner_form, "role", &saved_role);
    let owner_changed = f.changed(&owner_form);
    let note = f.text(&note_form, "text", "").trim().to_string();
    let editable = !task.state.is_terminal() && task.state != TaskState::Running;
    let waits = can_review(&task);
    let tone = match task.state {
        TaskState::Review => Tone::Needs,
        TaskState::Done | TaskState::Cancelled => Tone::Done,
        _ => Tone::There,
    };
    let project = snap.projects.iter().find(|p| p.id == task.project_id);
    let goal = project.and_then(|p| snap.goals.iter().find(|g| g.id == p.goal_id));
    let mut facts = vec![("project".to_string(), project.map_or_else(|| task.project_id.clone(), |p| p.title.clone()))];
    if let Some(g) = goal {
        facts.insert(0, ("goal".into(), g.title.clone()));
    }
    if !editable {
        facts.push(("done by".into(), owner_label(task.owner.as_ref(), &snap.agents, &snap.workspaces)));
    }
    let now = Local::now();
    let thread: Vec<_> = task
        .thread
        .iter()
        .map(|e| (format!("{}, {} at {}", sentence(author_label(&e.author)), in_sentence(&day(e.at, now)), clock(e.at)), shown(&entry_line(&e.entry))))
        .collect();
    let id = task.id.clone();
    // Every answer about this task is under its form, so what is wrong shows here.
    let send = {
        let form = form.clone();
        move |part: &str, payload: QueryPayload| send_form(ws, forms, &format!("{form}/{part}"), payload)
    };
    let (assign, start, approve, back, comment, cancel) = (send.clone(), send.clone(), send.clone(), send.clone(), send.clone(), send);
    let task_id = task.id.clone();
    let (t1, t2, t3, t4, t5, t6) = (task_id.clone(), task_id.clone(), task_id.clone(), task_id.clone(), task_id.clone(), task_id);
    let (note_back, note_say, refuse_form) = (note.clone(), note.clone(), note_form.clone());
    let assign_form = owner_form.clone();
    let owner = owner_from_choice(&who, &role);
    let needs_role = who == "role" && owner.is_none();
    rsx! {
        Slip {
            kind: "task", title: task.title.clone(), amount: owner_label(task.owner.as_ref(), &snap.agents, &snap.workspaces), status: state_words(task.state), tone,
            open, press: move |_| press.call(id.clone()),
            div { class: "page", div { class: "page-main",
                if !task.description.trim().is_empty() {
                    p { {shown(&task.description)} }
                }
                PairRows { pairs: facts }
                if !thread.is_empty() {
                    h3 { "What happened" }
                    for (i, (who, words)) in thread.into_iter().enumerate() {
                        p { key: "{i}", class: "said", strong { "{who}" } br {} "{words}" }
                    }
                }
                div { class: "form",
                    if editable {
                        FormPick { form: owner_form.clone(), field: "who", label: "Who does it", saved: saved.clone(), options: owners(&snap, &saved) }
                        RoleName { form: owner_form.clone(), field: "role", now: who.clone(), saved: saved_role.clone() }
                        if task.owner.is_none() && !owner_changed {
                            p { class: "remark", "Choose who does it. Then it can start." }
                        }
                    }
                    FormText { form: note_form.clone(), field: "text", label: "Note", lines: 2, help: if waits { "To send it back, say here what has to change." } else { "" } }
                }
            } }
            div { class: if waits { "foot" } else { "foot plain" },
                Trouble { why: f.trouble(&form) }
                div { class: "answers",
                    if waits {
                        Act { words: "Approve", first: true, on: move |_| approve("answer", QueryPayload::BoardApprove { task_id: t3.clone() }) }
                        Act { words: "Send it back", on: move |_| {
                            if note_back.is_empty() {
                                forms.write().refuse(&refuse_form, "Say in the note what has to change.");
                            } else {
                                back("note", QueryPayload::BoardSendBack { task_id: t4.clone(), why: note_back.clone() });
                            }
                        } }
                    }
                    if editable && owner_changed {
                        Act { words: "Save who does it", first: !waits, on: move |_| {
                            if needs_role {
                                forms.write().refuse(&assign_form, "Say which role.");
                            } else {
                                assign("owner", QueryPayload::BoardAssign { task_id: t1.clone(), owner: owner.clone() });
                            }
                        } }
                    } else if can_start(&task) {
                        Act { words: "Start", first: true, off: f.busy(&form), on: move |_| start("run", QueryPayload::BoardStart { task_id: t2.clone() }) }
                    }
                    Act { words: "Add the note", off: note.is_empty(), on: move |_| comment("note", QueryPayload::BoardComment { task_id: t5.clone(), text: note_say.clone() }) }
                    if can_cancel(&task) {
                        Act { words: "Cancel the task", sure: "Yes, cancel it", on: move |_| cancel("run", QueryPayload::BoardCancel { task_id: t6.clone() }) }
                    }
                }
            }
        }
    }
}

#[component]
fn NewTaskPage() -> Element {
    let ws = use_context::<Sender>();
    let ui = use_context::<Signal<BoardUi>>();
    let mut forms = use_context::<Signal<Forms>>();
    let u = ui.read().clone();
    // The project the board is narrowed to, else the first.
    let first = u.project.clone().or_else(|| {
        let goal = u.goal.as_deref();
        u.snapshot.projects.iter().find(|p| goal.is_none_or(|g| p.goal_id == g)).map(|p| p.id.clone())
    });
    let first = first.unwrap_or_default();
    let who = forms.read().text(NEW_TASK, "who", "");
    let options = u.snapshot.projects.iter().map(|p| (p.id.clone(), p.title.clone())).collect::<Vec<_>>();
    rsx! {
        div { class: "page", div { class: "page-main", div { class: "form",
            FormText { form: NEW_TASK, field: "title", label: "Task", example: "Write the first chapter" }
            FormText { form: NEW_TASK, field: "about", label: "More about it", lines: 3 }
            FormPick { form: NEW_TASK, field: "project", label: "Project", saved: first.clone(), options }
            FormPick { form: NEW_TASK, field: "who", label: "Who does it", options: owners(&u.snapshot, "") }
            RoleName { form: NEW_TASK, field: "role", now: who, saved: "" }
            FormCheck { form: NEW_TASK, field: "review", label: "I look at it before it is done", saved: true }
        } } }
        FormFoot {
            form: NEW_TASK, save: "Add it",
            on_save: move |_| {
                let f = forms.peek().clone();
                let who = f.text(NEW_TASK, "who", "");
                let owner = owner_from_choice(&who, &f.text(NEW_TASK, "role", ""));
                match filled(&f.text(NEW_TASK, "title", "")) {
                    None => forms.write().refuse(NEW_TASK, "Say what the task is."),
                    Some(_) if who == "role" && owner.is_none() => forms.write().refuse(NEW_TASK, "Say which role."),
                    Some(title) => send_form(ws, forms, NEW_TASK, QueryPayload::BoardCreateTask { task: NewTask {
                        project_id: f.text(NEW_TASK, "project", &first), parent_task: None, title, description: f.text(NEW_TASK, "about", "").trim().to_string(),
                        owner, review_required: is_yes(&f, NEW_TASK, "review", true),
                    } }),
                }
            },
        }
    }
}

#[component]
fn NewProjectPage() -> Element {
    let ws = use_context::<Sender>();
    let ui = use_context::<Signal<BoardUi>>();
    let mut forms = use_context::<Signal<Forms>>();
    let u = ui.read().clone();
    let first = u.goal.clone().or_else(|| u.snapshot.goals.first().map(|g| g.id.clone())).unwrap_or_default();
    let options = u.snapshot.goals.iter().map(|g| (g.id.clone(), g.title.clone())).collect::<Vec<_>>();
    rsx! {
        div { class: "page", div { class: "page-main", div { class: "form",
            FormText { form: NEW_PROJECT, field: "title", label: "Project" }
            FormText { form: NEW_PROJECT, field: "about", label: "More about it", lines: 2 }
            FormPick { form: NEW_PROJECT, field: "goal", label: "For the goal", saved: first.clone(), options }
        } } }
        FormFoot {
            form: NEW_PROJECT, save: "Add it",
            on_save: move |_| {
                let f = forms.peek().clone();
                match filled(&f.text(NEW_PROJECT, "title", "")) {
                    None => forms.write().refuse(NEW_PROJECT, "It needs a name."),
                    Some(title) => send_form(ws, forms, NEW_PROJECT, QueryPayload::BoardCreateProject {
                        goal_id: f.text(NEW_PROJECT, "goal", &first), title, description: f.text(NEW_PROJECT, "about", "").trim().to_string(),
                    }),
                }
            },
        }
    }
}

#[component]
fn NewGoalPage() -> Element {
    let ws = use_context::<Sender>();
    let mut forms = use_context::<Signal<Forms>>();
    rsx! {
        div { class: "page", div { class: "page-main", div { class: "form",
            FormText { form: NEW_GOAL, field: "title", label: "Goal", example: "A book of family recipes" }
            FormText { form: NEW_GOAL, field: "about", label: "More about it", lines: 2 }
        } } }
        FormFoot {
            form: NEW_GOAL, save: "Add it",
            on_save: move |_| {
                let f = forms.peek().clone();
                match filled(&f.text(NEW_GOAL, "title", "")) {
                    None => forms.write().refuse(NEW_GOAL, "Say what the goal is."),
                    Some(title) => send_form(ws, forms, NEW_GOAL, QueryPayload::BoardCreateGoal { title, description: f.text(NEW_GOAL, "about", "").trim().to_string() }),
                }
            },
        }
    }
}

#[component]
fn AgentStrip(agent: Agent, in_loop: bool, open: bool, press: EventHandler<String>) -> Element {
    let ui = use_context::<Signal<BoardUi>>();
    let snap = ui.read().snapshot.clone();
    let id = agent.id.clone();
    let title = if agent.title.is_empty() { agent.name.clone() } else { format!("{}, {}", agent.name, agent.title) };
    let status = match (agent.paused, &agent.heartbeat) {
        (true, _) => "paused".to_string(),
        (_, Some(cron)) => words(cron),
        _ if agent.wake_on_assign => "wakes for a task".into(),
        _ => "wakes when told".into(),
    };
    let facts = vec![
        ("works as".to_string(), works_as_label(&agent.works_as, &snap.workspaces)),
        ("reports to".into(), agent.reports_to.as_ref().map_or_else(|| "you".into(), |b| agent_name(&snap.agents, b))),
        ("last woke".into(), agent.last_wake.map_or("never".into(), rel_time)),
    ];
    rsx! {
        Slip {
            kind: "agent", title, amount: sentence(&open_words(open_count(&snap.tasks, &agent.id))), status, tone: Tone::There, open, press: move |_| press.call(id.clone()),
            AgentForm { agent: agent.clone(),
                PairRows { pairs: facts }
                if in_loop {
                    p { class: "remark", "It reports to someone who reports back to it. Change who it reports to." }
                }
            }
        }
    }
}

/// Changes `agent`, or adds one. The children stand above the form.
#[component]
fn AgentForm(#[props(default)] agent: Option<Agent>, children: Element) -> Element {
    let ws = use_context::<Sender>();
    let ui = use_context::<Signal<BoardUi>>();
    let mut forms = use_context::<Signal<Forms>>();
    let snap = ui.read().snapshot.clone();
    let form = agent.as_ref().map_or_else(|| NEW_AGENT.to_string(), |a| format!("board/agent-{}", a.id));
    let name = agent.as_ref().map(|a| a.name.clone()).unwrap_or_default();
    let title = agent.as_ref().map(|a| a.title.clone()).unwrap_or_default();
    let works = agent.as_ref().map_or_else(|| "team".into(), |a| works_choice(&a.works_as));
    let role = match agent.as_ref().map(|a| &a.works_as) {
        Some(WorksAs::Role { name }) => name.clone(),
        _ => String::new(),
    };
    let boss = agent.as_ref().and_then(|a| a.reports_to.clone()).unwrap_or_default();
    let cron = agent.as_ref().and_then(|a| a.heartbeat.clone()).unwrap_or_default();
    let wake = agent.as_ref().is_some_and(|a| a.wake_on_assign);
    let own = agent.as_ref().map(|a| a.id.clone());
    let paused = agent.as_ref().is_some_and(|a| a.paused);
    let editing = agent.is_some();
    let mut bosses = vec![(String::new(), "You".to_string())];
    bosses.extend(snap.agents.iter().filter(|a| own.as_ref() != Some(&a.id)).map(|a| (a.id.clone(), a.name.clone())));
    if !boss.is_empty() && !bosses.iter().any(|(id, _)| *id == boss) {
        bosses.push((boss.clone(), format!("{boss} (removed)")));
    }
    let works_now = forms.read().text(&form, "works", &works);
    let save = {
        let (form, name, title, works, role, boss, cron) = (form.clone(), name.clone(), title.clone(), works.clone(), role.clone(), boss.clone(), cron.clone());
        move |_| {
            let f = forms.peek().clone();
            let get = |field: &str, saved: &str| f.text(&form, field, saved);
            let (new_name, new_works, new_role) = (get("name", &name), get("works", &works), get("role", &role));
            let heartbeat = match When::or_never(Some(cron.as_str()).filter(|c| !c.is_empty())).cron(&f, &form) {
                Ok(h) => h,
                Err(why) => return forms.write().refuse(&form, why),
            };
            if new_name.trim().is_empty() {
                return forms.write().refuse(&form, "It needs a name.");
            }
            if new_works == "role" && new_role.trim().is_empty() {
                return forms.write().refuse(&form, "Say which role.");
            }
            let agent = agent_payload(&new_name, &get("title", &title), &new_works, &new_role, &get("boss", &boss), &heartbeat, is_yes(&f, &form, "wake", wake), editing);
            let payload = if editing { QueryPayload::BoardEditAgent { name: name.clone(), agent } } else { QueryPayload::BoardCreateAgent { agent } };
            send_form(ws, forms, &form, payload);
        }
    };
    let (run_form, wake_form) = (format!("{form}/run"), format!("{form}/run"));
    let (n_pause, n_wake) = (name.clone(), name.clone());
    rsx! {
        div { class: "page", div { class: "page-main",
            {children}
            div { class: "form",
                FormText { form: form.clone(), field: "name", label: "Name", saved: name.clone(), example: "ana", help: "Letters, digits, - and _." }
                FormText { form: form.clone(), field: "title", label: "What it is for", saved: title.clone(), example: "Looks after the garden" }
                FormPick { form: form.clone(), field: "works", label: "Works as", saved: works.clone(), options: workers(&snap, &works) }
                RoleName { form: form.clone(), field: "role", now: works_now, saved: role.clone() }
                FormPick { form: form.clone(), field: "boss", label: "Reports to", saved: boss.clone(), options: bosses }
                WhenRows { form: form.clone(), cron: cron.clone(), never: true }
                FormCheck { form: form.clone(), field: "wake", label: "It wakes when it gets a task", saved: wake }
            }
        } }
        FormFoot { form: form.clone(), save: if editing { "Save" } else { "Add it" }, on_save: save,
            if editing {
                Act { words: if paused { "Go on" } else { "Pause" }, on: move |_| {
                    let name = n_pause.clone();
                    send_form(ws, forms, &run_form, if paused { QueryPayload::BoardResumeAgent { name } } else { QueryPayload::BoardPauseAgent { name } });
                } }
                Act { words: "Wake it now", off: paused, on: move |_| send_form(ws, forms, &wake_form, QueryPayload::BoardWakeAgent { name: n_wake.clone() }) }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aivyx_ipc::board::{Goal, Project};

    fn task(id: &str, project: &str, state: TaskState, updated: u64) -> Task {
        Task {
            id: id.into(),
            project_id: project.into(),
            parent_task: None,
            title: id.into(),
            description: String::new(),
            owner: None,
            review_required: true,
            state,
            thread: vec![],
            active_run: None,
            created_at: 0,
            updated_at: updated,
        }
    }

    fn proj(id: &str, goal: &str) -> Project {
        Project {
            id: id.into(),
            goal_id: goal.into(),
            title: id.into(),
            description: String::new(),
            created_at: 0,
            updated_at: 0,
        }
    }

    fn snap() -> BoardSnapshot {
        BoardSnapshot {
            workspaces: vec![],
            agents: vec![],
            goals: vec![Goal {
                id: "g1".into(),
                title: "G1".into(),
                description: String::new(),
                created_at: 0,
                updated_at: 0,
            }],
            projects: vec![proj("p1", "g1"), proj("p2", "g2")],
            tasks: vec![
                task("a", "p1", TaskState::Todo, 1),
                task("b", "p1", TaskState::Todo, 5),
                task("c", "p2", TaskState::Todo, 3),
                task("d", "p2", TaskState::Review, 2),
                task("e", "p1", TaskState::Review, 2),
            ],
        }
    }

    fn ids(v: Vec<&Task>) -> Vec<&str> {
        v.into_iter().map(|t| t.id.as_str()).collect()
    }

    #[test]
    fn filters_by_goal_and_project() {
        let s = snap();
        assert_eq!(
            ids(tasks_in(&s, TaskState::Todo, None, None)),
            ["b", "c", "a"]
        );
        assert_eq!(
            ids(tasks_in(&s, TaskState::Todo, Some("g1"), None)),
            ["b", "a"]
        );
        assert_eq!(ids(tasks_in(&s, TaskState::Todo, Some("g2"), None)), ["c"]);
        assert_eq!(ids(tasks_in(&s, TaskState::Todo, None, Some("p2"))), ["c"]);
        assert!(tasks_in(&s, TaskState::Todo, Some("g1"), Some("p2")).is_empty());
        assert!(tasks_in(&s, TaskState::Done, None, None).is_empty());
    }

    #[test]
    fn counts_review() {
        assert_eq!(review_count(&snap()), 2);
        assert_eq!(review_count(&BoardSnapshot::default()), 0);
    }

    #[test]
    fn labels_owners() {
        assert_eq!(owner_label(None, &[], &[]), "Nobody yet");
        assert_eq!(owner_label(Some(&TaskOwner::Team), &[], &[]), "The team");
        assert_eq!(
            owner_label(
                Some(&TaskOwner::Role {
                    name: "coder".into()
                }),
                &[],
                &[]
            ),
            "The role coder"
        );
        let agents = [agent("a-1", "ana", None)];
        let owned = TaskOwner::Agent { id: "a-1".into() };
        assert_eq!(owner_label(Some(&owned), &agents, &[]), "ana");
        assert_eq!(owner_label(Some(&owned), &[], &[]), "a-1");
    }

    #[test]
    fn owner_picker_round_trips() {
        assert_eq!(owner_from_choice("", "x"), None);
        assert_eq!(owner_from_choice("team", ""), Some(TaskOwner::Team));
        assert_eq!(owner_from_choice("role", "  "), None);
        assert_eq!(
            owner_from_choice("role", " dev "),
            Some(TaskOwner::Role { name: "dev".into() })
        );
        assert_eq!(owner_choice(None), "");
        assert_eq!(owner_choice(Some(&TaskOwner::Team)), "team");
        assert_eq!(owner_from_choice("agent:", ""), None);
        assert_eq!(
            owner_choice(Some(&TaskOwner::Role { name: "a".into() })),
            "role"
        );
    }

    #[test]
    fn an_agent_owner_survives_the_picker() {
        let owner = TaskOwner::Agent { id: "a-1".into() };
        let choice = owner_choice(Some(&owner));
        assert_eq!(choice, "agent:a-1");
        assert_eq!(owner_from_choice(&choice, ""), Some(owner));
    }

    fn agent(id: &str, name: &str, reports_to: Option<&str>) -> Agent {
        Agent {
            id: id.into(),
            name: name.into(),
            title: String::new(),
            reports_to: reports_to.map(Into::into),
            works_as: WorksAs::Team,
            heartbeat: None,
            wake_on_assign: false,
            paused: false,
            last_wake: None,
            created_at: 0,
            updated_at: 0,
        }
    }

    fn rows(agents: &[Agent]) -> Vec<(usize, String, bool)> {
        agent_tree(agents)
            .into_iter()
            .map(|(d, a, l)| (d, a.name.clone(), l))
            .collect()
    }


    fn ws(id: &str, name: &str) -> Workspace {
        Workspace {
            id: id.into(),
            name: name.into(),
            path: format!("/w/{name}"),
            created_at: 0,
        }
    }

    #[test]
    fn coder_owners_label_and_survive_the_picker() {
        let list = [ws("w-1", "site")];
        let owner = TaskOwner::Coder {
            workspace: "w-1".into(),
        };
        assert_eq!(owner_label(Some(&owner), &[], &list), "The coder in site");
        assert_eq!(owner_label(Some(&owner), &[], &[]), "The coder in w-1");
        let choice = owner_choice(Some(&owner));
        assert_eq!(choice, "coder:w-1");
        assert_eq!(owner_from_choice(&choice, ""), Some(owner));
        assert_eq!(owner_from_choice("coder:", ""), None);
        assert_eq!(gone_workspace("coder:w-1", &list), None);
        assert_eq!(gone_workspace("coder:w-9", &list), Some("w-9"));
        assert_eq!(gone_workspace("team", &list), None);
    }

    #[test]
    fn a_removed_agent_owner_survives_the_picker() {
        let list = [agent("a-1", "ann", None)];
        assert_eq!(gone_agent("agent:a-1", &list), None);
        assert_eq!(gone_agent("agent:a-9", &list), Some("a-9"));
        assert_eq!(gone_agent("agent:", &list), None);
        assert_eq!(gone_agent("team", &list), None);
    }

    #[test]
    fn a_coder_agent_passes_through_the_form_unchanged() {
        let works = WorksAs::Coder {
            workspace: "w-1".into(),
        };
        let choice = works_choice(&works);
        assert_eq!(choice, "coder:w-1");
        let p = agent_payload("ana", "", &choice, "", "", "", false, true);
        assert_eq!(p.works_as, Some(works));
        assert_eq!(works_choice(&WorksAs::Team), "team");
        assert_eq!(
            works_from_choice(&works_choice(&WorksAs::Role { name: "dev".into() }), "dev"),
            WorksAs::Role { name: "dev".into() }
        );
        assert_eq!(works_from_choice("coder:", ""), WorksAs::Team);
        assert_eq!(
            works_as_label(&WorksAs::Coder { workspace: "w-1".into() }, &[ws("w-1", "site")]),
            "the coder in site"
        );
    }

    #[test]
    fn workspace_rows_count_direct_and_agent_tasks() {
        let list = [ws("w-2", "zed"), ws("w-1", "site")];
        let mut worker = agent("a-1", "ana", None);
        worker.works_as = WorksAs::Coder {
            workspace: "w-1".into(),
        };
        let mut t1 = task("t1", "p", TaskState::Running, 1);
        t1.owner = Some(TaskOwner::Coder {
            workspace: "w-1".into(),
        });
        let mut t2 = task("t2", "p", TaskState::Todo, 1);
        t2.owner = Some(TaskOwner::Agent { id: "a-1".into() });
        let mut t3 = task("t3", "p", TaskState::Done, 1);
        t3.owner = Some(TaskOwner::Coder {
            workspace: "w-1".into(),
        });
        let rows = workspace_rows(&list, &[t1, t2, t3], &[worker]);
        assert_eq!(rows[0].name, "site");
        assert_eq!((rows[0].busy, rows[0].open), (true, 2));
        assert_eq!(rows[1].name, "zed");
        assert_eq!((rows[1].busy, rows[1].open), (false, 0));
    }
    #[test]
    fn the_tree_nests_and_sorts_by_name() {
        let agents = [
            agent("a-1", "zed", None),
            agent("a-2", "mid", None),
            agent("a-3", "amy", Some("a-1")),
            agent("a-4", "bob", Some("a-1")),
            agent("a-5", "orphan", Some("a-gone")),
        ];
        assert_eq!(
            rows(&agents),
            [
                (0, "mid".to_string(), false),
                (0, "orphan".to_string(), false),
                (0, "zed".to_string(), false),
                (1, "amy".to_string(), false),
                (1, "bob".to_string(), false),
            ]
        );
    }

    #[test]
    fn a_stored_loop_renders_each_agent_once_marked() {
        let agents = [
            agent("a-1", "zed", Some("a-2")),
            agent("a-2", "amy", Some("a-1")),
            agent("a-3", "kid", Some("a-1")),
        ];
        let r = rows(&agents);
        assert_eq!(r.len(), 3);
        assert_eq!(r[0], (0, "amy".to_string(), true));
        assert!(r.iter().all(|(_, _, l)| *l));
        assert!(agent_tree(&[]).is_empty());
    }

    #[test]
    fn counts_open_tasks_per_agent() {
        let mut a = task("a", "p", TaskState::Todo, 0);
        a.owner = Some(TaskOwner::Agent { id: "a-1".into() });
        let mut b = task("b", "p", TaskState::Review, 0);
        b.owner = a.owner.clone();
        let mut c = task("c", "p", TaskState::Done, 0);
        c.owner = a.owner.clone();
        let mut d = task("d", "p", TaskState::Running, 0);
        d.owner = Some(TaskOwner::Agent { id: "a-2".into() });
        let tasks = [a, b, c, d, task("e", "p", TaskState::Todo, 0)];
        assert_eq!(open_count(&tasks, "a-1"), 2);
        assert_eq!(open_count(&tasks, "a-2"), 1);
        assert_eq!(open_count(&tasks, "a-9"), 0);
        assert_eq!(agent_name(&[agent("a-1", "ana", None)], "a-1"), "ana");
        assert_eq!(agent_name(&[], "a-1"), "a-1");
    }

    #[test]
    fn the_agent_form_clears_only_on_edit() {
        let create = agent_payload(" ana ", "Lead", "role", " dev ", "", "", true, false);
        assert_eq!(create.name.as_deref(), Some("ana"));
        assert_eq!(create.works_as, Some(WorksAs::Role { name: "dev".into() }));
        assert!(!create.clear_heartbeat && !create.clear_reports_to);
        assert_eq!(create.heartbeat, None);
        let edit = agent_payload("ana", "", "team", "", "", " ", false, true);
        assert_eq!(edit.works_as, Some(WorksAs::Team));
        assert!(edit.clear_heartbeat && edit.clear_reports_to);
        let kept = agent_payload("ana", "", "team", "", "a-2", "0 9 * * *", false, true);
        assert_eq!(kept.reports_to.as_deref(), Some("a-2"));
        assert_eq!(kept.heartbeat.as_deref(), Some("0 9 * * *"));
        assert!(!kept.clear_heartbeat && !kept.clear_reports_to);
    }

    #[test]
    fn describes_entries() {
        assert_eq!(entry_line(&EntryKind::Comment { text: "hi".into() }), "hi");
        assert_eq!(
            entry_line(&EntryKind::StateChange {
                from: TaskState::Todo,
                to: TaskState::Running
            }),
            "From to do to working."
        );
        let run = EntryKind::Run {
            mission_id: "m".into(),
            outcome: RunOutcome::Succeeded,
            answer: String::new(),
            tokens: 120,
            cost_usd: Some(0.5),
        };
        assert_eq!(entry_line(&run), "Done, 120 tokens, $0.50.");
        let answered = EntryKind::Run {
            mission_id: "b-1".into(),
            outcome: RunOutcome::Succeeded,
            answer: "Two lines.".into(),
            tokens: 7,
            cost_usd: None,
        };
        assert_eq!(entry_line(&answered), "Done, 7 tokens.\nTwo lines.");
        let failed = EntryKind::Run {
            mission_id: "m".into(),
            outcome: RunOutcome::Failed {
                reason: "timed out".into(),
            },
            answer: String::new(),
            tokens: 0,
            cost_usd: None,
        };
        assert_eq!(entry_line(&failed), "It failed: timed out.");
        let free = EntryKind::Run {
            mission_id: "m".into(),
            outcome: RunOutcome::Interrupted,
            answer: String::new(),
            tokens: 0,
            cost_usd: None,
        };
        assert_eq!(entry_line(&free), "Interrupted.");
        assert_eq!(author_label(&Author::Operator), "you");
        assert_eq!(
            author_label(&Author::Agent {
                mission_id: "m".into()
            }),
            "worker"
        );
    }

    #[test]
    fn actions_follow_the_state() {
        let mut t = task("a", "p1", TaskState::Todo, 0);
        assert!(!can_start(&t));
        t.owner = Some(TaskOwner::Team);
        assert!(can_start(&t) && can_cancel(&t) && !can_review(&t));
        t.state = TaskState::Review;
        assert!(!can_start(&t) && can_review(&t) && can_cancel(&t));
        t.state = TaskState::Running;
        assert!(!can_start(&t) && can_cancel(&t));
        t.state = TaskState::Done;
        assert!(!can_cancel(&t));
    }

    #[test]
    fn someone_who_was_removed_stays_a_choice() {
        let s = snap();
        assert!(owners(&s, "agent:a-9").contains(&("agent:a-9".into(), "a-9 (removed)".into())));
        assert!(owners(&s, "coder:w-9").iter().any(|(v, _)| v == "coder:w-9"));
        assert_eq!(owners(&s, "team").iter().filter(|(v, _)| v == "team").count(), 1);
    }

    #[test]
    fn a_goal_that_is_gone_no_longer_narrows_the_board() {
        let mut ui = BoardUi { goal: Some("gone".into()), project: Some("p1".into()), ..Default::default() };
        ui.on_snapshot(snap());
        assert_eq!((ui.goal, ui.project), (None, Some("p1".into())));
    }
}
