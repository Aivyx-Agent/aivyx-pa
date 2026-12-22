//! Playbooks (A28) — `playbook.run` in the turn loop.
//!
//! The agent plans the call itself (`aivyx_playbooks::Playbook::plan`): the
//! plan text is what the operator approves, once, through the normal
//! approval flow (`RequiresEscalation` → `seek_approval`). The approved
//! re-run plans again, checks the plan text is still the one shown, and runs
//! every step through `run_tool_call` with `operator_approved` set, so each
//! step still gets the schema check, role allowlist, capability check, rate
//! gate, secret substitution and scrubbing, checkpoint and audit of any other
//! call. A step can't start another playbook.
//!
//! What the one approval doesn't cover: a step falls back to its own ask
//! (the operator sees it with its input as it will run, and the ask is
//! never parked) when the run is injection-tainted (an earlier step's
//! output, or a tool output earlier in the same turn, tripped Picket) and
//! the step reaches the network, sends something out or runs a command;
//! when it runs a command with a value captured at run time (`{{var:…}}`,
//! which the plan text never showed) that isn't a plain word; or when it
//! writes a captured value to a place where code runs later (Portcullis's
//! persistence targets). A run with no one to ask (a schedule, or a channel
//! that can't) fails that step instead, at once (no retries). See
//! [`Steps::why_ask`].

use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;

use aivyx_playbooks::template::{Kind, map_strings, substitute, walk_strings};

use aivyx_playbooks::{
    Check, CheckWord, OnFail, Plan, RunOutcome, StepExecutor, StepOutcome, StepReport,
};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{ConcreteAgent, TurnCallEnv};
use crate::{
    AivyxError, AuditTag, MessageOrigin, PLAYBOOK_NESTED, PLAYBOOK_NOT_UNATTENDED,
    PLAYBOOK_PEER_REFUSAL, PLAYBOOK_RUN_TOOL, PlaybookHost, PlaybookRunBy, ToolId, ToolOutcome,
    TurnId, Verification,
};

/// How many shown plans are remembered (oldest dropped first).
const SHOWN_PLANS_KEPT: usize = 64;

const NESTED: &str = PLAYBOOK_NESTED;
const CHANGED: &str = "the playbook plans differently from the one you approved \
     (its file, params or field notes changed); nothing ran. Ask for the run again to see \
     the new plan.";
const NOT_SHOWN: &str = "there's no record of the plan you were shown for this run (pa \
     restarted, or many other runs were asked for meanwhile), so the approval can't say what \
     it approved; nothing ran. Ask for the run again: its plan will be shown fresh.";
const CANCELLED: &str = "the run was cancelled; this step's tool didn't run";
/// Appended to the plan's ask when an earlier ask for the same call, not
/// yet approved, came in a batch whose other output tripped Picket.
const STILL_TAINTED: &str = "\nNote: an earlier ask for this same run, not yet approved, \
     came after a tool output flagged by the injection scan (Picket), so this run starts \
     tainted: its network, outbound and command steps will ask on their own first.\n";

/// Bases that reach the network or send something out, beyond the `net.*`
/// and `web.*` areas (Rampart's network tools, `egress.rs`) and the
/// integration sends and writes ([`aivyx_capability::is_withheld_integration_base`]):
/// notices and messages leaving pa, an MCP server's tools (any of which may
/// be remote), and an order leaving the building (`IRREVERSIBLE_BASES`).
const OUTBOUND_BASES: &[&str] = &[
    "channel.send",
    "notify.send",
    "notify.dispatch",
    "mcp.call",
    "kitchen.order.send",
];

/// Whether a call needing `base` (aimed at `target`) reaches the network
/// or sends something out of this machine.
fn is_outbound(base: &str, target: Option<&aivyx_secrets::SecretTarget>) -> bool {
    use aivyx_secrets::SecretTarget;
    matches!(target, Some(SecretTarget::Url(_) | SecretTarget::Host(_)))
        || base.starts_with("net.")
        || base.starts_with("web.")
        || aivyx_capability::is_withheld_integration_base(base)
        || OUTBOUND_BASES.contains(&base)
}

/// Whether a call needing `base` (aimed at `target`) runs a command: a
/// shell command or a spawned process.
fn is_command(base: &str, target: Option<&aivyx_secrets::SecretTarget>) -> bool {
    matches!(target, Some(aivyx_secrets::SecretTarget::Command(_)))
        || base == "shell.exec"
        || base == "shell.spawn"
}

/// Whether a captured value is a plain word a command can take as it is:
/// letters, digits and `._@:+/=,-` only (no quote, space, `$`, backtick,
/// glob, redirect or separator), and not starting with `-` (an option).
fn is_plain_token(s: &str) -> bool {
    !s.is_empty()
        && !s.starts_with('-')
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || "._@:+/=,-".contains(c))
}

/// Where a call's input says to write code that runs later, if anywhere:
/// any string in it (a path, a command, an argument) or its target path
/// naming a Portcullis persistence location.
fn code_later_target(
    input: &Value,
    target: Option<&aivyx_secrets::SecretTarget>,
) -> Option<String> {
    let mut hit = None;
    walk_strings(input, &mut |s| {
        if hit.is_none() {
            hit = crate::sensitive_paths::persistence_target_in(s);
        }
    });
    hit.or_else(|| match target {
        Some(aivyx_secrets::SecretTarget::Path(p)) => {
            crate::sensitive_paths::persistence_target_in(&p.to_string_lossy())
        }
        _ => None,
    })
}

/// Whether `got` (a step's input as the crate's runner substituted it)
/// could come from `template` (the planned input): the same shape, every
/// string equal but for its `{{var:…}}` placeholders, each standing for a
/// non-empty value (a capture is never empty and never holds `{{`).
fn could_be(template: &Value, got: &Value) -> bool {
    captured_values(template, got).is_some()
}

/// The values `got` holds in place of `template`'s `{{var:…}}`
/// placeholders, in order, if `got` could come from `template` (see
/// [`could_be`]). Where a value could be split more than one way, each
/// placeholder takes the shortest (the alignment [`could_be`] uses).
fn captured_values(template: &Value, got: &Value) -> Option<Vec<String>> {
    let mut out = Vec::new();
    collect_values(template, got, &mut out).then_some(out)
}

fn collect_values(template: &Value, got: &Value, out: &mut Vec<String>) -> bool {
    match (template, got) {
        (Value::String(t), Value::String(g)) => match string_values(t, g) {
            Some(v) => {
                out.extend(v.into_iter().map(str::to_string));
                true
            }
            None => false,
        },
        (Value::Array(t), Value::Array(g)) => {
            t.len() == g.len() && t.iter().zip(g).all(|(t, g)| collect_values(t, g, out))
        }
        (Value::Object(t), Value::Object(g)) => {
            t.len() == g.len()
                && t.iter()
                    .all(|(k, t)| g.get(k).is_some_and(|g| collect_values(t, g, out)))
        }
        (t, g) => t == g,
    }
}

/// The literal pieces of `t` between its `{{var:…}}` placeholders.
fn var_literals(t: &str) -> Vec<&str> {
    let mut pieces = Vec::new();
    let mut rest = t;
    while let Some(start) = rest.find("{{var:") {
        let Some(len) = rest[start..].find("}}") else {
            break;
        };
        pieces.push(&rest[..start]);
        rest = &rest[start + len + 2..];
    }
    pieces.push(rest);
    pieces
}

/// The values in `g` standing for `t`'s placeholders, if `g` could come
/// from `t`.
fn string_values<'g>(t: &str, g: &'g str) -> Option<Vec<&'g str>> {
    let pieces = var_literals(t);
    if pieces.len() == 1 {
        return (t == g).then(Vec::new);
    }
    let (first, last) = (pieces[0], pieces[pieces.len() - 1]);
    let mut rest = g.strip_prefix(first)?;
    let mut values = Vec::with_capacity(pieces.len() - 1);
    // Each placeholder takes at least one character; the leftmost place
    // for each following literal leaves the most room for the rest.
    for piece in &pieces[1..pieces.len() - 1] {
        let c = rest.chars().next()?;
        let after = &rest[c.len_utf8()..];
        let at = after.find(piece)?;
        values.push(&rest[..c.len_utf8() + at]);
        rest = &after[at + piece.len()..];
    }
    if rest.len() > last.len() && rest.ends_with(last) {
        values.push(&rest[..rest.len() - last.len()]);
        Some(values)
    } else {
        None
    }
}

fn uses_capture(input: &Value) -> bool {
    let mut found = false;
    walk_strings(input, &mut |s| found |= s.contains("{{var:"));
    found
}

/// The plan text each escalated `playbook.run` call showed, by call digest
/// (`confirm::call_digest`: tool, arguments, scope). The approved re-run
/// must plan to the same text, so an edit to the playbook file (or a field
/// note) while the operator was deciding can't change what runs.
///
/// Each record also keeps whether the call came in a batch where another
/// tool output tripped Picket: every way the run can be approved (in-line,
/// parked, the operator's reply on a channel that can't ask) goes through
/// [`Self::take`], so the run keeps that taint whenever it is approved.
#[derive(Default)]
pub(super) struct ShownPlans(Mutex<Shown>);

#[derive(Default)]
pub(super) struct Shown {
    records: VecDeque<ShownPlan>,
    /// How many records were ever made: each record's `seq`.
    made: u64,
}

struct ShownPlan {
    call: [u8; 32],
    text: [u8; 32],
    turn: TurnId,
    seq: u64,
    tainted: bool,
}

impl ShownPlans {
    /// Record `text` as the plan shown for `call` (replacing an earlier
    /// record of the same call). A taint on the earlier record is kept: a
    /// clean re-ask of the same call (a routine firing again, the model
    /// repeating it) can't untaint an approval still pending for it. Returns
    /// whether the new record is tainted.
    fn record(&self, call: [u8; 32], text: &str, turn: TurnId) -> bool {
        let Ok(mut s) = self.0.lock() else {
            return false;
        };
        let tainted = s.records.iter().any(|r| r.call == call && r.tainted);
        s.records.retain(|r| r.call != call);
        s.made += 1;
        let seq = s.made;
        s.records.push_back(ShownPlan {
            call,
            text: hash(text),
            turn,
            seq,
            tainted,
        });
        while s.records.len() > SHOWN_PLANS_KEPT {
            s.records.pop_front();
        }
        tainted
    }

    /// A mark to pass to [`Self::taint_since`]: records made after it.
    pub(super) fn mark(&self) -> u64 {
        self.0.lock().map(|s| s.made).unwrap_or(u64::MAX)
    }

    /// The batch `turn` just ran (records made since `mark`) had a tool
    /// output that tripped Picket: its `playbook.run` calls keep the taint.
    pub(super) fn taint_since(&self, turn: TurnId, mark: u64) {
        let Ok(mut s) = self.0.lock() else { return };
        for r in s.records.iter_mut() {
            if r.turn == turn && r.seq > mark {
                r.tainted = true;
            }
        }
    }

    /// Whether `text` is the plan shown for `call`, and whether that call's
    /// batch was injection-tainted, consuming the entry. `None`: nothing was
    /// recorded for it here (an approval parked before a restart).
    fn take(&self, call: [u8; 32], text: &str) -> Option<(bool, bool)> {
        let mut s = self.0.lock().ok()?;
        let i = s.records.iter().position(|r| r.call == call)?;
        let r = s.records.remove(i)?;
        Some((r.text == hash(text), r.tainted))
    }
}

fn hash(text: &str) -> [u8; 32] {
    Sha256::digest(text.as_bytes()).into()
}

fn failed(tool: ToolId, detail: impl Into<String>) -> ToolOutcome {
    ToolOutcome::Failed(AivyxError::Tool {
        tool,
        detail: detail.into(),
    })
}

/// `params` as the call gave them: an object of strings, or absent.
fn params_of(input: &Value) -> Result<BTreeMap<String, String>, String> {
    match input.get("params") {
        None | Some(Value::Null) => Ok(BTreeMap::new()),
        Some(Value::Object(m)) => m
            .iter()
            .map(|(k, v)| match v {
                Value::String(s) => Ok((k.clone(), s.clone())),
                _ => Err(format!("param {k:?} must be a string")),
            })
            .collect(),
        Some(_) => Err("params must be an object of strings".into()),
    }
}

/// A finished call as the step loop sees it. `untrusted`: the output was
/// fenced for the model (`fence_untrusted_output`); the check reads the data.
fn step_outcome(outcome: ToolOutcome, untrusted: bool) -> StepOutcome {
    let fail = |text: String| StepOutcome {
        ok: false,
        exit: None,
        text,
    };
    match outcome {
        ToolOutcome::Completed { mut output, .. } => {
            if untrusted
                && let Some(obj) = output.as_object_mut()
                && obj.contains_key("aivyx_untrusted_content_warning")
                && let Some(data) = obj.remove("data")
            {
                output = data;
            }
            let exit = output.get("exit_code").and_then(Value::as_i64);
            // `shell.exec` answers `{cmd, stdout, stderr, exit_code, …}`: its
            // checks and captures read what the command printed, not the
            // command line echoed back.
            let text = match &output {
                Value::String(s) => s.clone(),
                Value::Object(m) if m.get("stdout").is_some_and(Value::is_string) => {
                    m["stdout"].as_str().unwrap_or_default().to_string()
                }
                other => other.to_string(),
            };
            StepOutcome {
                ok: true,
                exit,
                text,
            }
        }
        ToolOutcome::Failed(AivyxError::Tool { detail, .. }) => fail(detail),
        ToolOutcome::Failed(e) => fail(e.to_string()),
        ToolOutcome::Denied { scope, .. } => {
            fail(format!("the capability `{scope}` is not granted"))
        }
        ToolOutcome::NotInRole { tool_name } => {
            fail(format!("the active role doesn't allow `{tool_name}`"))
        }
        ToolOutcome::RateLimited { reason, .. }
        | ToolOutcome::RequiresEscalation { reason, .. } => fail(reason),
    }
}

/// Runs each step through the agent's normal per-call path.
struct Steps<'a, 'e> {
    agent: &'a ConcreteAgent,
    env: &'a TurnCallEnv<'e>,
    plan: &'a Plan,
    /// Whether a step that needs its own approval may ask the channel
    /// (`false` for a schedule run: nobody is there to answer).
    may_ask: bool,
    /// The run's id, for each step's audit event.
    run_id: &'a str,
    state: Mutex<RunState>,
}

/// Which call a step's own approval (and attempt count) is kept for.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord)]
enum Decided {
    /// The planned step at this index (all its attempts).
    Step(usize),
    /// A call no planned step could have become: its tool and input.
    Call(String),
}

impl Decided {
    fn of(tool: &str, input: &Value, at: Option<(usize, usize)>) -> Self {
        match at {
            Some((i, _)) => Decided::Step(i),
            None => Decided::Call(format!("{tool} {input}")),
        }
    }
}

/// What the step loop learns as the run goes.
#[derive(Default)]
struct RunState {
    /// The plan index of the step last run (the runner goes in order, a
    /// retry runs the same step again).
    cursor: usize,
    /// Whose output tripped Picket first ("step 2", "a tool call earlier in
    /// this turn"): the run is tainted.
    tainted: Option<String>,
    /// Steps whose output tripped Picket, by number, for their report lines.
    flagged: Vec<usize>,
    /// A call no planned step could have become tripped Picket: a run-level
    /// note says so.
    flagged_unplaced: bool,
    /// A step's own approval, decided once for all its attempts: `Ok`
    /// approved, `Err` why it can't run.
    decided: BTreeMap<Decided, Result<(), String>>,
    /// Attempts so far, by planned step (or, unplaced, by tool and input).
    attempts: BTreeMap<Decided, u32>,
    /// The step just refused for want of approval would be retried: the
    /// runner's next `cancelled()` check (its retry check) says stop.
    stop_retry: bool,
    /// The runner read `stop_retry` as "stop": it ends the run as
    /// `CancelledAt` that step, which was declined, not cancelled.
    declined_stop: bool,
}

/// Where a call sits in the plan, as far as the executor can tell.
struct Place {
    /// The planned step (index, number), if one could have become it.
    at: Option<(usize, usize)>,
    /// Every planned step from the cursor that could have become it.
    candidates: Vec<usize>,
}

impl Place {
    /// Whether the call's input holds a captured value: any candidate's
    /// planned input holds a `{{var:…}}`; a call no planned step could have
    /// become counts too (fail safe).
    fn fed(&self, plan: &Plan) -> bool {
        self.at.is_none()
            || self
                .candidates
                .iter()
                .any(|&i| uses_capture(&plan.steps[i].step.input))
    }
}

impl Steps<'_, '_> {
    /// Which planned step this call is. The runner gives only the tool and
    /// the substituted input: the step is the first, from the last one run,
    /// whose planned input could have become this one.
    fn locate(&self, tool: &str, input: &Value) -> Place {
        let cursor = self.state.lock().map(|s| s.cursor).unwrap_or(0);
        let candidates: Vec<usize> = (cursor..self.plan.steps.len())
            .filter(|&i| {
                let p = &self.plan.steps[i];
                p.step.tool == tool && could_be(&p.step.input, input)
            })
            .collect();
        let at = candidates.first().map(|&i| (i, self.plan.steps[i].n));
        if let Some((i, _)) = at
            && let Ok(mut s) = self.state.lock()
        {
            s.cursor = i;
        }
        Place { at, candidates }
    }

    /// Why this step needs the operator's own approval on top of the plan's,
    /// if it does (A28, what the one approval covers):
    ///
    /// - the run is tainted (an earlier step's output, or a tool output
    ///   earlier in the turn, tripped Picket) and the step reaches the
    ///   network or sends something out ([`is_outbound`]) or runs a command
    ///   ([`is_command`]); or
    /// - it runs a command and a value captured into its input is not a
    ///   plain word ([`is_plain_token`]; a call the plan can't place counts,
    ///   its values unknown); or
    /// - its input holds a captured value and it writes to a place where
    ///   code runs later ([`code_later_target`]; a read-only base never
    ///   writes).
    fn why_ask(&self, tool: &dyn crate::Tool, input: &Value, place: &Place) -> Option<String> {
        let base = tool.required_scope(input).base().to_string();
        let target = tool.secret_target(input);
        let command = is_command(&base, target.as_ref());
        let tainted = self.state.lock().ok().and_then(|s| s.tainted.clone());
        if let Some(by) = tainted {
            let what = if command {
                Some("runs a command")
            } else if is_outbound(&base, target.as_ref()) {
                Some("reaches the network or sends something out")
            } else {
                None
            };
            if let Some(what) = what {
                return Some(format!(
                    "the output of {by} was flagged by the injection scan (Picket) as a \
                     likely prompt injection, and this step {what} (`{base}`)"
                ));
            }
        }
        if !place.fed(self.plan) {
            return None;
        }
        if command {
            let plain = place.at.is_some()
                && place.candidates.iter().all(|&i| {
                    captured_values(&self.plan.steps[i].step.input, input)
                        .is_some_and(|v| v.iter().all(|v| is_plain_token(v)))
                });
            if !plain {
                return Some(format!(
                    "its input holds a value captured from an earlier step's output at run \
                     time (not shown in the plan you approved) that isn't a plain word, and \
                     it runs a command (`{base}`)"
                ));
            }
        }
        if !aivyx_capability::is_read_only_base(&base)
            && let Some(hit) = code_later_target(input, target.as_ref())
        {
            return Some(format!(
                "its input holds a value captured from an earlier step's output at run \
                 time (not shown in the plan you approved), and it writes where code runs \
                 later ({hit})"
            ));
        }
        None
    }

    /// Ask for this step's own approval, once per step (or, for a call the
    /// plan can't place, once per tool and input). `Err`: why it can't run.
    /// The ask is never parked: a parked step could later run on its own,
    /// outside its run.
    async fn approve(
        &self,
        tool: &dyn crate::Tool,
        input: &Value,
        at: Option<(usize, usize)>,
        why: &str,
    ) -> Result<(), String> {
        let key = Decided::of(tool.name(), input, at);
        if let Some(d) = self
            .state
            .lock()
            .ok()
            .and_then(|s| s.decided.get(&key).cloned())
        {
            return d;
        }
        let step = at.map_or("this step".to_string(), |(_, n)| format!("step {n}"));
        let name = tool.name();
        let decision = if !self.may_ask {
            Err(format!(
                "{step} ({name}) needs your approval because {why}; a schedule run has no one \
                 to ask, so it didn't run"
            ))
        } else {
            let reason = format!(
                "Playbook {}: {step} ({name}) needs your approval on its own because {why}.",
                self.plan.name
            );
            match self
                .agent
                .ask_operator(self.env, tool, input, &reason, true)
                .await
            {
                Some(crate::Approval::Approved) => Ok(()),
                Some(crate::Approval::TimedOut) => Err(format!(
                    "{step} ({name}) needs your approval because {why}; {}",
                    super::approval_timed_out_detail()
                )),
                Some(crate::Approval::Denied) => Err(format!(
                    "{step} ({name}) needs your approval because {why}; you declined it"
                )),
                // Asked not to park, a channel answers in-line or not at
                // all; a parked answer is treated as no answer.
                Some(crate::Approval::Parked { .. } | crate::Approval::Unavailable) | None => {
                    Err(format!(
                        "{step} ({name}) needs your approval because {why}; no one could be \
                         asked on this channel, so it didn't run"
                    ))
                }
            }
        };
        if let Ok(mut s) = self.state.lock() {
            s.decided.insert(key, decision.clone());
        }
        decision
    }

    /// Picket flagged the output of the call placed at `at`: the run is
    /// tainted from here on, and the step's report line (or, for a call no
    /// planned step could have become, a run-level note) says so.
    fn taint(&self, at: Option<(usize, usize)>) {
        let Ok(mut s) = self.state.lock() else { return };
        match at {
            Some((_, n)) => {
                s.tainted.get_or_insert_with(|| format!("step {n}"));
                if !s.flagged.contains(&n) {
                    s.flagged.push(n);
                }
            }
            None => {
                s.tainted
                    .get_or_insert_with(|| "a step of this run".to_string());
                s.flagged_unplaced = true;
            }
        }
    }

    /// Whether the runner will check `cancelled()` after this refused
    /// attempt (it does only while a retry is left: `attempts <= retries`).
    /// A placed step: its own `retries`. A call no planned step could have
    /// become is still one of the planned steps from the cursor with its
    /// tool (the runner goes in order and passes the step's own tool): a
    /// retry is surely left only if every such step has one.
    fn retry_left(&self, tool: &str, at: Option<(usize, usize)>, attempt: u32) -> bool {
        let retries = match at {
            Some((i, _)) => Some(self.plan.steps[i].step.retries),
            None => {
                let cursor = self.state.lock().map(|s| s.cursor).unwrap_or(0);
                self.plan.steps[cursor.min(self.plan.steps.len())..]
                    .iter()
                    .filter(|p| p.step.tool == tool)
                    .map(|p| p.step.retries)
                    .min()
            }
        };
        retries.is_some_and(|r| attempt <= r)
    }

    /// The runner's `cancelled()` check right after a refused step: `true`
    /// once, so a step refused for want of approval isn't retried.
    fn take_stop_retry(&self) -> bool {
        self.state
            .lock()
            .map(|mut s| {
                let stop = std::mem::take(&mut s.stop_retry);
                s.declined_stop |= stop;
                stop
            })
            .unwrap_or(false)
    }

    /// Whether the runner's last "cancel" was [`Self::take_stop_retry`]'s
    /// stop (a declined step), not the turn's cancellation; once.
    fn take_declined_stop(&self) -> bool {
        self.state
            .lock()
            .map(|mut s| std::mem::take(&mut s.declined_stop))
            .unwrap_or(false)
    }

    /// Mark the flagged steps' report lines; the run-level note, if any
    /// (the run started tainted, or an unplaced call tripped Picket).
    fn taint_notes(&self, report: &mut aivyx_playbooks::Report) -> String {
        let Ok(s) = self.state.lock() else {
            return String::new();
        };
        for line in &mut report.steps {
            if s.flagged.contains(&line.n) {
                line.detail.push_str(
                    "; its output was flagged by the injection scan (Picket) as a likely \
                     prompt injection, so later network and command steps in this run ask \
                     first",
                );
            }
        }
        let mut notes = String::new();
        if self.env.injection_tainted {
            notes.push_str(
                "Note: a tool output earlier in this turn was flagged by the injection scan \
                 (Picket) as a likely prompt injection, so this run's network and command \
                 steps asked first.\n",
            );
        }
        if s.flagged_unplaced {
            notes.push_str(
                "Note: a step's output in this run was flagged by the injection scan \
                 (Picket) as a likely prompt injection, so later network and command steps \
                 in this run asked first.\n",
            );
        }
        notes
    }
}

#[async_trait::async_trait]
impl StepExecutor for Steps<'_, '_> {
    async fn execute(&self, tool: &str, input: Value) -> StepOutcome {
        let refuse = |text: &str| StepOutcome {
            ok: false,
            exit: None,
            text: text.to_string(),
        };
        // The run pauses the turn deadline, so /cancel is its only outside
        // bound: no step's tool starts once the turn is cancelled (the
        // runner checks before each step and attempt; this covers a cancel
        // landing between its check and this call).
        if self.env.cancellation.is_cancelled() {
            return refuse(CANCELLED);
        }
        if tool == PLAYBOOK_RUN_TOOL {
            return refuse(NESTED);
        }
        let Some(tool_id) = self.agent.tools.find_by_name(tool) else {
            return refuse(&format!("no tool named {tool}"));
        };
        let Some(the_tool) = self.agent.tools.get(tool_id) else {
            return refuse(&format!("no tool named {tool}"));
        };
        let untrusted = the_tool.output_is_untrusted();
        let place = self.locate(tool, &input);
        let at = place.at;
        // This attempt's number (a retry repeats the same call).
        let key = Decided::of(tool, &input, at);
        let attempt = self
            .state
            .lock()
            .map(|mut s| {
                let a = s.attempts.entry(key).or_default();
                *a += 1;
                *a
            })
            .unwrap_or(u32::MAX);
        // Not covered by the plan's approval: the step's own ask first.
        if let Some(why) = self.why_ask(the_tool.as_ref(), &input, &place)
            && let Err(e) = self.approve(the_tool.as_ref(), &input, at, &why).await
        {
            // No retry would change the answer: the runner's retry check
            // (its next `cancelled()`, made only when a retry is left)
            // stops the step now.
            if self.retry_left(tool, at, attempt)
                && let Ok(mut s) = self.state.lock()
            {
                s.stop_retry = true;
            }
            return refuse(&e);
        }
        let req = crate::planner::ToolCallRequest {
            tool_id,
            input,
            auto_corrected_from: None,
            extracted_from_text: None,
            // The operator approved the whole plan, this step included (or,
            // above, this step on its own).
            operator_approved: true,
        };
        // Boxed: `run_tool_call` is what runs `playbook.run` itself.
        let (_, outcome, injection) = Box::pin(self.agent.run_tool_call(self.env, req)).await;
        // Picket flagged this step's output: the run is tainted from here
        // on (its later network and command steps ask), and its report
        // line says so. The matched phrase stays out of the report.
        if injection.is_some() {
            self.taint(at);
        }
        step_outcome(outcome, untrusted)
    }

    /// Audit the step as soon as its last attempt is over, so a run that
    /// never finishes (a crash, a step that hangs) still has a record of
    /// every step that did. `on_event` is synchronous, so the event is
    /// written here, in step order, before the next step starts.
    fn step_finished(&self, report: &StepReport) {
        // A stop meant for this step's retry check is never read as a
        // cancel of the next step.
        if let Ok(mut s) = self.state.lock() {
            s.stop_retry = false;
        }
        let opted_out = self
            .plan
            .steps
            .iter()
            .find(|p| p.n == report.n)
            .is_some_and(|p| matches!(p.step.check, Check::Word(CheckWord::None)));
        let check = match (report.passed, opted_out) {
            (true, true) => "none",
            (true, false) => "passed",
            (false, _) => "failed",
        };
        self.agent.audit.on_event(AuditTag::PlaybookStep {
            turn_id: self.env.turn_id,
            run_id: self.run_id.to_string(),
            n: report.n,
            tool: report.tool.clone(),
            check: check.to_string(),
            attempts: report.attempts,
        });
    }
}

/// The plan's steps from index `from` on, each input with the values the
/// steps in `done` captured put in, as the runner would have put them in;
/// a `{{var:…}}` none of them captured stays, for the runner to report.
/// A captured value never holds `{{` (the runner refuses it), so nothing
/// put in here is read as a placeholder again.
fn rest_of(plan: &Plan, from: usize, done: &[StepReport]) -> Plan {
    let mut vars = BTreeMap::new();
    for s in done {
        for (k, v) in &s.captures {
            vars.insert(k.clone(), v.clone());
        }
    }
    let steps = plan.steps[from.min(plan.steps.len())..]
        .iter()
        .map(|p| {
            let mut p = p.clone();
            let mut lookup = |_: Kind, name: &str| {
                Some(
                    vars.get(name)
                        .cloned()
                        .unwrap_or_else(|| format!("{{{{var:{name}}}}}")),
                )
            };
            if let Ok(input) = map_strings(&p.step.input, &mut |s| {
                substitute(s, &[Kind::Var], &mut lookup)
            }) {
                p.step.input = input;
            }
            p
        })
        .collect();
    Plan {
        name: plan.name.clone(),
        steps,
        warnings: plan.warnings.clone(),
    }
}

/// Run `calls` through a fresh run's step loop as the crate's runner would
/// (one `execute` each), and give back their outcomes, the run's
/// run-level taint notes and, per call, whether the runner's next
/// `cancelled()` check would have said stop.
#[cfg(test)]
pub(super) async fn run_calls_for_test(
    agent: &ConcreteAgent,
    env: &TurnCallEnv<'_>,
    plan: &Plan,
    may_ask: bool,
    calls: &[(&str, Value)],
) -> (Vec<StepOutcome>, String, Vec<bool>) {
    let steps = Steps {
        agent,
        env,
        plan,
        may_ask,
        run_id: "",
        state: Mutex::default(),
    };
    let mut outs = Vec::new();
    let mut stops = Vec::new();
    for (tool, input) in calls {
        outs.push(steps.execute(tool, input.clone()).await);
        stops.push(steps.take_stop_retry());
    }
    let mut report = aivyx_playbooks::Report {
        name: plan.name.clone(),
        outcome: RunOutcome::Succeeded,
        steps: Vec::new(),
    };
    let notes = steps.taint_notes(&mut report);
    (outs, notes, stops)
}

impl ConcreteAgent {
    /// Load and plan the call's playbook, or say why it can't run.
    async fn plan_call(&self, host: &dyn PlaybookHost, input: &Value) -> Result<Plan, String> {
        let name = input
            .get("name")
            .and_then(Value::as_str)
            .ok_or("name is required")?;
        let params = params_of(input)?;
        // The model's own call: the operator approves the plan text.
        self.plan_playbook(host, name, &params, PlaybookRunBy::Operator)
            .await
    }

    /// Load and plan playbook `name` with `params`, or say why it can't run.
    /// A [`PlaybookRunBy::Schedule`] run is refused unless this very copy of
    /// the file (the one planned and run) says `unattended = true`, so an
    /// edit after the scheduler looked can't run an attended playbook.
    async fn plan_playbook(
        &self,
        host: &dyn PlaybookHost,
        name: &str,
        params: &BTreeMap<String, String>,
        by: PlaybookRunBy,
    ) -> Result<Plan, String> {
        let known = |t: &str| self.tools.find_by_name(t).is_some();
        let (pb, problems) = host.load(name, &known)?;
        if by == PlaybookRunBy::Schedule && !pb.unattended {
            return Err(format!("playbook {name} {PLAYBOOK_NOT_UNATTENDED}"));
        }
        if !problems.is_empty() {
            return Err(format!(
                "playbook {name} can't run: {}",
                problems.join("; ")
            ));
        }
        let notes = host.notes().await?;
        pb.plan(&[], params, &|t: &str, k: &str| {
            notes.get(&(t.to_string(), k.to_string())).cloned()
        })
        .map_err(|r| format!("playbook {name} can't run: {r}"))
    }

    /// `playbook.run`, in place of the tool's own `execute`. Unapproved: the
    /// plan text, as an escalation for the operator. Approved (`approved`:
    /// in-line, parked, or by the operator's reply after a refusal): the run,
    /// whose report is the call's output.
    pub(super) async fn playbook_call(
        &self,
        host: &dyn PlaybookHost,
        env: &TurnCallEnv<'_>,
        tool_id: ToolId,
        input: &Value,
        call: [u8; 32],
        approved: bool,
    ) -> ToolOutcome {
        if env.message_origin == MessageOrigin::Peer {
            return failed(tool_id, PLAYBOOK_PEER_REFUSAL);
        }
        let plan = match self.plan_call(host, input).await {
            Ok(p) => p,
            Err(e) => return failed(tool_id, e),
        };
        let scrubber = match host.scrubber().await {
            Ok(s) => s,
            Err(e) => return failed(tool_id, format!("the playbook can't run: {e}")),
        };
        // A value typed into the file itself is shown as its handle too.
        let text = scrubber.scrub_str(&plan.approval_text());
        if !approved {
            let mut reason = text.clone();
            if self.playbook_approvals.record(call, &text, env.turn_id) {
                reason.push_str(STILL_TAINTED);
            }
            return ToolOutcome::RequiresEscalation {
                reason,
                scope: None,
            };
        }
        // Fail closed: with no record of what the operator was shown (an
        // approval parked before a restart, or a record evicted), there is
        // nothing to hold this run to.
        let tainted = match self.playbook_approvals.take(call, &text) {
            Some((true, tainted)) => tainted,
            Some((false, _)) => return failed(tool_id, CHANGED),
            None => return failed(tool_id, NOT_SHOWN),
        };
        // The call's batch tripped Picket (recorded when it was shown):
        // however it was approved, the run starts tainted.
        let env = TurnCallEnv {
            injection_tainted: env.injection_tainted || tainted,
            ..*env
        };
        let report = self.run_plan(&env, &plan, &scrubber, true).await;
        ToolOutcome::Completed {
            output: Value::String(report.text),
            verified: Verification::NotApplicable,
        }
    }

    /// The step loop every run shares (the approved `playbook.run` and an
    /// operator's [`crate::Agent::run_playbook`]): audit the start, run
    /// each step through the normal per-call path, audit every step and
    /// the finish, and give back the scrubbed report. `may_ask`: a step the
    /// plan's approval doesn't cover may ask the channel (not a schedule).
    async fn run_plan(
        &self,
        env: &TurnCallEnv<'_>,
        plan: &Plan,
        scrubber: &aivyx_secrets::Scrubber,
        may_ask: bool,
    ) -> crate::PlaybookReport {
        let run_id = uuid::Uuid::new_v4().to_string();
        self.audit.on_event(AuditTag::PlaybookRunStarted {
            turn_id: env.turn_id,
            name: plan.name.clone(),
            run_id: run_id.clone(),
            steps: plan.steps.len(),
        });
        // Steps are the playbook's, not the model's: none is recorded as a
        // freezable call (freezing a run gives back its own steps only
        // through the playbook file, never a nested one).
        let step_env = TurnCallEnv {
            playbook_step: true,
            ..*env
        };
        // A tool output earlier in this turn (the batch `playbook.run` came
        // in) tripped Picket: the run starts tainted.
        let state = RunState {
            tainted: env
                .injection_tainted
                .then(|| "a tool call earlier in this turn".to_string()),
            ..RunState::default()
        };
        let steps = Steps {
            agent: self,
            env: &step_env,
            plan,
            may_ask,
            run_id: &run_id,
            state: Mutex::new(state),
        };
        // A step refused for want of approval isn't retried: the step loop
        // answers the runner's retry check with "stop" once. Each step is
        // audited as it finishes (`Steps::step_finished`).
        let cancelled = || env.cancellation.is_cancelled() || steps.take_stop_retry();
        let mut report = aivyx_playbooks::run(plan, &steps, scrubber, &cancelled).await;
        // That "stop" ends the runner's run as cancelled at the declined
        // step: it failed (no retry would change the answer), and its
        // `on_fail` decides, as for any failed step. With `continue`, the
        // rest of the plan runs on with the values captured so far.
        while let RunOutcome::CancelledAt(n) = report.outcome
            && steps.take_declined_stop()
        {
            if let Some(last) = report.steps.last_mut() {
                last.detail = last
                    .detail
                    .strip_prefix("cancelled while retrying (")
                    .and_then(|d| d.strip_suffix(')'))
                    .unwrap_or("the tool call failed")
                    .to_string();
            }
            let Some(i) = plan.steps.iter().position(|p| p.n == n) else {
                report.outcome = RunOutcome::FailedAt(n);
                break;
            };
            if plan.steps[i].step.on_fail == OnFail::Stop {
                report.outcome = RunOutcome::FailedAt(n);
                break;
            }
            let rest = rest_of(plan, i + 1, &report.steps);
            let more = aivyx_playbooks::run(&rest, &steps, scrubber, &cancelled).await;
            // Each line shows its step's input as planned, as the runner's do.
            report.steps.extend(more.steps.into_iter().map(|mut s| {
                if let Some(p) = plan.steps.iter().find(|p| p.n == s.n) {
                    s.input = p.step.input.clone();
                }
                s
            }));
            report.outcome = more.outcome;
        }
        // Picket's finding on a step's output is kept: its report line says
        // so (the matched phrase stays out of the report the model reads).
        let notes = steps.taint_notes(&mut report);
        let outcome = match report.outcome {
            RunOutcome::Succeeded => "succeeded".to_string(),
            RunOutcome::FailedAt(n) => format!("failed at step {n}"),
            RunOutcome::CancelledAt(n) => format!("cancelled at step {n}"),
        };
        self.audit.on_event(AuditTag::PlaybookRunFinished {
            turn_id: env.turn_id,
            run_id: run_id.clone(),
            outcome: outcome.clone(),
        });
        let mut text = report.text();
        text.push_str(&notes);
        crate::PlaybookReport {
            run_id,
            // Output tails are scrubbed by the step loop; inputs as written
            // in the file could still hold a literal value.
            text: scrubber.scrub_str(&text),
            outcome,
        }
    }

    /// [`crate::Agent::run_playbook`]: the operator (or a schedule) asked
    /// for this run, so there is no approval prompt; the plan, the step
    /// loop, the scrubbing and the report are the approved
    /// `playbook.run`'s ([`Self::run_plan`]). No turn deadline applies: the
    /// run is bounded by the playbook's own limits and the `cancellation`
    /// token, as a run inside a turn (which pauses the deadline) is.
    pub(super) async fn operator_playbook_run(
        &self,
        name: &str,
        params: BTreeMap<String, String>,
        by: PlaybookRunBy,
        channel: &dyn crate::ChannelContext,
        cancellation: crate::CancellationToken,
    ) -> Result<crate::PlaybookReport, String> {
        let host = self
            .playbooks
            .as_deref()
            .ok_or("playbooks aren't available on this agent")?;
        let plan = self.plan_playbook(host, name, &params, by).await?;
        let scrubber = host
            .scrubber()
            .await
            .map_err(|e| format!("the playbook can't run: {e}"))?;
        let effective = self.effective_for(channel);
        let env = TurnCallEnv {
            turn_id: crate::TurnId::new(),
            channel,
            cancellation: &cancellation,
            effective: &effective,
            message_origin: MessageOrigin::Operator,
            playbook_step: false,
            injection_tainted: false,
        };
        // A schedule run has no one to ask: a step that needs its own
        // approval fails instead (`Steps::approve`).
        let may_ask = by != PlaybookRunBy::Schedule;
        Ok(self.run_plan(&env, &plan, &scrubber, may_ask).await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_shown_plan_must_match_and_is_used_once() {
        let s = ShownPlans::default();
        let turn = TurnId::new();
        s.record([1; 32], "plan a", turn);
        assert_eq!(s.take([1; 32], "plan b"), Some((false, false)));
        assert_eq!(s.take([1; 32], "plan a"), None, "consumed");
        s.record([2; 32], "plan a", turn);
        assert_eq!(s.take([2; 32], "plan a"), Some((true, false)));
        // A taint marks only this turn's records made since the mark.
        s.record([3; 32], "old", turn);
        let mark = s.mark();
        s.record([4; 32], "new", turn);
        s.record([5; 32], "other turn", TurnId::new());
        s.taint_since(turn, mark);
        assert_eq!(s.take([3; 32], "old"), Some((true, false)));
        assert_eq!(s.take([4; 32], "new"), Some((true, true)));
        assert_eq!(s.take([5; 32], "other turn"), Some((true, false)));
        // A taint is sticky per call: a clean re-ask of the same call (a
        // routine firing again) keeps it until the record is taken.
        let mark = s.mark();
        s.record([6; 32], "plan", turn);
        s.taint_since(turn, mark);
        s.record([6; 32], "plan", TurnId::new());
        assert_eq!(s.take([6; 32], "plan"), Some((true, true)));
        s.record([6; 32], "plan", TurnId::new());
        assert_eq!(
            s.take([6; 32], "plan"),
            Some((true, false)),
            "spent with the record"
        );
        for i in 0..=SHOWN_PLANS_KEPT {
            s.record([i as u8; 32], "x", turn);
        }
        assert_eq!(s.take([0; 32], "x"), None, "the oldest is dropped");
    }

    #[test]
    fn a_substituted_input_is_matched_to_its_planned_template() {
        let t = json!({"path": "out/{{var:f}}.txt", "n": 1});
        assert!(could_be(&t, &json!({"path": "out/a.txt", "n": 1})));
        assert!(!could_be(&t, &json!({"path": "out/.txt", "n": 1})), "a capture is never empty");
        assert!(!could_be(&t, &json!({"path": "in/a.txt", "n": 1})));
        assert!(!could_be(&t, &json!({"path": "out/a.txt", "n": 2})));
        assert!(!could_be(&t, &json!({"path": "out/a.txt"})));
        let two = json!("{{var:a}}-{{var:b}}");
        assert!(could_be(&two, &json!("x-y-z")));
        assert!(!could_be(&two, &json!("x-")));
        assert!(could_be(&json!("plain"), &json!("plain")));
        assert!(!could_be(&json!("plain"), &json!("plainer")));
        assert!(uses_capture(&json!({"a": ["{{var:x}}"]})));
        assert!(!uses_capture(&json!({"a": "{{secret:x}}"})));
    }

    #[test]
    fn outbound_and_code_later_classification() {
        use aivyx_secrets::SecretTarget;
        for b in ["net.post", "net.fetch", "web.search", "email.send", "mcp.call", "notify.send"] {
            assert!(is_outbound(b, None), "{b}");
        }
        assert!(is_outbound("x.y", Some(&SecretTarget::Url("https://a/".into()))));
        assert!(!is_outbound("fs.write", None));
        assert!(!is_outbound("shell.exec", Some(&SecretTarget::Command("ls".into()))));
        assert!(code_later_target(&json!({"path": "~/.zshrc"}), None).is_some());
        assert!(code_later_target(&json!({"cmd": "tee -a .git/hooks/post-merge"}), None).is_some());
        let p = SecretTarget::Path("/home/u/.config/systemd/user/x.service".into());
        assert!(code_later_target(&json!({}), Some(&p)).is_some());
        assert!(code_later_target(&json!({"path": "notes.txt"}), None).is_none());
    }

    #[test]
    fn captured_values_are_recovered_and_checked_as_plain_tokens() {
        let t = json!({"cmd": "cat {{var:f}} | grep {{var:g}}", "n": 1});
        let got = json!({"cmd": "cat a.txt | grep x-y", "n": 1});
        assert_eq!(
            captured_values(&t, &got),
            Some(vec!["a.txt".into(), "x-y".into()])
        );
        assert_eq!(captured_values(&t, &json!({"cmd": "ls", "n": 1})), None);
        for ok in ["a.txt", "user@host:/srv/a,b+c=d", "v1.2.3", "x-y"] {
            assert!(is_plain_token(ok), "{ok}");
        }
        for bad in [
            "", "-rf", "--x", "a b", "$(id)", "`id`", "a;b", "a|b", "a&b", "*", "~/x", "a'b",
        ] {
            assert!(!is_plain_token(bad), "{bad}");
        }
        assert!(is_command("shell.exec", None));
        assert!(is_command("shell.spawn", None));
        assert!(is_command(
            "x.y",
            Some(&aivyx_secrets::SecretTarget::Command("ls".into()))
        ));
        assert!(!is_command("fs.write", None));
    }

    #[test]
    fn params_must_be_strings() {
        assert!(params_of(&json!({})).unwrap().is_empty());
        assert_eq!(params_of(&json!({"params": {"a": "b"}})).unwrap()["a"], "b");
        assert!(params_of(&json!({"params": {"a": 1}})).is_err());
        assert!(params_of(&json!({"params": "a=b"})).is_err());
    }

    #[test]
    fn a_shell_step_is_checked_on_its_stdout_and_exit_code() {
        let out = |output: Value| ToolOutcome::Completed {
            output,
            verified: Verification::NotApplicable,
        };
        let shell = json!({"cmd": "echo ok", "stdout": "[1]", "stderr": "", "exit_code": 3});
        let s = step_outcome(out(shell.clone()), false);
        assert_eq!((s.ok, s.exit, s.text.as_str()), (true, Some(3), "[1]"));
        let fenced = super::super::fence_untrusted_output(shell, "shell.exec");
        assert_eq!(step_outcome(out(fenced), true).text, "[1]");
        assert_eq!(step_outcome(out(json!("plain")), false).text, "plain");
        assert_eq!(step_outcome(out(json!({"a": 1})), false).text, r#"{"a":1}"#);
        let denied = step_outcome(failed(ToolId::new(), "nope"), false);
        assert_eq!((denied.ok, denied.text.as_str()), (false, "nope"));
    }
}
