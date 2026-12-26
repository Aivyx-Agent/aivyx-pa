# Secret handles

A **secret handle** lets your assistant use a password, token or API key
without ever seeing it. The assistant writes `{{secret:name}}` in a tool
call. Aivyx swaps in the real value just before the tool runs, and only for
the tools and places you allowed. The assistant, the audit log and the
Studio only ever see the handle.

Secret handles need the assistant running in the background (the daemon),
which is how the Studio runs anyway.

## Add a secret

Open **Secrets** in the Studio, under **Settings**, and fill in **Add or replace a
secret**:

- **Name**: lowercase letters, digits, `.`, `_` and `-`, starting with a
  letter or digit, up to 64 characters (`github`, `nas-admin`).
- **Value**: at least 6 characters. It is stored encrypted and never shown
  again, not even to you.
- **Tools**: the tools that may use it, comma-separated. An exact name, or
  a trailing `*` for a family (`web.*`).
- **Hosts**, **URL prefixes**, **Paths** (optional): where those tools may
  use it.

A secret does nothing until it has tools. With tools only, those tools can
use it anywhere. Add hosts, URL prefixes or paths and a call must match
every list you filled in; a tool that doesn't say where it is going is
refused.

**Stored secrets** lists each secret with its binding and when it was last
used, never its value. **Edit binding** changes where a secret may go;
**Remove** deletes it. To change a value, add the secret again with the same
name.

## Use one

Tell the assistant which secret to use, by name. It sees the names and
where each one may be used, never the values, and writes the handle itself.
For a web call, a request body or header is better than a URL query, since
a query lands in the server's logs.

A handle is refused, and the call does not run, when the name is unknown,
the tool or target is not in the secret's binding, or the value would land
in a file path. The assistant is told the name and the reason. Don't copy a
handle into a note, a task or memory: stored text keeps the handle, and it
is refused anywhere the secret isn't bound.

## What it protects, and what it can't

Aivyx removes the value from what a tool sends back, also in base64 and
percent-encoded form, before the assistant sees it. It can't catch a value
the tool changed (a hash, part of the value, base64 of `user:password`), or
a value that a tool wrote to a file or another service and a later call
reads back. So:

- Bind each secret to the fewest tools and places you can.
- Never bind a secret to a tool that writes files.

Federation peers never get your secrets: every handle in a peer's request
is refused.

## From the terminal

    aivyx-pa secret set github --tools web.fetch,web.post --host api.github.com
    aivyx-pa secret list
    aivyx-pa secret bind github --tools web.fetch --host api.github.com
    aivyx-pa secret remove github
    aivyx-pa secret import --from-env-file .env --tools web.fetch

`set` reads the value from a hidden prompt (or stdin), never from the
command line. See the [command-line reference](../manual/reference/01-cli.md#aivyx-pa-secret)
and `docs/SECRETS.md` for every rule, where handles work (the daemon's
chat, channels, board runs, triggers and voice; not yet the local terminal
chat or team specialists), the audit events and the known limits.
