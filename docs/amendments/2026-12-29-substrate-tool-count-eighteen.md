# Amendment A30 — Substrate Tool Count Update (Fifteen → Eighteen)

**Date:** 2026-12-29
**Phase:** Toolset audit follow-up (after aivyx-pa 2.9.0).
**Amends:** **P10** (Substrate-Only Core). "Fifteen" becomes "eighteen", and
`fs.search`, `fs.edit` and `fs.move` join the list.
**Leaves unchanged:** the substrate principle, the three kinds of tools, the
capability bases, the trust tiers and every other commitment.

---

## Why

An audit of the tools (2026-12-29) found that ordinary work with files had no
tool of its own:

- To find a file or a line, the agent had to list folders and read files whole,
  or run a shell command.
- To change one line, it had to write the whole file again. That costs time
  with a local model, and it can lose the rest of the file.
- To rename a file, it had to write a copy and delete the original.

These are uses of the operator's own files, as `fs.read` and `fs.write` are.
Where `shell.exec` isn't available, as on remote channels, there was no way
around them.

## The tools

| Tool | Capability | What it may do |
|---|---|---|
| `fs.search` | `fs.read` | Read below the folder it searches. Its output is outside text. |
| `fs.edit` | `fs.write` | Replace text in a file. It asks first where an overwrite does. |
| `fs.move` | `fs.write` | Move within the folder that holds both ends. It never replaces anything. |

No new capability base. A grant for `docs/**` doesn't allow a search above
`docs`, or a move out of it. The guards for protected paths, for `.git` and for
links out of the root are those of `fs.read` and `fs.write`.

A role with a `tool_allowlist` has the new tools once the operator adds them.

## The amended rule

> **Aivyx PA core ships exactly eighteen first-party tools forever:
> `fs.read`, `fs.write`, `fs.delete`, `fs.metadata`, `fs.search`, `fs.edit`,
> `fs.move`, `memory.read`, `memory.write`, `memory.forget`, `shell.exec`,
> `web.fetch`, `web.post`, `web.extract`, `git.status`, `git.diff`,
> `git.commit`, `net.dns`. Adding to or removing from this list requires a
> `PRODUCT.md` amendment.**
