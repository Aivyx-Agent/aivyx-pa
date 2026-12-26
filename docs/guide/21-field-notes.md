# Field notes (preview)

**Field notes** are facts about named things, such as a server's address or
the user to log in as, that you have approved. Your assistant reads them so
it stops rediscovering the same things. It can suggest a new one, but only
you can make it a fact.

Field notes are a preview: they may change in a later version. They need
the assistant running in the background (the daemon), which is how the
Studio runs anyway.

## Review what it suggests

Open **Field notes** in the Studio, under **Memory**. Suggested facts wait in a
queue. Each shows the target, the key, the value, the assistant's reason,
and a mark:

- **Cited**: the value appeared in a recent tool result in that chat.
- **Uncited**: it didn't, so the assistant may have guessed.
- **Flagged**: the text looks like a prompt injection.

Cited doesn't mean true, and uncited doesn't mean false. A cited value can
come from something an attacker wrote, such as a web page. Read the value,
edit it if needed, then approve or reject.

If the assistant suggests a fact's current value again and it is cited,
the fact's check date is refreshed without asking you. That is a best
effort, not proof: the assistant could repeat a value through a tool it
controls. Values it wrote itself (its memory, its notes, team replies)
never count as cited, and every refresh is in the audit log.

If the fact changed after the suggestion was queued, approving is refused.
Check the current value, then choose **Approve anyway** if you still want it.

## Add and expire facts yourself

Add a target (a name, a kind such as `host` or `service`, a description),
then set facts on it. A fact expires after 90 days, or after the target's
own limit. An expired fact is still shown to the assistant, marked STALE.
You can set a fact's expiry in days, or to never.

Don't put a password or token in a note. Such a value is refused. Use a
[secret handle](22-secret-handles.md) such as `{{secret:proxmox_token}}` instead.

## From the terminal

    aivyx-pa notes list
    aivyx-pa notes queue
    aivyx-pa notes approve 3
    aivyx-pa notes expiry docker-vm address --days 365

See the [command-line reference](../manual/reference/01-cli.md#aivyx-pa-notes)
and `docs/FIELD_NOTES.md` for every command, export and import to
aivyx-coder, and what isn't covered. Field notes work in the main chat, the
autonomous loop, standing agents, board work and voice; not for federation
peers, aivyx-coder workers, or chat-app sessions. In the local terminal chat
the assistant can read notes, but its suggestions are always uncited.
