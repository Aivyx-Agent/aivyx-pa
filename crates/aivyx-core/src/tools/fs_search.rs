//! `fs.search`: find files by name and lines by text under the fs root.

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use async_trait::async_trait;
use serde_json::{Value, json};

use aivyx_capability::Scope;

use super::fs::{
    FsReadTool, lexical_resolve, open_regular_file, read_deny_scope, secret_path_target,
};
use crate::sensitive_paths::SensitivePolicy;
use crate::{AivyxError, CancellationToken, Tool, ToolContext, ToolId, ToolOutcome, Verification};

/// The most hits one call returns.
const MAX_HITS: usize = 100;
/// The most characters shown of a line.
const LINE_CHARS: usize = 300;
/// Bigger files aren't searched for text.
const MAX_FILE_BYTES: u64 = 16 * 1024 * 1024;
/// How many files and folders one call looks at, and for how long.
const MAX_ENTRIES: usize = 200_000;
const MAX_TIME: Duration = Duration::from_secs(20);

/// Searches what `fs.read` may read, behind the same guards.
#[derive(Debug)]
pub struct FsSearchTool {
    id: ToolId,
    root: Arc<Path>,
    schema: Value,
    sensitive: Arc<SensitivePolicy>,
}

impl FsSearchTool {
    /// With the root and the guards of `read`.
    pub fn beside(read: &FsReadTool) -> Self {
        FsSearchTool {
            id: ToolId::new(),
            root: Arc::clone(&read.sandbox_root),
            sensitive: Arc::clone(&read.sensitive),
            schema: json!({
                "type": "object",
                "properties": {
                    "text": {
                        "type": "string",
                        "description": "Text to find inside files, on one line; upper and \
                                       lower case are the same. Leave it out to find files \
                                       by `name` only."
                    },
                    "name": {
                        "type": "string",
                        "description": "Only files whose name matches, e.g. `*.md`. With a \
                                       `/` it is matched against the path under `path`, \
                                       e.g. `notes/**/*.md`."
                    },
                    "path": {
                        "type": "string",
                        "description": "Folder (or one file) to search. Default: the sandbox root."
                    },
                    "hidden": {
                        "type": "boolean",
                        "description": "Also search files and folders whose name starts with a dot."
                    }
                }
            }),
        }
    }
}

struct Search {
    root: Arc<Path>,
    sensitive: Arc<SensitivePolicy>,
    start: PathBuf,
    text: Option<String>,
    name: Option<(globset::GlobMatcher, bool)>,
    hidden: bool,
    cancel: CancellationToken,
}

#[derive(Default)]
struct Found {
    hits: Vec<Value>,
    more: bool,
    files: usize,
    too_big: usize,
    unreadable: usize,
    protected: usize,
}

impl Search {
    fn run(&self) -> Found {
        let mut found = Found::default();
        let began = Instant::now();
        let mut looked = 0;
        // Folders are read when their turn comes; the names in one are sorted.
        let mut waiting = vec![self.start.clone()];
        while let Some(path) = waiting.pop() {
            looked += 1;
            if looked > MAX_ENTRIES || began.elapsed() > MAX_TIME || self.cancel.is_cancelled() {
                found.more = true;
                break;
            }
            // Links aren't followed: what they point at is found where it is,
            // or is outside.
            let Ok(kind) = std::fs::symlink_metadata(&path) else {
                found.unreadable += 1;
                continue;
            };
            if self.sensitive.classify(&path).is_some() {
                found.protected += 1;
                continue;
            }
            if kind.is_dir() {
                let Ok(entries) = std::fs::read_dir(&path) else {
                    found.unreadable += 1;
                    continue;
                };
                let mut inside: Vec<PathBuf> = entries
                    .flatten()
                    .filter(|e| self.hidden || !e.file_name().as_encoded_bytes().starts_with(b"."))
                    .map(|e| e.path())
                    .collect();
                inside.sort_by(|a, b| b.cmp(a));
                waiting.append(&mut inside);
            } else if kind.is_file() && self.name_fits(&path) {
                found.files += 1;
                self.look_into(&path, kind.len(), &mut found);
                if found.more {
                    break;
                }
            }
        }
        found
    }

    fn name_fits(&self, path: &Path) -> bool {
        let Some((glob, whole)) = &self.name else {
            return true;
        };
        if *whole {
            glob.is_match(path.strip_prefix(&self.start).unwrap_or(path))
        } else {
            path.file_name().is_some_and(|n| glob.is_match(n))
        }
    }

    fn look_into(&self, path: &Path, size: u64, found: &mut Found) {
        let shown = path.strip_prefix(&self.root).unwrap_or(path).display().to_string();
        let Some(text) = &self.text else {
            found.add(json!({ "path": shown, "size": size }));
            return;
        };
        if size > MAX_FILE_BYTES {
            found.too_big += 1;
            return;
        }
        let Ok(file) = open_regular_file(path) else {
            found.unreadable += 1;
            return;
        };
        let mut lines = BufReader::new(std::io::Read::take(file, MAX_FILE_BYTES));
        let (mut offset, mut line) = (0, Vec::new());
        for n in 1.. {
            line.clear();
            match lines.read_until(b'\n', &mut line) {
                Ok(0) => return,
                Ok(_) => {}
                Err(_) => {
                    found.unreadable += 1;
                    return;
                }
            }
            // Not a text file.
            if line.contains(&0) {
                return;
            }
            let said = String::from_utf8_lossy(&line);
            if said.to_lowercase().contains(text) {
                let hit = json!({
                    "path": shown, "line": n, "offset": offset, "text": excerpt(&said, text),
                });
                found.add(hit);
                if found.more {
                    return;
                }
            }
            offset += line.len();
        }
    }
}

impl Found {
    fn add(&mut self, hit: Value) {
        if self.hits.len() >= MAX_HITS {
            self.more = true;
        } else {
            self.hits.push(hit);
        }
    }
}

/// The part of a long line that has the text in it.
fn excerpt(line: &str, text: &str) -> String {
    let line = line.trim();
    if line.chars().count() <= LINE_CHARS {
        return line.to_string();
    }
    let lower = line.to_lowercase();
    let at = lower.find(text).map_or(0, |i| lower[..i].chars().count());
    let part: String = line
        .chars()
        .skip(at.saturating_sub(LINE_CHARS / 3))
        .take(LINE_CHARS)
        .collect();
    format!("…{part}…")
}

#[async_trait]
impl Tool for FsSearchTool {
    fn id(&self) -> ToolId {
        self.id
    }

    fn name(&self) -> &str {
        "fs.search"
    }

    fn description(&self) -> &str {
        "Find files under the agent's sandbox root by name, by the text in them, or both. \
         Returns up to 100 hits: the path, and for text also the line, its number and the \
         `offset` at which `fs.read` can start. Protected files are left out, hidden ones \
         too unless `hidden` is true."
    }

    fn input_schema(&self) -> &Value {
        &self.schema
    }

    fn output_is_untrusted(&self) -> bool {
        true
    }

    fn secret_target(&self, input: &Value) -> Option<aivyx_secrets::SecretTarget> {
        secret_path_target(&self.root, input)
    }

    /// Reading everything below the folder: a grant for a part of it isn't
    /// enough.
    fn required_scope(&self, input: &Value) -> Scope {
        let path = match input.get("path") {
            None | Some(Value::Null) => ".",
            Some(p) => match p.as_str() {
                Some(p) => p,
                None => return read_deny_scope(),
            },
        };
        lexical_resolve(&self.root, Path::new(path))
            .and_then(|abs| Scope::parse(&format!("fs.read:{}", below(&abs))))
            .unwrap_or_else(read_deny_scope)
    }

    async fn execute(&self, input: Value, ctx: &ToolContext<'_>) -> ToolOutcome {
        let fail = |detail: String| {
            ToolOutcome::Failed(AivyxError::Tool {
                tool: self.id,
                detail,
            })
        };
        let field = |key: &str| {
            let value = input.get(key).and_then(Value::as_str);
            value.filter(|v| !v.trim().is_empty())
        };
        let (text, name) = (field("text"), field("name"));
        if text.is_none() && name.is_none() {
            return fail("say what to find: `text`, `name` or both".into());
        }
        if text.is_some_and(|t| t.contains('\n')) {
            return fail("`text` must be on one line".into());
        }
        let glob = match name.map(|n| {
            globset::GlobBuilder::new(n)
                .case_insensitive(true)
                .literal_separator(true)
                .build()
        }) {
            None => None,
            Some(Ok(g)) => Some((g.compile_matcher(), name.is_some_and(|n| n.contains('/')))),
            Some(Err(e)) => return fail(format!("`name` is not a valid pattern: {e}")),
        };
        let path = field("path").unwrap_or(".");
        let Some(lexical) = lexical_resolve(&self.root, Path::new(path)) else {
            return fail(format!("path {path:?} is outside the sandbox root"));
        };
        let start = match std::fs::canonicalize(&lexical) {
            Ok(p) if p.starts_with(&*self.root) => p,
            Ok(p) => return fail(format!("path {p:?} escapes the sandbox root")),
            Err(e) => return fail(format!("cannot search {path:?}: {e}")),
        };
        if let Some(reason) = self.sensitive.classify(&start) {
            crate::sensitive_paths::refused_read(&start, self.name());
            return fail(format!("refusing to search {} — {reason}.", start.display()));
        }
        let search = Search {
            root: Arc::clone(&self.root),
            sensitive: Arc::clone(&self.sensitive),
            start,
            text: text.map(str::to_lowercase),
            name: glob,
            hidden: input.get("hidden").and_then(Value::as_bool) == Some(true),
            cancel: ctx.cancellation.clone(),
        };
        let Ok(found) = tokio::task::spawn_blocking(move || search.run()).await else {
            return fail("the search stopped unexpectedly".into());
        };
        let mut output = json!({
            "hits": found.hits,
            "files_searched": found.files,
            "more": found.more,
        });
        for (key, n) in [
            ("skipped_too_big", found.too_big),
            ("skipped_unreadable", found.unreadable),
            ("skipped_protected", found.protected),
        ] {
            if n > 0 {
                output[key] = json!(n);
            }
        }
        if found.more {
            output["note"] = json!("Not everything was searched or shown: narrow `path` or `name`.");
        }
        ToolOutcome::Completed {
            output,
            verified: Verification::NotApplicable,
        }
    }
}

/// `dir` and everything in it, as a grant names it.
pub(super) fn below(dir: &Path) -> String {
    match dir.display().to_string().as_str() {
        "/" => "/**".into(),
        d => format!("{d}/**"),
    }
}
