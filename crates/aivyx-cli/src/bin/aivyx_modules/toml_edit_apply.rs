//! Phase 119 Task 3 — Atomic `aivyx-pa.toml` editing primitive for the
//! Phase 118 apply-side commands.
//!
//! Two operator-facing CLI commands need to mutate `aivyx-pa.toml`:
//!
//! - `aivyx-pa profile apply-hint <id>` (Task 4) — set or append a single
//!   `[profile]` field per an approved `ProfileFieldHint`.
//! - `aivyx-pa role import <id>` (Task 5) — add a new `[[role]]`
//!   entry per an approved `RoleDraft`.
//!
//! Both mutations share the same shape: parse the existing TOML with
//! `toml_edit` (comment-preserving), apply a single surgical change,
//! write the new document atomically.
//!
//! ## Why a dedicated module
//!
//! Phase 58's `aivyx-pa profile edit` (CLI editor flow in `profile.rs`)
//! already touches `aivyx-pa.toml` via `toml_edit`. Phase 119 introduces
//! programmatic apply paths that don't go through `$EDITOR`; sharing
//! the atomicity contract via this module avoids duplicating the
//! write-to-tmp + rename pattern in two CLI subcommands.
//!
//! ## Atomicity
//!
//! The file is written by `aivyx_config`'s shared writer: a temporary file,
//! then a rename, at `0600`.
//!
//! ## Pure transforms vs. I/O
//!
//! The pure-function transforms (`apply_profile_hint_to_doc` and
//! `apply_role_draft_to_doc`) take a `DocumentMut` and a payload and
//! return the mutated document. The I/O wrappers
//! (`apply_profile_hint_to_path`, `apply_role_draft_to_path`)
//! handle read + transform + atomic write.
//!
//! Tests exercise the pure transforms directly without touching the
//! filesystem; the e2e tests at Task 7 exercise the full I/O path.

use std::path::Path;

use aivyx_core::skill_proposer::{ProfileFieldHint, RoleDraft};

/// What the apply step actually wrote, returned to the caller so the
/// audit-event emission (Phase 119 Tasks 4-5) has the exact applied
/// value at hand.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedProfileHint {
    /// `ProfileField::label()` — matches the audit event's `field`.
    pub field: String,
    /// For scalar fields: the new value written. For list fields: the
    /// entry appended.
    pub applied_value: String,
}

/// Mirror of `AppliedProfileHint` for the second category.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedRoleDraft {
    pub role_name: String,
    pub parent: Option<String>,
}

/// Error shape for both apply paths. String-typed for CLI clarity;
/// the operator sees a one-line error.
#[derive(Debug, thiserror::Error)]
pub enum TomlApplyError {
    #[error("failed to read {path}: {reason}")]
    Read { path: String, reason: String },
    #[error("failed to parse {path} as TOML: {reason}")]
    Parse { path: String, reason: String },
    #[error("failed to write {path}: {reason}")]
    Write { path: String, reason: String },
    #[error("role `{name}` already exists in {path}; re-run with --force to overwrite")]
    RoleExists { name: String, path: String },
    #[error("can't add role `{name}` to {path}: {reason}")]
    Role { name: String, path: String, reason: String },
}

// ---------------------------------------------------------------------------
// ProfileHint apply path
// ---------------------------------------------------------------------------

/// Pure transform: apply a `ProfileFieldHint` to a parsed `DocumentMut`,
/// returning the description of what got written for downstream audit.
///
/// Scalar fields overwrite the existing scalar (the hint IS the
/// operator's decision; the routing forced Staged precisely so the
/// operator could review the overwrite explicitly).
///
/// List fields append the suggested value IF it isn't already present
/// (idempotent — re-applying the same hint is a no-op).
pub fn apply_profile_hint_to_doc(
    doc: &mut toml_edit::DocumentMut,
    hint: &ProfileFieldHint,
) -> AppliedProfileHint {
    // Ensure the [profile] table exists.
    if doc.get("profile").is_none_or(|p| !p.is_table_like()) {
        let table = toml_edit::Table::new();
        doc.insert("profile", toml_edit::Item::Table(table));
    }
    let profile_table = doc
        .get_mut("profile")
        .and_then(|item| item.as_table_like_mut())
        .expect("profile table just inserted");

    let key = hint.field.label();
    if hint.field.is_scalar() {
        profile_table.insert(key, toml_edit::value(hint.suggested_value.clone()));
    } else {
        // List field — append if absent.
        let array = match profile_table.get_mut(key) {
            Some(toml_edit::Item::Value(toml_edit::Value::Array(arr))) => arr,
            _ => {
                profile_table.insert(key, toml_edit::value(toml_edit::Array::new()));
                match profile_table.get_mut(key).unwrap() {
                    toml_edit::Item::Value(toml_edit::Value::Array(arr)) => arr,
                    _ => unreachable!("just inserted an Array"),
                }
            }
        };
        let already_present = array.iter().any(|v| {
            v.as_str()
                .map(|s| s == hint.suggested_value)
                .unwrap_or(false)
        });
        if !already_present {
            array.push(hint.suggested_value.clone());
        }
    }
    AppliedProfileHint {
        field: key.to_string(),
        applied_value: hint.suggested_value.clone(),
    }
}

/// I/O wrapper: read `path`, apply, write atomically. See
/// [`write_config`] for how it's written.
pub fn apply_profile_hint_to_path(
    path: &Path,
    hint: &ProfileFieldHint,
) -> Result<AppliedProfileHint, TomlApplyError> {
    let original = read_or_empty(path)?;
    let mut doc = parse_document(path, &original)?;
    let applied = apply_profile_hint_to_doc(&mut doc, hint);
    write_config(path, &doc.to_string())?;
    Ok(applied)
}

// ---------------------------------------------------------------------------
// RoleDraft apply path
// ---------------------------------------------------------------------------

/// Pure transform: add `role` to the document as a `[[role]]` entry.
///
/// A draft only says what to add to the role it builds on (`default` when it
/// names none), while a `[[role]]` entry's prompt and tool list stand on their
/// own. So the entry gets that role's prompt and tools with the additions.
///
/// Refuses to replace an existing role of that name unless `force` is set.
/// Nothing is changed when it returns an error.
pub fn apply_role_draft_to_doc(
    doc: &mut toml_edit::DocumentMut,
    role: &RoleDraft,
    force: bool,
    path_for_error: &str,
) -> Result<AppliedRoleDraft, TomlApplyError> {
    const DEFAULT: &str = aivyx_config::DEFAULT_ROLE_NAME;
    let refuse = |reason: String| TomlApplyError::Role {
        name: role.name.clone(),
        path: path_for_error.to_string(),
        reason,
    };
    let own_prompt = doc
        .get("agent")
        .and_then(|a| a.get("system_prompt"))
        .and_then(|p| p.as_str())
        .map(str::to_string);
    let mut roles = match doc.get("role") {
        Some(item) => item
            .as_array_of_tables()
            .cloned()
            .ok_or_else(|| refuse("its roles aren't written as [[role]] entries".into()))?,
        None => {
            // The first entry replaces the role PA runs with when there are
            // none, so that one has to be written down too.
            let mut table = toml_edit::Table::new();
            table.insert("name", toml_edit::value(DEFAULT));
            if let Some(prompt) = &own_prompt {
                table.insert("system_prompt", toml_edit::value(prompt));
            }
            toml_edit::ArrayOfTables::from_iter([table])
        }
    };
    let first = doc.get("role").is_none();
    let named = |name: &str| {
        roles.iter().position(|t| t.get("name").and_then(|n| n.as_str()) == Some(name))
    };

    let existing = named(&role.name);
    if existing.is_some() && !force {
        return Err(TomlApplyError::RoleExists {
            name: role.name.clone(),
            path: path_for_error.to_string(),
        });
    }
    let base_name = role.parent.as_deref().unwrap_or(DEFAULT);
    if base_name == role.name {
        return Err(refuse("it would build on itself".into()));
    }
    let base = named(base_name).and_then(|i| roles.get(i));
    if base.is_none() && role.parent.is_some() {
        return Err(refuse(format!("it builds on the role `{base_name}`, which isn't there")));
    }

    let mut table = toml_edit::Table::new();
    table.insert("name", toml_edit::value(&role.name));
    if let Some(parent) = &role.parent {
        table.insert("parent_role", toml_edit::value(parent));
    }
    let base_prompt = base
        .and_then(|t| t.get("system_prompt"))
        .and_then(|p| p.as_str())
        .unwrap_or(aivyx_config::DEFAULT_SYSTEM_PROMPT);
    let addendum = role.system_prompt_addendum.trim();
    let prompt = if addendum.is_empty() {
        base_prompt.to_string()
    } else {
        format!("{}\n\n{addendum}", base_prompt.trim_end())
    };
    table.insert("system_prompt", toml_edit::value(prompt));
    // A role without a list may use every tool: nothing to add to it.
    let base_tools = base.map(|t| t.get("tool_allowlist").and_then(|l| l.as_array()));
    let mut tools: Vec<&str> = Vec::new();
    if let Some(Some(list)) = base_tools {
        tools.extend(list.iter().filter_map(|v| v.as_str()));
    }
    if !matches!(base_tools, Some(None)) {
        for tool in &role.tool_allowlist_additions {
            if !tools.contains(&tool.as_str()) {
                tools.push(tool);
            }
        }
        table.insert("tool_allowlist", toml_edit::value(toml_edit::Array::from_iter(tools)));
    }

    match existing.and_then(|i| roles.get_mut(i)) {
        Some(old) => {
            // Keep its place in the file and the comment above it.
            *table.decor_mut() = old.decor().clone();
            if let Some(position) = old.position() {
                table.set_position(position);
            }
            *old = table;
        }
        None => roles.push(table),
    }
    doc.insert("role", toml_edit::Item::ArrayOfTables(roles));
    if first
        && own_prompt.is_some()
        && let Some(agent) = doc.get_mut("agent").and_then(|a| a.as_table_like_mut())
    {
        // It moved into the `default` role, where it still counts.
        agent.remove("system_prompt");
    }

    Ok(AppliedRoleDraft { role_name: role.name.clone(), parent: role.parent.clone() })
}

/// I/O wrapper for the RoleDraft apply path.
pub fn apply_role_draft_to_path(
    path: &Path,
    role: &RoleDraft,
    force: bool,
) -> Result<AppliedRoleDraft, TomlApplyError> {
    let original = read_or_empty(path)?;
    let mut doc = parse_document(path, &original)?;
    let path_str = path.display().to_string();
    let applied = apply_role_draft_to_doc(&mut doc, role, force, &path_str)?;
    write_config(path, &doc.to_string())?;
    Ok(applied)
}

// ---------------------------------------------------------------------------
// Shared helpers
// ---------------------------------------------------------------------------

fn read_or_empty(path: &Path) -> Result<String, TomlApplyError> {
    if !path.exists() {
        return Ok(String::new());
    }
    std::fs::read_to_string(path).map_err(|e| TomlApplyError::Read {
        path: path.display().to_string(),
        reason: e.to_string(),
    })
}

fn parse_document(path: &Path, text: &str) -> Result<toml_edit::DocumentMut, TomlApplyError> {
    text.parse::<toml_edit::DocumentMut>()
        .map_err(|e| TomlApplyError::Parse {
            path: path.display().to_string(),
            reason: aivyx_instance::toml_problem(text, e.message(), e.span()),
        })
}

/// The shared config writer: whole-file replacement at `0600`, following links.
fn write_config(path: &Path, contents: &str) -> Result<(), TomlApplyError> {
    aivyx_config::config_write::write_toml_0600(path, contents).map_err(|e| TomlApplyError::Write {
        path: path.display().to_string(),
        reason: e.to_string(),
    })
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use aivyx_core::skill_proposer::{ProfileField, ProfileFieldHint, RoleDraft};

    fn parse(text: &str) -> toml_edit::DocumentMut {
        text.parse().expect("test fixture parses")
    }

    // ----- ProfileHint apply (pure transform) -----

    #[test]
    fn profile_hint_scalar_sets_field_on_empty_document() {
        let mut doc = parse("");
        let hint = ProfileFieldHint {
            field: ProfileField::CommunicationStyle,
            suggested_value: "terse and bullet-formatted".into(),
            rationale: "...".into(),
        };
        let applied = apply_profile_hint_to_doc(&mut doc, &hint);
        assert_eq!(applied.field, "communication_style");
        assert_eq!(applied.applied_value, "terse and bullet-formatted");
        let out = doc.to_string();
        assert!(out.contains("[profile]"));
        assert!(out.contains("communication_style = \"terse and bullet-formatted\""));
    }

    #[test]
    fn profile_hint_scalar_overwrites_existing_value() {
        let mut doc = parse(
            "[profile]\n\
             communication_style = \"old verbose style\"\n",
        );
        let hint = ProfileFieldHint {
            field: ProfileField::CommunicationStyle,
            suggested_value: "terse".into(),
            rationale: "...".into(),
        };
        apply_profile_hint_to_doc(&mut doc, &hint);
        let out = doc.to_string();
        assert!(out.contains("communication_style = \"terse\""));
        assert!(!out.contains("old verbose style"));
    }

    #[test]
    fn profile_hint_list_appends_new_entry() {
        let mut doc = parse(
            "[profile]\n\
             behavioral_preferences = [\"cite sources\"]\n",
        );
        let hint = ProfileFieldHint {
            field: ProfileField::BehavioralPreferences,
            suggested_value: "use code blocks".into(),
            rationale: "...".into(),
        };
        apply_profile_hint_to_doc(&mut doc, &hint);
        let out = doc.to_string();
        assert!(out.contains("\"cite sources\""));
        assert!(out.contains("\"use code blocks\""));
    }

    #[test]
    fn profile_hint_list_apply_is_idempotent() {
        let mut doc = parse(
            "[profile]\n\
             behavioral_preferences = [\"cite sources\"]\n",
        );
        let hint = ProfileFieldHint {
            field: ProfileField::BehavioralPreferences,
            suggested_value: "cite sources".into(),
            rationale: "...".into(),
        };
        apply_profile_hint_to_doc(&mut doc, &hint);
        let out = doc.to_string();
        // The single existing entry remains; no duplicate.
        let occurrences = out.matches("\"cite sources\"").count();
        assert_eq!(occurrences, 1, "idempotent append left {out}");
    }

    #[test]
    fn profile_hint_creates_list_field_when_absent() {
        let mut doc = parse("[profile]\n");
        let hint = ProfileFieldHint {
            field: ProfileField::PrimaryUseCases,
            suggested_value: "oncall investigations".into(),
            rationale: "...".into(),
        };
        apply_profile_hint_to_doc(&mut doc, &hint);
        let out = doc.to_string();
        assert!(out.contains("primary_use_cases"));
        assert!(out.contains("\"oncall investigations\""));
    }

    #[test]
    fn profile_hint_preserves_other_sections_and_comments() {
        let mut doc = parse(
            "# Top-level comment.\n\
             \n\
             [profile]\n\
             # Operator-declared identity.\n\
             assistant_name = \"Aivyx PA\"\n\
             \n\
             [[role]]\n\
             name = \"coder\"\n\
             tool_allowlist = [\"fs.read\"]\n",
        );
        let hint = ProfileFieldHint {
            field: ProfileField::CommunicationStyle,
            suggested_value: "terse".into(),
            rationale: "...".into(),
        };
        apply_profile_hint_to_doc(&mut doc, &hint);
        let out = doc.to_string();
        // Top-level comment retained.
        assert!(out.contains("# Top-level comment."));
        // Profile comment retained.
        assert!(out.contains("# Operator-declared identity."));
        // Other section retained.
        assert!(out.contains("name = \"coder\""));
        assert!(out.contains("\"fs.read\""));
        // The scalar still set.
        assert!(out.contains("communication_style = \"terse\""));
    }

    /// `profile = { … }` is the same section written on one line.
    #[test]
    fn profile_hint_keeps_an_inline_profile() {
        let mut doc = parse("profile = { assistant_name = \"Iris\" }\n");
        let hint = ProfileFieldHint {
            field: ProfileField::CommunicationStyle,
            suggested_value: "terse".into(),
            rationale: "...".into(),
        };
        apply_profile_hint_to_doc(&mut doc, &hint);
        assert_eq!(doc["profile"]["assistant_name"].as_str(), Some("Iris"));
        assert_eq!(doc["profile"]["communication_style"].as_str(), Some("terse"));
    }

    // ----- RoleDraft apply -----

    fn draft(name: &str, parent: Option<&str>, tools: &[&str]) -> RoleDraft {
        RoleDraft {
            name: name.into(),
            parent: parent.map(Into::into),
            system_prompt_addendum: "Summarize the diff.".into(),
            tool_allowlist_additions: tools.iter().map(|t| t.to_string()).collect(),
            rationale: "...".into(),
        }
    }

    /// Import `role` into a config holding `before`, then load that config the
    /// way PA does.
    fn import(before: &str, role: &RoleDraft, force: bool) -> aivyx_config::AivyxConfig {
        let dir = tempdir("role-load");
        let path = dir.join("aivyx-pa.toml");
        std::fs::write(&path, before).unwrap();
        apply_role_draft_to_path(&path, role, force).expect("applies");
        let written = std::fs::read_to_string(&path).unwrap();
        let config = aivyx_config::AivyxConfig::load_from_env_and_toml(&aivyx_config::LoadOptions {
            toml_path: Some(path),
            require_api_key: false,
            require_telegram_token: false,
            require_discord_token: false,
            require_slack_tokens: false,
            role_override: None,
        })
        .unwrap_or_else(|e| panic!("PA must still start: {e}\n{written}"));
        std::fs::remove_dir_all(&dir).ok();
        config
    }

    fn tools_of(config: &aivyx_config::AivyxConfig, role: &str) -> Option<Vec<String>> {
        match &config.roles[role].tool_allowlist.value {
            aivyx_config::ToolAllowlist::AllowAll => None,
            aivyx_config::ToolAllowlist::Only(list) => Some(list.clone()),
        }
    }

    #[test]
    fn an_imported_role_is_one_pa_loads() {
        let config = import("", &draft("deploy", None, &["git.commit"]), false);
        assert!(config.roles.contains_key("deploy"), "{:?}", config.roles.keys());
        assert!(config.roles.contains_key("default"), "the role in use stays");
        // `default` may use every tool, so there's nothing to add to it.
        assert_eq!(tools_of(&config, "deploy"), None);
    }

    #[test]
    fn the_first_imported_role_keeps_your_own_system_prompt() {
        let config = import(
            "[agent]\nsystem_prompt = \"You are Iris.\"\n",
            &draft("deploy", None, &[]),
            false,
        );
        assert_eq!(config.roles["default"].system_prompt.value, "You are Iris.");
        assert_eq!(
            config.roles["deploy"].system_prompt.value,
            "You are Iris.\n\nSummarize the diff."
        );
    }

    #[test]
    fn an_imported_role_adds_to_the_role_it_builds_on() {
        let config = import(
            "[[role]]\nname = \"default\"\n\n[[role]]\nname = \"research\"\n\
             system_prompt = \"Find sources.\"\ntool_allowlist = [\"web.fetch\"]\n",
            &draft("deploy", Some("research"), &["git.commit", "web.fetch"]),
            false,
        );
        let role = &config.roles["deploy"];
        assert_eq!(role.parent_role.value.as_deref(), Some("research"));
        assert_eq!(role.system_prompt.value, "Find sources.\n\nSummarize the diff.");
        assert_eq!(
            tools_of(&config, "deploy"),
            Some(vec!["web.fetch".to_string(), "git.commit".to_string()])
        );
    }

    #[test]
    fn role_draft_with_an_unknown_parent_is_refused() {
        let mut doc = parse("");
        let before = doc.to_string();
        let err =
            apply_role_draft_to_doc(&mut doc, &draft("deploy", Some("gone"), &[]), false, "x.toml")
                .unwrap_err();
        assert!(err.to_string().contains("`gone`"), "{err}");
        assert_eq!(doc.to_string(), before);
    }

    const EXISTING: &str = "# mine\n[[role]]\nname = \"default\"\n\n[[role]]\n\
         name = \"deploy\"\ntool_allowlist = [\"git.status\"]\n";

    #[test]
    fn role_draft_refuses_to_overwrite_existing_role_without_force() {
        let mut doc = parse(EXISTING);
        let err = apply_role_draft_to_doc(&mut doc, &draft("deploy", None, &[]), false, "x.toml")
            .unwrap_err();
        assert!(matches!(err, TomlApplyError::RoleExists { .. }), "{err:?}");
        assert_eq!(doc.to_string(), EXISTING);
    }

    #[test]
    fn role_draft_overwrites_existing_role_with_force() {
        let mut doc = parse(EXISTING);
        apply_role_draft_to_doc(&mut doc, &draft("deploy", None, &[]), true, "x.toml").unwrap();
        let out = doc.to_string();
        assert!(!out.contains("git.status"), "{out}");
        assert_eq!(out.matches("name = \"deploy\"").count(), 1);
        assert!(out.starts_with("# mine\n"), "{out}");
    }

    // ----- Atomic I/O wrapper -----

    fn tempdir(name: &str) -> std::path::PathBuf {
        let p =
            std::env::temp_dir().join(format!("aivyx-phase119-{name}-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&p).unwrap();
        p
    }

    #[test]
    fn apply_profile_hint_to_path_creates_file_when_absent() {
        let dir = tempdir("create");
        let path = dir.join("aivyx-pa.toml");
        assert!(!path.exists());
        let hint = ProfileFieldHint {
            field: ProfileField::CommunicationStyle,
            suggested_value: "terse".into(),
            rationale: "...".into(),
        };
        let applied = apply_profile_hint_to_path(&path, &hint).expect("applies");
        assert_eq!(applied.field, "communication_style");
        let contents = std::fs::read_to_string(&path).unwrap();
        assert!(contents.contains("communication_style = \"terse\""));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn apply_profile_hint_to_path_is_atomic_via_rename() {
        // The tmp-file + rename pattern leaves no debris behind
        // after a successful apply. Concretely: walk the parent
        // directory after the apply and assert only `aivyx-pa.toml`
        // exists (no temporary file left).
        let dir = tempdir("atomic");
        let path = dir.join("aivyx-pa.toml");
        std::fs::write(&path, "[profile]\n").unwrap();
        let hint = ProfileFieldHint {
            field: ProfileField::AssistantName,
            suggested_value: "Aivyx PA".into(),
            rationale: "...".into(),
        };
        apply_profile_hint_to_path(&path, &hint).expect("applies");
        let entries: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(entries, vec!["aivyx-pa.toml".to_string()]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn apply_profile_hint_to_path_sets_0600_permissions() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempdir("perms");
        let path = dir.join("aivyx-pa.toml");
        let hint = ProfileFieldHint {
            field: ProfileField::AssistantName,
            suggested_value: "Aivyx PA".into(),
            rationale: "...".into(),
        };
        apply_profile_hint_to_path(&path, &hint).expect("applies");
        let meta = std::fs::metadata(&path).unwrap();
        let mode = meta.permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "atomic write must preserve 0600 perms");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn apply_role_draft_to_path_refuses_overwrite_without_force() {
        let dir = tempdir("role-refuse");
        let path = dir.join("aivyx-pa.toml");
        std::fs::write(
            &path,
            "[[role]]\nname = \"research-deploy\"\ntool_allowlist = [\"git.status\"]\n",
        )
        .unwrap();
        let role = RoleDraft {
            name: "research-deploy".into(),
            parent: None,
            system_prompt_addendum: "...".into(),
            tool_allowlist_additions: vec![],
            rationale: "...".into(),
        };
        let err = apply_role_draft_to_path(&path, &role, false).unwrap_err();
        assert!(matches!(err, TomlApplyError::RoleExists { .. }));
        // The original file is untouched.
        let contents = std::fs::read_to_string(&path).unwrap();
        assert!(contents.contains("\"git.status\""));
        std::fs::remove_dir_all(&dir).ok();
    }
}
