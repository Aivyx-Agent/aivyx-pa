//! One app per user: starting it again shows the window that is already
//! there. On a desktop without a tray, or on Wayland where no global hotkey
//! can be had, that is also the way back to a closed window.

use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// Where the running app listens: the instance's runtime directory, or beside
/// its log where there is none (macOS).
pub fn socket_path() -> Option<PathBuf> {
    let runtime = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()).map(PathBuf::from);
    let dir = match runtime {
        Some(dir) => dir,
        None => crate::first_run::daemon_log_path(
            std::env::var("XDG_STATE_HOME").ok().as_deref(),
            std::env::var("HOME").ok().as_deref(),
        )?
        .parent()?
        .to_path_buf(),
    };
    Some(dir.join("aivyx-desktop.sock")) // instance-paths: ok — the desktop app serves the default instance only (v1)
}

pub enum Instance {
    /// The first one. It hears of later starts.
    First(Option<UnixListener>),
    /// Another is running and has been asked to show itself.
    Second,
}

pub fn claim(path: &Path) -> Instance {
    if let Ok(mut other) = UnixStream::connect(path) {
        let _ = other.set_read_timeout(Some(Duration::from_secs(2)));
        let mut answer = [0; 2];
        // An answer, so that something else on the path doesn't keep the app
        // from starting.
        if other.write_all(b"show\n").and_then(|()| other.read_exact(&mut answer)).is_ok() && &answer == b"ok" {
            return Instance::Second;
        }
    }
    // Nobody there: what a crash left behind.
    let _ = std::fs::remove_file(path);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let listener = UnixListener::bind(path).ok();
    if listener.is_some() {
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    Instance::First(listener)
}

/// Calls `show` for every later start.
pub fn listen(listener: UnixListener, show: impl Fn()) {
    for stream in listener.incoming() {
        let Ok(mut stream) = stream else { return };
        let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
        let mut asked = [0; 5];
        if stream.read_exact(&mut asked).is_ok() && &asked == b"show\n" {
            let _ = stream.write_all(b"ok");
            show();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_start_shows_the_first() {
        let dir = std::env::temp_dir().join(format!("desk-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("a.sock");
        // What a crashed app leaves: a socket nobody listens on.
        drop(UnixListener::bind(&path).unwrap());
        let Instance::First(Some(listener)) = claim(&path) else { panic!("the first one runs") };
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || listen(listener, move || tx.send(()).unwrap()));
        assert!(matches!(claim(&path), Instance::Second));
        rx.recv_timeout(Duration::from_secs(5)).expect("the first was asked to show");
        assert!(matches!(claim(&path), Instance::Second), "and still listens");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
