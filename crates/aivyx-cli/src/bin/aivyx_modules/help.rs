//! Chapter — real `--help` / `-h` / `help` for `aivyx-pa` and every
//! subcommand. Spec:
//! `docs/superpowers/specs/2026-09-29-first-run-coherence-design.md` §A3.
//!
//! Before this module, `aivyx-pa --help`, `-h` and `help` all fell through
//! to `parse_cli_args_from`'s final "unrecognized argument" arm — the
//! 2026-09-28 UI/UX audit flagged this as the very first thing a new
//! operator hits. [`COMMANDS`] is the single source of truth for every
//! top-level subcommand's one-line summary and usage; [`intercept`] is
//! called at the top of `parse_cli_args_from` (so no subcommand module's
//! own parsing has to change), and `aivyx.rs`'s
//! `help_table_has_no_drift_from_dispatcher` test scans the parser source
//! for every `args[0] == "..."` dispatch and asserts each has an entry
//! here — add a subcommand without a table row, and that test fails.
//!
//! Never invent a flag here: every usage line below was read off the
//! subcommand's own parsing in `aivyx.rs` (or, for `--verify-only` /
//! `--channel` / `--role` / `--print-role` / `--no-daemon` / `--provider`
//! / `--mcp` / `--mcp-sse`, the REPL flag loop at the end of
//! `parse_cli_args_from`).

/// Which grouped section of the top-level help a command's entry prints
/// under. Declaration order of [`COMMANDS`] within a group is the order
/// it prints in; group order here matches spec A3's listed grouping.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Group {
    FrontEnds,
    Daemon,
    Setup,
    Agent,
    Tools,
    Inspection,
    Developer,
}

/// One top-level subcommand's help-table entry.
pub struct CommandHelp {
    /// Exactly the string matched by `args[0] == "<name>"` in
    /// `parse_cli_args_from` — this is also what `<name> --help`/`-h`
    /// matches against in [`intercept`].
    pub name: &'static str,
    pub group: Group,
    /// One line, no trailing period, fits after a padded name column.
    pub summary: &'static str,
    /// One `aivyx-pa ...` line per accepted form. A line that doesn't
    /// start with `aivyx-pa` is a wrapped continuation of the line
    /// above it (kept as a separate entry only to stay under ~80
    /// columns).
    pub usage: &'static [&'static str],
}

/// `args[0]` values the dispatcher matches with `args[0] == "..."` that
/// are *not* real subcommands — the version probe short-circuits before
/// any other parsing and has no per-command help entry of its own (it's
/// listed under "Global flags" in [`render_top_level_help`] instead).
/// The drift-guard test excludes these from the "every dispatched name
/// needs a table entry" check. Only that test (in `aivyx.rs`'s
/// `mod tests`) reads this, so it's `cfg(test)` — otherwise the plain
/// (non-test) `bin` target in `--all-targets` sees it as dead code.
#[cfg(test)]
pub const NON_SUBCOMMAND_DISPATCH_NAMES: &[&str] = &["--version", "-V"];

/// One global flag's entry under "Global flags" in the top-level help.
pub struct GlobalFlag {
    /// The flag and its argument, as typed (`--role <name>`).
    pub usage: &'static str,
    /// Its description, one entry per printed line.
    pub help: &'static [&'static str],
}

/// The global flags, in the order the top-level help prints them. R4: this
/// table is also the "(global flags)" block of `docs/stable/cli.txt`. Read
/// off the REPL flag loop at the end of `parse_cli_args_from` and the
/// `--instance` pre-pass; deprecated spellings are `DEPRECATED_FLAGS`.
pub const GLOBAL_FLAGS: &[GlobalFlag] = &[
    GlobalFlag {
        usage: "--instance <name>",
        help: &["Use a named instance (multi-instance support)."],
    },
    GlobalFlag { usage: "--verify-only", help: &["Forensic: verify the audit chain and exit."] },
    GlobalFlag {
        usage: "--channel <kind>",
        help: &["local | telegram | discord | slack | matrix |", "proton | signal | voice."],
    },
    GlobalFlag { usage: "--role <name>", help: &["Use a named role for this session."] },
    GlobalFlag {
        usage: "--print-role <name>",
        help: &["Print a role's rendered envelope and exit."],
    },
    GlobalFlag {
        usage: "--no-daemon",
        help: &["Chat in-process: don't connect to a running", "daemon or start one."],
    },
    GlobalFlag {
        usage: "--provider <kind>",
        help: &[
            "ollama | llamacpp | jan | lemonade | broker |",
            "mistralrs | openai (a local server).",
        ],
    },
    GlobalFlag {
        usage: "--mcp <name:command[:arg1,arg2,...]>",
        help: &[
            "Attach a stdio MCP server for this session",
            "(was --mcp-server, still accepted).",
        ],
    },
    GlobalFlag {
        usage: "--mcp-sse <name:url>",
        help: &["Attach an SSE MCP server for this session."],
    },
    GlobalFlag { usage: "--version, -V", help: &["Print the version and exit."] },
];

/// The "Global flags" lines of the top-level help: the flag in a 22-column
/// field, or on its own line when it is wider.
fn global_flag_lines() -> String {
    const WIDTH: usize = 22;
    let indent = " ".repeat(2 + WIDTH + 1);
    let mut out = String::new();
    for f in GLOBAL_FLAGS {
        let mut help = f.help.iter();
        if f.usage.len() <= WIDTH {
            let first = help.next().copied().unwrap_or_default();
            out.push_str(&format!("  {:<WIDTH$} {first}\n", f.usage));
        } else {
            out.push_str(&format!("  {}\n", f.usage));
        }
        for line in help {
            out.push_str(&format!("{indent}{line}\n"));
        }
    }
    out
}

/// `federation`'s usage lines; `yubikey-init` only in a `yubikey` build.
#[cfg(not(feature = "yubikey"))]
const FEDERATION_USAGE: &[&str] = &[
    "aivyx-pa federation card",
    "aivyx-pa federation peer add <id> <card> --address <host:port>",
    "    [--verbs chat,task,search] [--scopes <scope,...>]",
    "    [--ceiling manual|assisted] [--task-timeout-secs <N>]",
    "aivyx-pa federation peer list",
    "aivyx-pa federation peer remove <id>",
    "aivyx-pa federation ping <peer>",
    "aivyx-pa federation send <peer> <chat|task|search> <text>",
];
#[cfg(feature = "yubikey")]
const FEDERATION_USAGE: &[&str] = &[
    "aivyx-pa federation card",
    "aivyx-pa federation peer add <id> <card> --address <host:port>",
    "    [--verbs chat,task,search] [--scopes <scope,...>]",
    "    [--ceiling manual|assisted] [--task-timeout-secs <N>]",
    "aivyx-pa federation peer list",
    "aivyx-pa federation peer remove <id>",
    "aivyx-pa federation ping <peer>",
    "aivyx-pa federation send <peer> <chat|task|search> <text>",
    "aivyx-pa federation yubikey-init <instance-id> <key-binding-path>",
    "    [--card <serial>] [--overwrite-existing-key]",
];

/// `board`'s usage lines (A20, preview).
const BOARD_USAGE: &[&str] = &[
    "aivyx-pa board list [--project <id>]",
    "    [--state todo|running|review|done|cancelled]",
    "aivyx-pa board show <task>",
    "aivyx-pa board goal add \"<title>\"",
    "    [--description \"<text>\"]",
    "aivyx-pa board goal list",
    "aivyx-pa board project add <goal> \"<title>\"",
    "    [--description \"<text>\"]",
    "aivyx-pa board project list [--goal <id>]",
    "aivyx-pa board task add (--project <id> | --parent <task>) \"<title>\"",
    "    [--description \"<text>\"] [--no-review]",
    "    [--owner role:<name>|team|agent:<name>|coder:<name>]",
    "aivyx-pa board agent list",
    "aivyx-pa board agent add <name>",
    "    --works-as role:<name>|team|coder:<name>",
    "    [--title \"<t>\"] [--reports-to <agent>] [--heartbeat \"<cron>\"]",
    "    [--wake-on-assign]",
    "aivyx-pa board agent edit <name> [--name <new>] [--title \"<t>\"]",
    "    [--reports-to <agent>|--no-reports-to]",
    "    [--works-as role:<name>|team|coder:<name>]",
    "    [--heartbeat \"<cron>\"|--no-heartbeat]",
    "    [--wake-on-assign|--no-wake-on-assign]",
    "aivyx-pa board agent pause|resume|remove|wake <name>",
    "aivyx-pa board workspace list",
    "aivyx-pa board workspace add <name> <path>",
    "aivyx-pa board workspace remove <name>",
    "aivyx-pa board assign <task>",
    "    role:<name>|team|agent:<name>|coder:<name>|none",
    "aivyx-pa board start <task>",
    "aivyx-pa board approve <task>",
    "aivyx-pa board send-back <task> \"<why>\"",
    "aivyx-pa board cancel <task>",
    "aivyx-pa board comment <task> \"<text>\"",
];

/// `secret`'s usage lines.
const SECRET_USAGE: &[&str] = &[
    "aivyx-pa secret set <name> --tools <t>[,<t>...] [--host <h>]...",
    "    [--url-prefix <u>]... [--path <p>]...",
    "aivyx-pa secret list",
    "aivyx-pa secret bind <name> --tools <t>[,<t>...] [--host <h>]...",
    "    [--url-prefix <u>]... [--path <p>]...",
    "aivyx-pa secret remove <name>",
    "aivyx-pa secret import --from-env-file <file> --tools <t>[,<t>...]",
    "    [--host <h>]... [--url-prefix <u>]... [--path <p>]...",
];

/// `notes`'s usage lines.
const NOTES_USAGE: &[&str] = &[
    "aivyx-pa notes list",
    "aivyx-pa notes show <target>",
    "aivyx-pa notes add <target> --kind <host|service|repo|api|device|other>",
    "    [--description <text>] [--ttl-days <1-3650>]",
    "aivyx-pa notes set <target> <key> <value>",
    "aivyx-pa notes rm <target> [<key>] [--yes]",
    "aivyx-pa notes expiry <target> <key> (--days <N> | --never)",
    "aivyx-pa notes queue",
    "aivyx-pa notes approve <id> [--value <v>] [--force] [--yes]",
    "    (--force or --yes: approve through a conflict, a fact changed since)",
    "aivyx-pa notes reject <id>",
    "aivyx-pa notes export [--target <t>]...",
    "aivyx-pa notes import <file> [--yes]",
];

/// `playbook`'s usage lines.
const PLAYBOOK_USAGE: &[&str] = &[
    "aivyx-pa playbook list",
    "aivyx-pa playbook show <name>",
    "aivyx-pa playbook check <name>",
    "aivyx-pa playbook run <name> [<param>=<value>...]",
    "aivyx-pa playbook freeze --session <id> --out <name>",
    "    (--last <n> | --from <i> --to <j>)",
];

pub const COMMANDS: &[CommandHelp] = &[
    // ---- Chat and front ends ----------------------------------------
    CommandHelp {
        name: "tui",
        group: Group::FrontEnds,
        summary: "Terminal UI: your chat, what needs you and what is next",
        usage: &["aivyx-pa tui [--role <name>] [--theme <dark|light|terminal>]"],
    },
    CommandHelp {
        name: "--headless",
        group: Group::FrontEnds,
        summary: "One-shot or piped headless turn over the daemon",
        usage: &[
            "aivyx-pa --headless \"<task>\"",
            "aivyx-pa --headless          (stdin session mode, piped input)",
        ],
    },
    // ---- Daemon -------------------------------------------------------
    CommandHelp {
        name: "instances",
        group: Group::Setup,
        summary: "List, create, or remove named instances (separate agents)",
        usage: &[
            "aivyx-pa instances list",
            "aivyx-pa instances create <name>",
            "aivyx-pa instances remove <name>",
        ],
    },
    CommandHelp {
        name: "daemon",
        group: Group::Daemon,
        summary: "Run, check, stop, install, or uninstall the daemon",
        usage: &[
            "aivyx-pa daemon run [--studio] [--studio-port <N>]",
            "aivyx-pa daemon status",
            "aivyx-pa daemon stop",
            "aivyx-pa daemon install [--studio] [--no-start]",
            "aivyx-pa daemon uninstall",
        ],
    },
    // ---- Setup ----------------------------------------------------------
    CommandHelp {
        name: "init",
        group: Group::Setup,
        summary: "Interactive first-run setup wizard (local models only)",
        usage: &["aivyx-pa init [--template <name>] [--list-templates]"],
    },
    CommandHelp {
        name: "doctor",
        group: Group::Setup,
        summary: "Check config, storage, local-only models and the provider",
        usage: &["aivyx-pa doctor"],
    },
    CommandHelp {
        name: "studio",
        group: Group::Setup,
        summary: "Print the Studio sign-in link (or its token)",
        usage: &["aivyx-pa studio", "aivyx-pa studio --token"],
    },
    CommandHelp {
        name: "keyring",
        group: Group::Setup,
        summary: "Manage the OS-keyring-stored passphrase",
        usage: &["aivyx-pa keyring set|clear|status"],
    },
    CommandHelp {
        name: "card",
        group: Group::Setup,
        summary: "Manage the YubiKeys that unlock PA",
        usage: &[
            "aivyx-pa card add [--card <serial>] [--label <name>]",
            "aivyx-pa card list",
            "aivyx-pa card remove <serial>",
        ],
    },
    CommandHelp {
        name: "unlock",
        group: Group::Daemon,
        summary: "Unlock a locked daemon with a YubiKey (or the passphrase)",
        usage: &["aivyx-pa unlock [--card <serial>] [--passphrase]"],
    },
    CommandHelp {
        name: "lock",
        group: Group::Daemon,
        summary: "Lock the running daemon (it restarts locked)",
        usage: &["aivyx-pa lock"],
    },
    CommandHelp {
        name: "access",
        group: Group::Setup,
        summary: "Show or set the filesystem/network access level",
        usage: &[
            "aivyx-pa access show",
            "aivyx-pa access set <sandbox|workspace|home|full|custom>",
            "    [--root <dir>] [--yes]",
        ],
    },
    CommandHelp {
        name: "autonomy",
        group: Group::Setup,
        summary: "Show or set the autonomy level",
        usage: &[
            "aivyx-pa autonomy show",
            "aivyx-pa autonomy set <manual|assisted|supervised|autonomous|unleashed>",
            "    [--yes]",
        ],
    },
    // ---- The agent ------------------------------------------------------
    CommandHelp {
        name: "role",
        group: Group::Agent,
        summary: "Import an approved role-change proposal",
        usage: &["aivyx-pa role import <proposal-id> [--yes] [--force]"],
    },
    CommandHelp {
        name: "persona",
        group: Group::Agent,
        summary: "Inspect and manage the agent's learned persona",
        usage: &[
            "aivyx-pa persona show",
            "aivyx-pa persona list [--auto-only | --manual-only]",
            "aivyx-pa persona revert <delta-id>",
            "aivyx-pa persona proposals list",
            "    [--status <pending|approved|rejected|superseded|all>]",
            "aivyx-pa persona proposals show <proposal-id>",
            "aivyx-pa persona proposals approve <proposal-id>",
            "aivyx-pa persona proposals reject <proposal-id> [--reason <text>]",
            "aivyx-pa persona conflicts",
            "aivyx-pa persona resolve <id> --remove <a|b>",
            "aivyx-pa persona dismiss <id>",
        ],
    },
    CommandHelp {
        name: "profile",
        group: Group::Agent,
        summary: "Show, edit, or apply hints to the operator profile",
        usage: &[
            "aivyx-pa profile show",
            "aivyx-pa profile edit",
            "aivyx-pa profile apply-hint <proposal-id> [--yes]",
        ],
    },
    CommandHelp {
        name: "skills",
        group: Group::Agent,
        summary: "Teach, update, or forget a manual skill",
        usage: &[
            "aivyx-pa skills teach <name> <trigger> <procedure>",
            "aivyx-pa skills update <name> [--trigger <t>] [--procedure <p>]",
            "aivyx-pa skills forget <name>",
        ],
    },
    CommandHelp {
        name: "team",
        group: Group::Agent,
        summary: "Run and manage multi-agent team missions",
        usage: &[
            "aivyx-pa team roster [--config <path>]",
            "aivyx-pa team init [--pack <default|path>] [--out <path>] [--force]",
            "aivyx-pa team run \"<mission>\" [--config <path>]",
            "aivyx-pa team start \"<goal>\" [--config <path>]",
            "aivyx-pa team start --plan <file.json> [--config <path>]",
            "aivyx-pa team list",
            "aivyx-pa team status [<mission-id>]",
            "aivyx-pa team approve|reject <mission-id> <step>",
            "aivyx-pa team abort|pause|resume <mission-id>",
        ],
    },
    CommandHelp {
        name: "loop",
        group: Group::Agent,
        summary: "Stock the autonomous backlog and drive runs",
        usage: &[
            "aivyx-pa loop add <title> [<body>] [--body <text>] [--priority <N>]",
            "aivyx-pa loop list",
            "aivyx-pa loop start [--max-iterations <N>]",
            "aivyx-pa loop status",
            "aivyx-pa loop stop",
            "aivyx-pa loop skip <story-id>",
            "aivyx-pa loop log [--limit <N>]",
        ],
    },
    CommandHelp {
        name: "review",
        group: Group::Agent,
        summary: "Review steps parked for your approval",
        usage: &[
            "aivyx-pa review [list]",
            "aivyx-pa review approve <id> [--yes]",
            "aivyx-pa review deny <id>",
        ],
    },
    CommandHelp {
        name: "board",
        group: Group::Agent,
        summary: "The work board: goals, projects and tasks your agents work",
        usage: BOARD_USAGE,
    },
    CommandHelp {
        name: "secret",
        group: Group::Agent,
        summary: "Secret handles: credentials tools use, the model never sees",
        usage: SECRET_USAGE,
    },
    CommandHelp {
        name: "notes",
        group: Group::Agent,
        summary: "Field notes: approve, set, expire, import, export facts",
        usage: NOTES_USAGE,
    },
    CommandHelp {
        name: "playbook",
        group: Group::Agent,
        summary: "Playbooks: list, show, check, run and freeze them",
        usage: PLAYBOOK_USAGE,
    },
    CommandHelp {
        name: "memory",
        group: Group::Agent,
        summary: "Inspect, search, and manage agent memory",
        usage: &[
            "aivyx-pa memory list",
            "aivyx-pa memory show <topic> [--limit <N>]",
            "aivyx-pa memory search <query> [--semantic] [--limit <N>]",
            "aivyx-pa memory evict <topic> [--yes]",
            "aivyx-pa memory wiki [topic]",
            "aivyx-pa memory graph [entity]",
            "aivyx-pa memory conflicts",
            "aivyx-pa memory resolve <topic> --archive <seq>",
            "aivyx-pa memory dismiss <id>",
        ],
    },
    CommandHelp {
        name: "learning",
        group: Group::Agent,
        summary: "Show what the agent has learned recently",
        usage: &["aivyx-pa learning [--window <secs>]"],
    },
    // ---- Tools and integrations ------------------------------------------
    CommandHelp {
        name: "tools",
        group: Group::Tools,
        summary: "Show recent tool-call activity",
        usage: &["aivyx-pa tools [--window <secs>]"],
    },
    CommandHelp {
        name: "tool",
        group: Group::Tools,
        summary: "Scaffold a new out-of-process tool",
        usage: &["aivyx-pa tool init <path> [--force]"],
    },
    CommandHelp {
        name: "mcp",
        group: Group::Tools,
        summary: "Inspect MCP server status and recipes",
        usage: &["aivyx-pa mcp status", "aivyx-pa mcp recipes [name]"],
    },
    CommandHelp {
        name: "mcp-server",
        group: Group::Tools,
        summary: "Run a bundled MCP server",
        usage: &["aivyx-pa mcp-server web-search"],
    },
    CommandHelp {
        name: "tool-programs",
        group: Group::Setup,
        summary: "List or install the tool programs (Gmail, Toolkit, …)",
        usage: &["aivyx-pa tool-programs [list]", "aivyx-pa tool-programs install [--dir <folder>]"],
    },
    CommandHelp {
        name: "connect",
        group: Group::Tools,
        summary: "Guided OAuth credential onboarding",
        usage: &["aivyx-pa connect", "aivyx-pa connect <service>"],
    },
    CommandHelp {
        name: "signal",
        group: Group::Tools,
        summary: "Verify Signal safety numbers",
        usage: &["aivyx-pa signal verify"],
    },
    CommandHelp {
        name: "matrix",
        group: Group::Tools,
        summary: "Verify the assistant's Matrix device",
        usage: &["aivyx-pa matrix verify"],
    },
    CommandHelp {
        name: "pack",
        group: Group::Tools,
        summary: "Build, inspect, and install signed vertical packs",
        usage: &[
            "aivyx-pa pack keygen <keyfile>",
            "aivyx-pa pack build <staging-dir> --key <keyfile> --out <file>",
            "aivyx-pa pack inspect <bundle-file> [--allow-untrusted]",
            "aivyx-pa pack check <pack-dir>",
            "aivyx-pa [--instance <name>] pack install <bundle-file>",
        ],
    },
    CommandHelp {
        name: "notify",
        group: Group::Tools,
        summary: "Show notification delivery history",
        usage: &["aivyx-pa notify history [--target <name>] [--limit <N>]"],
    },
    // ---- Inspection -----------------------------------------------------
    CommandHelp {
        name: "audit",
        group: Group::Inspection,
        summary: "Export the HMAC-chained audit log",
        usage: &[
            "aivyx-pa audit export [--from <seq>] [--limit <N>]",
            "    [--event-type <type>]",
            "    (type: tool_call, scope_denied, turn_started, turn_ended,",
            "     memory_access, auto_notify_dispatched, skill_auto_proposal,",
            "     skill_invocation, store_unlocked, federation_crossing,",
            "     board_changed, secret_used, secret_refused, secret_changed,",
            "     field_note_proposed, field_note_read, field_note_approved,",
            "     field_note_rejected, field_note_changed, playbook_run_started,",
            "     playbook_step, playbook_run_finished, playbook_run)",
        ],
    },
    CommandHelp {
        name: "cost",
        group: Group::Inspection,
        summary: "Show model usage: turns and tokens",
        usage: &["aivyx-pa cost [--today]"],
    },
    CommandHelp {
        name: "routing",
        group: Group::Inspection,
        summary: "Inspect model-routing decisions",
        usage: &[
            "aivyx-pa routing status",
            "aivyx-pa routing explain [--limit <N>]",
            "aivyx-pa routing allow-shared <session-id>",
        ],
    },
    CommandHelp {
        name: "identity",
        group: Group::Inspection,
        summary: "Export or import the agent's federation identity",
        usage: &[
            "aivyx-pa identity export <path>",
            "aivyx-pa identity import <path> [--force]",
        ],
    },
    // A19: federation between your own machines, in every build. R9:
    // `yubikey-init` is a build-time feature (`yubikey`), so only builds
    // with it list it.
    CommandHelp {
        name: "federation",
        group: Group::Tools,
        summary: "Pair this instance with your other PA instances",
        usage: FEDERATION_USAGE,
    },
    CommandHelp {
        name: "tool-relevance",
        group: Group::Developer,
        summary: "Dump tool-relevance keyword scoring",
        usage: &["aivyx-pa tool-relevance dump [--keyword-key <key>]"],
    },
    CommandHelp {
        name: "workspace",
        group: Group::Inspection,
        summary: "Browse the agent's workspace directory",
        usage: &[
            "aivyx-pa workspace path",
            "aivyx-pa workspace ls [path]",
            "aivyx-pa workspace cat <path>",
        ],
    },
];

/// What [`intercept`] found in the raw argv, before any subcommand
/// dispatch or parsing runs.
pub enum HelpRequest {
    TopLevel,
    Command(&'static CommandHelp),
}

/// Look up a table entry by its dispatcher name.
pub fn command_help(name: &str) -> Option<&'static CommandHelp> {
    COMMANDS.iter().find(|c| c.name == name)
}

/// Check the raw post-binary-name argv for a help request, before
/// `parse_cli_args_from` (and therefore every subcommand's own
/// parsing) ever sees it.
///
/// - `aivyx-pa --help` / `-h` / `help` (as `args[0]`, regardless of
///   what follows) → [`HelpRequest::TopLevel`].
/// - `aivyx-pa <command> --help` / `-h` (as `args[1]`), where
///   `<command>` is a known dispatcher name → that command's
///   [`HelpRequest::Command`].
/// - Anything else → `None`, so the caller falls through to the
///   normal parse/dispatch path unchanged.
pub fn intercept(args: &[String]) -> Option<HelpRequest> {
    let first = args.first()?;
    if first == "--help" || first == "-h" || first == "help" {
        return Some(HelpRequest::TopLevel);
    }
    match args.get(1).map(String::as_str) {
        Some("--help") | Some("-h") => command_help(first).map(HelpRequest::Command),
        _ => None,
    }
}

/// Render one command's help entry: summary + usage lines.
pub fn render_command_help(cmd: &CommandHelp) -> String {
    let mut out = String::new();
    out.push_str(cmd.summary);
    out.push_str(".\n\nUsage:\n");
    for line in cmd.usage {
        out.push_str("  ");
        out.push_str(line);
        out.push('\n');
    }
    out
}

/// Render the `name  summary` lines for every [`COMMANDS`] entry in
/// `group`, in table order.
fn group_lines(group: Group) -> String {
    let mut out = String::new();
    for cmd in COMMANDS.iter().filter(|c| c.group == group) {
        out.push_str(&format!("  {:<17} {}.\n", cmd.name, cmd.summary));
    }
    out
}

/// Render the full grouped top-level help — what `aivyx-pa --help`,
/// `-h` and `help` print.
pub fn render_top_level_help() -> String {
    let mut out = String::new();
    out.push_str("aivyx-pa — a local-first autonomous agent platform.\n\n");
    out.push_str("Usage:\n");
    out.push_str("  aivyx-pa [flags]            Start an interactive chat session (REPL).\n");
    out.push_str("  aivyx-pa <command> [args]   Run a subcommand.\n");
    out.push_str("  aivyx-pa <command> --help   Show help for one command.\n\n");

    out.push_str("Chat and front ends:\n");
    out.push_str("  (no arguments)    Start an interactive chat session (REPL).\n");
    out.push_str(&group_lines(Group::FrontEnds));
    out.push_str("  --channel <kind>  Select the REPL's channel adapter (see Global flags).\n\n");

    out.push_str("Daemon:\n");
    out.push_str(&group_lines(Group::Daemon));
    out.push('\n');

    out.push_str("Setup:\n");
    out.push_str(&group_lines(Group::Setup));
    out.push('\n');

    out.push_str("The agent:\n");
    out.push_str(&group_lines(Group::Agent));
    out.push('\n');

    out.push_str("Tools and integrations:\n");
    out.push_str(&group_lines(Group::Tools));
    out.push('\n');

    out.push_str("Inspection:\n");
    out.push_str(&group_lines(Group::Inspection));
    out.push('\n');

    out.push_str("Developer:\n");
    out.push_str(&group_lines(Group::Developer));
    out.push('\n');

    out.push_str("Global flags:\n");
    out.push_str(&global_flag_lines());
    out.push('\n');

    out.push_str("Run `aivyx-pa <command> --help` for details.\n");
    out
}

/// Point an argument-parsing error at the help that would have answered it:
/// the command's own `--help` when `args` names a known command, otherwise
/// the top-level help. Errors that aren't about an unrecognized argument or
/// subcommand, or that already mention `--help`, pass through unchanged.
pub fn with_help_hint(err: String, args: &[String]) -> String {
    if !err.contains("unrecognized") || err.contains("--help") {
        return err;
    }
    let trimmed = err.trim_end().trim_end_matches('.');
    match args.first().and_then(|name| command_help(name)) {
        Some(cmd) => format!("{trimmed}. Run `aivyx-pa {} --help` for usage.", cmd.name),
        None => format!("{trimmed}. Run `aivyx-pa --help` to see every command."),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn top_level_help_groups_developer_commands_and_avoids_jargon() {
        let help = render_top_level_help();
        let dev = help.find("Developer:\n").expect("a Developer group");
        let tr = help.find("tool-relevance").expect("still listed");
        let flags = help.find("Global flags:").unwrap();
        assert!(dev < tr && tr < flags, "{help}");
        let inspection = help.find("Inspection:\n").unwrap();
        assert!(!help[inspection..dev].contains("tool-relevance"), "{help}");
        assert!(!help.contains("Nonagon"), "{help}");
        assert!(help.contains("multi-agent team missions"), "{help}");
    }

    use super::*;

    /// A19: `federation` is in every build's help. R9: `yubikey-init` needs
    /// the `yubikey` feature, so a build without it does not offer it.
    #[test]
    fn federation_yubikey_init_is_in_help_only_with_the_yubikey_feature() {
        let help = render_top_level_help();
        assert!(help.contains("  federation "), "{help}");
        let cmd = command_help("federation").expect("federation help");
        for sub in ["card", "peer add", "peer list", "peer remove", "ping", "send"] {
            let line = format!("aivyx-pa federation {sub}");
            assert!(cmd.usage.iter().any(|u| u.starts_with(&line)), "{line}");
        }
        let yubikey = cmd.usage.iter().any(|u| u.contains("yubikey-init"));
        assert_eq!(yubikey, cfg!(feature = "yubikey"));
    }

    /// The command line and on-disk/wire format versions pa's 1.0 promises
    /// (docs/COMPATIBILITY.md): every `COMMANDS` entry with its usage lines,
    /// and the version constants pa writes. A change fails until
    /// `UPDATE_STABLE_SURFACE=1 cargo test -p aivyx-cli stable_` rewrites
    /// `docs/stable/` on purpose.
    fn stable_surface() -> [(&'static str, String); 2] {
        use aivyx_config::not_stable::{NOT_STABLE, Snapshot, stale_entries, tag_for};
        let suffix = |line: &str| tag_for(Snapshot::Cli, line).map_or("", |t| t.suffix());
        let mut commands: Vec<&CommandHelp> = COMMANDS.iter().collect();
        commands.sort_by_key(|c| c.name);
        let mut cli = Vec::new();
        for c in commands {
            // R9: the snapshot is the default build's surface:
            // `federation yubikey-init` (and its continuation line) exists
            // only with the `yubikey` feature.
            let usage: Vec<&str> = c
                .usage
                .iter()
                .copied()
                .filter(|u| !u.contains("yubikey-init") && !u.contains("--overwrite-existing-key"))
                .collect();
            // A usage line is tagged by its own text (`not_stable`); a
            // continuation line (indented) carries its usage line's tag, and
            // the command's name line is tagged when all its usage lines are.
            // R26: every command in the Developer group is (developer).
            let developer = c.group == Group::Developer;
            let mut tags: Vec<&str> = Vec::new();
            for u in &usage {
                let tag = match tags.last() {
                    _ if developer => aivyx_config::not_stable::Tag::Developer.suffix(),
                    Some(last) if u.starts_with(' ') => last,
                    _ => suffix(u),
                };
                tags.push(tag);
            }
            let common = if tags.iter().all(|t| *t == tags[0]) { tags[0] } else { "" };
            cli.push(format!("{}{common}", c.name));
            cli.extend(usage.iter().zip(&tags).map(|(u, t)| format!("  {u}{t}")));
        }
        // R4: the global flags, from the table the help is rendered from. A
        // flag value that is not stable (`--channel matrix`) gets its own
        // tagged line, and must be one the flag's help names.
        cli.push("(global flags)".to_string());
        for f in GLOBAL_FLAGS {
            cli.push(format!("  {}{}", f.usage, suffix(f.usage)));
            let flag = f.usage.split([' ', ',']).next().unwrap();
            for e in NOT_STABLE.iter().filter(|e| e.snapshot == Snapshot::Cli) {
                let Some(value) = e.prefix.strip_prefix(flag).and_then(|v| v.strip_prefix(' ')) else {
                    continue;
                };
                let help = f.help.join(" ");
                assert!(
                    help.split(|c: char| !c.is_alphanumeric() && c != '-').any(|w| w == value),
                    "NOT_STABLE names `{flag} {value}`, which the flag's help does not list"
                );
                cli.push(format!("  {}{}", e.prefix, e.tag.suffix()));
            }
        }
        // Old flag spellings still accepted (they warn): part of the surface
        // until 2.0, like the config's deprecated aliases.
        cli.push("(deprecated flags)".to_string());
        cli.extend(
            crate::DEPRECATED_FLAGS
                .iter()
                .map(|(old, new)| format!("  {old}: deprecated alias of {new}")),
        );
        // Old subcommand spellings still accepted (the parser takes both),
        // as `(old, new)`: part of the surface until 3.0.
        const DEPRECATED_SUBCOMMANDS: &[(&str, &str)] =
            &[("aivyx-pa routing allow-cloud", "aivyx-pa routing allow-shared")];
        cli.push("(deprecated subcommands)".to_string());
        cli.extend(
            DEPRECATED_SUBCOMMANDS
                .iter()
                .map(|(old, new)| format!("  {old}: deprecated alias of {new}")),
        );

        // Webhook payloads as JSON key paths. Outgoing: the `notify_target`
        // webhook body. Inbound: `POST /trigger/<id>` reads no body; its
        // replies are the fixed JSON objects in `webhook_listener.rs`.
        // A `version` field is listed with its value, so a bump shows.
        fn walk(prefix: &str, v: &serde_json::Value, out: &mut Vec<String>) {
            match v {
                serde_json::Value::Object(map) if !map.is_empty() => {
                    for (k, v) in map {
                        walk(&format!("{prefix}.{k}"), v, out);
                    }
                }
                _ if prefix.ends_with(".version") => out.push(format!("{prefix} = {v}")),
                _ => out.push(prefix.to_string()),
            }
        }
        let mut webhook = Vec::new();
        let sample = aivyx_channel::notify_webhook::NotifyWebhookBackend::render_payload(
            "t",
            "m",
            Some("s"),
        );
        walk("webhook.notify", &serde_json::to_value(sample).unwrap(), &mut webhook);
        use aivyx_channel::webhook_listener::TriggerReply;
        let replies = [
            TriggerReply::Status { status: "s" },
            TriggerReply::Error { error: "e" },
        ];
        for r in &replies {
            // Exhaustive: a new reply shape must be added to `replies` above.
            match r {
                TriggerReply::Status { .. } | TriggerReply::Error { .. } => {}
            }
            walk("webhook.trigger.response", &serde_json::to_value(r).unwrap(), &mut webhook);
        }
        webhook.sort();

        let mut formats = vec![
            format!(
                "identity_export.schema_version = {}",
                aivyx_channel::identity_export::IDENTITY_EXPORT_SCHEMA_VERSION
            ),
            format!(
                "google_oauth.token_file.schema_version = {}",
                aivyx_google_oauth::storage::CURRENT_SCHEMA_VERSION
            ),
            format!(
                "toolkit.budget_store.schema_version = {}",
                aivyx_toolkit::budget_store::CURRENT_SCHEMA_VERSION
            ),
            format!(
                "toolkit.health_store.schema_version = {}",
                aivyx_toolkit::health_store::CURRENT_SCHEMA_VERSION
            ),
            format!(
                "toolkit.task_store.schema_version = {}",
                aivyx_toolkit::task_store::CURRENT_SCHEMA_VERSION
            ),
            // R2: the instance layout, the audit chain and its export.
            format!("instance.layout_version = {}", aivyx_instance::LAYOUT_VERSION),
            format!("instance.layout_version_file = {}", aivyx_instance::LAYOUT_VERSION_FILE),
            format!("audit.chain.format_version = {}", aivyx_audit::AUDIT_CHAIN_FORMAT_VERSION),
            format!("audit_export.version = {}", crate::audit_export::AUDIT_EXPORT_VERSION),
            format!("storage.schema_versions_table = {}", aivyx_storage::SCHEMA_VERSIONS_TABLE),
            format!("ipc.protocol_version = {}", aivyx_ipc::protocol::PROTOCOL_VERSION),
            format!("tool.protocol_version = {}", aivyx_tool::wire::TOOL_PROTOCOL_VERSION),
            // aivyx-pack exposes no constant: probe its manifest dispatcher for the
            // `format` values it does not refuse as `UnsupportedFormat`. Covers
            // 0..=16 and relies on `Manifest::parse` checking the format (and
            // rejecting unknown ones with `UnsupportedFormat`) before anything
            // else; a higher format number would need the range widened.
            format!(
                "pack.formats = {}",
                (0u32..=16)
                    .filter(|n| {
                        !matches!(
                            aivyx_pack::Manifest::parse(&format!("format = {n}\n")),
                            Err(aivyx_pack::PackError::UnsupportedFormat { .. })
                        )
                    })
                    .map(|n| n.to_string())
                    .collect::<Vec<_>>()
                    .join(",")
            ),
            // The encrypted store is versioned by its HKDF salt and by the `_vN`
            // suffix of each redb table name.
            format!("storage.hkdf_salt = {}", String::from_utf8_lossy(aivyx_crypto::HKDF_SALT)),
        ];
        for d in aivyx_storage::KeyDomain::ALL {
            let name = String::from_utf8_lossy(d.as_bytes()).into_owned();
            formats.push(format!("storage.table.{name} = {}", d.table_name()));
            formats.push(format!("storage.record_version.{name} = {}", d.record_version()));
        }
        formats.extend(webhook);
        formats.sort();
        for line in &mut formats {
            let tag = tag_for(Snapshot::Formats, line).map_or("", |t| t.suffix());
            line.push_str(tag);
        }
        for (snapshot, lines) in [(Snapshot::Cli, &cli), (Snapshot::Formats, &formats)] {
            let stale = stale_entries(snapshot, lines.iter().map(String::as_str));
            assert!(stale.is_empty(), "NOT_STABLE entries that tag no {snapshot:?} line: {stale:?}");
        }
        [("cli.txt", cli.join("\n") + "\n"), ("formats.txt", formats.join("\n") + "\n")]
    }

    /// R26: the Developer group's commands are tagged from the group, so a
    /// new one is tagged without a NOT_STABLE entry.
    #[test]
    fn developer_group_commands_are_tagged() {
        let [(_, cli), _] = stable_surface();
        let mut expected = vec!["  --print-role <name> (developer)".to_string()];
        for c in COMMANDS.iter().filter(|c| c.group == Group::Developer) {
            expected.push(format!("{} (developer)", c.name));
            expected.extend(c.usage.iter().map(|u| format!("  {u} (developer)")));
        }
        assert!(expected.len() > 1, "premise: a Developer group exists");
        let mut tagged: Vec<String> =
            cli.lines().filter(|l| l.ends_with(" (developer)")).map(String::from).collect();
        tagged.sort();
        expected.sort();
        assert_eq!(tagged, expected);
    }

    #[test]
    fn stable_surface_matches_the_snapshot() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/stable");
        let update = std::env::var_os("UPDATE_STABLE_SURFACE").is_some();
        for (name, text) in stable_surface() {
            let path = dir.join(name);
            if update {
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(&path, &text).unwrap();
                continue;
            }
            let saved = std::fs::read_to_string(&path).unwrap_or_default();
            assert!(
                saved == text,
                "docs/stable/{name} differs from the code: a change to pa's stable surface \
                 (docs/COMPATIBILITY.md). If it is intended, run \
                 UPDATE_STABLE_SURFACE=1 cargo test -p aivyx-cli stable_ and commit docs/stable/"
            );
        }
    }

    #[test]
    fn every_command_has_a_cli_reference_heading() {
        let manual = include_str!("../../../../../docs/manual/reference/01-cli.md");
        let missing: Vec<&str> = COMMANDS
            .iter()
            .map(|c| c.name)
            .filter(|name| !manual.contains(&format!("### `aivyx-pa {name}")))
            .collect();
        assert!(
            missing.is_empty(),
            "docs/manual/reference/01-cli.md has no heading for: {missing:?}"
        );
    }

    fn argv(args: &[&str]) -> Vec<String> {
        args.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn unrecognized_errors_point_at_the_commands_own_help() {
        let err = "unrecognized argument to `aivyx-pa routing status`: `--x`".to_string();
        assert_eq!(
            with_help_hint(err, &argv(&["routing", "status", "--x"])),
            "unrecognized argument to `aivyx-pa routing status`: `--x`. \
             Run `aivyx-pa routing --help` for usage."
        );
    }

    #[test]
    fn unrecognized_errors_outside_a_command_point_at_top_level_help() {
        let err = "unrecognized argument: `--x`".to_string();
        assert_eq!(
            with_help_hint(err, &argv(&["--x"])),
            "unrecognized argument: `--x`. Run `aivyx-pa --help` to see every command."
        );
    }

    #[test]
    fn errors_that_already_mention_help_or_are_not_parse_errors_are_untouched() {
        let hinted = "unrecognized argument: `--x`. Run `aivyx-pa --help` to see every command.";
        assert_eq!(with_help_hint(hinted.to_string(), &argv(&["--x"])), hinted);
        let other = "failed to open the store: permission denied";
        assert_eq!(with_help_hint(other.to_string(), &argv(&["memory", "list"])), other);
    }

    #[test]
    fn top_level_help_intercepts_help_flag() {
        assert!(matches!(
            intercept(&argv(&["--help"])),
            Some(HelpRequest::TopLevel)
        ));
    }

    #[test]
    fn top_level_help_intercepts_short_flag() {
        assert!(matches!(intercept(&argv(&["-h"])), Some(HelpRequest::TopLevel)));
    }

    #[test]
    fn top_level_help_intercepts_bare_help_word() {
        assert!(matches!(
            intercept(&argv(&["help"])),
            Some(HelpRequest::TopLevel)
        ));
    }

    #[test]
    fn empty_argv_is_not_a_help_request() {
        assert!(intercept(&argv(&[])).is_none());
    }

    #[test]
    fn unrelated_argv_is_not_a_help_request() {
        assert!(intercept(&argv(&["--role", "researcher"])).is_none());
    }

    #[test]
    fn command_help_flag_intercepts_known_commands() {
        for name in ["routing", "doctor", "init", "daemon", "tui"] {
            let req = intercept(&argv(&[name, "--help"]));
            assert!(
                matches!(req, Some(HelpRequest::Command(c)) if c.name == name),
                "`{name} --help` must resolve to its own entry"
            );
            let req = intercept(&argv(&[name, "-h"]));
            assert!(
                matches!(req, Some(HelpRequest::Command(c)) if c.name == name),
                "`{name} -h` must resolve to its own entry"
            );
        }
    }

    #[test]
    fn command_help_flag_ignores_unknown_commands() {
        assert!(intercept(&argv(&["bogus", "--help"])).is_none());
    }

    #[test]
    fn every_command_renders_its_summary_and_usage() {
        for cmd in COMMANDS {
            let rendered = render_command_help(cmd);
            assert!(rendered.contains(cmd.summary), "{}", cmd.name);
            for line in cmd.usage {
                assert!(rendered.contains(line), "{}: missing usage {line:?}", cmd.name);
            }
        }
    }

    #[test]
    fn top_level_help_lists_every_command_and_closes_with_the_help_hint() {
        let rendered = render_top_level_help();
        for cmd in COMMANDS {
            assert!(
                rendered.contains(cmd.name),
                "top-level help is missing `{}`",
                cmd.name
            );
        }
        assert!(rendered.contains("Run `aivyx-pa <command> --help` for details."));
    }

    #[test]
    fn help_output_fits_80_columns() {
        for line in render_top_level_help().lines() {
            assert!(line.chars().count() <= 80, "over 80 cols: {line:?}");
        }
        for cmd in COMMANDS {
            for line in render_command_help(cmd).lines() {
                assert!(line.chars().count() <= 80, "{}: over 80 cols: {line:?}", cmd.name);
            }
        }
    }
}
