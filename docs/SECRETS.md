# Secret handles

A secret handle lets an agent use a credential without ever seeing it.
The model writes `{{secret:name}}` in a tool call. Aivyx swaps in the
real value just before the tool runs. Anything the model, the audit log,
or Studio would show goes back to `{{secret:name}}`.

Design: Amendment A26, `docs/amendments/2026-12-01-secret-handles.md`.

## Set a secret

    aivyx-pa secret set github --tools web.fetch,web.post --host api.github.com

The command reads the value from a hidden prompt, or from stdin. It is
never an argument. It is stored encrypted, apart from pa's
own config secrets. A value must be at least 6 characters.

A secret is useless until it is bound. A binding says where it may go:

- `--tools`: tool names. An exact name, or a trailing `*` (`web.*`).
- `--host`: hosts a call may reach.
- `--url-prefix`: URL prefixes. The origin must match too.
- `--path`: absolute file paths. `*` is one path segment, `**` is many.
  No `.` or `..`.

The rules:

- A binding with only `--tools` allows the call whatever its target.
- A binding with any host, URL prefix or path list needs a target that
  matches every list given. A tool that reports no target is refused.

## Manage secrets

    aivyx-pa secret list
    aivyx-pa secret bind github --tools web.fetch --host api.github.com
    aivyx-pa secret remove github
    aivyx-pa secret import --from-env-file .env --tools web.fetch

`list` shows names and bindings, never values. `import` stops at the
first problem and imports nothing.

Studio has a Secrets page with the same actions. It never shows a value.

## Use a secret

Tell the agent the name. It sees a short list of names and where each may
be used, and writes the handle itself:

    web.fetch  {"url": "https://api.github.com/user?token={{secret:github}}"}

## What is refused

A handle is refused when the name is unknown, the secret is not bound to
this tool, not bound to this target, or the handle is malformed. The
model hears the name only. The audit log records `SecretRefused`.

## Where handles work

- The daemon agent: chat, channels through the daemon, board role runs,
  triggers.
- The role-switch child.
- The voice stack.

Not yet (a handle there is refused as unknown): the local non-daemon
REPL, standalone channel sessions, `aivyx-team` specialists, and the
`team run` lead.

## Federation peers

A peer's turn gets no secrets block. Every handle in it is refused with
the reason `peer`. A remote peer never spends your credentials.

## Limits

Aivyx removes the value from tool output and errors, in plain form,
base64, and percent-encoded forms. It cannot catch:

- a value the tool changes (a hash, a reversal, a split);
- base64 inside a bigger blob, such as HTTP Basic `user:pass`;
- JSON-escaped text;
- a secret bound to a file-writing tool: it lands in the file.

Bind a secret to the fewest tools and targets you can.

## Audit events

- `secret_used`: handles were resolved (turn, tool, secret names).
- `secret_refused`: a handle was refused (turn, tool, secret name or
  none, reason).
- `secret_changed`: you changed the store (op, name).

None of them holds a value. Export them with
`aivyx-pa audit export --event-type secret_used`.
