//! The vault tools against a real folder.

use std::path::Path;
use std::sync::Arc;

use aivyx_obsidian::tools::*;
use aivyx_obsidian::{VaultClient, VaultConfig};
use aivyx_tool::test_support::{call_err, call_ok};
use serde_json::{json, Value};

struct Vault {
    dir: tempfile::TempDir,
    client: Arc<VaultClient>,
}

fn vault(files: &[(&str, &str)]) -> Vault {
    let dir = tempfile::tempdir().unwrap();
    for (path, text) in files {
        let path = dir.path().join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    let client =
        Arc::new(VaultClient::new(VaultConfig { vault_path: dir.path().to_path_buf() }).unwrap());
    Vault { dir, client }
}

impl Vault {
    fn path(&self) -> &Path {
        self.dir.path()
    }
    fn read(&self, path: &str) -> String {
        std::fs::read_to_string(self.path().join(path)).unwrap()
    }
    async fn search(&self, input: Value) -> Value {
        call_ok(&ObsidianSearch::new(self.client.clone()), input).await
    }
    async fn paths(&self, input: Value) -> Vec<String> {
        paths(&self.search(input).await["matches"])
    }
}

fn paths(list: &Value) -> Vec<String> {
    list.as_array().unwrap().iter().map(|m| m["path"].as_str().unwrap().to_string()).collect()
}

#[tokio::test]
async fn obsidians_own_settings_and_other_files_are_out_of_reach() {
    let v = vault(&[
        (".obsidian/plugins/x/main.js", "original"),
        (".obsidian/notes.md", "original"),
        ("photo.png", "original"),
    ]);
    for path in [".obsidian/plugins/x/main.js", ".obsidian/notes.md", "photo.png"] {
        let input = json!({"path": path, "mode": "replace", "content": "changed"});
        call_err(&ObsidianUpdateNote::new(v.client.clone()), input).await;
        call_err(&ObsidianDeleteNote::new(v.client.clone()), json!({"path": path})).await;
        call_err(&ObsidianGetNote::new(v.client.clone()), json!({"path": path})).await;
        assert_eq!(v.read(path), "original");
    }
    let new = json!({"path": ".obsidian/new.md", "content": "x"});
    call_err(&ObsidianCreateNote::new(v.client.clone()), new).await;
    call_err(&ObsidianListFolder::new(v.client.clone()), json!({"folder": ".obsidian"})).await;
}

#[cfg(unix)]
#[tokio::test]
async fn links_do_not_lead_out_of_the_vault() {
    let outside = tempfile::tempdir().unwrap();
    std::fs::write(outside.path().join("private.md"), "the secret word").unwrap();
    let v = vault(&[("in.md", "the other word")]);
    let link = |to: &Path, name: &str| std::os::unix::fs::symlink(to, v.path().join(name)).unwrap();
    link(outside.path(), "out");
    link(&outside.path().join("private.md"), "leak.md");
    link(&outside.path().join("later.md"), "dangling.md");

    assert_eq!(v.paths(json!({"q": "word"})).await, ["in.md"]);
    let create = ObsidianCreateNote::new(v.client.clone());
    for path in ["out/new/deep.md", "dangling.md"] {
        call_err(&create, json!({"path": path, "content": "x", "create_parents": true})).await;
    }
    let left: Vec<_> = std::fs::read_dir(outside.path()).unwrap().collect();
    assert_eq!(left.len(), 1, "{left:?}");
}

#[cfg(unix)]
#[tokio::test]
async fn a_link_to_a_note_in_the_vault_is_searched() {
    let v = vault(&[("real.md", "word")]);
    std::os::unix::fs::symlink(v.path().join("real.md"), v.path().join("alias.md")).unwrap();
    assert_eq!(v.paths(json!({"q": "word"})).await, ["alias.md", "real.md"]);
}

#[tokio::test]
async fn appended_text_starts_on_its_own_line() {
    let v = vault(&[("a.md", "- one"), ("b.md", "- one\n"), ("c.md", "- one\r\n- two"), ("d.md", "")]);
    let update = ObsidianUpdateNote::new(v.client.clone());
    for path in ["a.md", "b.md", "c.md", "d.md"] {
        call_ok(&update, json!({"path": path, "mode": "append", "content": "- new"})).await;
    }
    assert_eq!(v.read("a.md"), "- one\n- new");
    assert_eq!(v.read("b.md"), "- one\n- new");
    assert_eq!(v.read("c.md"), "- one\r\n- two\r\n- new");
    assert_eq!(v.read("d.md"), "- new");
}

#[cfg(unix)]
#[tokio::test]
async fn a_replaced_note_is_swapped_in_whole_and_keeps_its_permissions() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let v = vault(&[("a.md", "old")]);
    let path = v.path().join("a.md");
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o640)).unwrap();
    let before = std::fs::metadata(&path).unwrap().ino();
    let input = json!({"path": "a.md", "mode": "replace", "content": "new"});
    call_ok(&ObsidianUpdateNote::new(v.client.clone()), input).await;
    let after = std::fs::metadata(&path).unwrap();
    assert_eq!(v.read("a.md"), "new");
    assert_ne!(after.ino(), before, "written in place: a crash halfway would lose the note");
    assert_eq!(after.permissions().mode() & 0o777, 0o640);
    assert_eq!(std::fs::read_dir(v.path()).unwrap().count(), 1, "nothing left behind");
}

#[tokio::test]
async fn a_missing_folder_says_how_to_create_it() {
    let v = vault(&[]);
    let input = json!({"path": "new/a.md", "content": "x"});
    let e = call_err(&ObsidianCreateNote::new(v.client.clone()), input).await;
    assert!(e.contains("create_parents"), "{e}");
}

#[tokio::test]
async fn line_numbers_are_the_files_own() {
    let v = vault(&[("a.md", "---\ntitle: x\n---\n\nfirst\nthe word\n")]);
    let out = v.search(json!({"q": "word"})).await;
    assert_eq!(out["matches"][0]["line_number"], 6);
}

#[tokio::test]
async fn a_note_is_found_by_its_name() {
    let v = vault(&[("work/Budget 2026.md", "numbers"), ("other.md", "text")]);
    assert_eq!(v.paths(json!({"q": "budget"})).await, ["work/Budget 2026.md"]);
}

#[tokio::test]
async fn tags_are_matched_the_way_obsidian_does() {
    let v = vault(&[
        ("list.md", "---\ntags:\n  - project\n  - other\n---\nx"),
        ("inline.md", "---\ntags: [a, \"project\"]\n---\nx"),
        ("one.md", "---\ntag: project\n---\nx"),
        ("nested.md", "x #project/alpha"),
        ("case.md", "x #Project"),
        ("code.md", "```\n#project\n```\n"),
        ("longer.md", "x #projects"),
        ("umlaut.md", "x #größe"),
    ]);
    assert_eq!(
        v.paths(json!({"tag": "project"})).await,
        ["case.md", "inline.md", "list.md", "nested.md", "one.md"]
    );
    assert_eq!(v.paths(json!({"tag": "größe"})).await, ["umlaut.md"]);
    let get = ObsidianGetNote::new(v.client.clone());
    assert_eq!(call_ok(&get, json!({"path": "umlaut.md"})).await["tags"], json!(["größe"]));
    let listed = call_ok(&get, json!({"path": "list.md"})).await;
    assert_eq!(listed["tags"], json!(["project", "other"]));
}

#[tokio::test]
async fn frontmatter_lists_and_case_are_matched() {
    let v = vault(&[
        ("list.md", "---\npeople:\n  - Ann\n  - Bob\nstatus: Open\n---\nx"),
        ("other.md", "---\npeople: Carl\nteam: Bob\n---\nx"),
    ]);
    let find = |k: &str, value: &str| json!({"frontmatter_key": k, "frontmatter_value": value});
    assert_eq!(v.paths(find("people", "bob")).await, ["list.md"]);
    assert_eq!(v.paths(find("Status", "open")).await, ["list.md"]);
}

#[tokio::test]
async fn only_a_real_opening_line_starts_the_frontmatter() {
    let v = vault(&[("rule.md", "---- heading\ntext\n---\nmore")]);
    let out = call_ok(&ObsidianGetNote::new(v.client.clone()), json!({"path": "rule.md"})).await;
    assert_eq!(out["frontmatter_raw"], Value::Null);
}

#[tokio::test]
async fn a_note_is_not_sent_twice() {
    let v = vault(&[("a.md", "---\nk: v\n---\nUNIQUE")]);
    let out = call_ok(&ObsidianGetNote::new(v.client.clone()), json!({"path": "a.md"})).await;
    assert_eq!(out.to_string().matches("UNIQUE").count(), 1);
    assert_eq!(out["content"], "---\nk: v\n---\nUNIQUE");
}

#[tokio::test]
async fn cut_results_are_in_order_and_say_so() {
    let files: Vec<(String, &str)> = (0..30).map(|i| (format!("n{i:02}.md"), "word")).collect();
    let files: Vec<(&str, &str)> = files.iter().map(|(p, t)| (p.as_str(), *t)).collect();
    let v = vault(&files);
    let some = v.search(json!({"q": "word", "max_results": 3})).await;
    assert_eq!(paths(&some["matches"]), ["n00.md", "n01.md", "n02.md"]);
    assert_eq!(some["truncated"], true);
    assert_eq!(v.search(json!({"q": "word", "max_results": 30})).await["truncated"], false);

    let list = ObsidianListFolder::new(v.client.clone());
    let some = call_ok(&list, json!({"max_results": 3})).await;
    assert_eq!(paths(&some["notes"]), ["n00.md", "n01.md", "n02.md"]);
    assert_eq!(some["truncated"], true);
    let when = some["notes"][0]["modified_at"].as_str().expect("a readable time");
    assert!(when.starts_with("20") && when.contains('T'), "{when}");
    assert_eq!(call_ok(&list, json!({"max_results": 30})).await["truncated"], false);
}

#[tokio::test]
async fn a_note_in_an_old_encoding_is_still_searched() {
    let v = vault(&[]);
    std::fs::write(v.path().join("old.md"), b"caf\xe9 word").unwrap();
    assert_eq!(v.paths(json!({"q": "word"})).await, ["old.md"]);
}
