# Amendment A25 — Turn Loop Bounds and Crash Handling

**Date:** 2026-11-30
**Phase:** Agent-loop audit fixes (after aivyx-pa 2.1.2).
**Amends:** **D1** (the turn loop contract): two new bounds beside
`MAX_STEPS_PER_TURN`, how a parallel batch runs, and what a tool that
panics produces. The chat-approval audit events (2026-10-01 design): when
`ApprovalRequested` is written, and one more `ApprovalResolved` outcome.
**Leaves unchanged:** D2–D7, every capability check and its order, the
audit event set (no new variant), the outcome types, and the rest of the
amendments.

---

## Why

An audit of the turn loop (2026-11-30) found four ways a turn could escape
D1's bounds or its "no action is unaudited" promise, and five smaller gaps.

## Bounds

- **Unknown tools:** a model step whose every call names a tool that does
  not exist is retried at most `MAX_UNKNOWN_TOOL_ROUNDS` (3) times. Then
  the step ends with a final message saying so, and the turn counts as
  repair-exhausted (A16 arms the next turn). These retries are model calls
  that neither `MAX_STEPS_PER_TURN` nor the loop breakers counted.
- **Batch size:** one step runs at most `MAX_BATCH_CALLS` (8) tool calls.
  Calls past the cap are not run, not audited as `ToolCall` (nothing
  executed), and come back to the model as failed with the reason, so it
  can ask again.

## Parallel batches

Calls in one batch whose tool changes files under `fs_root`
(`Tool::mutates_fs_root`) run one after another; every other call still
runs in parallel alongside them. Each changing call therefore gets its own
checkpoint, taken before it and after the one before it, and two writes in
one batch no longer race. Results keep batch order.

## A tool that panics

A panic inside `Tool::execute` becomes `ToolOutcome::Failed` ("the tool
crashed"). The call is audited as a failed `ToolCall`, the turn carries
on, and `TurnEnded` and the channel's finalize happen as for any turn.
Before, the panic ended the turn with neither. The turn's deadline timer
now also stops when a turn is dropped before it finishes.

## Checkpoints

The checkpoint before a file-changing call is taken only when the call is
about to run. A call that stops to ask the operator first takes none.

## Approval audit

A channel that will really put the request in front of the operator says
so (`ChannelContext::asks_for_approval`). For those, `ApprovalRequested`
is written before the wait, so a prompt still open, or a daemon that dies
during it, leaves a record. `ApprovalResolved` gains the outcome
`unavailable`: the channel meant to ask but couldn't. A channel that
doesn't say it asks is audited as before.

## Small-cycle breaker on by default

`[agent] cycle_detection` unset now means on, for the interactive agent as
it already was for autonomous ones. It trips only when the tail of a turn
is the same block of 2–3 calls three times over, so a healthy turn never
sees it; `false` turns it off.

## Refusal ledger

The ledger of refused calls keeps at most 1024 sessions by dropping the
ones seen longest ago that have nothing pending. It used to empty itself
completely, losing a refusal the operator was about to approve.
