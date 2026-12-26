# Memory — how your assistant remembers

Your assistant has a long-term memory that grows as you work together. It's
stored encrypted on your machine and is the reason it gets more useful over time
instead of starting fresh every conversation.

In the Studio, the place **Memory** gives you a window into it, with the pages
**Memory**, **Wiki** and **Graph**. ([Field notes](21-field-notes.md) are there
too.)

## What it remembers

As you talk, the assistant records durable facts worth keeping — your
preferences, ongoing projects, decisions, useful context. It doesn't memorize
every message; it keeps what's likely to matter later. When you ask something, it
pulls back the relevant pieces to inform its answer.

Recall finds memories by keyword and — when an embeddings model is set up —
by meaning, so asking about "the trip to Japan" finds the note that says
"flights to Tokyo booked for May". Setup arranges embeddings for you with Ollama (it offers to
download a small model). Any other local server needs an `[embedding]` section
with an explicit local `base_url`, `model` and `dimensions`; until then recall is keyword-only.

## The Memory screen

Everything your assistant has learned is here: its topics first, then the
newest memories by day. Open a strip to read it. Search by word, or switch on
**By meaning**. **Map** shows the topics as dots, with a line between topics
that are often recalled together; press a dot to open that topic.

At the end it says how recall has gone lately: how often it helped, what was
kept for longer because of it, and which topics helped most.

### When two memories don't agree

Each time you open the page, the model looks for memories that contradict each
other, such as two dates for one birthday. This can take a few seconds, and you
can go on meanwhile. What it finds is a yellow strip at the top. Open it to
read both and the reason, then keep the newer one, keep the older one, or say
that both are right. The one you don't keep is deleted. A pair you called right
isn't shown again.

## The Wiki screen

The **Wiki** is your assistant's knowledge consolidated into readable per-topic
pages. Where the Memory screen shows raw entries, the Wiki shows a synthesized
summary of what it knows about a subject, with links to related topics. Think of
it as the encyclopedia your assistant writes about your world.

## The Graph screen

The **Graph** is your assistant's knowledge as a map of things and how they
relate: people, projects and places are the points, and each line is a
named relationship — *works on*, *lives in*, *depends on*. Press a point to
open its strip below the map, which says the same in sentences. On a narrow
screen only the strips are shown. It's a good way to see the shape of what your assistant
understands.

## Turning on the full memory

The Wiki and the Graph stay empty until you turn on the **smart** memory
profile, because building them takes model calls in the background. Add
this to your config file and restart the daemon:

```toml
[memory]
profile = "smart"
```

`lite` is the middle ground: smarter recall over what's already stored, with
no extra model calls. See the [configuration reference](https://github.com/Aivyx-Agent/aivyx-pa/blob/main/docs/manual/reference/02-configuration.md)
for the finer settings.

## Privacy

All of this lives in an encrypted file on your machine, unlocked by your
passphrase. It is never uploaded anywhere. If you delete a memory, it's gone.
