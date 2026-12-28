//! `fs.edit` replaces a piece of text in a file; `fs.move` moves or renames.
//! Both write where `fs.write` may, behind the same guards.

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use async_trait::async_trait;
use serde_json::{Value, json};

use aivyx_capability::Scope;

use super::fs::{
    FsWriteTool, GIT_METADATA_WRITE_BLOCKED, confirmed_schema_property, is_confirmed,
    lexical_resolve, open_regular_file, place, secret_path_target, touches_git_metadata,
    write_deny_scope,
};
use super::fs_search::below;
use crate::{AivyxError, Tool, ToolContext, ToolId, ToolOutcome, Verification};

/// The biggest file `fs.edit` changes.
const MAX_EDIT_BYTES: u64 = 4 * 1024 * 1024;
/// The most files and folders inside a folder that `fs.move` moves: each is
/// checked against the protected places.
const MAX_MOVE_ENTRIES: usize = 20_000;

fn fail(tool: ToolId, detail: impl Into<String>) -> ToolOutcome {
    ToolOutcome::Failed(AivyxError::Tool {
        tool,
        detail: detail.into(),
    })
}

/// Why nothing may be written at `path`, reported as a refusal.
fn protected(write: &FsWriteTool, path: &Path, name: &str) -> Option<String> {
    let reason = if touches_git_metadata(path) {
        GIT_METADATA_WRITE_BLOCKED.to_string()
    } else {
        let reason = write.sensitive.classify_file_write(path)?;
        format!(
            "refusing to change {} — {reason}. Add it to `[access] allow_sensitive_paths` if \
             you intend the agent to change it.",
            path.display()
        )
    };
    crate::sensitive_paths::refused_write(path, name);
    Some(reason)
}

/// Replaces one piece of text in a file and leaves the rest as it is.
#[derive(Debug)]
pub struct FsEditTool {
    id: ToolId,
    write: Arc<FsWriteTool>,
    schema: Value,
}

impl FsEditTool {
    /// Writes with `write`: its root, its guards and its confirm-first rule.
    pub fn beside(write: &Arc<FsWriteTool>) -> Self {
        FsEditTool {
            id: ToolId::new(),
            write: Arc::clone(write),
            schema: json!({
                "type": "object",
                "properties": {
                    "path": {
                        "type": "string",
                        "description": "The file to change, relative to the sandbox root or \
                                       absolute under it."
                    },
                    "old_text": {
                        "type": "string",
                        "description": "The exact text to replace, with its spaces and line \
                                       breaks. It must be in the file once; add lines \
                                       around it if it is there more often."
                    },
                    "new_text": {
                        "type": "string",
                        "description": "The text to put there. Empty removes the old text."
                    },
                    "all": {
                        "type": "boolean",
                        "description": "Replace the old text everywhere in the file."
                    },
                    "confirmed": confirmed_schema_property()
                },
                "required": ["path", "old_text", "new_text"]
            }),
        }
    }
}

#[async_trait]
impl Tool for FsEditTool {
    fn id(&self) -> ToolId {
        self.id
    }

    fn name(&self) -> &str {
        "fs.edit"
    }

    fn description(&self) -> &str {
        "Change part of a text file — the operator's files, under your fs root — by \
         replacing `old_text` with `new_text`. The rest of the file stays as it is, so \
         prefer this to `fs.write` for a small change. Read the file first: `old_text` \
         must match exactly. Files up to 4 MiB."
    }

    fn input_schema(&self) -> &Value {
        &self.schema
    }

    fn mutates_fs_root(&self) -> bool {
        true
    }

    fn secret_target(&self, input: &Value) -> Option<aivyx_secrets::SecretTarget> {
        secret_path_target(&self.write.sandbox_root, input)
    }

    fn required_scope(&self, input: &Value) -> Scope {
        self.write.required_scope(input)
    }

    async fn execute(&self, input: Value, ctx: &ToolContext<'_>) -> ToolOutcome {
        let field = |key: &str| input.get(key).and_then(Value::as_str);
        let (Some(path), Some(old), Some(new)) =
            (field("path"), field("old_text"), field("new_text"))
        else {
            return fail(self.id, "`path`, `old_text` and `new_text` must be strings");
        };
        if old.is_empty() {
            return fail(self.id, "`old_text` is empty: use `fs.write` to write a whole file");
        }
        if old == new {
            return fail(self.id, "`old_text` and `new_text` are the same");
        }
        let root = &self.write.sandbox_root;
        let Some(lexical) = lexical_resolve(root, Path::new(path)) else {
            return fail(self.id, format!("path {path:?} is outside the sandbox root"));
        };
        let file = place(&lexical);
        if !file.starts_with(root) {
            return fail(self.id, format!("path {path:?} escapes the sandbox root"));
        }
        if let Some(why) = protected(&self.write, &file, self.name()) {
            return fail(self.id, why);
        }
        // Writing would replace the link and leave the file it names as it was.
        if file.is_symlink() {
            return fail(self.id, format!("{path:?} is a link: edit the file it points at"));
        }
        let mut bytes = Vec::new();
        let read = open_regular_file(&file)
            .and_then(|f| f.take(MAX_EDIT_BYTES + 1).read_to_end(&mut bytes));
        if let Err(e) = read {
            return fail(self.id, format!("cannot read {path:?}: {e}"));
        }
        if bytes.len() as u64 > MAX_EDIT_BYTES {
            return fail(self.id, format!("{path:?} is bigger than 4 MiB"));
        }
        let Ok(text) = String::from_utf8(bytes) else {
            return fail(self.id, format!("{path:?} isn't UTF-8 text"));
        };
        // The model sees the line breaks of a Windows file as plain ones.
        let windows = |t: &str| t.replace("\r\n", "\n").replace('\n', "\r\n");
        let (mut old, mut new) = (old.to_string(), new.to_string());
        if !text.contains(&old) && text.contains("\r\n") {
            (old, new) = (windows(&old), windows(&new));
        }
        let times = text.matches(&old).count();
        let all = input.get("all").and_then(Value::as_bool) == Some(true);
        if times == 0 {
            return fail(
                self.id,
                format!("`old_text` isn't in {path:?}: read the file again and copy the text exactly"),
            );
        }
        if times > 1 && !all {
            return fail(
                self.id,
                format!(
                    "`old_text` is in {path:?} {times} times: add lines around it, or set `all`"
                ),
            );
        }
        let changed = text.replace(&old, &new);
        if changed.len() as u64 > MAX_EDIT_BYTES {
            return fail(self.id, format!("{path:?} would be bigger than 4 MiB"));
        }
        let outcome = self.write.put(
            self.id,
            self.name(),
            path,
            changed.as_bytes(),
            is_confirmed(&input),
            ctx.turn_id,
        );
        match outcome {
            ToolOutcome::Completed {
                mut output,
                verified,
            } => {
                output["replaced"] = json!(times);
                ToolOutcome::Completed { output, verified }
            }
            other => other,
        }
    }
}

/// Moves or renames a file or folder. Never replaces anything.
#[derive(Debug)]
pub struct FsMoveTool {
    id: ToolId,
    write: Arc<FsWriteTool>,
    schema: Value,
}

impl FsMoveTool {
    /// Moves within the root of `write`, behind its guards.
    pub fn beside(write: &Arc<FsWriteTool>) -> Self {
        FsMoveTool {
            id: ToolId::new(),
            write: Arc::clone(write),
            schema: json!({
                "type": "object",
                "properties": {
                    "from": {
                        "type": "string",
                        "description": "The file or folder to move, relative to the sandbox \
                                       root or absolute under it."
                    },
                    "to": {
                        "type": "string",
                        "description": "Its new path, with the new name. Nothing may be \
                                       there yet; missing folders are created."
                    }
                },
                "required": ["from", "to"]
            }),
        }
    }

    fn ends(&self, input: &Value) -> Option<(PathBuf, PathBuf)> {
        let end = |key: &str| {
            let path = input.get(key)?.as_str()?;
            lexical_resolve(&self.write.sandbox_root, Path::new(path))
        };
        Some((end("from")?, end("to")?))
    }
}

/// The deepest folder that holds both.
fn common(a: &Path, b: &Path) -> PathBuf {
    let holds = |dir: &&Path| b.parent().is_some_and(|b| b.starts_with(dir));
    let mut dirs = a.ancestors().skip(1);
    dirs.find(holds).unwrap_or(Path::new("/")).to_path_buf()
}

#[async_trait]
impl Tool for FsMoveTool {
    fn id(&self) -> ToolId {
        self.id
    }

    fn name(&self) -> &str {
        "fs.move"
    }

    fn description(&self) -> &str {
        "Move or rename a file or folder — the operator's files, under your fs root. \
         `to` is the full new path including the name. It never replaces anything: if \
         something is at `to` already, the call fails and nothing changes."
    }

    fn input_schema(&self) -> &Value {
        &self.schema
    }

    fn mutates_fs_root(&self) -> bool {
        true
    }

    /// Writing in the folder that holds both ends, so that one scope covers
    /// the two.
    fn required_scope(&self, input: &Value) -> Scope {
        self.ends(input)
            .and_then(|(from, to)| {
                Scope::parse(&format!("fs.write:{}", below(&common(&from, &to))))
            })
            .unwrap_or_else(write_deny_scope)
    }

    async fn execute(&self, input: Value, _ctx: &ToolContext<'_>) -> ToolOutcome {
        let Some((from, to)) = self.ends(&input) else {
            return fail(self.id, "`from` and `to` must be paths under the sandbox root");
        };
        let root = &self.write.sandbox_root;
        if from == **root || to == **root {
            return fail(self.id, "the sandbox root itself can't be moved or replaced");
        }
        let (from, to) = (place(&from), place(&to));
        for end in [&from, &to] {
            if !end.starts_with(root) {
                return fail(self.id, format!("{end:?} escapes the sandbox root"));
            }
            if let Some(why) = protected(&self.write, end, self.name()) {
                return fail(self.id, why);
            }
        }
        let kind = match std::fs::symlink_metadata(&from) {
            Ok(m) => m,
            Err(e) => return fail(self.id, format!("cannot move {from:?}: {e}")),
        };
        if to.starts_with(&from) && to != from {
            return fail(self.id, "a folder can't be moved into itself");
        }
        if std::fs::symlink_metadata(&to).is_ok() {
            return fail(self.id, format!("something is at {to:?} already; nothing was moved"));
        }
        // A protected place inside the folder, now or once it is moved.
        if kind.is_dir() {
            let mut waiting = vec![from.clone()];
            let mut seen = 0;
            while let Some(dir) = waiting.pop() {
                let entries = match std::fs::read_dir(&dir) {
                    Ok(e) => e,
                    Err(e) => return fail(self.id, format!("cannot look into {dir:?}: {e}")),
                };
                for entry in entries.flatten() {
                    seen += 1;
                    if seen > MAX_MOVE_ENTRIES {
                        return fail(
                            self.id,
                            format!("{from:?} holds more than {MAX_MOVE_ENTRIES} files: ask the operator to move it"),
                        );
                    }
                    let path = entry.path();
                    let after = to.join(path.strip_prefix(&from).unwrap_or(&path));
                    for p in [&path, &after] {
                        if let Some(why) = self.write.sensitive.classify_file_write(p) {
                            crate::sensitive_paths::refused_write(p, self.name());
                            return fail(
                                self.id,
                                format!("refusing to move {} — {why}.", p.display()),
                            );
                        }
                    }
                    if entry.file_type().is_ok_and(|t| t.is_dir()) {
                        waiting.push(path);
                    }
                }
            }
        }
        if let Some(parent) = to.parent()
            && let Err(e) = std::fs::create_dir_all(parent)
        {
            return fail(self.id, format!("cannot create {parent:?}: {e}"));
        }
        if let Err(e) = std::fs::rename(&from, &to) {
            let why = if e.kind() == std::io::ErrorKind::CrossesDevices {
                "it is on another disk; copy it with `fs.read` and `fs.write` instead".into()
            } else {
                e.to_string()
            };
            return fail(self.id, format!("cannot move {from:?} to {to:?}: {why}"));
        }
        if let Ok(mut created) = self.write.created_this_turn.lock() {
            created.moved(&from, &to);
        }
        let there = std::fs::symlink_metadata(&to).is_ok();
        let gone = std::fs::symlink_metadata(&from).is_err();
        ToolOutcome::Completed {
            output: json!({
                "from": from.display().to_string(),
                "to": to.display().to_string(),
            }),
            verified: if there && gone {
                Verification::Verified
            } else {
                Verification::Unverified
            },
        }
    }
}
