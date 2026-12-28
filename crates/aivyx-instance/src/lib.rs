//! Per-instance path and name resolver for Aivyx PA.
//!
//! Supports running multiple independent Aivyx PA instances under one OS user.
//! The default instance uses the standard XDG paths; named instances nest
//! directories under `/instances/<name>` variants.

use std::path::PathBuf;

mod settings_file;
pub use settings_file::{close_to_others, toml_problem};

pub const ENV_INSTANCE: &str = "AIVYX_PA_INSTANCE";
pub const DEFAULT_INSTANCE: &str = "default";

/// The version of the instance layout on disk (R2): which files and
/// directories an instance has and where. Recorded in each instance's
/// data directory ([`InstancePaths::layout_version_file`]). Bump it (with a
/// migration) only for a move older code could not follow.
pub const LAYOUT_VERSION: u32 = 1;

/// The layout version file's name, in the instance's data directory.
pub const LAYOUT_VERSION_FILE: &str = "layout-version";

/// Aivyx Wardcorn's folders, by the name given and by the real one: its
/// settings and the list of its decoys, which no agent may see. The guards
/// know the usual names themselves; these cover a link and a place moved by
/// `XDG_CONFIG_HOME` or `XDG_STATE_HOME`.
pub fn wardcorn_dirs() -> Vec<PathBuf> {
    let var = |name| std::env::var_os(name).map(PathBuf::from);
    let home = |below| var("HOME").map(|h| h.join(below));
    wardcorn_dirs_in([
        var("XDG_CONFIG_HOME"),
        var("XDG_STATE_HOME"),
        home(".config"),
        home(".local/state"),
    ])
}

fn wardcorn_dirs_in(bases: [Option<PathBuf>; 4]) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    // Wardcorn ignores a relative one as well.
    for base in bases.into_iter().flatten().filter(|b| b.is_absolute()) {
        let dir = base.join("aivyx-wardcorn");
        // Also where it isn't there yet and the folder above is a link.
        let real = std::fs::canonicalize(&dir)
            .or_else(|_| std::fs::canonicalize(&base).map(|b| b.join("aivyx-wardcorn")));
        dirs.extend(real.ok().filter(|r| *r != dir));
        dirs.push(dir);
    }
    dirs
}

/// Instance name — validated alphanumeric + hyphens, max 32 chars.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstanceName(String);

impl InstanceName {
    /// Parse and validate an instance name.
    /// Allows "default" and alphanumeric + hyphens (1-32 chars, no leading/trailing hyphens).
    pub fn parse(s: &str) -> Result<Self, String> {
        if s.is_empty() || s.len() > 32 {
            return Err(format!(
                "instance name must be 1-32 characters, got {}",
                s.len()
            ));
        }

        if s.starts_with('-') || s.ends_with('-') {
            return Err("instance name cannot start or end with hyphen".to_string());
        }

        // Check for valid characters: alphanumeric and hyphens only
        if !s.chars().all(|c| c.is_ascii_alphanumeric() || c == '-') {
            return Err(format!(
                "instance name must contain only lowercase alphanumeric and hyphens, got {}",
                s
            ));
        }

        // Check if all lowercase (numbers and hyphens are fine, but letters must be lowercase)
        if s.chars().any(|c| c.is_ascii_uppercase()) {
            return Err(format!("instance name must be lowercase, got {}", s));
        }

        Ok(InstanceName(s.to_string()))
    }

    /// The default instance.
    pub fn default_instance() -> Self {
        InstanceName(DEFAULT_INSTANCE.to_string())
    }

    /// Get the instance name as a string.
    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// Check if this is the default instance.
    pub fn is_default(&self) -> bool {
        self.0 == DEFAULT_INSTANCE
    }

    /// Parse instance name from the `AIVYX_PA_INSTANCE` environment variable.
    /// Unset or empty env var returns the default instance.
    pub fn from_env() -> Result<Self, String> {
        match std::env::var(ENV_INSTANCE) {
            Ok(s) if !s.is_empty() => Self::parse(&s),
            _ => Ok(Self::default_instance()),
        }
    }
}

impl std::fmt::Display for InstanceName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// Base directory paths from the environment.
#[derive(Clone, Debug)]
pub struct BaseDirs {
    pub home: Option<PathBuf>,
    pub xdg_config_home: Option<PathBuf>,
    pub xdg_data_home: Option<PathBuf>,
    pub xdg_runtime_dir: Option<PathBuf>,
}

impl BaseDirs {
    /// Construct BaseDirs from the current process environment.
    pub fn from_process() -> Self {
        BaseDirs {
            home: std::env::var("HOME").ok().map(PathBuf::from),
            xdg_config_home: std::env::var("XDG_CONFIG_HOME")
                .ok()
                .and_then(|s| if s.is_empty() { None } else { Some(PathBuf::from(s)) }),
            xdg_data_home: std::env::var("XDG_DATA_HOME")
                .ok()
                .and_then(|s| if s.is_empty() { None } else { Some(PathBuf::from(s)) }),
            xdg_runtime_dir: std::env::var("XDG_RUNTIME_DIR")
                .ok()
                .and_then(|s| if s.is_empty() { None } else { Some(PathBuf::from(s)) }),
        }
    }
}

/// Per-instance directory paths.
#[derive(Clone, Debug)]
pub struct InstancePaths {
    name: InstanceName,
    dirs: BaseDirs,
}

impl InstancePaths {
    /// Create instance paths from a name and base directories.
    pub fn new(name: InstanceName, dirs: BaseDirs) -> Self {
        InstancePaths { name, dirs }
    }

    /// Create instance paths from the current environment.
    /// Uses `InstanceName::from_env()` and `BaseDirs::from_process()`.
    pub fn current() -> Result<Self, String> {
        let name = InstanceName::from_env()?;
        let dirs = BaseDirs::from_process();
        Ok(InstancePaths { name, dirs })
    }

    /// The selected instance (as [`InstancePaths::current`]), but rooted at
    /// `home` instead of `$HOME` — for code that is handed a home directory
    /// by its caller.
    pub fn with_home(home: &std::path::Path) -> Result<Self, String> {
        let mut paths = Self::current()?;
        paths.dirs.home = Some(home.to_path_buf());
        Ok(paths)
    }

    /// [`InstancePaths::with_home`], falling back to the default instance if
    /// `AIVYX_PA_INSTANCE` is invalid (`main` rejects that at startup, so
    /// this only matters to code called outside the CLI). Home-based paths
    /// (`home_dir`, `tool_process_dir`, `sandbox_dir`) are then always `Some`.
    pub fn with_home_or_default(home: &std::path::Path) -> Self {
        Self::with_home(home).unwrap_or_else(|_| {
            Self::new(
                InstanceName::default_instance(),
                BaseDirs {
                    home: Some(home.to_path_buf()),
                    xdg_config_home: None,
                    xdg_data_home: None,
                    xdg_runtime_dir: None,
                },
            )
        })
    }

    /// Get the instance name.
    pub fn name(&self) -> &InstanceName {
        &self.name
    }

    /// Config directory: `<config_home>/aivyx-pa[/instances/<n>]`
    fn config_dir_base(&self) -> Option<PathBuf> {
        let config_home = self
            .dirs
            .xdg_config_home
            .as_ref()
            .cloned()
            .or_else(|| {
                self.dirs
                    .home
                    .as_ref()
                    .map(|h| h.join(".config"))
            });

        config_home.map(|h| h.join("aivyx-pa"))
    }

    pub fn config_dir(&self) -> Option<PathBuf> {
        let base = self.config_dir_base()?;
        if self.name.is_default() {
            Some(base)
        } else {
            Some(base.join("instances").join(self.name.as_str()))
        }
    }

    /// Config file path: `config_dir/aivyx-pa.toml`
    pub fn config_file(&self) -> Option<PathBuf> {
        self.config_dir().map(|d| d.join("aivyx-pa.toml"))
    }

    /// Card unlock file (A18): `config_dir/card-unlock.toml`, beside `aivyx-pa.toml`.
    pub fn card_unlock_file(&self) -> Option<PathBuf> {
        self.config_dir().map(|d| d.join("card-unlock.toml"))
    }

    /// The model registry's operator file, `<config_home>/aivyx/models.toml`:
    /// shared by every instance and with aivyx-coder, so it sits beside
    /// `aivyx-pa/`, not inside it (aivyx-models).
    pub fn models_registry_file(&self) -> Option<PathBuf> {
        let config_home = self
            .dirs
            .xdg_config_home
            .clone()
            .or_else(|| self.dirs.home.as_ref().map(|h| h.join(".config")))?;
        Some(config_home.join("aivyx").join("models.toml"))
    }

    /// Data directory: `<data_home>/aivyx-pa[/instances/<n>]`
    fn data_dir_base(&self) -> Option<PathBuf> {
        let data_home = self
            .dirs
            .xdg_data_home
            .as_ref()
            .cloned()
            .or_else(|| {
                self.dirs
                    .home
                    .as_ref()
                    .map(|h| h.join(".local").join("share"))
            });

        data_home.map(|h| h.join("aivyx-pa"))
    }

    pub fn data_dir(&self) -> Option<PathBuf> {
        let base = self.data_dir_base()?;
        if self.name.is_default() {
            Some(base)
        } else {
            Some(base.join("instances").join(self.name.as_str()))
        }
    }

    /// Layout version file: `data_dir/layout-version`, holding
    /// [`LAYOUT_VERSION`] as a decimal number.
    pub fn layout_version_file(&self) -> Option<PathBuf> {
        self.data_dir().map(|d| d.join(LAYOUT_VERSION_FILE))
    }

    /// Check the instance's layout version without writing anything (R2):
    /// for read-only runs such as `--verify-only`. A missing file means
    /// version 1. A version newer than [`LAYOUT_VERSION`] is refused,
    /// naming the file.
    pub fn check_layout_version(&self) -> Result<(), String> {
        let path = self
            .layout_version_file()
            .ok_or("can't resolve the instance's data folder (is HOME set?)")?;
        self.read_layout_version(&path).map(|_| ())
    }

    /// [`check_layout_version`](Self::check_layout_version), then record the
    /// version when the file is missing (R2). Run when an instance is
    /// created and each time one starts. An instance without the file
    /// predates it and is version 1; the file is written then (with the
    /// data directory if needed), atomically: a temp file renamed into
    /// place, so a process starting at the same moment never reads it
    /// half-written. When it cannot be written (a read-only directory),
    /// the instance is still version 1: `Ok(Some(warning))` says so, for
    /// the caller to print once, and start goes on.
    pub fn ensure_layout_version(&self) -> Result<Option<String>, String> {
        let path = self
            .layout_version_file()
            .ok_or("can't resolve the instance's data folder (is HOME set?)")?;
        if self.read_layout_version(&path)?.is_some() {
            return Ok(None);
        }
        let write = || -> std::io::Result<()> {
            let dir = path.parent().expect("the file is in the data directory");
            std::fs::create_dir_all(dir)?;
            // Unique per write (process and call), so writers never share one.
            static WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let n = WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let tmp = dir.join(format!(".{LAYOUT_VERSION_FILE}.{}.{n}.tmp", std::process::id()));
            std::fs::write(&tmp, format!("{LAYOUT_VERSION}\n"))?;
            std::fs::rename(&tmp, &path).inspect_err(|_| {
                let _ = std::fs::remove_file(&tmp);
            })
        };
        Ok(write().err().map(|e| {
            format!(
                "could not record the instance layout version in {} ({e}); \
                 going on as version {LAYOUT_VERSION}",
                path.display()
            )
        }))
    }

    /// The recorded layout version, `None` when the file is missing.
    fn read_layout_version(&self, path: &std::path::Path) -> Result<Option<u32>, String> {
        match std::fs::read_to_string(path) {
            Ok(text) => {
                let found: u32 = text.trim().parse().map_err(|_| {
                    format!("{} does not hold a layout version: {:?}", path.display(), text.trim())
                })?;
                if found > LAYOUT_VERSION {
                    return Err(format!(
                        "instance `{}` uses layout version {found} ({}), newer than this \
                         aivyx-pa knows ({LAYOUT_VERSION}): it was set up by a newer aivyx-pa. \
                         Upgrade aivyx-pa to use it.",
                        self.name,
                        path.display()
                    ));
                }
                Ok(Some(found))
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(format!("read {}: {e}", path.display())),
        }
    }

    /// Store file path: `data_dir/store.redb`
    pub fn store_file(&self) -> Option<PathBuf> {
        self.data_dir().map(|d| d.join("store.redb"))
    }

    /// Runtime directory: `$XDG_RUNTIME_DIR/aivyx-pa[/instances/<n>]`, else `$HOME/.local/share/aivyx-pa`
    /// (falls back to hardcoded `~/.local/share`, not `$XDG_DATA_HOME`, matching today's protocol.rs)
    fn runtime_dir_base(&self) -> Option<PathBuf> {
        self.dirs
            .xdg_runtime_dir
            .as_ref()
            .cloned()
            .map(|r| r.join("aivyx-pa"))
            .or_else(|| {
                self.dirs
                    .home
                    .as_ref()
                    .map(|h| h.join(".local").join("share").join("aivyx-pa"))
            })
    }

    pub fn runtime_dir(&self) -> Option<PathBuf> {
        let base = self.runtime_dir_base()?;
        if self.name.is_default() {
            Some(base)
        } else {
            Some(base.join("instances").join(self.name.as_str()))
        }
    }

    /// `$HOME/.local/share/aivyx-pa[/instances/<n>]`, ignoring
    /// `XDG_DATA_HOME` — for the few historical paths (vision output) that
    /// were always home-based, so the default instance's never move.
    pub fn home_data_dir(&self) -> Option<PathBuf> {
        let base = self.dirs.home.as_ref()?.join(".local").join("share").join("aivyx-pa");
        Some(if self.name.is_default() {
            base
        } else {
            base.join("instances").join(self.name.as_str())
        })
    }

    /// Socket path: `runtime_dir/daemon.sock`
    pub fn socket_path(&self) -> Option<PathBuf> {
        self.runtime_dir().map(|d| d.join("daemon.sock"))
    }

    /// PID path: `runtime_dir/daemon.pid`
    pub fn pid_path(&self) -> Option<PathBuf> {
        self.runtime_dir().map(|d| d.join("daemon.pid"))
    }

    /// Home directory: `~/.aivyx-pa[/instances/<n>]`
    fn home_dir_base(&self) -> Option<PathBuf> {
        self.dirs.home.as_ref().map(|h| h.join(".aivyx-pa"))
    }

    pub fn home_dir(&self) -> Option<PathBuf> {
        let base = self.home_dir_base()?;
        if self.name.is_default() {
            Some(base)
        } else {
            Some(base.join("instances").join(self.name.as_str()))
        }
    }

    /// Tool process directory: `home_dir/tool-processes/<tool>`
    pub fn tool_process_dir(&self, tool: &str) -> Option<PathBuf> {
        self.home_dir()
            .map(|h| h.join("tool-processes").join(tool))
    }

    /// The user's own home folder, which `~/` stands for.
    pub fn user_home(&self) -> Option<&std::path::Path> {
        self.dirs.home.as_deref()
    }

    /// Installed packs: `home_dir/packs` (`<name>/<version>/` inside).
    pub fn packs_dir(&self) -> Option<PathBuf> {
        self.home_dir().map(|h| h.join("packs"))
    }

    /// Playbooks: `home_dir/playbooks` (`<name>.toml` files inside).
    pub fn playbooks_dir(&self) -> Option<PathBuf> {
        self.home_dir().map(|h| h.join("playbooks"))
    }

    /// Matrix channel state: `data_dir/matrix` — the `matrix-sdk` SQLite
    /// store and the sealed `session.enc`. Per instance, so each named
    /// instance is its own Matrix device.
    pub fn matrix_dir(&self) -> Option<PathBuf> {
        self.data_dir().map(|d| d.join("matrix"))
    }

    /// Proton Mail channel state: `data_dir/proton` — the resume cursor
    /// (`state.json`) and the per-process lock. The Bridge credential is
    /// not here: it lives in `tool_process_dir("proton")`, which the
    /// sandboxed `proton.*` tools can reach.
    pub fn proton_dir(&self) -> Option<PathBuf> {
        self.data_dir().map(|d| d.join("proton"))
    }

    /// Signal channel state: `data_dir/signal` — the per-process lock.
    /// signal-cli's own socket is not here: it lives in
    /// `tool_process_dir("signal")`, which the sandboxed `signal.send`
    /// tool can reach.
    pub fn signal_dir(&self) -> Option<PathBuf> {
        self.data_dir().map(|d| d.join("signal"))
    }

    /// `<data_dir>/federation`: this instance's federation state (transport
    /// key, pinned peer keys).
    pub fn federation_dir(&self) -> Option<PathBuf> {
        self.data_dir().map(|d| d.join("federation"))
    }

    /// The directories that hold the state of *every* instance on this
    /// machine (the default instance's dirs, which contain each named
    /// instance's `instances/<n>`): config, data, `~/.aivyx-pa`, the
    /// runtime dir and the home-based data dir. For a sandbox that must
    /// keep any instance's secrets out of reach, not just this one's.
    pub fn all_instances_state_dirs(&self) -> Vec<PathBuf> {
        let home_data = self
            .dirs
            .home
            .as_ref()
            .map(|h| h.join(".local").join("share").join("aivyx-pa"));
        [
            self.config_dir_base(),
            self.data_dir_base(),
            self.home_dir_base(),
            self.runtime_dir_base(),
            home_data,
        ]
        .into_iter()
        .flatten()
        .collect()
    }

    /// Sandbox directory: `~/aivyx-pa-sandbox[-<n>]`
    pub fn sandbox_dir(&self) -> Option<PathBuf> {
        self.dirs.home.as_ref().map(|h| {
            if self.name.is_default() {
                h.join("aivyx-pa-sandbox")
            } else {
                h.join(format!("aivyx-pa-sandbox-{}", self.name.as_str()))
            }
        })
    }

    /// Keyring account name: `base` or `base:<n>`
    pub fn keyring_account(&self, base: &str) -> String {
        if self.name.is_default() {
            base.to_string()
        } else {
            format!("{}:{}", base, self.name.as_str())
        }
    }

    /// Systemd unit name: `aivyx-pa-daemon[-<n>].service`
    pub fn systemd_unit(&self) -> String {
        if self.name.is_default() {
            "aivyx-pa-daemon.service".to_string()
        } else {
            format!("aivyx-pa-daemon-{}.service", self.name.as_str())
        }
    }

    /// Launchd label: `com.aivyx-pa.daemon[.<n>]`
    pub fn launchd_label(&self) -> String {
        if self.name.is_default() {
            "com.aivyx-pa.daemon".to_string()
        } else {
            format!("com.aivyx-pa.daemon.{}", self.name.as_str())
        }
    }
}

/// List all instances whose config or data directory exists.
/// Returns a sorted list with the default instance first.
pub fn list_instances(dirs: &BaseDirs) -> Vec<InstanceName> {
    let default_paths = InstancePaths::new(InstanceName::default_instance(), dirs.clone());

    let mut instances = std::collections::HashSet::new();

    // Check if default instance exists (has config or store file)
    if default_paths.config_dir().and_then(|d| {
        std::fs::metadata(d.join("aivyx-pa.toml")).ok()
    }).is_some() || default_paths.store_file().and_then(|f| {
        std::fs::metadata(f).ok()
    }).is_some() {
        instances.insert("default".to_string());
    }

    // Scan for named instances in config dir
    if let Some(config_base) = default_paths.config_dir_base() {
        let instances_dir = config_base.join("instances");
        if let Ok(entries) = std::fs::read_dir(&instances_dir) {
            for entry in entries.flatten() {
                if let Ok(name) = entry.file_name().into_string() {
                    if name != DEFAULT_INSTANCE && InstanceName::parse(&name).is_ok() {
                        instances.insert(name);
                    }
                }
            }
        }
    }

    // Scan for named instances in data dir
    if let Some(data_base) = default_paths.data_dir_base() {
        let instances_dir = data_base.join("instances");
        if let Ok(entries) = std::fs::read_dir(&instances_dir) {
            for entry in entries.flatten() {
                if let Ok(name) = entry.file_name().into_string() {
                    if name != DEFAULT_INSTANCE && InstanceName::parse(&name).is_ok() {
                        instances.insert(name);
                    }
                }
            }
        }
    }

    // Sort with default first, then alphabetically
    let mut result: Vec<InstanceName> = instances
        .iter()
        .filter_map(|n| InstanceName::parse(n).ok())
        .collect();

    result.sort_by(|a, b| {
        match (a.is_default(), b.is_default()) {
            (true, false) => std::cmp::Ordering::Less,
            (false, true) => std::cmp::Ordering::Greater,
            _ => a.as_str().cmp(b.as_str()),
        }
    });

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(home: Option<&str>, cfg: Option<&str>, data: Option<&str>, run: Option<&str>) -> BaseDirs {
        BaseDirs {
            home: home.map(PathBuf::from),
            xdg_config_home: cfg.map(PathBuf::from),
            xdg_data_home: data.map(PathBuf::from),
            xdg_runtime_dir: run.map(PathBuf::from),
        }
    }

    fn p(name: &str, d: BaseDirs) -> InstancePaths {
        InstancePaths::new(InstanceName::parse(name).unwrap(), d)
    }

    // ---- R2: the layout version ----------------------------------------

    fn temp_instance(name: &str) -> (tempfile::TempDir, InstancePaths) {
        let tmp = tempfile::tempdir().unwrap();
        let d = dirs(Some(tmp.path().to_str().unwrap()), None, None, None);
        (tmp, p(name, d))
    }

    #[test]
    fn a_new_instance_gets_the_layout_version_file() {
        let (_tmp, paths) = temp_instance("research");
        assert_eq!(paths.ensure_layout_version().unwrap(), None);
        let file = paths.layout_version_file().unwrap();
        assert!(file.ends_with("aivyx-pa/instances/research/layout-version"), "{file:?}");
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "1\n");
        assert_eq!(paths.ensure_layout_version().unwrap(), None); // idempotent
        let names: Vec<_> = std::fs::read_dir(file.parent().unwrap()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert_eq!(names, vec![std::ffi::OsString::from("layout-version")], "no temp file left");
    }

    /// An instance set up before the file existed: its data directory holds
    /// the store and nothing else. It starts as version 1 and gets the file;
    /// nothing else in the directory changes.
    #[test]
    fn an_instance_from_before_the_file_is_version_1() {
        let (_tmp, paths) = temp_instance("default");
        let data = paths.data_dir().unwrap();
        std::fs::create_dir_all(&data).unwrap();
        std::fs::write(data.join("store.redb"), b"old store").unwrap();
        paths.ensure_layout_version().unwrap();
        assert_eq!(std::fs::read_to_string(data.join("layout-version")).unwrap(), "1\n");
        assert_eq!(std::fs::read(data.join("store.redb")).unwrap(), b"old store");
    }

    /// Instances starting together: a reader never sees the file empty or
    /// half-written, because it is renamed into place.
    #[test]
    fn concurrent_starts_never_read_a_partial_file() {
        let (_tmp, paths) = temp_instance("research");
        let file = paths.layout_version_file().unwrap();
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| {
                    for _ in 0..50 {
                        assert_eq!(paths.ensure_layout_version().unwrap(), None);
                        if let Ok(text) = std::fs::read_to_string(&file) {
                            assert_eq!(text, "1\n");
                        }
                        let _ = std::fs::remove_file(&file); // make the next round write again
                    }
                });
            }
        });
    }

    /// A read-only data directory: start goes on as version 1, with one
    /// warning, and nothing is written.
    #[cfg(unix)]
    #[test]
    fn an_unwritable_directory_warns_and_goes_on() {
        use std::os::unix::fs::PermissionsExt;
        let (_tmp, paths) = temp_instance("default");
        let file = paths.layout_version_file().unwrap();
        let dir = file.parent().unwrap().to_path_buf();
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o555)).unwrap();
        let got = paths.ensure_layout_version();
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o755)).unwrap();
        if file.exists() {
            return; // running as root: permissions don't stop the write
        }
        let warning = got.unwrap().expect("a warning");
        assert!(warning.contains("going on as version 1"), "{warning}");
        assert!(warning.contains("layout-version"), "{warning}");
    }

    /// `--verify-only` reads, never writes: a missing file is version 1.
    #[test]
    fn check_layout_version_never_writes() {
        let (_tmp, paths) = temp_instance("default");
        paths.check_layout_version().unwrap();
        let file = paths.layout_version_file().unwrap();
        assert!(!file.exists());
        assert!(!file.parent().unwrap().exists(), "not even the directory");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "2\n").unwrap();
        assert!(paths.check_layout_version().unwrap_err().contains("layout version 2"));
    }

    #[test]
    fn a_newer_layout_is_refused() {
        let (_tmp, paths) = temp_instance("default");
        let file = paths.layout_version_file().unwrap();
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, "2\n").unwrap();
        let err = paths.ensure_layout_version().unwrap_err();
        assert!(err.contains("layout version 2") && err.contains("Upgrade aivyx-pa"), "{err}");
        std::fs::write(&file, "two").unwrap();
        assert!(paths.ensure_layout_version().unwrap_err().contains("does not hold"));
    }

    #[test]
    fn with_home_roots_home_paths_at_the_given_dir() {
        let p = InstancePaths::with_home(std::path::Path::new("/tmp/h")).unwrap();
        assert_eq!(p.home_dir().unwrap(), PathBuf::from("/tmp/h/.aivyx-pa"));
    }

    #[test]
    fn home_data_dir_ignores_xdg_data_home() {
        let d = p("default", dirs(Some("/h"), None, Some("/d"), None));
        assert_eq!(d.home_data_dir().unwrap(), PathBuf::from("/h/.local/share/aivyx-pa"));
        let r = p("research", dirs(Some("/h"), None, Some("/d"), None));
        assert_eq!(r.home_data_dir().unwrap(), PathBuf::from("/h/.local/share/aivyx-pa/instances/research"));
    }

    #[test]
    fn a_moved_wardcorn_is_found_by_both_its_names() {
        assert!(wardcorn_dirs_in([None, None, None, None]).is_empty());
        assert!(wardcorn_dirs_in([Some("rel".into()), Some("".into()), None, None]).is_empty());
        let tmp = std::env::temp_dir().join(format!("aivyx-moved-wardcorn-{}", std::process::id()));
        std::fs::create_dir_all(tmp.join("real")).unwrap();
        let tmp = tmp.canonicalize().unwrap();
        let link = tmp.join("link");
        let _ = std::fs::remove_file(&link);
        std::os::unix::fs::symlink(tmp.join("real"), &link).unwrap();
        let state = Some("/nowhere/state".into());
        let found = wardcorn_dirs_in([Some(link.clone()), state, None, None]);
        assert_eq!(
            found,
            [
                tmp.join("real/aivyx-wardcorn"),
                link.join("aivyx-wardcorn"),
                PathBuf::from("/nowhere/state/aivyx-wardcorn"),
            ]
        );
        std::fs::remove_dir_all(&tmp).unwrap();
    }

    #[test]
    fn all_instances_state_dirs_are_the_same_for_every_instance() {
        let d = dirs(Some("/h"), Some("/c"), Some("/d"), Some("/r"));
        let named = p("work", d.clone()).all_instances_state_dirs();
        assert_eq!(named, p("default", d).all_instances_state_dirs());
        for expected in ["/c/aivyx-pa", "/d/aivyx-pa", "/h/.aivyx-pa", "/r/aivyx-pa", "/h/.local/share/aivyx-pa"] {
            assert!(named.contains(&PathBuf::from(expected)), "{expected} missing: {named:?}");
        }
    }

    #[test]
    fn packs_dir_sits_in_the_instance_home() {
        let d = p("default", dirs(Some("/h"), None, None, None));
        assert_eq!(d.packs_dir().unwrap(), PathBuf::from("/h/.aivyx-pa/packs"));
        let r = p("shop", dirs(Some("/h"), None, None, None));
        assert_eq!(r.packs_dir().unwrap(), PathBuf::from("/h/.aivyx-pa/instances/shop/packs"));
    }

    #[test]
    fn playbooks_dir_sits_in_the_instance_home() {
        let d = p("default", dirs(Some("/h"), None, None, None));
        assert_eq!(d.playbooks_dir().unwrap(), PathBuf::from("/h/.aivyx-pa/playbooks"));
        let r = p("shop", dirs(Some("/h"), None, None, None));
        assert_eq!(r.playbooks_dir().unwrap(), PathBuf::from("/h/.aivyx-pa/instances/shop/playbooks"));
    }

    #[test]
    fn matrix_dir_is_under_the_instance_data_dir() {
        let dirs = BaseDirs {
            home: Some(PathBuf::from("/h")),
            xdg_config_home: None,
            xdg_data_home: None,
            xdg_runtime_dir: None,
        };
        let default = InstancePaths::new(InstanceName::default_instance(), dirs.clone());
        assert_eq!(
            default.matrix_dir(),
            Some(PathBuf::from("/h/.local/share/aivyx-pa/matrix"))
        );
        let work = InstancePaths::new(InstanceName::parse("work").unwrap(), dirs);
        assert_eq!(
            work.matrix_dir(),
            Some(PathBuf::from("/h/.local/share/aivyx-pa/instances/work/matrix"))
        );
    }

    #[test]
    fn proton_dir_is_under_the_instance_data_dir() {
        let dirs = BaseDirs {
            home: Some(PathBuf::from("/h")),
            xdg_config_home: None,
            xdg_data_home: None,
            xdg_runtime_dir: None,
        };
        let default = InstancePaths::new(InstanceName::default_instance(), dirs.clone());
        assert_eq!(
            default.proton_dir(),
            Some(PathBuf::from("/h/.local/share/aivyx-pa/proton"))
        );
        let work = InstancePaths::new(InstanceName::parse("work").unwrap(), dirs);
        assert_eq!(
            work.proton_dir(),
            Some(PathBuf::from("/h/.local/share/aivyx-pa/instances/work/proton"))
        );
    }

    #[test]
    fn signal_dir_is_under_the_instance_data_dir() {
        let dirs = BaseDirs {
            home: Some(PathBuf::from("/h")),
            xdg_config_home: None,
            xdg_data_home: None,
            xdg_runtime_dir: None,
        };
        let default = InstancePaths::new(InstanceName::default_instance(), dirs.clone());
        assert_eq!(
            default.signal_dir(),
            Some(PathBuf::from("/h/.local/share/aivyx-pa/signal"))
        );
        let work = InstancePaths::new(InstanceName::parse("work").unwrap(), dirs);
        assert_eq!(
            work.signal_dir(),
            Some(PathBuf::from("/h/.local/share/aivyx-pa/instances/work/signal"))
        );
    }

    #[test]
    fn federation_dir_is_under_the_instance_data_dir() {
        let dirs = BaseDirs {
            home: Some(PathBuf::from("/h")),
            xdg_config_home: None,
            xdg_data_home: None,
            xdg_runtime_dir: None,
        };
        let default = InstancePaths::new(InstanceName::default_instance(), dirs.clone());
        assert_eq!(
            default.federation_dir(),
            Some(PathBuf::from("/h/.local/share/aivyx-pa/federation"))
        );
        let laptop = InstancePaths::new(InstanceName::parse("laptop").unwrap(), dirs);
        assert_eq!(
            laptop.federation_dir(),
            Some(PathBuf::from("/h/.local/share/aivyx-pa/instances/laptop/federation"))
        );
    }

    #[test]
    fn names_are_validated() {
        for ok in ["default", "research", "a", "home-2", "x1"] {
            assert!(InstanceName::parse(ok).is_ok(), "{ok}");
        }
        for bad in ["", "-a", "a-", "Research", "a_b", "a b", "../x", &"a".repeat(33)] {
            assert!(InstanceName::parse(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_card_unlock_file_sits_beside_the_config() {
        let d = p("default", dirs(Some("/h"), Some("/c"), Some("/d"), Some("/r")));
        assert_eq!(d.card_unlock_file().unwrap(), d.config_dir().unwrap().join("card-unlock.toml"));
    }

    #[test]
    fn the_models_registry_file_is_shared_by_every_instance() {
        let d = p("default", dirs(Some("/h"), Some("/c"), Some("/d"), Some("/r")));
        assert_eq!(d.models_registry_file().unwrap(), PathBuf::from("/c/aivyx/models.toml"));
        let named = p("work", dirs(Some("/h"), Some("/c"), Some("/d"), Some("/r")));
        assert_eq!(named.models_registry_file(), d.models_registry_file());
        let no_xdg = p("default", dirs(Some("/h"), None, Some("/d"), Some("/r")));
        assert_eq!(
            no_xdg.models_registry_file().unwrap(),
            PathBuf::from("/h/.config/aivyx/models.toml")
        );
    }

    #[test]
    fn default_matches_todays_paths_with_xdg_set() {
        let d = p("default", dirs(Some("/h"), Some("/c"), Some("/d"), Some("/r")));
        assert_eq!(d.config_file().unwrap(), PathBuf::from("/c/aivyx-pa/aivyx-pa.toml"));
        assert_eq!(d.store_file().unwrap(), PathBuf::from("/d/aivyx-pa/store.redb"));
        assert_eq!(d.socket_path().unwrap(), PathBuf::from("/r/aivyx-pa/daemon.sock"));
        assert_eq!(d.pid_path().unwrap(), PathBuf::from("/r/aivyx-pa/daemon.pid"));
        assert_eq!(d.home_dir().unwrap(), PathBuf::from("/h/.aivyx-pa"));
        assert_eq!(d.tool_process_dir("gmail").unwrap(), PathBuf::from("/h/.aivyx-pa/tool-processes/gmail"));
        assert_eq!(d.sandbox_dir().unwrap(), PathBuf::from("/h/aivyx-pa-sandbox"));
        assert_eq!(d.systemd_unit(), "aivyx-pa-daemon.service");
        assert_eq!(d.launchd_label(), "com.aivyx-pa.daemon");
        assert_eq!(d.keyring_account("passphrase"), "passphrase");
    }

    #[test]
    fn default_matches_todays_paths_with_only_home() {
        let d = p("default", dirs(Some("/h"), None, None, None));
        assert_eq!(d.config_file().unwrap(), PathBuf::from("/h/.config/aivyx-pa/aivyx-pa.toml"));
        assert_eq!(d.store_file().unwrap(), PathBuf::from("/h/.local/share/aivyx-pa/store.redb"));
        assert_eq!(d.socket_path().unwrap(), PathBuf::from("/h/.local/share/aivyx-pa/daemon.sock"));
    }

    #[test]
    fn named_instances_nest_under_instances() {
        let r = p("research", dirs(Some("/h"), Some("/c"), Some("/d"), Some("/r")));
        assert_eq!(r.config_file().unwrap(), PathBuf::from("/c/aivyx-pa/instances/research/aivyx-pa.toml"));
        assert_eq!(r.store_file().unwrap(), PathBuf::from("/d/aivyx-pa/instances/research/store.redb"));
        assert_eq!(r.socket_path().unwrap(), PathBuf::from("/r/aivyx-pa/instances/research/daemon.sock"));
        assert_eq!(r.home_dir().unwrap(), PathBuf::from("/h/.aivyx-pa/instances/research"));
        assert_eq!(r.sandbox_dir().unwrap(), PathBuf::from("/h/aivyx-pa-sandbox-research"));
        assert_eq!(r.systemd_unit(), "aivyx-pa-daemon-research.service");
        assert_eq!(r.launchd_label(), "com.aivyx-pa.daemon.research");
        assert_eq!(r.keyring_account("passphrase"), "passphrase:research");
    }

    #[test]
    fn no_base_dirs_gives_none() {
        let d = p("default", dirs(None, None, None, None));
        assert!(d.config_file().is_none() && d.socket_path().is_none() && d.home_dir().is_none());
    }

    #[test]
    fn socket_fallback_ignores_xdg_data_home_like_today() {
        let d = p("default", dirs(Some("/h"), None, Some("/d"), None));
        assert_eq!(d.socket_path().unwrap(), PathBuf::from("/h/.local/share/aivyx-pa/daemon.sock"));
        let r = p("research", dirs(Some("/h"), None, Some("/d"), None));
        assert_eq!(r.socket_path().unwrap(), PathBuf::from("/h/.local/share/aivyx-pa/instances/research/daemon.sock"));
    }

    #[test]
    fn config_uses_xdg_config_home_when_set() {
        let d = p("default", dirs(Some("/h"), Some("/c"), None, None));
        assert_eq!(d.config_file().unwrap(), PathBuf::from("/c/aivyx-pa/aivyx-pa.toml"));
    }

    #[test]
    fn data_uses_xdg_data_home_when_set() {
        let d = p("default", dirs(Some("/h"), None, Some("/d"), None));
        assert_eq!(d.store_file().unwrap(), PathBuf::from("/d/aivyx-pa/store.redb"));
    }

    #[test]
    fn config_falls_back_to_home_when_xdg_config_not_set() {
        let d = p("default", dirs(Some("/h"), None, None, None));
        assert_eq!(d.config_file().unwrap(), PathBuf::from("/h/.config/aivyx-pa/aivyx-pa.toml"));
    }

    #[test]
    fn data_falls_back_to_home_when_xdg_data_not_set() {
        let d = p("default", dirs(Some("/h"), None, None, None));
        assert_eq!(d.store_file().unwrap(), PathBuf::from("/h/.local/share/aivyx-pa/store.redb"));
    }

    #[test]
    fn list_instances_finds_default_and_named() {
        let tmp = tempfile::tempdir().unwrap();
        let h = tmp.path();
        std::fs::create_dir_all(h.join(".config/aivyx-pa/instances/research")).unwrap();
        std::fs::create_dir_all(h.join(".local/share/aivyx-pa/instances/household")).unwrap();
        std::fs::create_dir_all(h.join(".config/aivyx-pa")).unwrap();
        std::fs::write(h.join(".config/aivyx-pa/aivyx-pa.toml"), "").unwrap();
        let d = BaseDirs { home: Some(h.to_path_buf()), xdg_config_home: None, xdg_data_home: None, xdg_runtime_dir: None };
        let names: Vec<String> = list_instances(&d).iter().map(|n| n.as_str().to_string()).collect();
        assert_eq!(names, vec!["default", "household", "research"]);
    // A stray `instances/default` dir is not a second default.
    std::fs::create_dir_all(h.join(".config/aivyx-pa/instances/default")).unwrap();
    let again: Vec<String> = list_instances(&d).iter().map(|n| n.as_str().to_string()).collect();
    assert_eq!(again, vec!["default", "household", "research"]);
    }
}
