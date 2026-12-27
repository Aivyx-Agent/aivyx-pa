//! Starting, restarting and stopping the daemon behind the window.
//!
//! All of it waits for other programs, so it runs on a thread of its own: the
//! window asks with a [`Request`] and hears back through [`UserEvent`]s.

use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use crate::UserEvent;
use crate::first_run::{self, SetupProblem};
use crate::studio::Studio;

/// How long a daemon may take to serve its Studio.
const START_LIMIT: Duration = Duration::from_secs(12);
/// How long a daemon may take to finish what it is doing when it is stopped.
const STOP_LIMIT: Duration = Duration::from_secs(15);

pub enum Request {
    /// Show the Studio, starting the daemon when nothing serves it.
    Show,
    Restart,
    /// Stop what this app started, then say [`UserEvent::Stopped`].
    Quit,
}

/// Runs until `Quit`. `report` hands an event to the window.
pub fn run(studio: Studio, requests: mpsc::Receiver<Request>, report: impl Fn(UserEvent)) {
    let mut daemon = Daemon { studio, bin: aivyx_bin(), unit: service_unit(), child: None };
    for request in requests {
        match request {
            Request::Show => {}
            Request::Restart if daemon.studio.local => daemon.stop_for_restart(),
            // A remote Studio's daemon isn't ours to restart: look again.
            Request::Restart => {}
            Request::Quit => {
                daemon.stop_owned();
                break;
            }
        }
        report(match daemon.ensure() {
            None => UserEvent::Ready { token: token(&daemon.studio) },
            Some(problem) => UserEvent::Problem(problem),
        });
    }
    report(UserEvent::Stopped);
}

/// The `aivyx-pa` that goes with this app.
pub fn aivyx_bin() -> String {
    let sibling = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("aivyx-pa"))) // instance-paths: ok — the aivyx-pa binary beside this one, not a data path
        .filter(|p| p.is_file());
    first_run::pick_aivyx_bin(std::env::var("AIVYX_PA_BIN").ok(), sibling)
}

/// The config `aivyx-pa` reads; `None` when there's no home to look in.
pub fn config_file() -> Option<PathBuf> {
    let standard = aivyx_instance::InstancePaths::current().ok().and_then(|paths| paths.config_file());
    first_run::config_file(std::env::var("AIVYX_PA_CONFIG_PATH").ok(), standard)
}

/// The Studio sign-in token: `AIVYX_PA_STUDIO_TOKEN` when set, else, for this
/// machine's own Studio, what `aivyx-pa studio --token` reports. `None`: no
/// token needed, or none could be found.
pub fn token(studio: &Studio) -> Option<String> {
    if let Ok(token) = std::env::var("AIVYX_PA_STUDIO_TOKEN")
        && !token.trim().is_empty()
    {
        return Some(token.trim().to_string());
    }
    if !studio.local {
        return None;
    }
    let out = output_within(Command::new(aivyx_bin()).args(["studio", "--token"]), Duration::from_secs(10))?;
    let token = out.trim();
    (!token.is_empty()).then(|| token.to_string())
}

/// What `command` prints, when it ends well within `limit`.
fn output_within(command: &mut Command, limit: Duration) -> Option<String> {
    let mut child =
        command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::null()).spawn().ok()?;
    if !ends_within(&mut child, limit) {
        let _ = child.kill();
    }
    if !child.wait().ok()?.success() {
        return None;
    }
    let mut out = String::new();
    child.stdout.take()?.read_to_string(&mut out).ok()?;
    Some(out)
}

fn ends_within(child: &mut Child, limit: Duration) -> bool {
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(None) if start.elapsed() < limit => std::thread::sleep(Duration::from_millis(50)),
            Ok(None) => return false,
            Ok(Some(_)) | Err(_) => return true,
        }
    }
}

struct Daemon {
    studio: Studio,
    /// The `aivyx-pa` to run.
    bin: String,
    /// The service it may run as.
    unit: Option<String>,
    /// The daemon this app started; one that was already running isn't.
    child: Option<Child>,
}

impl Daemon {
    /// Make sure the Studio is served; says why when it isn't.
    fn ensure(&mut self) -> Option<SetupProblem> {
        if self.studio.is_reachable() {
            return None;
        }
        if !self.studio.local {
            return Some(SetupProblem::RemoteUnreachable { url: self.studio.url().to_string() });
        }
        let log_path = first_run::daemon_log_path(
            std::env::var("XDG_STATE_HOME").ok().as_deref(),
            std::env::var("HOME").ok().as_deref(),
        );
        if !self.owns_a_running_one() {
            // Nothing set up yet is a first launch, not a daemon that failed.
            // An unknown home counts as set up: the daemon says what's wrong.
            if config_file().is_some_and(|path| !path.exists()) {
                return Some(SetupProblem::NotSetUp { bin: self.bin.clone(), terminal_failed: false });
            }
            match self.spawn(log_path.as_deref()) {
                Ok(child) => self.child = Some(child),
                Err(problem) => return Some(problem),
            }
        }
        let start = Instant::now();
        loop {
            if self.studio.is_reachable() {
                return None;
            }
            if !self.owns_a_running_one() {
                let output = log_path.as_ref().and_then(|p| std::fs::read(p).ok()).unwrap_or_default();
                return Some(SetupProblem::Exited {
                    log_tail: first_run::tail_lines(&String::from_utf8_lossy(&output), 8),
                    log_path: log_path.unwrap_or_default(),
                });
            }
            if start.elapsed() > START_LIMIT {
                return Some(SetupProblem::NoAnswer { log_path: log_path.unwrap_or_default() });
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    fn owns_a_running_one(&mut self) -> bool {
        let running = self.child.as_mut().is_some_and(|c| matches!(c.try_wait(), Ok(None)));
        if !running {
            self.child = None;
        }
        running
    }

    fn spawn(&self, log: Option<&std::path::Path>) -> Result<Child, SetupProblem> {
        let log = log.and_then(|path| first_run::open_log(path).ok());
        let (out, err) = match log.and_then(|f| Some((f.try_clone().ok()?, f))) {
            Some((out, err)) => (Stdio::from(out), Stdio::from(err)),
            None => (Stdio::null(), Stdio::null()),
        };
        Command::new(&self.bin)
            .args(["daemon", "run", "--studio"])
            .stdin(Stdio::null())
            .stdout(out)
            .stderr(err)
            .spawn()
            .map_err(|e| SetupProblem::NotInstalled { bin: self.bin.clone(), error: e.to_string() })
    }

    /// Stop the daemon this app started, letting it finish what it's writing.
    /// One it didn't start keeps running.
    fn stop_owned(&mut self) {
        if !self.owns_a_running_one() {
            return;
        }
        let _ = output_within(Command::new(&self.bin).args(["daemon", "stop"]), STOP_LIMIT);
        if let Some(mut child) = self.child.take() {
            if !ends_within(&mut child, STOP_LIMIT) {
                let _ = child.kill();
            }
            let _ = child.wait();
        }
    }

    /// Stop the daemon, whoever started it: that is what was asked for. One
    /// that runs as a service is restarted by its service manager, so it
    /// stays a service; [`ensure`](Self::ensure) then waits for it.
    fn stop_for_restart(&mut self) {
        if self.owns_a_running_one() {
            return self.stop_owned();
        }
        if !self.studio.is_reachable() {
            return;
        }
        if let Some(unit) = &self.unit
            && output_within(Command::new("systemctl").args(["--user", "is-active", "--quiet", unit]), STOP_LIMIT).is_some()
        {
            let restarted =
                output_within(Command::new("systemctl").args(["--user", "restart", unit]), START_LIMIT + STOP_LIMIT);
            let start = Instant::now();
            while restarted.is_some() && !self.studio.is_reachable() && start.elapsed() < START_LIMIT {
                std::thread::sleep(Duration::from_millis(200));
            }
            return;
        }
        let _ = output_within(Command::new(&self.bin).args(["daemon", "stop"]), STOP_LIMIT);
        let start = Instant::now();
        while self.studio.is_reachable() && start.elapsed() < STOP_LIMIT {
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

/// The service `aivyx-pa daemon install` makes, where systemd runs it.
fn service_unit() -> Option<String> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    Some(aivyx_instance::InstancePaths::current().ok()?.systemd_unit())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn sh(script: &str) -> Command {
        let mut command = Command::new("sh");
        command.args(["-c", script]);
        command
    }

    #[test]
    fn a_command_that_hangs_or_fails_gives_nothing() {
        assert_eq!(output_within(&mut sh("echo tok"), Duration::from_secs(5)).as_deref(), Some("tok\n"));
        assert_eq!(output_within(&mut sh("echo tok; exit 1"), Duration::from_secs(5)), None);
        let start = Instant::now();
        assert_eq!(output_within(&mut sh("exec sleep 30"), Duration::from_millis(100)), None);
        assert!(start.elapsed() < Duration::from_secs(5));
        assert_eq!(output_within(&mut Command::new("/nope/aivyx-pa"), Duration::from_secs(1)), None);
    }

    #[test]
    fn a_remote_studio_that_is_down_is_a_problem_to_show_not_a_daemon_to_start() {
        // A reserved name: it never resolves.
        let studio = Studio::choose(Some("http://studio.invalid:7843"), None).unwrap();
        let mut daemon = Daemon { studio, bin: "/nope".into(), unit: None, child: None };
        let problem = daemon.ensure();
        assert_eq!(
            problem,
            Some(SetupProblem::RemoteUnreachable { url: "http://studio.invalid:7843/".into() })
        );
        assert!(daemon.child.is_none());
    }

    /// A stand-in `aivyx-pa`: `daemon run` waits for `daemon stop`, then
    /// takes a moment to finish, as a real one writing its state does.
    fn stand_in(name: &str) -> (PathBuf, String) {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("desk-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("aivyx-pa"); // instance-paths: ok — a stand-in program for a test
        let script = format!(
            "#!/bin/sh\ncd '{}'\ncase \"$2\" in\n\
             run) echo up > up; while [ ! -e stop ]; do sleep 0.05; done; sleep 0.5; echo saved > saved;;\n\
             stop) echo stop >> stop;;\nesac\n",
            dir.display()
        );
        std::fs::write(&bin, script).unwrap();
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        (dir, bin.display().to_string())
    }

    #[test]
    fn a_stopped_daemon_gets_to_finish_and_is_asked_only_while_it_runs() {
        let (dir, bin) = stand_in("stop");
        let studio = Studio::choose(Some("127.0.0.1:1"), None).unwrap();
        let mut daemon = Daemon { studio, bin, unit: None, child: None };
        daemon.stop_owned();
        assert!(!dir.join("stop").exists(), "it started none");
        daemon.child = Some(daemon.spawn(None).unwrap());
        while !dir.join("up").exists() {
            std::thread::sleep(Duration::from_millis(20));
        }
        daemon.stop_owned();
        assert!(dir.join("saved").exists(), "not killed half way");
        daemon.stop_owned();
        assert_eq!(std::fs::read_to_string(dir.join("stop")).unwrap(), "stop\n");
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn a_restart_stops_a_daemon_somebody_else_started() {
        let (dir, bin) = stand_in("restart");
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let studio = Studio::choose(Some(&listener.local_addr().unwrap().to_string()), None).unwrap();
        let stop = dir.join("stop");
        std::thread::spawn(move || {
            while !stop.exists() {
                std::thread::sleep(Duration::from_millis(20));
            }
            drop(listener);
        });
        let mut daemon = Daemon { studio, bin, unit: None, child: None };
        daemon.stop_for_restart();
        assert!(!daemon.studio.is_reachable());
        assert!(dir.join("stop").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn quitting_leaves_a_daemon_it_did_not_start_alone() {
        let (tx, rx) = mpsc::channel();
        tx.send(Request::Quit).unwrap();
        let events = std::cell::RefCell::new(Vec::new());
        let studio = Studio::choose(Some("http://studio.invalid"), None).unwrap();
        run(studio, rx, |e| events.borrow_mut().push(matches!(e, UserEvent::Stopped)));
        assert_eq!(*events.borrow(), [true]);
    }
}
