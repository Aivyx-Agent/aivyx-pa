# Amendment A24 — Board Wake and Crash Fixes

**Date:** 2026-11-30
**Phase:** Board minors patch (after aivyx-pa 2.1.1; the board is a preview).
**Amends:** **A21** (standing agents and heartbeats): its `BoardChanged` op
list and the wake request's answer. **A20** (the work board) and **A22**
(aivyx-coder as a board worker): what happens to a run that crashes, and
the coder run folders left by a daemon that was killed.
**Leaves unchanged:** D1–D7, the `board_changed` event name, every other
op, the storage lines, and the rest of the amendments. No new capability
scope and no new storage domain.

---

## Why

Four gaps found after the board's release, all in how failures surface:

- A run that panicked left its task Running until a restart or a cancel.
- A wake that errored was printed to the daemon's stderr and nowhere else.
- Studio's **Wake now** accepted a wake for a paused agent, which then
  started nothing and said nothing.
- A daemon killed outright (SIGKILL, power loss) left its coder runs'
  report folders in the temp directory.

## Audit

`BoardChanged` gains one op: **`wake_failed`** (object: the agent id;
actor: `agent`), written when a wake ends in an error. As with every other
board op, no free text goes into the chain: the error itself stays in the
daemon's stderr.

## Waking a paused agent

`BoardWakeAgent` for a paused agent now answers `board_not_allowed`
("the agent is paused; resume it to wake it") instead of
`BoardWoke { started: 0 }`. The CLI already refused this on its own;
now every frontend gets the same answer from the daemon.

## Turning off wake-on-assign

Editing an agent from `wake_on_assign = true` to `false` drops the wake an
earlier assignment set, as a pause does (A21). A cron heartbeat is not
affected.

## A run that crashes

A role or coder run that panics is finished as `Failed` with the reason
"the run crashed": its mission record is closed failed and the task goes
back to To do with that note, as any failed run does (A20). A run that
already finished is left alone.

## Stale coder run folders

At startup, before the restart sweep (A20), the daemon removes
`aivyx-pa-coder-<pid>-…` folders in the temp directory that are real
directories owned by the daemon's user and whose pid is no longer running.
Folders of another running instance (A22: one daemon per named instance)
and of other users are left alone.

## Removing an agent

`remove_agent` clears the `reports_to` of the agents under it before it
deletes the agent. The store has no multi-key write, so this is ordering,
not atomicity: a failure part way leaves the agent in place, and removing
it again finishes the job.
