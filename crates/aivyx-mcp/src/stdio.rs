//! Stdio transport — communicates with an MCP server over
//! stdin/stdout of a child process using newline-delimited
//! JSON-RPC 2.0.

use std::sync::Arc;

use async_trait::async_trait;
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::process::Child;
use tokio::sync::Mutex;

use crate::transport_trait::McpTransport;

/// Phase 55 — operator-supplied command wrapper that hardens an
/// MCP server spawn.
///
/// Parallel to `aivyx_tool::SandboxConfig` (Phase 52). Same wire
/// shape (`wrapper`, `args`); independent type so MCP and
/// Aivyx-native tools can diverge if their sandbox needs differ
/// later. See `docs/TOOL_SDK.md` §9 for worked examples and
/// `docs/THREAT_MODEL.md` §5.2 for the threat this addresses.
///
/// The wrapper is responsible for setting up isolation (mount
/// namespaces, network namespaces, seccomp filters, etc.) and
/// then `exec`'ing the real command. Standard sandbox tools all
/// support this `wrapper [wrapper-args...] command [command-args...]`
/// shape natively.
#[derive(Debug, Clone)]
pub struct SandboxConfig {
    pub wrapper: String,
    pub args: Vec<String>,
}

/// Chapter Conduit (CD.3) — the last N stderr lines kept per stdio
/// server, so a misconfigured server's own diagnostic survives instead
/// of going to `/dev/null`. Caller-owned (the daemon holds a clone) so
/// the tail can be read for the failure log and `aivyx-pa mcp status`
/// without putting it on the [`McpTransport`] trait.
const MAX_STDERR_LINES: usize = 50;

#[derive(Clone, Default)]
pub struct StderrLog(Arc<std::sync::Mutex<std::collections::VecDeque<String>>>);

impl StderrLog {
    pub fn new() -> Self {
        Self::default()
    }

    fn push(&self, line: String) {
        let mut g = self.0.lock().unwrap();
        if g.len() >= MAX_STDERR_LINES {
            g.pop_front();
        }
        g.push_back(line);
    }

    /// The captured stderr lines, oldest first.
    pub fn tail(&self) -> Vec<String> {
        self.0.lock().unwrap().iter().cloned().collect()
    }
}

/// Whether an MCP server gets this variable of PA's environment: what a
/// program needs to run, find its files and reach the network or desktop.
/// Anything else it needs is for its `env` setting.
fn is_passed_to_servers(name: &str) -> bool {
    const NAMES: &[&str] = &[
        "PATH", "HOME", "USER", "LOGNAME", "SHELL", "TERM", "LANG", "TZ", "TMPDIR", "DISPLAY",
        "WAYLAND_DISPLAY", "XAUTHORITY", "DBUS_SESSION_BUS_ADDRESS", "DOCKER_HOST",
        "SSL_CERT_FILE", "SSL_CERT_DIR", "NODE_EXTRA_CA_CERTS",
        aivyx_instance::ENV_INSTANCE,
    ];
    const PROXIES: &[&str] = &["HTTP_PROXY", "HTTPS_PROXY", "ALL_PROXY", "NO_PROXY"];
    NAMES.contains(&name)
        || PROXIES.iter().any(|p| p.eq_ignore_ascii_case(name))
        || name.starts_with("LC_")
        || name.starts_with("XDG_")
}

/// Owns a child process and implements `McpTransport` over its
/// stdin/stdout pipes. The child is spawned with `kill_on_drop(true)`
/// so it is cleaned up when the transport is dropped.
pub struct StdioTransport {
    #[allow(dead_code)]
    child: Mutex<Child>,
    writer: Arc<Mutex<tokio::process::ChildStdin>>,
    /// The pipe, and the start of a line whose read was given up on: the
    /// next read continues it.
    reader: Mutex<(BufReader<tokio::process::ChildStdout>, Vec<u8>)>,
}

impl StdioTransport {
    /// Spawn a child process and take ownership of its stdio handles.
    ///
    /// Phase 55: when `sandbox` is `Some`, the effective spawn is
    /// `wrapper wrapper_args... command command_args...`. The wrapper
    /// is responsible for stdio passthrough — see
    /// `docs/TOOL_SDK.md` §9 for the contract a wrapper must satisfy.
    pub async fn start(
        command: &str,
        args: &[&str],
        env: &[(String, String)],
        sandbox: Option<&SandboxConfig>,
        stderr_log: Option<&StderrLog>,
    ) -> Result<Self, String> {
        // Phase 55 — pick the spawn shape based on the sandbox
        // wrapper. Same factoring as `aivyx-tool::ToolProcessBridge::spawn`.
        let mut cmd = match sandbox {
            Some(s) => {
                let mut c = tokio::process::Command::new(&s.wrapper);
                c.args(&s.args);
                c.arg(command);
                c.args(args);
                c
            }
            None => {
                let mut c = tokio::process::Command::new(command);
                c.args(args);
                c
            }
        };
        // Not PA's own environment: it can hold the store passphrase and bot
        // tokens, and most servers are other people's packages.
        cmd.env_clear();
        cmd.envs(std::env::vars_os().filter(|(name, _)| {
            name.to_str().is_some_and(is_passed_to_servers)
        }));
        // Chapter Conduit (CD.1) — operator-supplied env vars (e.g. a
        // server's API token). Set on the spawned command; a sandbox
        // wrapper inherits and passes them to the wrapped child.
        cmd.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        // Field notes (A27): after the operator's env, so it always holds.
        cmd.envs(aivyx_core::AGENT_MARKS);
        // Chapter Conduit (CD.3) — capture stderr into a bounded ring
        // buffer when the caller wants diagnostics; otherwise discard
        // it as before.
        let stderr_mode = if stderr_log.is_some() {
            std::process::Stdio::piped()
        } else {
            std::process::Stdio::null()
        };
        let mut child = cmd
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::piped())
            .stderr(stderr_mode)
            .kill_on_drop(true)
            .spawn()
            .map_err(|e| {
                // Report the actual binary that failed to launch.
                // When sandboxed that's the wrapper (e.g., "bwrap not
                // on PATH"), not the wrapped MCP command. Operators
                // diagnose missing sandbox tools quickly that way.
                let blamed = match sandbox {
                    Some(s) => &s.wrapper,
                    None => command,
                };
                format!("spawn MCP server `{blamed}`: {e}")
            })?;

        let stdin = child.stdin.take().ok_or("no stdin on child")?;
        let stdout = child.stdout.take().ok_or("no stdout on child")?;

        // Drain captured stderr into the caller's ring buffer.
        if let (Some(log), Some(stderr)) = (stderr_log.cloned(), child.stderr.take()) {
            tokio::spawn(async move {
                let mut lines = BufReader::new(stderr).lines();
                while let Ok(Some(line)) = lines.next_line().await {
                    log.push(line);
                }
            });
        }

        Ok(StdioTransport {
            child: Mutex::new(child),
            writer: Arc::new(Mutex::new(stdin)),
            reader: Mutex::new((BufReader::new(stdout), Vec::new())),
        })
    }

    /// Kill the child process. Called during bridge shutdown.
    pub async fn kill(&self) {
        let mut child = self.child.lock().await;
        let _ = child.kill().await;
    }
}

#[async_trait]
impl McpTransport for StdioTransport {
    async fn send(&self, message: &str) -> Result<(), String> {
        let mut w = Arc::clone(&self.writer).lock_owned().await;
        let message = message.to_string();
        // Its own task: a caller that gives up halfway must not leave half a
        // message in the pipe.
        tokio::spawn(async move {
            w.write_all(message.as_bytes())
                .await
                .map_err(|e| format!("write to MCP server: {e}"))?;
            w.flush().await.map_err(|e| format!("flush to MCP server: {e}"))
        })
        .await
        .map_err(|e| format!("write to MCP server: {e}"))?
    }

    async fn receive(&self) -> Result<String, String> {
        let mut guard = self.reader.lock().await;
        let (reader, partial) = &mut *guard;
        let mut line = crate::limits::read_line_capped(reader, partial, crate::limits::MAX_MESSAGE_BYTES)
            .await
            .map_err(|e| format!("read from MCP server: {e}"))?;

        if line.is_empty() {
            return Err("MCP server closed stdout".into());
        }

        // Strip trailing newline for consistency with the trait contract.
        if line.ends_with('\n') {
            line.pop();
        }

        Ok(line)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_gets_what_a_program_needs_and_none_of_pas_secrets() {
        for name in ["PATH", "HOME", "LC_ALL", "XDG_CONFIG_HOME", "https_proxy"] {
            assert!(is_passed_to_servers(name), "{name}");
        }
        for name in ["AIVYX_PA_PASSPHRASE", "TELEGRAM_BOT_TOKEN", "GITHUB_TOKEN"] {
            assert!(!is_passed_to_servers(name), "{name}");
        }
    }

    #[tokio::test]
    async fn a_server_does_not_inherit_the_rest_of_the_environment() {
        // Set by cargo for every test run, and not on the list.
        assert!(std::env::var("CARGO_PKG_NAME").is_ok());
        let script = "echo \"[$CARGO_PKG_NAME][$GIVEN]\"";
        let env = [("GIVEN".to_string(), "yes".to_string())];
        let t = StdioTransport::start("sh", &["-c", script], &env, None, None).await.unwrap();
        assert_eq!(t.receive().await.unwrap(), "[][yes]");
    }

    #[tokio::test]
    async fn a_read_that_was_given_up_on_is_continued_by_the_next() {
        let script = "printf 'first '; sleep 0.5; echo half";
        let t = StdioTransport::start("sh", &["-c", script], &[], None, None).await.unwrap();
        let short = std::time::Duration::from_millis(200);
        assert!(tokio::time::timeout(short, t.receive()).await.is_err());
        assert_eq!(t.receive().await.unwrap(), "first half");
    }

    /// Phase 55 — when a sandbox wrapper is supplied and the wrapper
    /// itself is missing (e.g., `bwrap` not on PATH), the
    /// operator-facing error must name the *wrapper*, not the
    /// wrapped MCP command. This is the ergonomic that makes
    /// diagnosing "missing sandbox tool" quick.
    #[tokio::test]
    async fn sandbox_wrapper_failure_reports_wrapper_name() {
        let sandbox = SandboxConfig {
            wrapper: "/definitely/not/a/real/sandbox-binary".into(),
            args: vec!["--isolated".into()],
        };
        let result = StdioTransport::start("python3", &[], &[], Some(&sandbox), None).await;
        match result {
            Ok(_) => panic!("missing wrapper must error at spawn"),
            Err(err) => {
                assert!(
                    err.contains("sandbox-binary"),
                    "error must name the wrapper, not the wrapped command \
                     — got {err:?}",
                );
            }
        }
    }

    /// Field notes (A27): the server always sees the marker, even when the
    /// operator's env sets it to something else.
    #[cfg(unix)]
    #[tokio::test]
    async fn the_server_always_gets_the_no_field_notes_marker() {
        let env = aivyx_core::AGENT_MARKS.map(|(k, _)| (k.to_string(), "0".to_string()));
        let t = StdioTransport::start(
            "sh",
            &["-c", "echo \"marks=$AIVYX_CODER_NO_FIELD_NOTES $AIVYX_AGENT_COMMAND\""],
            &env,
            None,
            None,
        )
        .await
        .expect("sh spawns");
        assert_eq!(t.receive().await.unwrap(), "marks=1 1");
        t.kill().await;
    }

    /// Sanity: with no sandbox, the existing failure path is
    /// preserved — error names the wrapped command itself.
    #[tokio::test]
    async fn unsandboxed_failure_reports_command_name() {
        let result =
            StdioTransport::start("/definitely/not/a/real/mcp-server", &[], &[], None, None).await;
        match result {
            Ok(_) => panic!("missing command must error at spawn"),
            Err(err) => {
                assert!(
                    err.contains("mcp-server"),
                    "error must name the wrapped command — got {err:?}",
                );
            }
        }
    }
}
