//! Every tool the assistant has, by the first part of its name.

use aivyx_ipc::TrustTier;
use aivyx_ipc::protocol::{FrontendMessage, QueryPayload, ToolCatalogEntry};
use dioxus::prelude::*;

use crate::slip::{PairRows, Slip, Tone, shown};
use crate::{Sender, tool_text};

#[derive(Clone, Default, PartialEq)]
pub struct ToolsState {
    pub tools: Vec<ToolCatalogEntry>,
    pub loaded: bool,
}

fn catalog_query() -> FrontendMessage {
    FrontendMessage::Query { id: "mc-tool-catalog".into(), payload: QueryPayload::GetToolCatalog }
}

/// `fs` for `fs.read`.
fn family(name: &str) -> &str {
    name.split('.').next().unwrap_or(name)
}

/// The tools that match, in groups, both by name.
fn groups(tools: &[ToolCatalogEntry], query: &str) -> Vec<(String, Vec<ToolCatalogEntry>)> {
    let q = query.trim().to_lowercase();
    let has = |text: &str| text.to_lowercase().contains(&q);
    let mut found: Vec<_> = tools.iter().filter(|t| has(&t.name) || has(&t.description) || has(&t.scope_base)).cloned().collect();
    found.sort_by(|a, b| (family(&a.name), &a.name).cmp(&(family(&b.name), &b.name)));
    let mut out: Vec<(String, Vec<ToolCatalogEntry>)> = Vec::new();
    for tool in found {
        match out.last_mut() {
            Some((name, tools)) if name == family(&tool.name) => tools.push(tool),
            _ => out.push((family(&tool.name).to_string(), vec![tool])),
        }
    }
    out
}

/// Which conversations can use it at all.
fn who(tier: TrustTier) -> &'static str {
    match tier {
        TrustTier::Kernel => "Only the assistant's own core",
        TrustTier::Trusted => "Only where you are signed in: the Studio, a terminal",
        TrustTier::SemiTrusted => "Also chat apps you connected",
        TrustTier::Untrusted => "Anyone who can write to it",
    }
}

#[component]
pub fn ToolsPanel() -> Element {
    let ws = use_context::<Sender>();
    let tools = use_context::<Signal<ToolsState>>();
    let mut query = use_signal(String::new);
    let mut unfolded = use_signal(|| None::<String>);
    let mut open = use_signal(|| None::<String>);
    use_hook(|| ws.send(catalog_query()));
    let t = tools.read().clone();
    let searching = !query.read().trim().is_empty();
    let found = groups(&t.tools, &query.read());
    let count: usize = found.iter().map(|(_, tools)| tools.len()).sum();
    rsx! {
        section { class: "place",
            div { class: "place-head",
                input { class: "input", r#type: "search", "aria-label": "Find a tool", placeholder: "Find a tool", value: "{query}", oninput: move |e| query.set(e.value()) }
            }
            p { class: "place-note", role: "status",
                if !t.loaded { "Loading." } else if count == 0 { "No tool matches." } else if count == 1 { "1 tool." } else { "{count} tools." }
            }
            ol { class: "strips", "aria-label": "Tools",
                for (name, tools) in found {
                    {
                        let shown = searching || unfolded.read().as_ref() == Some(&name);
                        let pressed = name.clone();
                        rsx! {
                            if !searching {
                                Slip {
                                    key: "{name}", kind: "tools", title: name.clone(), amount: tools.len().to_string(), tone: Tone::Folded,
                                    open: shown,
                                    press: move |_| {
                                        let next = if unfolded.peek().as_ref() == Some(&pressed) { None } else { Some(pressed.clone()) };
                                        unfolded.set(next);
                                    },
                                }
                            }
                            if shown {
                                for tool in tools {
                                    ToolStrip {
                                        key: "{tool.name}", open: open.read().as_ref() == Some(&tool.name),
                                        press: { let name = tool.name.clone(); move |_| {
                                            let next = if open.peek().as_ref() == Some(&name) { None } else { Some(name.clone()) };
                                            open.set(next);
                                        } },
                                        tool: tool.clone(),
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn ToolStrip(tool: ToolCatalogEntry, open: bool, press: EventHandler<()>) -> Element {
    rsx! {
        Slip {
            kind: "tool", title: tool.name.clone(), tone: Tone::There, open, press,
            div { class: "page", div { class: "page-main",
                p { {shown(&tool_text::tool_summary(&tool.description))} }
                PairRows { pairs: vec![("needs".into(), tool.scope_base.clone()), ("open to".into(), who(tool.min_tier).to_string())] }
                if tool_text::has_details(&tool.description) {
                    h3 { "What the model reads about it" }
                    pre { class: "long", {shown(&tool.description)} }
                }
            } }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str, description: &str) -> ToolCatalogEntry {
        ToolCatalogEntry { name: name.into(), description: description.into(), scope_base: "x".into(), min_tier: TrustTier::Trusted }
    }

    #[test]
    fn tools_are_grouped_by_the_first_part_of_their_name() {
        let all = [tool("fs.write", "Write"), tool("web.fetch", "Get a page"), tool("fs.read", "Read"), tool("fsx", "Other")];
        let names = |q: &str| groups(&all, q).into_iter().map(|(n, t)| (n, t.into_iter().map(|t| t.name).collect::<Vec<_>>())).collect::<Vec<_>>();
        assert_eq!(names("")[0], ("fs".into(), vec!["fs.read".to_string(), "fs.write".into()]));
        assert_eq!(names("").len(), 3);
        assert_eq!(names(" PAGE "), [("web".to_string(), vec!["web.fetch".to_string()])]);
        assert!(names("nothing").is_empty());
    }
}
