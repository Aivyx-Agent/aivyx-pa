//! How this instance's two federation keys get onto the disk.

use std::io::{self, ErrorKind, Write as _};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

/// Put `data` in a new file at `path`, readable by its owner only, making the
/// folder if needed. The file appears whole or not at all: half a key would
/// be refused at every later start. `AlreadyExists` when a file is there,
/// which is never replaced; the caller then uses that one (the daemon and a
/// `federation` command can both be the first to need a key).
pub fn write_new(path: &Path, data: &[u8]) -> io::Result<()> {
    static WRITES: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let n = WRITES.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_file_name(format!(".{name}.{}.{n}.tmp", std::process::id()));
    let done = write_private(&tmp, data).and_then(|()| match std::fs::hard_link(&tmp, path) {
        // A file system without hard links: the plain way.
        Err(e) if e.kind() != ErrorKind::AlreadyExists && !path.exists() => write_private(path, data),
        done => done,
    });
    let _ = std::fs::remove_file(&tmp);
    done
}

fn write_private(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut open = std::fs::OpenOptions::new();
    open.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut open, 0o600);
    let mut file = open.open(path)?;
    file.write_all(data).and_then(|()| file.sync_all())
}
