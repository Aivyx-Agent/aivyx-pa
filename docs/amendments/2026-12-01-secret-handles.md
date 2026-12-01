# Amendment A26 — Secret Handles

**Date:** 2026-12-01
**Phase:** Secret handles (aivyx-pa 2.2.0; spec `2026-12-01-secret-handles-design.md`).
**Amends:** **D1** (the turn loop contract): a handle check and handle
substitution at dispatch, authority judged on the substituted input,
everything recorded over handles, and output scrubbing. **D7** (encrypted
storage): one new key domain, `KeyDomain::UserSecrets`.
**Leaves unchanged:** D2–D6, the capability taxonomy, the outcome types,
and the rest of the amendments. Adds three audit events.

---

## Why

An agent often needs a credential (an API token, a password) to call a
tool, and the model should never see it. A handle, written
`{{secret:name}}`, lets the model name a secret. The runtime puts the
value in at the last moment and takes it out of everything the model, the
log, or the operator's screen would otherwise show.

## D1: dispatch order

For each tool call, after schema validation, the allowlist, and the
session and role injections, and before `required_scope`:

1. Every handle in the input is resolved against the operator's secret
   catalog. A handle is refused when the name is unknown, the secret is
   not bound to this tool, not bound to this call's target (host, URL
   prefix, or path), the handle is malformed, or the turn is a federation
   peer turn. The model is told the name only, never a value. The audit
   log gets `SecretRefused`.
2. The capability check (`required_scope`) judges the **resolved** input,
   so a secret can never widen what a call may reach.
3. The tool runs on the resolved input. `SecretUsed` (turn, tool, secret
   names; never a value) is written only when the tool actually ran, not
   when the call stopped to ask for approval.
4. A value that would land in a file path is refused (reason `path`).
   A handle in an unbound (prose) tool is refused, and the secrets block
   says which tools each secret works in.

## D1: recording over handles

Nothing recorded or shown holds a value. The input hash, the call digest,
`ToolCallStarted`, the approval prompt, the scope in `ScopeDenied`,
`Denied` and `ToolCall` (`recorded_scope`), the RN.3 stamp, escalation
reasons, outcomes, and every error variant are written with handles. An
error that carries a value is re-wrapped as a tool error after scrubbing.

## D1: scrubbing

Tool output and errors are scrubbed in one pass: the plain value, base64
(standard and URL-safe, padded and unpadded), and percent-encoded forms (all-encoded, RFC 3986,
`encodeURIComponent`, `+` for space, lowercase hex). Overlapping matches
merge into one span. Object keys are scrubbed as well as values. Each hit
becomes the handle again.

A call that carries a secret streams through a guarded channel: raw output
chunks are withheld, status lines are scrubbed, and tool-process log lines
are scrubbed. `shell.exec` scrubs before its 1 MiB cap.

Known limits: a value the tool transforms (hashed, reversed, split);
base64 inside a larger blob (HTTP Basic `user:pass`); JSON-escaped text;
a secret bound to a file-writing tool, which lands in the file and can be
read back by a later call (values are forgotten after each call); a path
reached through a symlink (the binding checks the path as written); images
and other binary output; panic messages (daemon log); and third-party tool
processes' own logs and files. Zeroizing the resolved input and the
scrubber after a call is a follow-up; only the stored value is wiped.

## Federation peers

A peer turn gets no secrets block and every handle is refused with the
reason `peer`. The operator chose this: a remote peer never spends the
operator's credentials.

## D7: storage

New key domain `KeyDomain::UserSecrets` (HKDF info `user-secrets`, table
`aivyx_user_secrets_v1`, record version 1). It is separate from the
domain that holds pa's own config secrets. Encrypted storage domains go
from 29 to 30. The change is additive.

## Surfaces

- IPC: `SecretList`, `SecretSet`, `SecretBind`, `SecretRemove`. They are
  operator-only actions. The set value travels as redacted text.
- CLI: `aivyx-pa secret set|list|bind|remove|import --from-env-file`.
- Studio: a Secrets page. Values are written, never shown.
- System prompt: a secrets block (names and where each may be used),
  added after the prompt refiner, once per turn, never for peers.

## Audit events

| Event | When |
|---|---|
| `SecretUsed` | handles were resolved for a call (turn, tool, secret names) |
| `SecretRefused` | a handle was refused (turn, tool, secret name or none, reason) |
| `SecretChanged` | the operator changed the store (op, name) |

No event ever holds a value.

## Where handles work

The daemon agent (interactive, channels through the daemon, board role
runs, triggers), the role-switch child, and the voice stack. Not yet: the
local non-daemon REPL, standalone channel sessions, and `aivyx-team`
specialists and the `team run` lead. There a handle is refused as unknown,
so the failure is closed.
