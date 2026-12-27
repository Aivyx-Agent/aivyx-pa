//! The files the assistant can reach. A folder's contents are strips, and a
//! file opens on its own page, where it is read, changed, renamed or deleted.

use aivyx_ipc::protocol::DocFile;
use dioxus::prelude::*;

use crate::slip::{Slip, Tone};
use crate::{
    DocumentsState, Sender, breadcrumb_segments, delete_file_query, ensure_mermaid_loaded_then_run, fmt_size, guide,
    join_doc_path, list_dir_query, list_dir_refresh_query, make_dir_query, read_file_query, read_saved_query,
    rename_path_query, switch_doc_root, write_file_query,
};

fn kind_name(kind: &str) -> &'static str {
    match kind {
        "dir" => "folder",
        "symlink" => "link",
        "file" => "file",
        _ => "other",
    }
}

/// The folder something is in.
fn parent(path: &str) -> &str {
    path.rsplit_once('/').map(|(dir, _)| dir).unwrap_or("")
}

/// What was typed, with the line ends the file has: a text box gives back
/// `\n` only.
fn typed_text(file: &DocFile, typed: String) -> String {
    match &file.content {
        Some(was) if was.contains("\r\n") => typed.replace("\r\n", "\n").replace('\n', "\r\n"),
        _ => typed,
    }
}

/// What was typed into the open file, if anything was.
#[derive(Clone, Default, PartialEq)]
pub struct Draft(Option<String>);

/// Whether what is in the box differs from the open file.
fn changed(draft: &Draft, file: Option<&DocFile>) -> bool {
    match (&draft.0, file) {
        (Some(d), Some(f)) => f.content.as_ref() != Some(d),
        _ => false,
    }
}

#[component]
pub fn DocumentsPanel() -> Element {
    let ws = use_context::<Sender>();
    let mut documents = use_context::<Signal<DocumentsState>>();
    // What is being made: a file (true) or a folder.
    let mut making = use_signal(|| None::<bool>);
    let mut draft = use_context::<Signal<Draft>>();
    let mut naming = use_signal(|| false);
    // Something else was pressed while the open file had changes.
    let mut hold = use_signal(|| false);

    use_future(move || async move {
        if documents.peek().root.is_empty() {
            documents.write().root = "workspace".to_string();
            ws.send(list_dir_query("workspace", ""));
        } else {
            let d = documents.peek();
            ws.send(list_dir_refresh_query(&d.root, &d.path));
        }
    });

    let d = documents();
    let root = if d.root.is_empty() { "workspace".to_string() } else { d.root.clone() };
    let here = d.path.clone();
    let opened = d.file.as_ref().map(|f| f.path.clone());
    // Nothing takes typed text away unasked.
    let mut leave = move || {
        let stay = changed(&draft.peek(), documents.peek().file.as_ref());
        hold.set(stay);
        if !stay {
            draft.set(Draft::default());
            making.set(None);
            naming.set(false);
        }
        !stay
    };
    let top = if root == "fs" { "Files" } else { "Workspace" };

    rsx! {
        div { class: "place",
            div { class: "place-head",
                for (name, to) in [("Workspace", "workspace"), ("Files", "fs")] {
                    button {
                        key: "{to}",
                        class: if root == to { "btn on" } else { "btn" },
                        "aria-pressed": if root == to { "true" } else { "false" },
                        onclick: move |_| if leave() { switch_doc_root(documents, ws, to) },
                        "{name}"
                    }
                }
                span { class: "spring" }
                button { class: "btn", onclick: move |_| if leave() { making.set(Some(true)) }, "New file" }
                button { class: "btn", onclick: move |_| if leave() { making.set(Some(false)) }, "New folder" }
            }
            nav { class: "crumbs", "aria-label": "Folder",
                button { class: "quiet-btn", onclick: { let r = root.clone(); move |_| if leave() { ws.send(list_dir_query(&r, "")) } }, "{top}" }
                for (label, path) in breadcrumb_segments(&here) {
                    span { "/" }
                    button {
                        key: "{path}",
                        class: "quiet-btn",
                        onclick: { let r = root.clone(); move |_| if leave() { ws.send(list_dir_query(&r, &path)) } },
                        "{label}"
                    }
                }
                if !here.is_empty() {
                    span { class: "spring" }
                    button { class: "quiet-btn", onclick: move |_| if leave() { naming.set(true) }, "Rename this folder" }
                    // The daemon deletes an empty folder, and no other.
                    if d.entries.is_empty() {
                        button {
                            class: "quiet-btn",
                            onclick: {
                                let (r, here) = (root.clone(), here.clone());
                                move |_| {
                                    ws.send(delete_file_query(&r, &here));
                                    ws.send(list_dir_refresh_query(&r, parent(&here)));
                                }
                            },
                            "Delete this folder"
                        }
                    }
                }
            }
            if let Some((ok, text)) = d.notice.clone() {
                p { class: if ok { "notice ok" } else { "notice err" }, role: "status", "{text}" }
            }
            if let Some(file) = making() {
                NameForm {
                    key: "{file}",
                    label: if file { "Name of the new file" } else { "Name of the new folder" },
                    start: "",
                    action: "Make it",
                    on_name: {
                        let (r, base) = (root.clone(), here.clone());
                        move |name: String| {
                            let path = join_doc_path(&base, &name);
                            ws.send(if file { write_file_query(&r, &path, String::new(), false) } else { make_dir_query(&r, &path) });
                            ws.send(list_dir_refresh_query(&r, &base));
                            making.set(None);
                        }
                    },
                    on_cancel: move |_| making.set(None),
                }
            }
            if d.loaded && d.entries.is_empty() {
                p { class: "place-note", "This folder is empty." }
            }
            if naming() {
                NameForm {
                    label: "New name of this folder", start: here.rsplit('/').next().unwrap_or_default(), action: "Rename",
                    on_name: {
                        let (r, here) = (root.clone(), here.clone());
                        move |name: String| {
                            let to = join_doc_path(parent(&here), &name);
                            ws.send(rename_path_query(&r, &here, &to));
                            // If that was refused, this shows the reason beside the folder it is in.
                            ws.send(list_dir_refresh_query(&r, parent(&here)));
                            naming.set(false);
                        }
                    },
                    on_cancel: move |_| naming.set(false),
                }
            }
            ol { class: "strips", "aria-label": "In this folder",
                for e in d.entries.clone() {
                    {
                        let path = join_doc_path(&here, &e.name);
                        let folder = e.kind == "dir";
                        let open = !folder && opened.as_deref() == Some(path.as_str());
                        rsx! {
                            Slip {
                                key: "{path}",
                                kind: kind_name(&e.kind),
                                // Narrow pages leave the kind out.
                                title: if folder { format!("{}/", e.name) } else { e.name.clone() },
                                amount: if folder { String::new() } else { fmt_size(e.size_bytes) },
                                tone: Tone::There,
                                open,
                                press: {
                                    let (r, path) = (root.clone(), path.clone());
                                    move |_| {
                                        if !leave() {
                                            return;
                                        }
                                        if open {
                                            documents.write().file = None;
                                        } else if folder {
                                            ws.send(list_dir_query(&r, &path));
                                        } else {
                                            ws.send(read_file_query(&r, &path));
                                        }
                                    }
                                },
                                if let Some(file) = d.file.clone().filter(|_| open) {
                                    FilePage { key: "{path}", file, root: root.clone(), hold }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A name to give, and what happens with it.
#[component]
fn NameForm(label: String, start: String, action: String, on_name: EventHandler<String>, on_cancel: EventHandler<()>) -> Element {
    let mut name = use_signal(|| start);
    let give = move || {
        let given = name.peek().trim().to_string();
        if !given.is_empty() {
            on_name.call(given);
        }
    };
    rsx! {
        div { class: "name-form",
            label { r#for: "name-box", "{label}" }
            input {
                id: "name-box", class: "input", value: "{name}",
                onmounted: move |e| async move { let _ = e.set_focus(true).await; },
                oninput: move |e| name.set(e.value()),
                onkeydown: move |e| match e.key() {
                    Key::Enter => give(),
                    Key::Escape => on_cancel.call(()),
                    _ => {}
                },
            }
            button { class: "answer first", onclick: move |_| give(), "{action}" }
            button { class: "answer", onclick: move |_| on_cancel.call(()), "Cancel" }
        }
    }
}

/// The page of a file. Text can be changed; Markdown is shown as it reads
/// until its text is asked for.
#[component]
fn FilePage(file: DocFile, root: String, hold: Signal<bool>) -> Element {
    let ws = use_context::<Sender>();
    let mut draft = use_context::<Signal<Draft>>();
    let mut hold = hold;
    let mut renaming = use_signal(|| false);
    let mut sure = use_signal(|| false);
    let markdown = guide::is_markdown_path(&file.path) && file.content.is_some() && !file.truncated;
    let mut as_text = use_signal(|| !markdown || changed(&draft.peek(), Some(&file)));
    let html = (markdown && !as_text()).then(|| guide::render_untrusted_markdown(file.content.as_deref().unwrap_or_default()));
    let diagrams = html.as_ref().is_some_and(|h| h.contains("class=\"mermaid\""));
    // Runs again each time the text is shown as it reads: the markup is new.
    use_effect(use_reactive!(|(diagrams, )| {
        let _ = as_text();
        if diagrams {
            ensure_mermaid_loaded_then_run();
        }
    }));
    let editable = file.content.is_some() && !file.binary && !file.truncated;
    let dirty = changed(&draft(), Some(&file));
    let text = draft().0.or_else(|| file.content.clone()).unwrap_or_default();
    let folder = parent(&file.path).to_string();
    let at = (root.clone(), file.path.clone());

    rsx! {
        div { class: "page", div { class: "page-main",
            if file.truncated {
                p { class: "trouble", "This is the first 256 KB of a larger file. It can't be changed here, so nothing is cut off." }
            }
            if let Some(html) = html {
                div { class: "guide-content", dangerous_inner_html: html }
            } else if editable {
                textarea {
                    class: "file-text", spellcheck: "false", "aria-label": "Text of {file.path}",
                    rows: "{(text.lines().count() + 1).clamp(4, 28)}",
                    value: text.replace("\r\n", "\n"),
                    oninput: { let file = file.clone(); move |e: FormEvent| draft.set(Draft(Some(typed_text(&file, e.value())))) },
                }
            } else if let Some(text) = &file.content {
                pre { class: "long", tabindex: "0", "{text}" }
            } else if file.binary {
                p { class: "quiet", "This file isn't text, so it isn't shown." }
            } else {
                p { class: "quiet", "This file is too large to show." }
            }
        } }
        div { class: "foot plain",
            if hold() && dirty {
                p { class: "warning", role: "alert", "You changed this file and haven't saved it. Save it, or drop the changes, first." }
            }
            // Renaming closes the file, so what was typed is saved first.
            if renaming() && !dirty {
                NameForm {
                    label: "New name", start: file.path.rsplit('/').next().unwrap_or_default(), action: "Rename",
                    on_name: {
                        let ((r, p), folder) = (at.clone(), folder.clone());
                        move |name: String| {
                            ws.send(rename_path_query(&r, &p, &join_doc_path(&folder, &name)));
                            ws.send(list_dir_refresh_query(&r, &folder));
                        }
                    },
                    on_cancel: move |_| renaming.set(false),
                }
            } else {
                div { class: "answers",
                    if dirty {
                        button {
                            class: "answer first",
                            onclick: {
                                let ((r, p), folder) = (at.clone(), folder.clone());
                                move |_| {
                                    let Some(text) = draft.peek().0.clone() else { return };
                                    ws.send(write_file_query(&r, &p, text, true));
                                    // Answered in order, so this reads what was just saved.
                                    ws.send(read_saved_query(&r, &p));
                                    ws.send(list_dir_refresh_query(&r, &folder));
                                    hold.set(false);
                                }
                            },
                            "Save"
                        }
                        button { class: "answer", onclick: move |_| { draft.set(Draft::default()); hold.set(false); }, "Drop the changes" }
                    } else {
                        if markdown {
                            button { class: "answer", onclick: move |_| as_text.toggle(), if as_text() { "Show as it reads" } else { "Change the text" } }
                        }
                        button { class: "answer", onclick: move |_| renaming.set(true), "Rename" }
                        button {
                            class: "answer",
                            onclick: {
                                let ((r, p), folder) = (at.clone(), folder.clone());
                                move |_| {
                                    if !sure() {
                                        sure.set(true);
                                        return;
                                    }
                                    ws.send(delete_file_query(&r, &p));
                                    ws.send(list_dir_refresh_query(&r, &folder));
                                }
                            },
                            if sure() { "Yes, delete it for good" } else { "Delete" }
                        }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_text_that_differs_from_the_file_counts_as_a_change() {
        let file = DocFile { path: "a/b.md".into(), size_bytes: 2, content: Some("hi".into()), truncated: false, binary: false };
        let typed = |t: &str| Draft(Some(t.into()));
        assert!(!changed(&Draft(None), Some(&file)));
        assert!(!changed(&typed("hi"), Some(&file)), "typed and taken back, or saved");
        assert!(changed(&typed("ho"), Some(&file)));
        assert!(!changed(&typed("hi"), None), "a file renamed or deleted holds nothing up");
        assert_eq!((parent("a/b.md"), parent("b.md")), ("a", ""));
    }

    #[test]
    fn windows_line_ends_survive_an_edit() {
        let f = |text: &str| DocFile { path: "a.txt".into(), content: Some(text.into()), ..serde_json::from_value(serde_json::json!({"path":"a.txt","size_bytes":0,"content":null,"binary":false,"truncated":false})).unwrap() };
        assert_eq!(typed_text(&f("a\r\nb\r\n"), "a\nbc\n".into()), "a\r\nbc\r\n");
        assert_eq!(typed_text(&f("a\nb\n"), "a\nbc\n".into()), "a\nbc\n");
    }

    #[test]
    fn another_place_starts_empty() {
        let mut d = DocumentsState { root: "workspace".into(), path: "notes".into(), loaded: true, ..Default::default() };
        d.entries = serde_json::from_value(serde_json::json!([{"name":"plan.md","kind":"file","size_bytes":1}])).unwrap();
        d.go_to("fs");
        assert_eq!((d.root.as_str(), d.path.as_str(), d.entries.len(), d.loaded), ("fs", "", 0, false));
    }

    #[test]
    fn a_file_stays_open_until_its_rename_or_delete_went_through() {
        let file = DocFile { path: "a.md".into(), size_bytes: 2, content: Some("hi".into()), truncated: false, binary: false };
        let after = |id: &str, ok: bool| {
            let mut d = DocumentsState { file: Some(file.clone()), ..Default::default() };
            d.settle(id, ok, (!ok).then(|| "already exists".to_string()));
            (d.file.is_some(), d.notice.unwrap())
        };
        assert_eq!(after("mc-docs-rename", false), (true, (false, "already exists".into())));
        assert_eq!(after("mc-docs-rename", true), (false, (true, "Renamed.".into())));
        assert!(after("mc-docs-delete", false).0);
        assert_eq!(after("mc-docs-delete", true), (false, (true, "Deleted.".into())));
        assert_eq!(after("mc-docs-write", true), (true, (true, "Saved.".into())));
    }
}
