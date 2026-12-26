# Field notes (preview)

**Field notes** are facts about named things, such as a server's address or
the user to log in as, that you have approved. Your assistant reads them so
it stops rediscovering the same things. It can suggest a new one, but only
you can make it a fact.

Field notes are a preview: they may change in a later version. They need
the assistant running in the background (the daemon), which is how the
Studio runs anyway.

## Review what it suggests

Open **Field notes** in the Studio, under **Memory**. Suggested facts are the
yellow strips at the top. A strip opens to the assistant's reason, the value
the fact has now, and whether the value was **seen**:

- **Yes**, with the tool: the value appeared in what that tool gave back in
  that chat. In the terminal this is called *cited*.
- **Not confirmed**: it didn't, so the assistant may have guessed. In the
  terminal this is called *uncited*.

A warning is added when the text looks like a prompt injection.

Seen doesn't mean true, and not confirmed doesn't mean false. A value that was
seen can come from something an attacker wrote, such as a web page. Read the
value, then choose **Approve**, **Change it** or **Turn down**.

If the assistant suggests a fact's current value again and it is cited,
the fact's check date is refreshed without asking you. That is a best
effort, not proof: the assistant could repeat a value through a tool it
controls. Values it wrote itself (its memory, its notes, team replies)
never count as cited, and every refresh is in the audit log.

If the fact changed after the suggestion was queued, approving is refused.
Check the current value, then choose **Approve anyway** if you still want it.

## Add and expire facts yourself

Under **What you approved**, open **Add a machine, service or repository** and
give it a name, a kind such as `host` or `service`, and a description. Then open
its strip and choose **Add a fact**. A fact expires after 90 days, or after the target's
own limit. An expired fact is still shown to the assistant, marked STALE.
**Change** next to a fact sets its value and
its expiry, in days or never.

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
