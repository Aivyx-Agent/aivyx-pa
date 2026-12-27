//! `aivyx-pa … | head`: a reader that has seen enough is no error.
#![cfg(unix)]

use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::process::{Command, Stdio};

#[test]
fn output_nobody_reads_ends_it_quietly() {
    let home = tempfile::tempdir().unwrap();
    for args in [&["--help"][..], &["mcp", "recipes"], &["mcp", "recipes", "filesystem"]] {
        let (gone, out) = UnixStream::pair().unwrap();
        drop(gone);
        let done = Command::new(env!("CARGO_BIN_EXE_aivyx-pa"))
            .args(args)
            .env_clear()
            .env("HOME", home.path())
            .current_dir(home.path())
            .stdout(Stdio::from(OwnedFd::from(out)))
            .stderr(Stdio::piped())
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&done.stderr);
        assert_eq!(said, "", "{args:?}");
        // What a shell reports for a program a closed pipe stopped.
        assert_eq!(done.status.code(), Some(141), "{args:?}");
    }
}
