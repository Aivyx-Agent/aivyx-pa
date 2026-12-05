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
be used, and writes the handle itself. Prefer a request body (or a header
the tool lets you set) over a URL query, because a query string lands in
the server's logs:

    web.post  {"url": "https://api.example.com/login",
               "body": {"token": "{{secret:example}}"}}

Handles only work in the tools listed for each secret. Don't copy one into
a task list, a note or memory: stored text keeps the handle, and it is
refused anywhere it isn't bound.

## What is refused

A handle is refused when the name is unknown, the secret is not bound to
this tool, not bound to this target, the handle is malformed, or the value
would land in a file path (reason `path`: a path is shown and logged as
plain text, so it can't carry a secret). A handle in a tool that has no
binding for it (a prose-only tool such as a note or a message) is refused
the same way; the secrets block tells the model which tools each secret
works in. The model hears the name only. The audit log records
`SecretRefused`. A store that can't be read refuses the call with a
generic "secret store" message.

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
base64 (standard and URL-safe, padded and unpadded), and percent-encoded
forms. While a call that carries a secret runs, its streamed output is
withheld (live output isn't shown; the result still arrives at the end)
and the final output is scrubbed before it reaches the model. It cannot catch:

- a value the tool changes (a hash, a reversal, a split);
- base64 inside a bigger blob, such as HTTP Basic `user:pass`;
- JSON-escaped text;
- a secret bound to a file-writing tool: it lands in the file, and a
  later call can read it back. Never bind a secret to a tool that writes
  files;
- a later call: values are forgotten after each call, but whatever a tool
  stored somewhere (a file, a service) can be read by a later call, which
  is scrubbed only if it carries the same secret;
- a path through a symlink: a path binding is checked on the path as
  written, not on where a symlink leads;
- an image or other binary output: it is not scrubbed;
- a third-party tool process (an MCP or external tool): its own logs and
  files are its own, though its output and log lines pa sees are scrubbed;
- a panic message: it goes to the daemon log, not the model.

A value is held in memory only for the call, but the resolved input and
the scrubber are not wiped when the call ends (the stored copy is); that
is a known follow-up.

Bind a secret to the fewest tools and targets you can.

## Who can change secrets

Setting, removing and rebinding secrets are operator-only daemon
operations. That holds while nothing the model drives can reach the daemon
socket: the Linux default, where the confined shell can't open a Unix
socket. It does not hold on macOS (the shell is unconfined), with
`[sandbox] allow_unix_sockets = true`, with `[studio] insecure_no_auth =
true`, or through an MCP stdio server or a `[[tool_process]]` without a
sandbox wrapper that can run commands (both run unconfined). An operator token for operator-only
operations is planned; see `docs/THREAT_MODEL.md` §5.11.

## Audit events

- `secret_used`: handles were resolved (turn, tool, secret names).
- `secret_refused`: a handle was refused (turn, tool, secret name or
  none, reason).
- `secret_changed`: you changed the store (op, name).

None of them holds a value. Export them with
`aivyx-pa audit export --event-type secret_used`.
