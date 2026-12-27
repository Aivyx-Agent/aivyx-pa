//! A passphrase saved in the OS keyring is found again, also one an earlier
//! version saved, on a real Secret Service.
//!
//! The operator's own keyring is never touched: each test starts itself again
//! inside a private D-Bus session with a throwaway keyring (`gnome-keyring`)
//! in a temporary home. Where those programs aren't installed the test says
//! it checked nothing.

#![cfg(target_os = "linux")]

use std::path::Path;
use std::process::{Command, Stdio};

use aivyx_channel::keyring_store::{clear_for, is_stored_for, retrieve_for, store_for};
use aivyx_instance::InstancePaths;
use secrecy::{ExposeSecret, SecretString};

/// Set in the copy of the test that runs inside the private session.
const INSIDE: &str = "AIVYX_TEST_PRIVATE_KEYRING";

const SESSION: &str = r#"printf 'test\n' | gnome-keyring-daemon --unlock --components=secrets >/dev/null 2>&1
exec "$0" "$@""#;

fn installed(program: &str) -> bool {
    std::env::var_os("PATH").is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(program).is_file()))
}

/// `true` inside the private session, where the test does its work. Outside,
/// runs the test named `name` in one and passes its result on.
fn in_private_session(name: &str) -> bool {
    if std::env::var_os(INSIDE).is_some() {
        return true;
    }
    for program in ["dbus-run-session", "gnome-keyring-daemon", "secret-tool"] {
        if !installed(program) {
            eprintln!("{name}: NOT CHECKED, {program} is not installed");
            return false;
        }
    }
    // Short, because the keyring makes a socket under it.
    let home = tempfile::Builder::new().prefix("kr").tempdir().unwrap();
    let out = Command::new("dbus-run-session")
        .args(["--", "sh", "-c", SESSION])
        .arg(std::env::current_exe().unwrap())
        .args([name, "--exact", "--nocapture"])
        .env_clear()
        .env("PATH", std::env::var_os("PATH").unwrap())
        .env("HOME", home.path())
        .env("XDG_RUNTIME_DIR", home.path())
        .env("XDG_DATA_HOME", home.path().join("data"))
        .env(INSIDE, "1")
        .output()
        .unwrap();
    let text = format!(
        "{}{}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(out.status.success() && text.contains("1 passed"), "{text}");
    false
}

fn paths() -> InstancePaths {
    InstancePaths::with_home(Path::new("/nonexistent-home")).unwrap()
}

fn secret(s: &str) -> SecretString {
    SecretString::from(s.to_string())
}

fn stored() -> Option<String> {
    retrieve_for(&paths()).unwrap().map(|s| s.expose_secret().to_string())
}

/// The daemon reads the passphrase inside its tokio runtime.
#[tokio::test]
async fn a_saved_passphrase_is_found_replaced_and_cleared() {
    if !in_private_session("a_saved_passphrase_is_found_replaced_and_cleared") {
        return;
    }
    assert_eq!(stored(), None);
    store_for(&paths(), &secret("first")).unwrap();
    assert_eq!(stored().as_deref(), Some("first"));
    store_for(&paths(), &secret("second")).unwrap();
    assert_eq!(stored().as_deref(), Some("second"));
    clear_for(&paths()).unwrap();
    assert!(!is_stored_for(&paths()).unwrap());
    clear_for(&paths()).unwrap();
}

/// Up to 2.8.0 the entry also had a `target` and an `application`.
#[tokio::test(flavor = "multi_thread")]
async fn a_passphrase_saved_by_an_earlier_version_is_found_and_replaced() {
    if !in_private_session("a_passphrase_saved_by_an_earlier_version_is_found_and_replaced") {
        return;
    }
    let mut old = Command::new("secret-tool")
        .args(["store", "--label=master-passphrase@aivyx-pa:default (keyring v3.6.3)"])
        .args(["service", "aivyx-pa", "username", "master-passphrase"])
        .args(["target", "default", "application", "rust-keyring"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    std::io::Write::write_all(&mut old.stdin.take().unwrap(), b"from-2.8.0").unwrap();
    assert!(old.wait().unwrap().success());

    assert_eq!(stored().as_deref(), Some("from-2.8.0"));
    // Replaced, not saved a second time next to the old one.
    store_for(&paths(), &secret("newer")).unwrap();
    assert_eq!(stored().as_deref(), Some("newer"));
    clear_for(&paths()).unwrap();
    assert_eq!(stored(), None);
}

/// The keyring program can restart while the daemon runs: every call opens
/// its own connection, so the next one works again.
#[test]
fn a_restarted_keyring_is_found_again() {
    if !in_private_session("a_restarted_keyring_is_found_again") {
        return;
    }
    store_for(&paths(), &secret("kept")).unwrap();
    let restarted = Command::new("sh")
        .args(["-c", "printf 'test\\n' | gnome-keyring-daemon --replace --unlock --components=secrets"])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .unwrap();
    assert!(restarted.success());
    assert_eq!(stored().as_deref(), Some("kept"));
}
