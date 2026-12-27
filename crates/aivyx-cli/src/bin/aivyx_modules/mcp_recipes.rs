//! Phase 106 — `aivyx-pa mcp recipes` curated catalog.
//!
//! The substrate piece of the recipes catalog. The
//! canonical reference is `docs/MCP_RECIPES.md`; this module
//! holds the same data as a `&'static [Recipe]` slice so the
//! CLI can list and print recipes in-shell.
//!
//! Each recipe carries a paste-able `[[mcp_server]]` block,
//! an inline `[mcp_server.sandbox]` block per Q3a (the
//! Phase 55 sandbox-layer story is load-bearing; copy-paste
//! must produce a sandboxed config out of the gate),
//! required env-var notes, and capability-scope guidance for
//! the resulting `mcp.call:<server>:<tool>` qualifiers.
//!
//! ## Adding a recipe
//!
//! Append a new `Recipe { ... }` literal to `RECIPES` and add
//! a matching section to `docs/MCP_RECIPES.md`. The
//! `the_document_and_the_command_show_the_same_recipe` test
//! compares each entry with the TOML under its heading there.

// ---------------------------------------------------------------------------
// Recipe type
// ---------------------------------------------------------------------------

/// One curated MCP server recipe. All fields are `&'static
/// str` so the registry compiles to a flat byte slab — no
/// allocation at startup, no per-recipe `String` cost.
#[derive(Debug, Clone, Copy)]
pub struct Recipe {
    /// Short slug used as the `aivyx-pa mcp recipes <name>`
    /// lookup key. Stable; recipes must not be renamed once
    /// shipped without filing it as a renaming note in
    /// `docs/MCP_RECIPES.md`.
    pub name: &'static str,
    /// One-line description shown by `aivyx-pa mcp recipes`
    /// (no arg). Keep under ~70 chars so the listing fits
    /// in a terminal column without wrapping.
    pub description: &'static str,
    /// Paste-able TOML snippet — both `[[mcp_server]]` and
    /// `[mcp_server.sandbox]` blocks plus inline comments
    /// for env vars and capability scopes. Multi-line.
    pub toml_snippet: &'static str,
}

/// Lookup error for [`render_recipe`]. Carries the candidate
/// list so the dispatch printer can surface "did you mean…"
/// guidance without re-walking the registry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecipeError {
    pub message: String,
    pub candidates: Vec<&'static str>,
}

impl std::fmt::Display for RecipeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)?;
        if !self.candidates.is_empty() {
            write!(f, "\nAvailable recipes: {}", self.candidates.join(", "))?;
        }
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Registry
// ---------------------------------------------------------------------------

/// The curated MCP recipe set. Ordered by expected operator-
/// touch frequency: filesystem and version-control servers
/// come first; auxiliary / experimental servers come last.
pub const RECIPES: &[Recipe] = &[
    Recipe {
        name: "filesystem",
        description: "Read/write files inside a configured directory. Official npm package.",
        toml_snippet: r#"# Filesystem MCP server: read/write inside a single directory.
# The path argument scopes the server; the sandbox is what
# *enforces* that scope.
#
# Required env: none.
# Capability scopes the agent gets: mcp.call:fs-local:*

[[mcp_server]]
name = "fs-local"
command = "npx"
args = ["-y", "@modelcontextprotocol/server-filesystem", "/home/me/projects"]

[mcp_server.sandbox]
# The same path the server is told about: nothing else of yours is in here.
# `npx` downloads the server each time it starts, so the network stays on.
wrapper = "bwrap"
args = [
    "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin",
    "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
    "--ro-bind", "/etc", "/etc",
    "--ro-bind-try", "/run/systemd/resolve", "/run/systemd/resolve",
    "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp",
    "--unshare-pid", "--die-with-parent",
    "--bind", "/home/me/projects", "/home/me/projects",
    "--",
]
"#,
    },
    Recipe {
        name: "github",
        description: "GitHub repos, issues and PRs (npm package no longer maintained).",
        toml_snippet: r#"# GitHub MCP server: issue / PR / repo operations.
# Its authors have stopped maintaining this package; it still works.
# GitHub's own server: https://github.com/github/github-mcp-server
#
# Required env: GITHUB_TOKEN with the scopes the agent needs
# (typically `repo` for private + `read:org`).
# Capability scopes the agent gets: mcp.call:github:*

[[mcp_server]]
name = "github"
command = "npx"
args = ["-y", "@modelcontextprotocol/server-github"]
env = { GITHUB_PERSONAL_ACCESS_TOKEN = "${GITHUB_TOKEN}" }

[mcp_server.sandbox]
# No files of yours are in here.
# `npx` downloads the server each time it starts, so the network stays on.
wrapper = "bwrap"
args = [
    "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin",
    "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
    "--ro-bind", "/etc", "/etc",
    "--ro-bind-try", "/run/systemd/resolve", "/run/systemd/resolve",
    "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp",
    "--unshare-pid", "--die-with-parent",
    "--",
]
"#,
    },
    Recipe {
        name: "gitlab",
        description: "GitLab projects, issues and MRs (npm package no longer maintained).",
        toml_snippet: r#"# GitLab MCP server.
# Its authors have stopped maintaining this package; it still works.
#
# Required env: GITLAB_TOKEN. Self-hosted? Add
# GITLAB_API_URL = "https://gitlab.example.com/api/v4" to `env`.
# Capability scopes the agent gets: mcp.call:gitlab:*

[[mcp_server]]
name = "gitlab"
command = "npx"
args = ["-y", "@modelcontextprotocol/server-gitlab"]
env = { GITLAB_PERSONAL_ACCESS_TOKEN = "${GITLAB_TOKEN}" }

[mcp_server.sandbox]
# No files of yours are in here.
# `npx` downloads the server each time it starts, so the network stays on.
wrapper = "bwrap"
args = [
    "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin",
    "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
    "--ro-bind", "/etc", "/etc",
    "--ro-bind-try", "/run/systemd/resolve", "/run/systemd/resolve",
    "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp",
    "--unshare-pid", "--die-with-parent",
    "--",
]
"#,
    },
    Recipe {
        name: "sqlite",
        description: "Query and change one local SQLite database.",
        toml_snippet: r#"# SQLite MCP server: point it at a single .db file.
# A Python package, no longer maintained: it needs the 1.x MCP library.
#
# Required env: none.
# Capability scopes the agent gets: mcp.call:sqlite:*

[[mcp_server]]
name = "sqlite"
command = "uvx"
args = ["--with", "mcp<2", "mcp-server-sqlite", "--db-path", "/home/me/data/notes.db"]

[mcp_server.sandbox]
# Only the directory holding the db file.
# `uvx` downloads the server each time it starts, so the network stays on.
# It needs uv installed under /usr (most distributions have a package).
wrapper = "bwrap"
args = [
    "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin",
    "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
    "--ro-bind", "/etc", "/etc",
    "--ro-bind-try", "/run/systemd/resolve", "/run/systemd/resolve",
    "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp",
    "--unshare-pid", "--die-with-parent",
    "--bind", "/home/me/data", "/home/me/data",
    "--",
]
"#,
    },
    Recipe {
        name: "postgres",
        description: "Read-only Postgres queries (npm package no longer maintained).",
        toml_snippet: r#"# Postgres MCP server: runs its queries in a read-only transaction.
# Give it a database user that can only read as well.
# Its authors have stopped maintaining this package; it still works.
#
# Required env: POSTGRES_CONNECTION_STRING (e.g.
# "postgresql://user:pass@host:5432/dbname").
# Capability scopes the agent gets: mcp.call:postgres:*

[[mcp_server]]
name = "postgres"
# The server takes the address as an argument, not from its environment.
command = "sh"
args = ["-c", 'exec npx -y @modelcontextprotocol/server-postgres "$POSTGRES_CONNECTION_STRING"']
env = { POSTGRES_CONNECTION_STRING = "${POSTGRES_CONNECTION_STRING}" }

[mcp_server.sandbox]
# No files of yours are in here.
# `npx` downloads the server each time it starts, so the network stays on.
wrapper = "bwrap"
args = [
    "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin",
    "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
    "--ro-bind", "/etc", "/etc",
    "--ro-bind-try", "/run/systemd/resolve", "/run/systemd/resolve",
    "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp",
    "--unshare-pid", "--die-with-parent",
    "--",
]
"#,
    },
    Recipe {
        name: "time",
        description: "Timezone-aware date / time math (current time, conversion).",
        toml_snippet: r#"# Time MCP server: a small Python package.
#
# Required env: none.
# Capability scopes the agent gets: mcp.call:time:*

[[mcp_server]]
name = "time"
command = "uvx"
args = ["mcp-server-time"]

[mcp_server.sandbox]
# No files of yours are in here.
# `uvx` downloads the server each time it starts, so the network stays on.
# It needs uv installed under /usr (most distributions have a package).
wrapper = "bwrap"
args = [
    "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin",
    "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
    "--ro-bind", "/etc", "/etc",
    "--ro-bind-try", "/run/systemd/resolve", "/run/systemd/resolve",
    "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp",
    "--unshare-pid", "--die-with-parent",
    "--",
]
"#,
    },
    Recipe {
        name: "fetch",
        description: "HTTP GET into clean markdown; respects robots.txt.",
        toml_snippet: r#"# Fetch MCP server: HTTP GET with markdown conversion, a Python package.
# Mostly overlaps with Aivyx's first-party `web.fetch` tool; use this
# when an agent wants markdown rather than raw response bytes.
# It can also reach addresses on your own network.
#
# Required env: none.
# Capability scopes the agent gets: mcp.call:fetch:*

[[mcp_server]]
name = "fetch"
command = "uvx"
args = ["mcp-server-fetch"]

[mcp_server.sandbox]
# No files of yours are in here.
# `uvx` downloads the server each time it starts, so the network stays on.
# It needs uv installed under /usr (most distributions have a package).
wrapper = "bwrap"
args = [
    "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin",
    "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
    "--ro-bind", "/etc", "/etc",
    "--ro-bind-try", "/run/systemd/resolve", "/run/systemd/resolve",
    "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp",
    "--unshare-pid", "--die-with-parent",
    "--",
]
"#,
    },
    Recipe {
        name: "brave-search",
        description: "Web + local search via the Brave Search API.",
        toml_snippet: r#"# Brave Search MCP server.
# Its authors have stopped maintaining this package; it still works.
#
# Aivyx already ships a bundled `web-search` server that can use Brave
# too; this one is for its exact tools (web search and local search).
#
# Required env: BRAVE_API_KEY (sign up at api.search.brave.com).
# Capability scopes the agent gets: mcp.call:brave-search:*

[[mcp_server]]
name = "brave-search"
command = "npx"
args = ["-y", "@modelcontextprotocol/server-brave-search"]
env = { BRAVE_API_KEY = "${BRAVE_API_KEY}" }

[mcp_server.sandbox]
# No files of yours are in here.
# `npx` downloads the server each time it starts, so the network stays on.
wrapper = "bwrap"
args = [
    "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin",
    "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
    "--ro-bind", "/etc", "/etc",
    "--ro-bind-try", "/run/systemd/resolve", "/run/systemd/resolve",
    "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp",
    "--unshare-pid", "--die-with-parent",
    "--",
]
"#,
    },
    Recipe {
        name: "slack",
        description: "Read / post Slack messages via a bot token.",
        toml_snippet: r#"# Slack MCP server: read channels, post messages.
# Its authors have stopped maintaining this package; it still works.
#
# This lets the agent use Slack as a tool. To talk to Aivyx from
# Slack, set up the Slack channel instead; the two work together.
#
# Required env: SLACK_BOT_TOKEN (xoxb-…) and SLACK_TEAM_ID.
# Capability scopes the agent gets: mcp.call:slack:*

[[mcp_server]]
name = "slack"
command = "npx"
args = ["-y", "@modelcontextprotocol/server-slack"]
env = { SLACK_BOT_TOKEN = "${SLACK_BOT_TOKEN}", SLACK_TEAM_ID = "${SLACK_TEAM_ID}" }

[mcp_server.sandbox]
# No files of yours are in here.
# `npx` downloads the server each time it starts, so the network stays on.
wrapper = "bwrap"
args = [
    "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin",
    "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
    "--ro-bind", "/etc", "/etc",
    "--ro-bind-try", "/run/systemd/resolve", "/run/systemd/resolve",
    "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp",
    "--unshare-pid", "--die-with-parent",
    "--",
]
"#,
    },
    Recipe {
        name: "memory",
        description: "Knowledge-graph memory the agent maintains across turns.",
        toml_snippet: r#"# Memory MCP server: a knowledge graph in one file, unencrypted.
# Distinct from Aivyx's first-party `memory.*` tools, which keep
# theirs in the encrypted store.
#
# Required env: none.
# Capability scopes the agent gets: mcp.call:kg-memory:*

[[mcp_server]]
name = "kg-memory"
command = "npx"
args = ["-y", "@modelcontextprotocol/server-memory"]
# Without this it writes inside the sandbox and forgets at every restart.
env = { MEMORY_FILE_PATH = "/home/me/kg-memory/memory.jsonl" }

[mcp_server.sandbox]
# Make the directory first: mkdir ~/kg-memory
# `npx` downloads the server each time it starts, so the network stays on.
wrapper = "bwrap"
args = [
    "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin",
    "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
    "--ro-bind", "/etc", "/etc",
    "--ro-bind-try", "/run/systemd/resolve", "/run/systemd/resolve",
    "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp",
    "--unshare-pid", "--die-with-parent",
    "--bind", "/home/me/kg-memory", "/home/me/kg-memory",
    "--",
]
"#,
    },
    Recipe {
        name: "puppeteer",
        description: "Headless-browser automation (navigate, screenshot, eval).",
        toml_snippet: r#"# Puppeteer MCP server: browser automation. The agent can open any
# page the machine can reach, your own network included.
# Its authors have stopped maintaining this server; it still works.
#
# Required env: none.
# Capability scopes the agent gets: mcp.call:puppeteer:*

[[mcp_server]]
name = "puppeteer"
command = "node"
args = ["dist/index.js"]

[mcp_server.sandbox]
# A container that brings its own browser. Rootless Podman; Docker takes
# the same args (wrapper = "docker"). Fetch it once before the first
# start: podman pull docker.io/mcp/puppeteer
wrapper = "podman"
args = [
    "run", "--rm", "-i", "--init",
    "--cap-drop=ALL",
    "--security-opt=no-new-privileges",
    "-e", "DOCKER_CONTAINER=true",
    "--entrypoint", "",
    "docker.io/mcp/puppeteer",   # full name: Podman won't guess a registry
]
"#,
    },
    Recipe {
        name: "everything",
        description: "Official reference / test server, useful to smoke-test setup.",
        toml_snippet: r#"# Everything MCP server: the official reference / test server, with
# one of each kind of tool. Useful first thing after `aivyx-pa init`.
#
# Required env: none.
# Capability scopes the agent gets: mcp.call:everything:*

[[mcp_server]]
name = "everything"
command = "npx"
args = ["-y", "@modelcontextprotocol/server-everything"]

[mcp_server.sandbox]
# No files of yours are in here.
# `npx` downloads the server each time it starts, so the network stays on.
wrapper = "bwrap"
args = [
    "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin",
    "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
    "--ro-bind", "/etc", "/etc",
    "--ro-bind-try", "/run/systemd/resolve", "/run/systemd/resolve",
    "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp",
    "--unshare-pid", "--die-with-parent",
    "--",
]
"#,
    },
    Recipe {
        name: "aivyx-coder",
        description: "Delegate bounded coding tasks to a local aivyx-coder process over MCP.",
        toml_snippet: r#"# aivyx-coder MCP server -- delegates bounded coding tasks to a
# local `aivyx-coder --mcp-server` process (coder's flag; aivyx-pa's
# own `--mcp` attaches a server for one session). Unlike every other
# recipe in this catalog, aivyx-coder is not third-party code: it
# ships its own Landlock+seccomp confinement and its own tiered
# access ceiling, so the sandbox block below is optional
# defense-in-depth here, not the thing actually keeping the
# operator safe -- that's the prerequisite below.
#
# Prerequisite: aivyx-coder's own config.toml must set
# `[mcp_server].max_access_level` ("plan" | "edit" | "execute")
# before this server can start -- there is no default, and it
# refuses to start unconfigured. This ceiling caps every session's
# access regardless of what a specialist's model requests; set it
# no higher than the specialists calling it actually need.
#
# Security note: an MCP-server session has no human to show a
# permission prompt to -- every tool call within its granted tier
# auto-resolves. "execute" means run_shell is auto-approved with no
# human in the loop; set max_access_level no higher than this team
# actually needs (see aivyx-coder's own README "MCP server
# integration" section for the full caveat).
#
# Required env: none.
# Capability scopes the agent gets: mcp.call:aivyx-coder:*

[[mcp_server]]
name = "aivyx-coder"
# Where yours is: `command -v aivyx-coder`.
command = "/home/me/.cargo/bin/aivyx-coder"
args = ["--mcp-server"]

[mcp_server.sandbox]
# Your project is the working directory and the only one of your
# directories it can change, besides aivyx-coder's own data (it can't
# change its settings). Make those directories first if they aren't there.
# The network stays on for its local model server.
wrapper = "bwrap"
args = [
    "--ro-bind", "/usr", "/usr", "--symlink", "usr/bin", "/bin",
    "--symlink", "usr/lib", "/lib", "--symlink", "usr/lib64", "/lib64",
    "--ro-bind", "/etc", "/etc",
    "--ro-bind-try", "/run/systemd/resolve", "/run/systemd/resolve",
    "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp",
    "--unshare-pid", "--die-with-parent",
    "--ro-bind", "/home/me/.cargo/bin/aivyx-coder", "/home/me/.cargo/bin/aivyx-coder",
    "--bind", "/home/me/.config/aivyx-coder", "/home/me/.config/aivyx-coder",
    "--ro-bind", "/home/me/.config/aivyx-coder/config.toml", "/home/me/.config/aivyx-coder/config.toml",
    "--bind", "/home/me/.local/share/aivyx-coder", "/home/me/.local/share/aivyx-coder",
    "--bind", "/home/me/.local/state/aivyx-coder", "/home/me/.local/state/aivyx-coder",
    "--bind", "/home/me/projects/app", "/home/me/projects/app",
    "--chdir", "/home/me/projects/app",
    "--",
]
"#,
    },
];

// ---------------------------------------------------------------------------
// Public surface
// ---------------------------------------------------------------------------
//
// `RECIPES` itself is `pub const` so callers needing to walk
// the set can do so directly; no `list_recipes()` accessor
// until a non-trivial caller surfaces (per the project's
// "fields added only when a concrete caller needs them"
// convention).

/// Render a single recipe's worked snippet, or an error
/// with the candidate list when `name` is not in the set.
///
/// The returned `String` is the exact bytes that
/// `aivyx-pa mcp recipes <name>` writes to stdout — no header,
/// no trailing summary, just the snippet plus a final
/// newline if the snippet didn't already end with one.
pub fn render_recipe(name: &str) -> Result<String, RecipeError> {
    match RECIPES.iter().find(|r| r.name == name) {
        Some(r) => {
            let mut out = r.toml_snippet.to_string();
            if !out.ends_with('\n') {
                out.push('\n');
            }
            Ok(out)
        }
        None => Err(RecipeError {
            message: format!("unknown recipe: `{name}`"),
            candidates: RECIPES.iter().map(|r| r.name).collect(),
        }),
    }
}

/// Render the bare `aivyx-pa mcp recipes` listing — one line
/// per recipe with the name padded to the longest name in
/// the set so the descriptions line up.
pub fn render_listing() -> String {
    let max_name_len = RECIPES.iter().map(|r| r.name.len()).max().unwrap_or(0);
    let mut out = String::new();
    for r in RECIPES {
        out.push_str(&format!(
            "  {:<width$}  {}\n",
            r.name,
            r.description,
            width = max_name_len,
        ));
    }
    out.push_str(
        "\nRun `aivyx-pa mcp recipes <name>` to print a recipe's full \
         TOML snippet.\nSee https://github.com/Aivyx-Agent/aivyx-pa/blob/main/docs/MCP_RECIPES.md for the canonical \
         catalog.\n",
    );
    out
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    // -- Registry shape --------------------------------------------------

    #[test]
    fn registry_is_non_empty() {
        assert!(!RECIPES.is_empty(), "RECIPES must ship at least one entry");
    }

    #[test]
    fn every_recipe_has_a_unique_name() {
        let mut seen: HashSet<&str> = HashSet::new();
        for r in RECIPES {
            assert!(
                seen.insert(r.name),
                "duplicate recipe name `{}` in RECIPES",
                r.name,
            );
        }
    }

    #[test]
    fn every_recipe_has_a_non_empty_name() {
        for r in RECIPES {
            assert!(
                !r.name.is_empty(),
                "RECIPES contains an entry with an empty name",
            );
        }
    }

    #[test]
    fn every_recipe_has_a_non_empty_description() {
        for r in RECIPES {
            assert!(
                !r.description.is_empty(),
                "recipe `{}` has an empty description",
                r.name,
            );
        }
    }

    #[test]
    fn every_recipe_has_a_non_empty_toml_snippet() {
        for r in RECIPES {
            assert!(
                !r.toml_snippet.is_empty(),
                "recipe `{}` has an empty snippet",
                r.name,
            );
        }
    }

    #[test]
    fn every_recipe_snippet_includes_an_mcp_server_block() {
        // Q3a (sandbox by default) means every recipe's
        // snippet must carry a `[[mcp_server]]` block; this
        // test pins the property so a future recipe that
        // accidentally ships a sandbox-only snippet trips
        // here.
        for r in RECIPES {
            assert!(
                r.toml_snippet.contains("[[mcp_server]]"),
                "recipe `{}` snippet missing [[mcp_server]] block",
                r.name,
            );
        }
    }

    #[test]
    fn every_recipe_snippet_includes_a_sandbox_block() {
        // The Q3a contract: every recipe ships a sandbox
        // block so a copy-paste produces a sandboxed config
        // out of the gate.
        for r in RECIPES {
            assert!(
                r.toml_snippet.contains("[mcp_server.sandbox]"),
                "recipe `{}` snippet missing [mcp_server.sandbox] block",
                r.name,
            );
        }
    }

    // -- Recipes that work -----------------------------------------------

    fn server(toml: &str) -> toml::Value {
        let parsed: toml::Value = toml::from_str(toml).unwrap();
        parsed["mcp_server"].as_array().unwrap()[0].clone()
    }

    fn strings(v: &toml::Value) -> Vec<String> {
        v.as_array().unwrap().iter().map(|a| a.as_str().unwrap().to_string()).collect()
    }

    /// The first TOML block under each recipe's heading in the document.
    fn in_the_document(name: &str) -> toml::Value {
        let doc = include_str!("../../../../../docs/MCP_RECIPES.md");
        let at = doc.find(&format!("\n## {name}\n")).unwrap_or_else(|| panic!("no section for {name}"));
        let section = &doc[at + 4..];
        let section = &section[..section.find("\n## ").unwrap_or(section.len())];
        let block = section.split("```toml\n").nth(1).unwrap_or_else(|| panic!("no TOML for {name}"));
        server(block.split("```").next().unwrap())
    }

    #[test]
    fn the_document_and_the_command_show_the_same_recipe() {
        for r in RECIPES {
            assert_eq!(server(r.toml_snippet), in_the_document(r.name), "{}", r.name);
        }
    }

    /// Only `env` is filled in from the daemon's environment. Anywhere else
    /// the server gets the text `${TOKEN}` for a token.
    #[test]
    fn a_token_is_only_asked_for_where_it_is_filled_in() {
        for r in RECIPES {
            let mut s = server(r.toml_snippet);
            let env = s.as_table_mut().unwrap().remove("env");
            assert!(!s.to_string().contains("${"), "{}: {s}", r.name);
            let named = r.toml_snippet.contains("Required env: none.");
            assert!(named || env.is_some(), "{}", r.name);
        }
    }

    #[test]
    fn the_scope_named_is_the_servers_own() {
        for r in RECIPES {
            let s = server(r.toml_snippet);
            let scope = format!("mcp.call:{}:*", s["name"].as_str().unwrap());
            assert!(r.toml_snippet.contains(&scope), "{}: {scope}", r.name);
        }
    }

    /// `npx` and `uvx` fetch the server when it starts.
    #[test]
    fn a_server_that_is_fetched_has_a_network() {
        for r in RECIPES {
            let s = server(r.toml_snippet);
            let fetched = matches!(s["command"].as_str().unwrap(), "npx" | "uvx" | "sh");
            let args = strings(&s["sandbox"]["args"]);
            assert!(!fetched || !args.contains(&"--unshare-net".to_string()), "{}", r.name);
        }
    }

    /// With only `/usr` and `/etc` in it no program starts: the loader is
    /// looked for in `/lib64`.
    #[cfg(target_os = "linux")]
    #[test]
    fn programs_start_in_every_sandbox_and_see_no_other_ones() {
        let here = tempfile::tempdir().unwrap();
        let home = here.path().display().to_string();
        let probe = |args: &[String], script: &str| {
            std::process::Command::new("bwrap").args(args).args(["/usr/bin/env", "sh", "-c", script]).output()
        };
        let plain: Vec<String> = ["--ro-bind", "/", "/", "--"].map(String::from).into();
        if !probe(&plain, "true").is_ok_and(|o| o.status.success()) {
            eprintln!("skipped: bubblewrap doesn't work here");
            return;
        }
        for r in RECIPES {
            let sandbox = server(r.toml_snippet)["sandbox"].clone();
            if sandbox["wrapper"].as_str() != Some("bwrap") {
                continue;
            }
            let args: Vec<String> = strings(&sandbox["args"]).iter().map(|a| a.replace("/home/me", &home)).collect();
            for bound in args.iter().filter(|a| a.starts_with(&home)) {
                std::fs::create_dir_all(bound).unwrap();
            }
            // Another program's environment can hold the passphrase.
            let script = format!("test -w /tmp && ! grep -q . /proc/{}/environ 2>/dev/null", std::process::id());
            let done = probe(&args, &script).unwrap();
            assert!(done.status.success(), "{}: {}", r.name, String::from_utf8_lossy(&done.stderr));
        }
    }

    // -- render_recipe ---------------------------------------------------

    #[test]
    fn render_recipe_known_name_returns_snippet() {
        let out = render_recipe("filesystem").expect("filesystem recipe must exist");
        assert!(out.contains("[[mcp_server]]"));
        assert!(out.contains("server-filesystem"));
        assert!(out.ends_with('\n'), "snippet must end with newline");
    }

    #[test]
    fn render_recipe_aivyx_coder_returns_snippet() {
        let out = render_recipe("aivyx-coder").expect("aivyx-coder recipe must exist");
        assert!(out.contains("[[mcp_server]]"));
        assert!(out.contains("aivyx-coder"));
        assert!(out.contains("--mcp-server"));
        assert!(out.contains("mcp.call:aivyx-coder:*"));
        assert!(out.ends_with('\n'), "snippet must end with newline");
    }

    #[test]
    fn render_recipe_unknown_name_errors_with_candidate_list() {
        let err = render_recipe("does-not-exist").expect_err("unknown recipe must error");
        assert!(err.message.contains("does-not-exist"));
        assert!(
            err.candidates.contains(&"filesystem"),
            "candidate list should include known recipes; got {:?}",
            err.candidates,
        );
    }

    #[test]
    fn render_recipe_error_display_carries_candidates() {
        let err = render_recipe("nope").unwrap_err();
        let s = format!("{err}");
        assert!(s.contains("nope"));
        assert!(s.contains("Available recipes:"));
        assert!(s.contains("filesystem"));
    }

    // -- render_listing --------------------------------------------------

    #[test]
    fn render_listing_includes_every_recipe_name() {
        let listing = render_listing();
        for r in RECIPES {
            assert!(
                listing.contains(r.name),
                "listing missing recipe name `{}`",
                r.name,
            );
        }
    }

    #[test]
    fn render_listing_points_at_canonical_doc() {
        let listing = render_listing();
        assert!(
            listing
                .contains("https://github.com/Aivyx-Agent/aivyx-pa/blob/main/docs/MCP_RECIPES.md"),
            "listing should point at the canonical doc",
        );
    }

    #[test]
    fn render_listing_pads_names_for_column_alignment() {
        // The padding is what makes the descriptions line
        // up in a terminal column. Verify by checking that
        // the longest name's row has the smallest padding
        // (or equal — depends on tie-breaking).
        let listing = render_listing();
        let max_name_len = RECIPES.iter().map(|r| r.name.len()).max().unwrap();
        // Every line that names a recipe should be wider
        // than the longest name + the two-space leader.
        for r in RECIPES {
            let needle = format!("  {:<width$}", r.name, width = max_name_len);
            assert!(
                listing.contains(&needle),
                "expected padded recipe line for `{}`, got listing: {listing}",
                r.name,
            );
        }
    }
}
