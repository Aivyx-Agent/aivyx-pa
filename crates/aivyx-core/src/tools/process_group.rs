//! Process-group lifetime for confined spawns.
//!
//! `aivyx-confine`'s `LandlockConfiner` makes every confined command the
//! leader of a new process group and refuses `setsid`/`setpgid` inside
//! the sandbox (unless `[sandbox] allow_leaving_process_group` is set),
//! so everything a command starts — a `cmd &` background job, a git hook's
//! daemonised grandchild — stays in that group. The caller owns the
//! group's lifetime: [`ProcessGroupGuard`] records the leader's pid right
//! after `spawn()` and `SIGKILL`s the whole group when it is dropped, so
//! the group dies when the tool call finishes, fails, times out or is
//! cancelled (the `execute` future dropped mid-await).
//!
//! Every spawn site that uses a guard also calls `process_group(0)` on the
//! command itself before confining it, so the group exists even under
//! `NoopConfiner` (which changes nothing) and the kill can never reach
//! the daemon's own group.
//!
//! A guard only runs when it is dropped, and nothing is dropped when the
//! process ends on a signal (`SIGTERM`, `SIGHUP` when its terminal goes
//! away) or calls `std::process::exit`. So every live group is also kept in
//! a process-wide registry, and [`kill_all_process_groups`] kills them all
//! before such an exit — without it a running command outlived aivyx-pa
//! indefinitely, reparented to init (live check, 2026-10-21).

use std::collections::BTreeSet;
use std::process::Output;
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use tokio::process::{Child, Command};
use tokio_util::sync::CancellationToken;

/// Every group a guard (or a timed-out call's delayed kill) still owns.
/// `closed` is set by [`kill_all_process_groups`]: the process is on its
/// way out, so a group spawned after that is killed straight away.
struct Registry {
    live: BTreeSet<u32>,
    closed: bool,
}

static REGISTRY: Mutex<Registry> = Mutex::new(Registry {
    live: BTreeSet::new(),
    closed: false,
});

fn registry() -> MutexGuard<'static, Registry> {
    REGISTRY
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Record a live group. `false` once the registry is closed: the caller
/// must kill the group itself.
fn register(pgid: u32) -> bool {
    let mut registry = registry();
    if registry.closed {
        return false;
    }
    registry.live.insert(pgid);
    true
}

/// Kill a registered group and forget it.
fn kill_registered(pgid: u32) -> std::io::Result<()> {
    registry().live.remove(&pgid);
    kill_group(pgid)
}

/// Kill every command still running — every process group a
/// `shell.exec` or `git.*` call still owns — and refuse new ones: a group
/// spawned afterwards is killed as soon as it starts. For a process about
/// to exit without unwinding (a signal handler, `std::process::exit`) and
/// for a daemon starting its shutdown, which would otherwise wait for
/// those commands to finish. `SIGKILL` can't be caught, so it still
/// leaves them running.
pub fn kill_all_process_groups() {
    let live = {
        let mut registry = registry();
        registry.closed = true;
        std::mem::take(&mut registry.live)
    };
    for pgid in live {
        let _ = kill_group(pgid);
    }
}

/// Kills the process group led by a spawned child when dropped (or when
/// [`ProcessGroupGuard::kill_now`] is called, whichever comes first).
#[derive(Debug)]
pub(crate) struct ProcessGroupGuard {
    pgid: Option<u32>,
}

impl ProcessGroupGuard {
    /// Record `child`'s pid as its process-group id. Call right after
    /// `spawn()`: `Child::id()` is `None` once the child has been reaped.
    /// The command must have been spawned with `process_group(0)`.
    /// Also registers the group (see [`kill_all_process_groups`]); after
    /// that has run, the group is killed at once.
    pub(crate) fn new(child: &Child) -> Self {
        let pgid = child.id();
        if let Some(pgid) = pgid
            && !register(pgid)
        {
            let _ = kill_group(pgid);
        }
        ProcessGroupGuard { pgid }
    }

    /// `SIGKILL` the group now and disarm the guard. A group that no
    /// longer exists is not an error; any other failure is ignored too —
    /// there is nothing more a tool call can do about it.
    pub(crate) fn kill_now(&mut self) {
        if let Some(pgid) = self.pgid.take() {
            let _ = kill_registered(pgid);
        }
    }

    /// Disarm the guard without killing, handing the group id to a caller
    /// that takes over its lifetime (the `shell.exec` timeout path's
    /// SIGTERM-then-SIGKILL sequence). The group stays registered until
    /// that caller kills it with [`kill_registered`].
    pub(crate) fn disarm(&mut self) -> Option<u32> {
        self.pgid.take()
    }
}

/// `aivyx_confine::kill_process_group` on Linux. Elsewhere aivyx-confine
/// is built without its sandbox backend and that function is a no-op
/// (`NoopConfiner` makes no groups), but these spawn sites put the command
/// in its own group themselves, so kill it directly.
pub(crate) fn kill_group(pgid: u32) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        aivyx_confine::kill_process_group(pgid)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let pgid = libc::pid_t::try_from(pgid)
            .ok()
            .filter(|&p| p > 0)
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
        // SAFETY: plain syscall with a validated, positive group id.
        if unsafe { libc::killpg(pgid, libc::SIGKILL) } == 0 {
            return Ok(());
        }
        let err = std::io::Error::last_os_error();
        if err.raw_os_error() == Some(libc::ESRCH) {
            return Ok(());
        }
        Err(err)
    }
}

impl Drop for ProcessGroupGuard {
    fn drop(&mut self) {
        self.kill_now();
    }
}

/// How [`run_in_own_group`] ended.
#[derive(Debug)]
pub(crate) enum GroupRun {
    /// The command exited; its status and everything it wrote.
    Finished(Output),
    /// The timeout fired first. The group was ended; what it had written by
    /// then.
    TimedOut(Output),
    /// The cancellation token fired first (the turn was cancelled or hit
    /// its deadline). The group was ended; what it had written by then.
    Cancelled(Output),
}

/// Why [`run_in_own_group`] failed.
#[derive(Debug)]
pub(crate) enum RunError {
    Spawn(std::io::Error),
    Wait(std::io::Error),
}

impl std::fmt::Display for RunError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            RunError::Spawn(e) => write!(f, "spawn failed: {e}"),
            RunError::Wait(e) => write!(f, "wait failed: {e}"),
        }
    }
}

/// How long an ended command gets between SIGTERM and SIGKILL.
const STOP_GRACE: Duration = Duration::from_millis(1500);

/// Run an (already confined) command under the process-group contract
/// and capture its output. Shared by `shell.exec` and the `git.*` tools.
///
/// The command leads its own group (`process_group(0)`). The call ends
/// when the command itself exits, not when its pipes reach EOF: the
/// group is killed first, which closes any pipe a background job (`cmd
/// &`, a git hook's detached child) still holds, and then the pipes are
/// drained. The group is also killed if this future is dropped. With
/// `timeout` or `cancellation`, a command still running when either fires is
/// ended: SIGTERM on its whole group, so git can remove its lock files, then
/// SIGKILL after [`STOP_GRACE`]. The call returns what it wrote. The turn loop
/// waits for a running tool rather than dropping it, so without
/// `cancellation` a cancelled turn sat out the command's whole timeout.
pub(crate) async fn run_in_own_group(
    mut command: Command,
    timeout: Option<Duration>,
    cancellation: Option<&CancellationToken>,
    extra_capture: usize,
) -> Result<GroupRun, RunError> {
    command
        .process_group(0)
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .kill_on_drop(true);
    let mut child = command.spawn().map_err(RunError::Spawn)?;
    let pgid = child.id();
    let mut group = ProcessGroupGuard::new(&child);
    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    // Outside `run`, so what was read survives a pipe that never closes.
    let (out, err) = (Capture::default(), Capture::default());

    let run = async {
        let (status, (), ()) = tokio::join!(
            async {
                let status = child.wait().await;
                group.kill_now();
                status
            },
            read_pipe(stdout_pipe.as_mut(), &out, MAX_CAPTURED_OUTPUT + extra_capture),
            read_pipe(stderr_pipe.as_mut(), &err, MAX_CAPTURED_OUTPUT + extra_capture),
        );
        status
    };
    let mut run = Box::pin(run);
    let deadline = async {
        match timeout {
            Some(limit) => tokio::time::sleep(limit).await,
            None => std::future::pending().await,
        }
    };
    let cancelled = async {
        match cancellation {
            Some(token) => token.cancelled().await,
            None => std::future::pending().await,
        }
    };
    enum Ended {
        Finished(std::io::Result<std::process::ExitStatus>),
        TimedOut,
        Cancelled,
    }
    let ended = tokio::select! {
        biased;
        result = &mut run => Ended::Finished(result),
        () = deadline => Ended::TimedOut,
        () = cancelled => Ended::Cancelled,
    };
    let output = |status| Output {
        status,
        stdout: out.take(MAX_CAPTURED_OUTPUT + extra_capture),
        stderr: err.take(MAX_CAPTURED_OUTPUT + extra_capture),
    };
    let timed_out = match ended {
        Ended::Finished(result) => {
            drop(run);
            return result
                .map(|status| GroupRun::Finished(output(status)))
                .map_err(RunError::Wait);
        }
        Ended::TimedOut => true,
        Ended::Cancelled => false,
    };
    // `run` keeps draining the pipes and reaps the command meanwhile.
    if let Some(raw) = pgid.and_then(|p| libc::pid_t::try_from(p).ok()) {
        // SAFETY: killpg with a positive group id. A group that already
        // exited returns ESRCH, ignored.
        unsafe {
            libc::killpg(raw, libc::SIGTERM);
        }
    }
    let mut status = tokio::time::timeout(STOP_GRACE, &mut run).await.ok();
    if status.is_none() {
        if let Some(pgid) = pgid {
            let _ = kill_group(pgid);
        }
        // A process that left the group may still hold a pipe: don't wait for
        // it past this.
        status = tokio::time::timeout(Duration::from_secs(1), &mut run).await.ok();
    }
    drop(run);
    let status = match status {
        Some(result) => result.map_err(RunError::Wait)?,
        None => std::os::unix::process::ExitStatusExt::from_raw(libc::SIGKILL),
    };
    Ok(if timed_out {
        GroupRun::TimedOut(output(status))
    } else {
        GroupRun::Cancelled(output(status))
    })
}

/// How [`run_command_in_group`] ended.
#[derive(Debug)]
pub enum CommandRun {
    /// The command exited; its status and everything it wrote.
    Finished(Output),
    /// The timeout fired first; the whole group was sent SIGTERM, then SIGKILL.
    TimedOut,
}

/// Run an (already confined) command under the process-group contract with a
/// wall-clock `timeout`, for callers outside this crate (the loop's gate
/// command). The command leads its own group, the group is killed when the
/// command exits or this future is dropped, on timeout, and by
/// [`kill_all_process_groups`] when the daemon shuts down.
pub async fn run_command_in_group(
    command: Command,
    timeout: Duration,
) -> Result<CommandRun, String> {
    match run_in_own_group(command, Some(timeout), None, 0).await {
        Ok(GroupRun::Finished(output) | GroupRun::Cancelled(output)) => {
            Ok(CommandRun::Finished(output))
        }
        Ok(GroupRun::TimedOut(_)) => Ok(CommandRun::TimedOut),
        Err(e) => Err(e.to_string()),
    }
}

/// [`run_in_own_group`] as an `io::Result<Output>` like `Command::output()`,
/// where running past `timeout` or being stopped is an error. stdin is
/// `/dev/null`.
pub(crate) async fn confined_output(
    mut command: Command,
    timeout: Duration,
    cancellation: &CancellationToken,
) -> std::io::Result<Output> {
    command.stdin(std::process::Stdio::null());
    match run_in_own_group(command, Some(timeout), Some(cancellation), 0).await {
        Ok(GroupRun::Finished(output)) => Ok(output),
        Ok(GroupRun::TimedOut(_)) => Err(std::io::Error::other(format!(
            "stopped after {} seconds without finishing",
            timeout.as_secs()
        ))),
        Ok(GroupRun::Cancelled(_)) => Err(std::io::Error::other("stopped with the turn")),
        Err(RunError::Spawn(e) | RunError::Wait(e)) => Err(e),
    }
}

/// The most a captured stream keeps: its last 1 MiB. A command that prints
/// without end (a build log, `yes`) must not grow the daemon without bound.
pub(crate) const MAX_CAPTURED_OUTPUT: usize = 1024 * 1024;

/// The tail of one output stream, filled by [`read_pipe`].
#[derive(Default)]
struct Capture(std::sync::Mutex<Vec<u8>>);

impl Capture {
    /// Add `bytes`, keeping only about the last `keep` of everything.
    fn push(&self, bytes: &[u8], keep: usize) {
        let mut buf = self.0.lock().unwrap_or_else(|e| e.into_inner());
        buf.extend_from_slice(bytes);
        if buf.len() > 2 * keep {
            let excess = buf.len() - keep;
            buf.drain(..excess);
        }
    }

    /// The last `keep` bytes captured.
    fn take(&self, keep: usize) -> Vec<u8> {
        let mut buf = std::mem::take(&mut *self.0.lock().unwrap_or_else(|e| e.into_inner()));
        if buf.len() > keep {
            let excess = buf.len() - keep;
            buf.drain(..excess);
        }
        buf
    }
}

/// Read a child's captured pipe to EOF into `into`, which keeps only its last
/// `keep` bytes ([`MAX_CAPTURED_OUTPUT`], plus the margin a caller that
/// scrubs secrets asks for). A read error ends the capture early with what
/// was read so far — the command's own exit status is what the caller acts
/// on, not a broken pipe.
async fn read_pipe<R: tokio::io::AsyncRead + Unpin>(
    pipe: Option<&mut R>,
    into: &Capture,
    keep: usize,
) {
    use tokio::io::AsyncReadExt;
    let Some(pipe) = pipe else { return };
    let mut chunk = vec![0u8; 64 * 1024];
    while let Ok(n @ 1..) = pipe.read(&mut chunk).await {
        into.push(&chunk[..n], keep);
    }
}

/// A captured stream as text. With a scrubber (the call carries secrets) a
/// stream the drain cut the head of is scrubbed first, then stripped of the
/// leading bytes where half a value could sit, then capped to
/// [`MAX_CAPTURED_OUTPUT`]; the turn loop's scrub can't see a value whose
/// head was dropped.
pub(crate) fn captured_text(bytes: &[u8], scrubber: Option<&aivyx_secrets::Scrubber>) -> String {
    let text = String::from_utf8_lossy(bytes);
    match scrubber {
        Some(scrubber) if !scrubber.is_empty() && bytes.len() > MAX_CAPTURED_OUTPUT => {
            let scrubbed = scrubber.scrub_str(&text);
            let rest = scrubber.strip_leading_fragment(&scrubbed, scrubber.edge_margin());
            scrubber.cut_scrubbed(rest, MAX_CAPTURED_OUTPUT, aivyx_secrets::Keep::Tail, "")
        }
        _ => text.into_owned(),
    }
}

#[cfg(all(test, target_os = "linux"))]
pub(crate) mod test_support {
    use std::time::{Duration, Instant};

    /// Whether `pid` is gone (no `/proc` entry, or a zombie waiting to be
    /// reaped), polling for up to three seconds so a just-sent `SIGKILL`
    /// has time to land.
    pub(crate) fn wait_until_gone(pid: u32) -> bool {
        let deadline = Instant::now() + Duration::from_secs(3);
        loop {
            match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
                Err(_) => return true,
                Ok(stat) => {
                    // Field 3 (after the parenthesised comm) is the state.
                    let state = stat
                        .rsplit_once(')')
                        .and_then(|(_, rest)| rest.split_whitespace().next().map(str::to_owned));
                    if matches!(state.as_deref(), Some("Z") | Some("X")) {
                        return true;
                    }
                }
            }
            if Instant::now() >= deadline {
                return false;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Kill a leftover test process so a failing test doesn't leave a
    /// `sleep 300` behind.
    pub(crate) fn cleanup(pid: u32) {
        if let Ok(pid) = i32::try_from(pid) {
            // SAFETY: plain kill(2) on a positive pid.
            unsafe {
                libc::kill(pid, libc::SIGKILL);
            }
        }
    }
}
