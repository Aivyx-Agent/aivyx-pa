//! The filesystem-sandbox spine the structured-data readers share.
//!
//! Chapter Sheaf (SH.1). Every reader (`data.csv`, and the SH.2/SH.3
//! `data.xlsx` / `data.pdf`) reads a file via **the exact same
//! `fs.read` capability and sandbox fence** as `aivyx_core`'s
//! [`FsReadTool`]: lexically resolve the `path` against the agent's
//! `fs_root`, derive an `fs.read:<resolved>` scope, then at execute
//! time re-resolve + canonicalize + verify the result still lives
//! under the root (the TOCTOU-resistant second fence). A reader can
//! therefore only ever read a file the agent could already `fs.read`
//! — it adds **no new capability and no new I/O reach**.
//!
//! [`FsReadTool`]: aivyx_core::tools::FsReadTool

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use aivyx_capability::Scope;
use aivyx_core::tools::fs::{
    GIT_METADATA_WRITE_BLOCKED, lexical_resolve, resolve_through_existing_ancestor,
    touches_git_metadata,
};
use aivyx_core::{AivyxError, ToolId, ToolOutcome};
use serde_json::Value;

/// Hard cap on the raw bytes a reader will pull off disk before
/// parsing, to bound memory on a hostile/huge file. Row/cell/text
/// caps apply *on top* of this per format.
pub const MAX_FILE_BYTES: usize = 64 * 1024 * 1024;

/// How much a packed file (a spreadsheet, one part of a PDF) may unpack to: a
/// few megabytes of zeros can hold gigabytes, and this is the daemon's memory.
pub const MAX_UNPACKED_BYTES: u64 = 256 * 1024 * 1024;

/// How long one document may take.
pub const TIME_LIMIT: Duration = Duration::from_secs(60);

/// The most characters, and cells, one table answer holds.
pub const MAX_TABLE_CHARS: usize = 8 * 1024 * 1024;
pub const MAX_TABLE_CELLS: usize = 200_000;

/// Per-cell character cap shared by the tabular readers — a single
/// pathological cell can't blow the context. Mirrors `fs.read`'s
/// truncation discipline.
pub const MAX_CELL_CHARS: usize = 4_096;

/// Truncate an oversize cell at a char boundary, marking the cut with
/// an ellipsis.
pub fn cap_cell(s: &str) -> String {
    if s.chars().count() <= MAX_CELL_CHARS {
        return s.to_string();
    }
    let mut out: String = s.chars().take(MAX_CELL_CHARS).collect();
    out.push('…');
    out
}

/// `field` as a whole number, `default` when absent. Models write `10.0` too.
pub fn whole_number(input: &Value, field: &str, default: usize) -> Result<usize, String> {
    match input.get(field) {
        None | Some(Value::Null) => Ok(default),
        Some(v) => v
            .as_u64()
            .or_else(|| v.as_f64().filter(|f| *f >= 0.0 && f.fract() == 0.0).map(|f| f as u64))
            .map(|n| usize::try_from(n).unwrap_or(usize::MAX))
            .ok_or_else(|| format!("`{field}` must be a whole number, 0 or more")),
    }
}

/// Runs `work` off the async threads, so a big document doesn't hold up the
/// daemon. `work` is told to stop (its flag turns true) when the time is up or
/// the turn is cancelled; one that crashes is an error like any other.
pub async fn off_thread<T: Send + 'static>(
    work: impl FnOnce(&AtomicBool) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    struct StopOnDrop(Arc<AtomicBool>);
    impl Drop for StopOnDrop {
        fn drop(&mut self) {
            self.0.store(true, Ordering::Relaxed);
        }
    }
    let stop = StopOnDrop(Arc::default());
    let flag = Arc::clone(&stop.0);
    match tokio::time::timeout(TIME_LIMIT, tokio::task::spawn_blocking(move || work(&flag))).await {
        Ok(Ok(result)) => result,
        Ok(Err(_)) => Err("the file is damaged in a way that can't be read".to_string()),
        Err(_) => Err(format!("gave up after {} seconds", TIME_LIMIT.as_secs())),
    }
}

/// A canonicalized read sandbox shared by all readers. Construct once
/// at agent assembly (like `FsReadToolConfig::build`); cheap to clone
/// (an `Arc<Path>`) across the readers and concurrent turns.
#[derive(Debug, Clone)]
pub struct ReaderSandbox {
    root: Arc<Path>,
    /// Chapter Ward — the sensitive-path read guard, shared with `fs.read`.
    /// Disabled by default (byte-identical) until the binary wires the
    /// operator's policy in.
    sensitive: Arc<aivyx_core::sensitive_paths::SensitivePolicy>,
    /// With `[access] confirm_destructive` on: replacing an existing file
    /// needs the operator's approval (`confirmed`, set by the agent) as well
    /// as `overwrite: true`.
    confirm_destructive: bool,
}

/// A file that passed both fences, with its bytes read (capped).
pub struct GuardedFile {
    /// The canonicalized absolute path actually read.
    pub path: PathBuf,
    /// File bytes, truncated to [`MAX_FILE_BYTES`].
    pub bytes: Vec<u8>,
    /// `true` if the file was larger than the byte cap.
    pub truncated: bool,
}

impl ReaderSandbox {
    /// Canonicalize `root` and return a ready sandbox. Fails if the
    /// root doesn't exist or isn't a directory — a configuration error
    /// the caller must see at startup, not at tool-call time.
    pub fn new(
        root: impl Into<PathBuf>,
        sensitive: Arc<aivyx_core::sensitive_paths::SensitivePolicy>,
    ) -> Result<Self, AivyxError> {
        let root = root.into();
        let canonical = std::fs::canonicalize(&root).map_err(|e| {
            AivyxError::Config(format!(
                "dataread sandbox root {root:?} cannot be canonicalized: {e}"
            ))
        })?;
        if !canonical.is_dir() {
            return Err(AivyxError::Config(format!(
                "dataread sandbox root {canonical:?} is not a directory"
            )));
        }
        Ok(Self {
            root: Arc::from(canonical),
            sensitive,
            confirm_destructive: false,
        })
    }

    /// Chapter N — confirm-first for replacing an existing file: it needs
    /// the operator's approval (the agent sets `confirmed` once given).
    pub fn with_confirm_destructive(mut self, on: bool) -> Self {
        self.confirm_destructive = on;
        self
    }

    /// The canonicalized sandbox root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Derive the `fs.read:<resolved>` scope for a reader call, or a
    /// deny-by-construction scope when `path` is missing or escapes
    /// the sandbox lexically. Identical shape to `FsReadTool`'s, so a
    /// reader is gated by the *same* capability the agent already
    /// holds for plain reads.
    pub fn scope_for(&self, input: &Value) -> Scope {
        let Some(path_str) = input.get("path").and_then(|v| v.as_str()) else {
            return deny_read_scope();
        };
        match lexical_resolve(&self.root, Path::new(path_str)) {
            Some(abs) => Scope::parse(&format!("fs.read:{}", abs.display()))
                .unwrap_or_else(deny_read_scope),
            None => deny_read_scope(),
        }
    }

    /// Derive the `fs.write:<resolved>` scope for a writer call (Chapter
    /// Sheaf SH.6 — `data.xlsx.write` / `data.pdf.write`). Same shape as
    /// [`Self::scope_for`], gating a writer on the *existing* `fs.write`
    /// capability rather than a new base — a writer can only ever write
    /// where the agent could already `fs.write`.
    pub fn scope_for_write(&self, input: &Value) -> Scope {
        let Some(path_str) = input.get("path").and_then(|v| v.as_str()) else {
            return deny_write_scope();
        };
        match lexical_resolve(&self.root, Path::new(path_str)) {
            Some(abs) => Scope::parse(&format!("fs.write:{}", abs.display()))
                .unwrap_or_else(deny_write_scope),
            None => deny_write_scope(),
        }
    }

    /// Resolve + fence a write target: lexical resolve, auto-create the
    /// parent directory (mirroring `FsWriteTool`'s precedent), then a
    /// canonical re-check that the parent still lives under the sandbox
    /// root (the TOCTOU-resistant fence, matching the read side).
    /// Refuses to clobber an existing file unless `input.overwrite ==
    /// true` — simpler than `FsWriteTool`'s `confirm_destructive` gate
    /// (this crate has no operator-facing confirm-first toggle), but the
    /// same no-silent-overwrite property.
    ///
    /// Returns `(tmp_path, final_path)` for [`Self::commit_write`]:
    /// `tmp_path` sits in the same directory as `final_path`, so its rename
    /// is atomic. Call this last: it makes the missing folders.
    pub fn resolve_write_target(
        &self,
        input: &Value,
        tool: ToolId,
        name: &str,
    ) -> Result<(PathBuf, PathBuf), ToolOutcome> {
        let path_str = match input.get("path").and_then(|v| v.as_str()) {
            Some(s) => s,
            None => return Err(fail(tool, "input must have a string `path` field".to_string())),
        };
        let overwrite = input.get("overwrite").and_then(Value::as_bool).unwrap_or(false);

        let lexical = match lexical_resolve(&self.root, Path::new(path_str)) {
            Some(p) => p,
            None => {
                return Err(fail(tool, format!("path {path_str:?} escapes the sandbox root")))
            }
        };

        // git-metadata block (unconditional) — shared by data.xlsx.write /
        // data.pdf.write, same as fs.write/fs.delete/workspace.*. Checked
        // before the overwrite/confirm logic below, and never gated by
        // `[access] allow_sensitive_paths`. See `touches_git_metadata`'s
        // doc comment in `aivyx_core::tools::fs`.
        if touches_git_metadata(&lexical) {
            aivyx_core::sensitive_paths::refused_write(&lexical, name);
            return Err(fail(tool, GIT_METADATA_WRITE_BLOCKED.to_string()));
        }

        if lexical.exists() {
            if !overwrite {
                return Err(fail(
                    tool,
                    format!("{path_str:?} already exists — pass `overwrite: true` to replace it"),
                ));
            }
            if self.confirm_destructive && !aivyx_core::confirm::is_confirmed(input) {
                return Err(ToolOutcome::RequiresEscalation {
                    reason: format!(
                        "{path_str:?} already exists and replacing it can't be undone, so it \
                         needs approval first."
                    ),
                    scope: None,
                });
            }
        }

        let parent = match lexical.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => {
                return Err(fail(
                    tool,
                    format!("path {lexical:?} has no parent directory"),
                ))
            }
        };
        let file_name = match lexical.file_name() {
            Some(n) => n.to_owned(),
            None => {
                return Err(fail(
                    tool,
                    format!("path {lexical:?} has no final component (trailing slash?)"),
                ))
            }
        };

        // Links are followed before anything is made: a refused write must
        // not leave folders behind, least of all outside the root.
        let real_parent = resolve_through_existing_ancestor(&parent);
        if !real_parent.starts_with(&*self.root) {
            return Err(fail(
                tool,
                format!("parent {real_parent:?} escapes sandbox root {:?}", self.root),
            ));
        }
        let real_target = real_parent.join(&file_name);
        if touches_git_metadata(&real_target) {
            aivyx_core::sensitive_paths::refused_write(&real_target, name);
            return Err(fail(tool, GIT_METADATA_WRITE_BLOCKED.to_string()));
        }
        if let Some(reason) = self.sensitive.classify_file_write(&real_target) {
            aivyx_core::sensitive_paths::refused_write(&real_target, name);
            return Err(fail(tool, self.sensitive_write_refusal(&real_target, &reason)));
        }

        if let Err(e) = std::fs::create_dir_all(&parent) {
            return Err(fail(tool, format!("cannot create parent {parent:?}: {e}")));
        }
        let canonical_parent = match std::fs::canonicalize(&parent) {
            Ok(p) => p,
            Err(e) => return Err(fail(tool, format!("cannot canonicalize parent {parent:?}: {e}"))),
        };
        if !canonical_parent.starts_with(&*self.root) {
            return Err(fail(
                tool,
                format!(
                    "parent {canonical_parent:?} escapes sandbox root {:?} after \
                     symlink resolution",
                    self.root
                ),
            ));
        }

        let canonical_target = canonical_parent.join(&file_name);

        // git-metadata block, re-checked on the CANONICAL target — a
        // symlink alias (`<root>/link -> .git`) lets `path: "link/config"`
        // lexically resolve with no `.git` component at all, while still
        // landing inside `.git` once the parent is canonicalized above.
        // See `touches_git_metadata`'s doc comment in `aivyx_core::tools::fs`.
        if touches_git_metadata(&canonical_target) {
            aivyx_core::sensitive_paths::refused_write(&canonical_target, name);
            return Err(fail(tool, GIT_METADATA_WRITE_BLOCKED.to_string()));
        }

        // Chapter Portcullis — refuse a sensitive write location even
        // inside the sandbox, matching fs.write's guard.
        if let Some(reason) = self.sensitive.classify_file_write(&canonical_target) {
            aivyx_core::sensitive_paths::refused_write(&canonical_target, name);
            return Err(fail(tool, self.sensitive_write_refusal(&canonical_target, &reason)));
        }

        let tmp_name = format!(".aivyx-dataread-write-{}.tmp", uuid::Uuid::new_v4().simple());
        let tmp_path = canonical_parent.join(tmp_name);
        Ok((tmp_path, canonical_target))
    }

    fn sensitive_write_refusal(&self, target: &Path, reason: &impl std::fmt::Display) -> String {
        format!(
            "refusing to write {} — {reason}. Add it to `[access] \
             allow_sensitive_paths` if you intend the agent to write it.",
            target.display()
        )
    }

    /// Writes `bytes` to `tmp_path` and moves it to `final_path`, so the file
    /// there is the old one or the whole new one, also after a power cut.
    pub fn commit_write(
        tmp_path: &Path,
        final_path: &Path,
        bytes: &[u8],
        tool: ToolId,
    ) -> Result<(), ToolOutcome> {
        let write = || {
            use std::io::Write;
            let mut file = std::fs::File::create_new(tmp_path)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            // A replaced file keeps its permissions.
            if let Some(old) = std::fs::symlink_metadata(final_path).ok().filter(|m| m.is_file()) {
                std::fs::set_permissions(tmp_path, old.permissions())?;
            }
            std::fs::rename(tmp_path, final_path)
        };
        write().map_err(|e: std::io::Error| {
            let _ = std::fs::remove_file(tmp_path);
            fail(tool, format!("cannot write {final_path:?}: {e}"))
        })
    }

    /// Run both fences and read the file (capped). On any failure
    /// returns a `Failed` [`ToolOutcome`] ready to hand back from
    /// `execute`.
    pub fn read_guarded(
        &self,
        input: &Value,
        tool: ToolId,
        name: &str,
    ) -> Result<GuardedFile, ToolOutcome> {
        let path_str = match input.get("path").and_then(|v| v.as_str()) {
            Some(s) => s,
            None => return Err(fail(tool, "input must have a string `path` field".to_string())),
        };

        // Lexical fence (matches required_scope's resolve).
        let lexical = match lexical_resolve(&self.root, Path::new(path_str)) {
            Some(p) => p,
            None => {
                return Err(fail(
                    tool,
                    format!("path {path_str:?} escapes the sandbox root"),
                ))
            }
        };

        // Canonical fence — resolve symlinks, re-check containment.
        let canonical = match std::fs::canonicalize(&lexical) {
            Ok(p) => p,
            Err(e) => return Err(fail(tool, format!("cannot canonicalize {lexical:?}: {e}"))),
        };
        if !canonical.starts_with(&*self.root) {
            return Err(fail(
                tool,
                format!(
                    "path {canonical:?} escapes sandbox root {:?} after symlink resolution",
                    self.root
                ),
            ));
        }

        // Chapter Ward — refuse a secret location even inside the sandbox,
        // matching the `fs.read` guard so readers aren't an exfil bypass.
        if let Some(reason) = self.sensitive.classify(&canonical) {
            aivyx_core::sensitive_paths::refused_read(&canonical, name);
            return Err(fail(
                tool,
                format!(
                    "refusing to read {} — {reason}. Add it to `[access] \
                     allow_sensitive_paths` to permit it.",
                    canonical.display()
                ),
            ));
        }

        match read_capped(&canonical) {
            Ok((bytes, truncated)) => Ok(GuardedFile { path: canonical, bytes, truncated }),
            Err(e) => Err(fail(tool, format!("read error on {canonical:?}: {e}"))),
        }
    }
}

/// Read a file up to [`MAX_FILE_BYTES`], reporting whether more
/// remained (so callers can flag truncation honestly).
fn read_capped(path: &Path) -> std::io::Result<(Vec<u8>, bool)> {
    use std::io::Read;
    // A regular file only, opened without blocking (a FIFO would wait).
    let mut file = aivyx_core::tools::fs::open_regular_file(path)?;
    let mut buf = Vec::with_capacity(64 * 1024);
    let mut probe = [0u8; 64 * 1024];
    loop {
        let n = file.read(&mut probe)?;
        if n == 0 {
            return Ok((buf, false));
        }
        if buf.len() + n > MAX_FILE_BYTES {
            let room = MAX_FILE_BYTES.saturating_sub(buf.len());
            buf.extend_from_slice(&probe[..room]);
            return Ok((buf, true));
        }
        buf.extend_from_slice(&probe[..n]);
    }
}

/// A scope no real agent holds — denies a malformed / escaping call by
/// construction (the loop's scope gate refuses it before `execute`).
fn deny_read_scope() -> Scope {
    Scope::parse("fs.read:/aivyx/__deny__/invalid-input").expect("deny scope must parse")
}

fn deny_write_scope() -> Scope {
    Scope::parse("fs.write:/aivyx/__deny__/invalid-input").expect("deny scope must parse")
}

fn fail(tool: ToolId, detail: String) -> ToolOutcome {
    ToolOutcome::Failed(AivyxError::Tool { tool, detail })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn scratch_root() -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "aivyx-dataread-{}-{}",
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::SeqCst),
        ));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn new_rejects_missing_root() {
        assert!(ReaderSandbox::new("/no/such/dir/aivyx-xyz", aivyx_core::sensitive_paths::SensitivePolicy::disabled().into()).is_err());
    }

    #[test]
    fn scope_for_derives_fs_read() {
        let root = scratch_root();
        std::fs::write(root.join("a.csv"), b"x").unwrap();
        let sb = ReaderSandbox::new(&root, aivyx_core::sensitive_paths::SensitivePolicy::disabled().into()).unwrap();
        let scope = sb.scope_for(&json!({"path": "a.csv"}));
        assert_eq!(scope.base(), "fs.read");
    }

    #[test]
    fn escape_is_denied_lexically() {
        let root = scratch_root();
        let sb = ReaderSandbox::new(&root, aivyx_core::sensitive_paths::SensitivePolicy::disabled().into()).unwrap();
        // `../` past the root resolves to a deny scope.
        let scope = sb.scope_for(&json!({"path": "../../../etc/passwd"}));
        assert!(scope.qualifier().unwrap_or_default().contains("__deny__"));
        // And read_guarded refuses it too.
        let err = sb.read_guarded(&json!({"path": "../../../etc/passwd"}), ToolId::new(), "test");
        assert!(err.is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_fifo_is_refused_instead_of_blocking() {
        let root = scratch_root();
        let fifo = root.join("pipe.csv");
        assert!(std::process::Command::new("mkfifo").arg(&fifo).status().unwrap().success());
        let sb = ReaderSandbox::new(&root, aivyx_core::sensitive_paths::SensitivePolicy::disabled().into()).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(sb.read_guarded(&json!({"path": "pipe.csv"}), ToolId::new(), "test").is_err());
        });
        let refused = rx
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("reading a FIFO must not block");
        assert!(refused);
    }

    #[test]
    fn ward_guard_refuses_a_sensitive_file() {
        use aivyx_core::sensitive_paths::SensitivePolicy;
        let root = scratch_root();
        std::fs::write(root.join(".env"), b"API_KEY=secret").unwrap();
        std::fs::write(root.join("data.csv"), b"a,b\n1,2\n").unwrap();
        let sb = ReaderSandbox::new(&root, Arc::new(SensitivePolicy::new(vec![], vec![])))
            .unwrap();
        // A reader cannot slurp a secret even inside the sandbox…
        assert!(sb
            .read_guarded(&json!({"path": ".env"}), ToolId::new(), "test")
            .is_err());
        // …ordinary data still reads.
        assert!(sb
            .read_guarded(&json!({"path": "data.csv"}), ToolId::new(), "test")
            .is_ok());
    }

    #[test]
    fn read_guarded_reads_a_file() {
        let root = scratch_root();
        std::fs::write(root.join("hello.txt"), b"hello world").unwrap();
        let sb = ReaderSandbox::new(&root, aivyx_core::sensitive_paths::SensitivePolicy::disabled().into()).unwrap();
        let gf = sb.read_guarded(&json!({"path": "hello.txt"}), ToolId::new(), "test").unwrap();
        assert_eq!(gf.bytes, b"hello world");
        assert!(!gf.truncated);
    }

    #[test]
    fn resolve_write_target_refuses_dotgit_config() {
        // Shared by data.xlsx.write / data.pdf.write — the git-metadata
        // block must fire here too, unconditionally (no sensitive-policy
        // opt-in needed), matching fs.write/fs.delete/workspace.*.
        let root = scratch_root();
        let sb = ReaderSandbox::new(&root, aivyx_core::sensitive_paths::SensitivePolicy::disabled().into()).unwrap();
        let err = sb
            .resolve_write_target(&json!({"path": ".git/config"}), ToolId::new(), "test")
            .expect_err("must refuse a write target under .git");
        match err {
            ToolOutcome::Failed(AivyxError::Tool { detail, .. }) => {
                assert!(detail.contains("Writing inside .git is blocked"), "{detail}");
            }
            other => panic!("expected Failed(Tool), got {other:?}"),
        }
        assert!(!root.join(".git/config").exists());
    }

    #[test]
    fn resolve_write_target_refuses_dotgit_even_with_overwrite_true() {
        // The block must come before the overwrite/confirm logic, not be
        // bypassable by `overwrite: true`.
        let root = scratch_root();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        std::fs::write(root.join(".git/config"), b"[core]\n").unwrap();
        let sb = ReaderSandbox::new(&root, aivyx_core::sensitive_paths::SensitivePolicy::disabled().into()).unwrap();
        let err = sb
            .resolve_write_target(
                &json!({"path": ".git/config", "overwrite": true}),
                ToolId::new(), "test",
            )
            .expect_err("must refuse even with overwrite: true");
        assert!(matches!(err, ToolOutcome::Failed(AivyxError::Tool { .. })));
    }

    #[test]
    fn resolve_write_target_still_allows_ordinary_paths() {
        let root = scratch_root();
        let sb = ReaderSandbox::new(&root, aivyx_core::sensitive_paths::SensitivePolicy::disabled().into()).unwrap();
        assert!(sb
            .resolve_write_target(&json!({"path": "report.xlsx"}), ToolId::new(), "test")
            .is_ok());
    }

    #[test]
    #[cfg(unix)]
    fn resolve_write_target_refuses_dotgit_via_a_symlink_alias() {
        // `<root>/.git/` is a real dir; `<root>/link -> .git` is a symlink
        // alias. `path: "link/config"` has no `.git` *component* lexically,
        // but canonicalizes through the symlink to `<root>/.git/config`.
        use std::os::unix::fs::symlink;
        let root = scratch_root();
        std::fs::create_dir_all(root.join(".git")).unwrap();
        symlink(root.join(".git"), root.join("link")).expect("can create alias symlink");
        let sb = ReaderSandbox::new(&root, aivyx_core::sensitive_paths::SensitivePolicy::disabled().into()).unwrap();

        let err = sb
            .resolve_write_target(&json!({"path": "link/config"}), ToolId::new(), "test")
            .expect_err("must refuse a write target reached via a symlink alias to .git");
        match err {
            ToolOutcome::Failed(AivyxError::Tool { detail, .. }) => {
                assert!(detail.contains("Writing inside .git is blocked"), "{detail}");
            }
            other => panic!("expected Failed(Tool), got {other:?}"),
        }
        assert!(!root.join(".git/config").exists());
    }
}
