# Files and paths

Where Aivyx PA keeps things, for the default instance and for a named one.
Every path is built in one place in the code (`crates/aivyx-instance`), so
this page is the whole list.

`~` is your home directory. `$XDG_CONFIG_HOME`, `$XDG_DATA_HOME` and
`$XDG_RUNTIME_DIR` are honoured when set; the defaults below assume they
aren't (`~/.config`, `~/.local/share`, and no runtime directory). The same
layout is used on Linux, macOS and WSL.

## The default instance

| What | Where | Change it with |
|---|---|---|
| Config file | `~/.config/aivyx-pa/aivyx-pa.toml` (a `./aivyx-pa.toml` in the current directory is not read) | `AIVYX_PA_CONFIG_PATH` |
| Team config (optional) | `team.toml` beside the config file | `[team] roster_path` |
| Encrypted store — memory, Persona, skills, audit log, secrets | `~/.local/share/aivyx-pa/store.redb`, plus its salt, `store.redb.salt` | `[storage] path`, `AIVYX_PA_STORAGE_PATH` |
| Studio sign-in token | `studio-token`, next to the store | — (`aivyx-pa studio` prints a sign-in link) |
| Layout version of the instance (`1`; a newer aivyx-pa's layout is refused) | `~/.local/share/aivyx-pa/layout-version` | — |
| Saved passphrase, when there's no OS keyring | `~/.config/aivyx-pa/daemon.env` (mode `0600`) | delete it to be asked each time |
| YubiKey unlock entries: the wrapped master key for each enrolled card (useless without the card; back it up with your config) | `~/.config/aivyx-pa/card-unlock.toml` (mode `0600`) | `aivyx-pa card add` / `remove` |
| Federation keys (preview): the Ed25519 identity and the X25519 transport key, each sealed under the master key | `~/.local/share/aivyx-pa/federation/identity.key`, `transport.key` | created by the first `aivyx-pa federation card`; peers are in the config file's `[[federation.peers]]` |
| Daemon socket and PID file | `$XDG_RUNTIME_DIR/aivyx-pa/daemon.sock`, `daemon.pid` — else `~/.local/share/aivyx-pa/` | — |
| Log of a daemon started on demand | `daemon.log`, next to the socket | — |
| Log of a daemon running as a service | the system journal: `journalctl --user -u aivyx-pa-daemon -f` | — |
| Your files at the `sandbox` access level | `~/aivyx-pa-sandbox` | `aivyx-pa access`, `[access]`, `[fs] root` |
| The agent's own workspace (journal, notes, plans) | `~/.aivyx-pa/workspace` | `[workspace] path`, `AIVYX_PA_WORKSPACE` |
| Integration settings (Gmail, Obsidian, toolkit…) | `~/.aivyx-pa/tool-processes/<tool>/` | — |
| Playbooks (preview): one `<name>.toml` each; the agent can't write here | `~/.aivyx-pa/playbooks/` | — |
| KV-cache slots (local llama.cpp) | Linux: `~/.local/share/aivyx-pa/kvcache`; macOS: `~/Library/Application Support/aivyx-pa/kvcache` | `[kvcache] store_path`, `AIVYX_PA_KVCACHE_STORE_PATH` |
| Generated images | `~/.local/share/aivyx-pa/vision/` | the vision tool's own config |
| Studio | `http://127.0.0.1:7843` | `[studio] port`, `host` |
| Background service | Linux: `aivyx-pa-daemon.service` (user unit); macOS: `com.aivyx-pa.daemon` | `aivyx-pa daemon install` / `uninstall` |
| Passphrase in the OS keyring | service `aivyx-pa`, account `passphrase` | — |
| The binary | `~/.cargo/bin/aivyx-pa` from the installer | the installer's `--install-path` |

## A named instance

A [named instance](../../guide/16-named-instances.md) `<n>` gets its own copy
of everything. The default instance's paths never change.

| What | Where |
|---|---|
| Config file | `~/.config/aivyx-pa/instances/<n>/aivyx-pa.toml` |
| Saved passphrase | `~/.config/aivyx-pa/instances/<n>/daemon.env` |
| Store, Studio token | `~/.local/share/aivyx-pa/instances/<n>/` |
| Federation keys (preview) | `~/.local/share/aivyx-pa/instances/<n>/federation/` |
| Daemon socket, PID file, log | `$XDG_RUNTIME_DIR/aivyx-pa/instances/<n>/` — else `~/.local/share/aivyx-pa/instances/<n>/` |
| Your files at `sandbox` | `~/aivyx-pa-sandbox-<n>` |
| Workspace, integration settings, playbooks | `~/.aivyx-pa/instances/<n>/` |
| KV-cache slots | `…/aivyx-pa/instances/<n>/kvcache` under the same base as above |
| Generated images | `~/.local/share/aivyx-pa/instances/<n>/vision/` |
| Studio | the port `aivyx-pa instances create` picked, from 7844 up |
| Background service | `aivyx-pa-daemon-<n>.service`; macOS `com.aivyx-pa.daemon.<n>` |
| Keyring entry | service `aivyx-pa`, account `passphrase:<n>` |

Instance names are 1–32 letters, digits and `-`, not starting or ending
with `-`. `aivyx-pa instances list` shows every instance with its
config path and Studio port.

## What to back up

The store holds everything the agent has learned and done — memory,
Persona, skills, missions, the audit log and your saved keys — encrypted
with your passphrase. Back up:

1. the store (`store.redb`) **and** its salt file (`store.redb.salt`) —
   the salt is needed to turn your passphrase into the key, so a store
   without it can't be opened,
2. the config file (and `team.toml`, if you use one),
   and, if you use federation, the `federation/` folder next to the store
   (without it, `card` makes new keys and every peer must re-add the new
   card),
3. your passphrase, somewhere safe and separate — without it the store
   can't be opened.

To carry only your Profile and Persona to another install, use
`aivyx-pa identity export` / `import` instead. See
[Backups, upgrades and moving](../../guide/18-backups-upgrades-and-moving.md).

## What the agent can't read

Ward, the sensitive-path guard, blocks the agent's own file and shell tools
from reading the store, `daemon.env`, the Studio token, the KV-cache
directory and the federation `.key` files, along with your SSH keys, cloud credentials and `.env` files —
whatever the access level. See
[Security and privacy](../../guide/17-security-and-privacy.md).
