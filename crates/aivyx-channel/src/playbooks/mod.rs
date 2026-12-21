//! pa's playbook library: `<instance dir>/playbooks/<name>.toml`, read on
//! every call so a hand edit takes effect at once.

pub mod ipc;
mod tools;
pub use tools::{PlaybookListTool, PlaybookRunTool};

use std::path::PathBuf;
use std::sync::Arc;

use aivyx_instance::InstancePaths;
use aivyx_playbooks::{NoteFact, Playbook, Problem, is_slug};
use futures_util::future::BoxFuture;

/// One library file, as listed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    pub name: String,
    pub description: String,
    pub unattended: bool,
    /// Parse error or validation problems, as text; empty when the playbook
    /// is ready to run. Tool names are not checked at listing time.
    pub problems: Vec<String>,
}

pub struct PlaybookLibrary {
    dir: PathBuf,
}

impl PlaybookLibrary {
    /// A library with no home directory (`dir` empty) lists nothing and
    /// refuses every load and save.
    pub fn open(paths: &InstancePaths) -> Self {
        Self {
            dir: paths.playbooks_dir().unwrap_or_default(),
        }
    }

    /// The library of the current instance; one with no directory (lists
    /// nothing, refuses every load) when the instance can't be resolved.
    pub fn current() -> Self {
        match InstancePaths::current() {
            Ok(paths) => Self::open(&paths),
            Err(_) => Self {
                dir: PathBuf::new(),
            },
        }
    }

    fn file(&self, name: &str) -> Result<PathBuf, String> {
        if !is_slug(name) {
            return Err(format!("{name:?} is not a valid playbook name"));
        }
        if self.dir.as_os_str().is_empty() {
            return Err("no playbook directory for this instance".into());
        }
        Ok(self.dir.join(format!("{name}.toml")))
    }

    /// The file's text, refusing one over the crate's 64 KB limit before
    /// reading it whole (the size is checked first, and the read is bounded
    /// in case the file grows meanwhile).
    fn read_text(&self, name: &str) -> Result<String, String> {
        use std::io::Read;
        let path = self.file(name)?;
        let cant = |e: std::io::Error| format!("can't read playbook {name:?}: {e}");
        let too_big = || format!("playbook {name:?} is larger than 64 KB");
        let limit = aivyx_playbooks::MAX_FILE_BYTES;
        let f = std::fs::File::open(&path).map_err(cant)?;
        if f.metadata().map_err(cant)?.len() > limit as u64 {
            return Err(too_big());
        }
        let mut bytes = Vec::new();
        f.take(limit as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(cant)?;
        if bytes.len() > limit {
            return Err(too_big());
        }
        String::from_utf8(bytes).map_err(|_| format!("playbook {name:?} is not UTF-8 text"))
    }

    fn read(&self, name: &str) -> Result<Playbook, String> {
        let text = self.read_text(name)?;
        Playbook::from_toml(&text, name).map_err(|e| e.to_string())
    }

    /// Every `.toml` file, sorted by name. Tool names are not checked here
    /// (the caller knows the tool registry; see [`Self::problems`]).
    pub fn list(&self) -> Vec<Entry> {
        let Ok(rd) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut out: Vec<Entry> = rd
            .flatten()
            .filter_map(|e| {
                let path = e.path();
                if path.extension()? != "toml" || !path.is_file() {
                    return None;
                }
                let stem = path.file_stem()?.to_str()?.to_string();
                Some(match self.read(&stem) {
                    Ok(pb) => Entry {
                        problems: self.check(&pb, &|_| true),
                        description: pb.description,
                        unattended: pb.unattended,
                        name: stem,
                    },
                    Err(e) => Entry {
                        name: stem,
                        description: String::new(),
                        unattended: false,
                        problems: vec![e],
                    },
                })
            })
            .collect();
        out.sort_by(|a, b| a.name.cmp(&b.name));
        out
    }

    pub fn load(&self, name: &str) -> Result<Playbook, String> {
        self.read(name)
    }

    /// The file's text as written (for `aivyx-pa playbook show`).
    pub fn text(&self, name: &str) -> Result<String, String> {
        self.read_text(name)
    }

    /// Writes `toml` as a new file, as given: it is not parsed or checked
    /// (a frozen draft's `TODO` checks are expected; `check` and `list`
    /// report them). An existing file is never overwritten. Unix: the file
    /// is created with mode 0600 (a draft holds the calls' inputs).
    pub fn save_draft(&self, name: &str, toml: &str) -> Result<PathBuf, String> {
        use std::io::Write;
        let path = self.file(name)?;
        if toml.len() > aivyx_playbooks::MAX_FILE_BYTES {
            return Err("the playbook is larger than 64 KB".into());
        }
        std::fs::create_dir_all(&self.dir)
            .map_err(|e| format!("can't create the playbook directory: {e}"))?;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut f = opts
            .open(&path)
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::AlreadyExists {
                    format!("a playbook named {name:?} already exists")
                } else {
                    format!("can't write playbook {name:?}: {e}")
                }
            })?;
        f.write_all(toml.as_bytes())
            .map_err(|e| format!("can't write playbook {name:?}: {e}"))?;
        Ok(path)
    }

    /// Every problem that stops `pb` from running, as text
    /// ([`aivyx_core::playbook_problems`]: the crate's validation with
    /// `known_tool`, every field-note target visible, and a step that would
    /// start another playbook). The daemon's listing, the offline `check`
    /// and the agent's planner (through [`PaPlaybookHost`]) all use it, so
    /// they give the same answer.
    pub fn check(&self, pb: &Playbook, known_tool: &dyn Fn(&str) -> bool) -> Vec<String> {
        aivyx_core::playbook_problems(pb, known_tool)
    }

    /// The crate's validation, with this product's tool registry and the
    /// field-note targets visible here (`notes_visible` takes a target name).
    pub fn problems(
        &self,
        pb: &Playbook,
        known_tool: &dyn Fn(&str) -> bool,
        notes_visible: &dyn Fn(&str) -> bool,
    ) -> Vec<Problem> {
        pb.validate(known_tool, notes_visible)
    }
}

/// `PlaybookRun`'s `by`: the operator asked (CLI, Studio).
pub const BY_OPERATOR: &str = "operator";
/// `PlaybookRun`'s `by`: a `[[schedule]]` fired.
pub const BY_SCHEDULE: &str = "schedule";
/// `PlaybookRun`'s `outcome` for a schedule naming a playbook without
/// `unattended = true`.
pub const NOT_UNATTENDED: &str = "refused: not unattended";
/// `PlaybookRun`'s `outcome` for a run that couldn't start (unknown
/// playbook, problems, a missing or bad param); the reason goes to whoever
/// asked, not to the audit chain.
pub const NOT_STARTED: &str = "refused: couldn't start";

/// `PlaybookRun`'s `by` for who asked.
pub fn by_label(by: aivyx_core::PlaybookRunBy) -> &'static str {
    match by {
        aivyx_core::PlaybookRunBy::Operator => BY_OPERATOR,
        aivyx_core::PlaybookRunBy::Schedule => BY_SCHEDULE,
    }
}

/// Append the operator event `PlaybookRun` (names only, never a value).
pub fn audit_run(
    audit: Option<&aivyx_audit::PersistentAuditLog>,
    name: &str,
    run_id: &str,
    outcome: &str,
    by: &str,
) {
    use aivyx_audit::AuditWriter;
    if let Some(log) = audit
        && let Err(e) = log.append(aivyx_audit::AuditEvent::PlaybookRun {
            name: name.to_string(),
            run_id: run_id.to_string(),
            outcome: outcome.to_string(),
            by: by.to_string(),
        })
    {
        eprintln!("aivyx-pa playbooks: couldn't audit a run: {e}");
    }
}

/// Run playbook `name` through `agent` (`Agent::run_playbook`: no prompt,
/// every step through the normal per-call path, a schedule run refused by
/// the agent unless the file it plans from says `unattended = true`) and
/// audit it as `PlaybookRun { by }`, a run that can't start included.
/// `cancel` stops the run between steps.
pub async fn run_audited(
    agent: &dyn aivyx_core::Agent,
    name: &str,
    params: std::collections::BTreeMap<String, String>,
    by: aivyx_core::PlaybookRunBy,
    channel: &dyn aivyx_core::ChannelContext,
    cancel: aivyx_core::CancellationToken,
    audit: Option<&aivyx_audit::PersistentAuditLog>,
) -> Result<aivyx_core::PlaybookReport, String> {
    let label = by_label(by);
    let result = agent.run_playbook(name, params, by, channel, cancel).await;
    match &result {
        Ok(report) => audit_run(audit, name, &report.run_id, &report.outcome, label),
        // The reason stays out of the chain: a parse error can quote a line
        // of the file, and the file could hold a literal value.
        Err(e) => {
            let run_id = uuid::Uuid::new_v4().to_string();
            let outcome = if by == aivyx_core::PlaybookRunBy::Schedule
                && e.ends_with(aivyx_core::PLAYBOOK_NOT_UNATTENDED)
            {
                NOT_UNATTENDED
            } else {
                NOT_STARTED
            };
            audit_run(audit, name, &run_id, outcome, label);
        }
    }
    result
}

/// The fixed reason a run that couldn't start gives anyone but the
/// operator at the CLI (a notify target, the daemon's log): the agent's
/// own reason can quote a line of the file, which could hold a literal
/// value. Matches the audit's `refused: couldn't start`.
pub fn not_started_notice(name: &str) -> String {
    format!("Playbook {name} couldn't start: see `aivyx-pa playbook check {name}`.")
}

/// The fixed reason for a schedule naming a playbook without
/// `unattended = true` (the audit's `refused: not unattended`).
pub fn not_unattended_notice(name: &str) -> String {
    format!(
        "Playbook {name} didn't run: it doesn't say `unattended = true`, so a schedule \
         can't run it."
    )
}

/// The 0-based, end-exclusive slice `range` picks from `len` recorded
/// calls (numbered from 1, oldest first), or why it can't.
pub fn select_calls(
    len: usize,
    range: aivyx_ipc::protocol::PlaybookFreezeRange,
) -> Result<std::ops::Range<usize>, String> {
    use aivyx_ipc::protocol::PlaybookFreezeRange;
    if len == 0 {
        return Err("no tool calls are recorded for that session (calls are kept in \
                    memory for live sessions, the last 50 each)"
            .into());
    }
    match range {
        PlaybookFreezeRange::Last { n: 0 } => Err("--last must be at least 1".into()),
        PlaybookFreezeRange::Last { n } if n > len => Err(format!(
            "--last {n}: the session has only {len} recorded call{}",
            if len == 1 { "" } else { "s" }
        )),
        PlaybookFreezeRange::Last { n } => Ok(len - n..len),
        PlaybookFreezeRange::Span { from, to } if from == 0 || from > to => {
            Err(format!("--from {from} --to {to}: calls are numbered from 1 and from <= to"))
        }
        PlaybookFreezeRange::Span { to, .. } if to > len => Err(format!(
            "--to {to}: the session has only {len} recorded call{}",
            if len == 1 { "" } else { "s" }
        )),
        PlaybookFreezeRange::Span { from, to } => Ok(from - 1..to),
    }
}

/// A draft playbook `name` from `range` of `session`'s recorded calls
/// (`aivyx_playbooks::freeze`: inputs as the model wrote them, secret
/// handles kept, every check `TODO`, never `unattended`). Every input is
/// run through `scrubber` first, so a secret's value the model typed
/// literally becomes its `{{secret:NAME}}` handle and never reaches the
/// draft (or the file the CLI saves it to).
pub fn freeze_draft(
    log: &aivyx_core::call_log::CallLog,
    session: &str,
    range: aivyx_ipc::protocol::PlaybookFreezeRange,
    name: &str,
    scrubber: &aivyx_secrets::Scrubber,
) -> Result<String, String> {
    if !is_slug(name) {
        return Err(format!("{name:?} is not a valid playbook name"));
    }
    let calls = log.calls(session);
    let picked = select_calls(calls.len(), range)?;
    let description = format!(
        "Frozen from calls {}-{} of a session",
        picked.start + 1,
        picked.end
    );
    let recorded: Vec<aivyx_playbooks::RecordedCall> = calls[picked]
        .iter()
        .map(|c| {
            let mut input = c.input.clone();
            scrubber.scrub_value(&mut input);
            aivyx_playbooks::RecordedCall {
                tool: c.tool.clone(),
                input,
            }
        })
        .collect();
    let toml = aivyx_playbooks::freeze(name, &description, &recorded);
    if toml.len() > aivyx_playbooks::MAX_FILE_BYTES {
        return Err("the draft would be larger than 64 KB: freeze fewer calls".into());
    }
    Ok(toml)
}

/// The agent's view of pa's playbooks (`aivyx_core::PlaybookHost`): the
/// library, the approved field notes and the scrubber over every secret.
pub struct PaPlaybookHost {
    library: Arc<PlaybookLibrary>,
    notes: Arc<dyn aivyx_fieldnotes::NotesStore>,
    secrets: Arc<dyn aivyx_secrets::SecretStore>,
}

impl PaPlaybookHost {
    pub fn new(
        library: Arc<PlaybookLibrary>,
        notes: Arc<dyn aivyx_fieldnotes::NotesStore>,
        secrets: Arc<dyn aivyx_secrets::SecretStore>,
    ) -> Self {
        Self {
            library,
            notes,
            secrets,
        }
    }
}

impl aivyx_core::PlaybookHost for PaPlaybookHost {
    fn load(
        &self,
        name: &str,
        known_tool: &dyn Fn(&str) -> bool,
    ) -> Result<(Playbook, Vec<String>), String> {
        let pb = self.library.load(name)?;
        // Every target is visible in pa (`Visibility::All`); tool names are
        // the agent's registry.
        let problems = self.library.check(&pb, known_tool);
        Ok((pb, problems))
    }

    fn notes(&self) -> BoxFuture<'_, Result<aivyx_core::NoteFacts, String>> {
        Box::pin(async move {
            // The store's error text is not passed on (see `NotesCatalog`).
            let nb = self
                .notes
                .load()
                .await
                .map_err(|_| "the field notes can't be read".to_string())?;
            let now = aivyx_fieldnotes::now_secs();
            Ok(nb
                .targets
                .iter()
                .flat_map(|(t, target)| {
                    target.facts.iter().map(move |(k, f)| {
                        (
                            (t.clone(), k.clone()),
                            NoteFact {
                                value: f.value.clone(),
                                stale: f.is_stale(now),
                            },
                        )
                    })
                })
                .collect())
        })
    }

    fn scrubber(&self) -> BoxFuture<'_, Result<aivyx_secrets::Scrubber, String>> {
        Box::pin(async move {
            aivyx_fieldnotes::scrubber_from(self.secrets.as_ref())
                .await
                .map_err(|_| "the secret store can't be read".to_string())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const GOOD: &str = r#"
name = "good"
description = "A good one"
unattended = true

[[step]]
tool = "shell.exec"
input = { command = "true" }
check = { exit = 0 }
"#;

    const TODO: &str = r#"
name = "draft"
description = "Not checked yet"

[[step]]
tool = "shell.exec"
input = { command = "true" }
check = "TODO"
"#;

    fn lib() -> (tempfile::TempDir, PlaybookLibrary) {
        let tmp = tempfile::tempdir().unwrap();
        let paths = InstancePaths::with_home_or_default(tmp.path());
        let lib = PlaybookLibrary::open(&paths);
        std::fs::create_dir_all(&lib.dir).unwrap();
        (tmp, lib)
    }

    fn put(lib: &PlaybookLibrary, file: &str, text: &str) {
        std::fs::write(lib.dir.join(file), text).unwrap();
    }

    #[test]
    fn lives_under_the_instance_dir() {
        let tmp = tempfile::tempdir().unwrap();
        let paths = InstancePaths::with_home_or_default(tmp.path());
        let lib = PlaybookLibrary::open(&paths);
        assert_eq!(lib.dir, paths.playbooks_dir().unwrap());
        assert!(lib.dir.starts_with(tmp.path()));
    }

    #[test]
    fn lists_good_bad_and_todo_files() {
        let (_t, lib) = lib();
        put(&lib, "good.toml", GOOD);
        put(&lib, "draft.toml", TODO);
        put(&lib, "broken.toml", "this is = not [ valid");
        put(&lib, "notes.txt", "ignored");
        let list = lib.list();
        let names: Vec<_> = list.iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, ["broken", "draft", "good"]);
        assert!(list[0].problems[0].contains("not a playbook"));
        assert!(list[1].problems.iter().any(|p| p.contains("TODO")));
        assert!(list[1].problems.iter().all(|p| !p.contains("unknown tool")));
        assert_eq!(list[2].description, "A good one");
        assert!(list[2].unattended);
        assert!(list[2].problems.is_empty());
    }

    #[test]
    fn loads_by_name_and_sees_hand_edits() {
        let (_t, lib) = lib();
        put(&lib, "good.toml", GOOD);
        assert_eq!(lib.load("good").unwrap().description, "A good one");
        put(&lib, "good.toml", &GOOD.replace("A good one", "Edited"));
        assert_eq!(lib.load("good").unwrap().description, "Edited");
        assert!(lib.load("absent").is_err());
    }

    #[test]
    fn a_name_that_is_not_the_stem_is_refused() {
        let (_t, lib) = lib();
        put(&lib, "other.toml", GOOD);
        let err = lib.load("other").unwrap_err();
        assert!(err.contains("doesn't match"), "{err}");
        let listed = lib.list();
        assert_eq!(listed.len(), 1);
        assert!(!listed[0].problems.is_empty());
    }

    #[test]
    fn save_draft_writes_once_and_never_overwrites() {
        let (_t, lib) = lib();
        let path = lib.save_draft("draft", TODO).unwrap();
        assert_eq!(path, lib.dir.join("draft.toml"));
        assert_eq!(std::fs::read_to_string(&path).unwrap(), TODO);
        let err = lib.save_draft("draft", GOOD).unwrap_err();
        assert!(err.contains("already exists"), "{err}");
        assert_eq!(std::fs::read_to_string(&path).unwrap(), TODO);
    }

    #[cfg(unix)]
    #[test]
    fn save_draft_creates_the_file_owner_only() {
        use std::os::unix::fs::PermissionsExt;
        let (_t, lib) = lib();
        let path = lib.save_draft("draft", TODO).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "{mode:o}");
    }

    #[test]
    fn a_file_over_the_size_limit_is_refused_before_it_is_read() {
        let (_t, lib) = lib();
        let big = format!("{GOOD}\n# {}\n", "x".repeat(aivyx_playbooks::MAX_FILE_BYTES));
        put(&lib, "big.toml", &big);
        let err = lib.load("big").unwrap_err();
        assert!(err.contains("larger than 64 KB"), "{err}");
        let err = lib.text("big").map(|t| t.len()).unwrap_err();
        assert!(err.contains("larger than 64 KB"), "{err}");
        let listed = lib.list();
        assert!(listed[0].problems[0].contains("larger than 64 KB"), "{listed:?}");
        // At the limit is fine.
        let named = GOOD.replace("name = \"good\"", "name = \"big\"");
        let pad = aivyx_playbooks::MAX_FILE_BYTES - named.len() - 3;
        put(&lib, "big.toml", &format!("{named}# {}\n", "x".repeat(pad)));
        assert_eq!(lib.text("big").unwrap().len(), aivyx_playbooks::MAX_FILE_BYTES);
        lib.load("big").map(|_| ()).unwrap();
    }

    #[test]
    fn text_is_the_file_as_written() {
        let (_t, lib) = lib();
        put(&lib, "good.toml", GOOD);
        assert_eq!(lib.text("good").unwrap(), GOOD);
        assert!(lib.text("absent").is_err());
        assert!(lib.text("../evil").is_err());
    }

    #[test]
    fn save_draft_creates_the_directory() {
        let tmp = tempfile::tempdir().unwrap();
        let lib = PlaybookLibrary::open(&InstancePaths::with_home_or_default(tmp.path()));
        assert!(!lib.dir.exists());
        lib.save_draft("draft", TODO).unwrap();
        assert!(lib.dir.join("draft.toml").exists());
    }

    #[test]
    fn names_that_could_leave_the_directory_are_refused() {
        let (tmp, lib) = lib();
        for bad in ["../evil", "a/b", "/abs", "..", ".hidden", "UPPER", ""] {
            assert!(lib.load(bad).is_err(), "load {bad:?}");
            assert!(lib.save_draft(bad, TODO).is_err(), "save {bad:?}");
        }
        let outside = tmp.path().join("evil.toml");
        assert!(!outside.exists());
    }

    #[test]
    fn problems_combine_crate_validation_and_product_checks() {
        let (_t, lib) = lib();
        put(&lib, "good.toml", GOOD);
        let pb = lib.load("good").unwrap();
        assert!(lib.problems(&pb, &|_| true, &|_| true).is_empty());
        let p = lib.problems(&pb, &|_| false, &|_| true);
        assert!(matches!(p[0], Problem::UnknownTool { step: 1, .. }));
        let note = GOOD.replace("true\" }", "{{note:srv.key}}\" }");
        put(&lib, "good.toml", &note);
        let pb = lib.load("good").unwrap();
        let p = lib.problems(&pb, &|_| true, &|_| false);
        assert!(matches!(p[0], Problem::NoteNotVisible { .. }), "{p:?}");
    }
}
