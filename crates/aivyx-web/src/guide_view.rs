//! The guide: a strip for each chapter, which opens to its text.

use dioxus::prelude::*;
use wasm_bindgen::JsCast;

use crate::guide;
use crate::slip::{Slip, Tone};

/// The chapter Help opens. It is shared, so that another page can choose it.
pub static CHAPTER: GlobalSignal<Option<usize>> = Signal::global(|| None);

/// Opens a chapter by its id, for a link to `#guide`.
pub fn go_to(id: &str) {
    *CHAPTER.write() = guide::PAGES.iter().position(|p| p.id == id);
}

/// Brings the open chapter's strip to the top once it is drawn.
fn into_sight() {
    let found = web_sys::window().and_then(|w| w.document()).and_then(|d| d.get_element_by_id("chapter"));
    if let Some(strip) = found.and_then(|page| page.parent_element()) {
        strip.scroll_into_view();
    }
}

#[component]
pub fn GuidePanel() -> Element {
    use dioxus::web::WebEventExt;

    let text = use_memo(move || CHAPTER().and_then(|i| guide::PAGES.get(i)).map(|p| guide::render(p.body)));
    use_effect(move || {
        if CHAPTER().is_some() {
            into_sight();
        }
    });
    // Links between chapters are plain links to their files, so that they work
    // where the files are read as well. Here they open the other strip.
    let follow = move |e: Event<MouseData>| {
        let Some(target) = e.try_as_web_event().and_then(|e| e.target()) else { return };
        let Ok(Some(link)) = target.dyn_ref::<web_sys::Element>().map_or(Ok(None), |el| el.closest("a")) else { return };
        if let Some(i) = link.get_attribute("href").and_then(|href| guide::index_for_href(&href)) {
            e.prevent_default();
            *CHAPTER.write() = Some(i);
        }
    };
    rsx! {
        section { class: "place",
            ol { class: "strips", "aria-label": "Guide",
                for (i, page) in guide::PAGES.iter().enumerate() {
                    Slip {
                        key: "{page.id}", kind: "chapter {i + 1}", title: page.title, tone: Tone::There, open: CHAPTER() == Some(i),
                        press: move |_| {
                            let next = if *CHAPTER.peek() == Some(i) { None } else { Some(i) };
                            *CHAPTER.write() = next;
                        },
                        div { id: "chapter", class: "page",
                            div { class: "page-main said chapter", onclick: follow, dangerous_inner_html: text().unwrap_or_default() }
                        }
                    }
                }
            }
        }
    }
}
