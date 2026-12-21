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

use std::collections::{BTreeMap, VecDeque};
use std::sync::Mutex;

use aivyx_playbooks::{Check, CheckWord, Plan, RunOutcome, StepExecutor, StepOutcome};
use serde_json::Value;
use sha2::{Digest, Sha256};

use super::{ConcreteAgent, TurnCallEnv};
use crate::{
    AivyxError, AuditTag, MessageOrigin, PLAYBOOK_NESTED, PLAYBOOK_NOT_UNATTENDED,
    PLAYBOOK_PEER_REFUSAL, PLAYBOOK_RUN_TOOL, PlaybookHost, PlaybookRunBy, ToolId, ToolOutcome,
    Verification,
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

/// The plan text each escalated `playbook.run` call showed, by call digest
/// (`confirm::call_digest`: tool, arguments, scope). The approved re-run
/// must plan to the same text, so an edit to the playbook file (or a field
/// note) while the operator was deciding can't change what runs.
#[derive(Default)]
pub(super) struct ShownPlans(Mutex<VecDeque<([u8; 32], [u8; 32])>>);

impl ShownPlans {
    fn record(&self, call: [u8; 32], text: &str) {
        let Ok(mut q) = self.0.lock() else { return };
        q.retain(|(c, _)| *c != call);
        q.push_back((call, hash(text)));
        while q.len() > SHOWN_PLANS_KEPT {
            q.pop_front();
        }
    }

    /// Whether `text` is the plan shown for `call`, consuming the entry.
    /// `None`: nothing was recorded for it here (an approval parked before
    /// a restart).
    fn take(&self, call: [u8; 32], text: &str) -> Option<bool> {
        let mut q = self.0.lock().ok()?;
        let i = q.iter().position(|(c, _)| *c == call)?;
        let (_, shown) = q.remove(i)?;
        Some(shown == hash(text))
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
        // crate's runner doesn't check again after a retry wait).
        if self.env.cancellation.is_cancelled() {
            return refuse(CANCELLED);
        }
        if tool == PLAYBOOK_RUN_TOOL {
            return refuse(NESTED);
        }
        let Some(tool_id) = self.agent.tools.find_by_name(tool) else {
            return refuse(&format!("no tool named {tool}"));
        };
        let untrusted = self
            .agent
            .tools
            .get(tool_id)
            .is_some_and(|t| t.output_is_untrusted());
        let req = crate::planner::ToolCallRequest {
            tool_id,
            input,
            auto_corrected_from: None,
            extracted_from_text: None,
            // The operator approved the whole plan, this step included.
            operator_approved: true,
        };
        // Boxed: `run_tool_call` is what runs `playbook.run` itself. The
        // inner Picket reason is dropped: no model reads a step's output, only
        // the run's report, which is scanned and fenced as `playbook.run`'s.
        let (_, outcome, _) = Box::pin(self.agent.run_tool_call(self.env, req)).await;
        step_outcome(outcome, untrusted)
    }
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
            self.playbook_approvals.record(call, &text);
            return ToolOutcome::RequiresEscalation {
                reason: text,
                scope: None,
            };
        }
        // Fail closed: with no record of what the operator was shown (an
        // approval parked before a restart, or a record evicted), there is
        // nothing to hold this run to.
        match self.playbook_approvals.take(call, &text) {
            Some(true) => {}
            Some(false) => return failed(tool_id, CHANGED),
            None => return failed(tool_id, NOT_SHOWN),
        }
        let report = self.run_plan(env, &plan, &scrubber).await;
        ToolOutcome::Completed {
            output: Value::String(report.text),
            verified: Verification::NotApplicable,
        }
    }

    /// The step loop every run shares (the approved `playbook.run` and an
    /// operator's [`crate::Agent::run_playbook`]): audit the start, run
    /// each step through the normal per-call path, audit every step and
    /// the finish, and give back the scrubbed report.
    async fn run_plan(
        &self,
        env: &TurnCallEnv<'_>,
        plan: &Plan,
        scrubber: &aivyx_secrets::Scrubber,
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
        let steps = Steps {
            agent: self,
            env: &step_env,
        };
        let cancelled = || env.cancellation.is_cancelled();
        let report = aivyx_playbooks::run(plan, &steps, scrubber, &cancelled).await;
        for s in &report.steps {
            let opted_out = plan
                .steps
                .iter()
                .find(|p| p.n == s.n)
                .is_some_and(|p| matches!(p.step.check, Check::Word(CheckWord::None)));
            let check = match (s.passed, opted_out) {
                (true, true) => "none",
                (true, false) => "passed",
                (false, _) => "failed",
            };
            self.audit.on_event(AuditTag::PlaybookStep {
                turn_id: env.turn_id,
                run_id: run_id.clone(),
                n: s.n,
                tool: s.tool.clone(),
                check: check.to_string(),
                attempts: s.attempts,
            });
        }
        // A step whose last attempt was refused because the run was
        // cancelled (during its retry wait, say) "failed" only through the
        // cancel: the run is reported and audited as cancelled at that step.
        let cancelled_in_step = match report.outcome {
            RunOutcome::FailedAt(n)
                if env.cancellation.is_cancelled()
                    && report.steps.last().is_some_and(|s| {
                        s.n == n && !s.passed && s.output_tail.contains(CANCELLED)
                    }) =>
            {
                Some(n)
            }
            _ => None,
        };
        let outcome = match (report.outcome.clone(), cancelled_in_step) {
            (_, Some(n)) | (RunOutcome::CancelledAt(n), None) => format!("cancelled at step {n}"),
            (RunOutcome::Succeeded, None) => "succeeded".to_string(),
            (RunOutcome::FailedAt(n), None) => format!("failed at step {n}"),
        };
        self.audit.on_event(AuditTag::PlaybookRunFinished {
            turn_id: env.turn_id,
            run_id: run_id.clone(),
            outcome: outcome.clone(),
        });
        let mut text = report.text();
        if let Some(n) = cancelled_in_step {
            // The crate's head line says the step failed.
            let rest = text.split_once('\n').map_or("", |(_, r)| r).to_string();
            text = format!(
                "Playbook {} was cancelled at step {n}: no tool started after the cancel.\n{rest}",
                plan.name
            );
        }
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
        };
        Ok(self.run_plan(&env, &plan, &scrubber).await)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_shown_plan_must_match_and_is_used_once() {
        let s = ShownPlans::default();
        s.record([1; 32], "plan a");
        assert_eq!(s.take([1; 32], "plan b"), Some(false));
        assert_eq!(s.take([1; 32], "plan a"), None, "consumed");
        s.record([2; 32], "plan a");
        assert_eq!(s.take([2; 32], "plan a"), Some(true));
        for i in 0..=SHOWN_PLANS_KEPT {
            s.record([i as u8; 32], "x");
        }
        assert_eq!(s.take([0; 32], "x"), None, "the oldest is dropped");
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
