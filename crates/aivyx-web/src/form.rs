//! What the forms on a strip's page are made of.

use dioxus::prelude::*;

/// A named line of text, or several lines when `lines` is more than one.
#[component]
pub fn TextRow(
    id: String,
    label: String,
    value: String,
    #[props(default)] example: String,
    #[props(default)] help: String,
    #[props(default = 1)] lines: usize,
    #[props(default = "text".to_string())] kind: String,
    on: EventHandler<String>,
) -> Element {
    let described = (!help.is_empty()).then(|| format!("{id}-help"));
    rsx! {
        div { class: "field-row",
            label { r#for: "{id}", "{label}" }
            div {
                if lines > 1 {
                    textarea {
                        id: "{id}", class: "input", rows: "{(value.lines().count() + 1).clamp(lines, 12)}", placeholder: "{example}",
                        "aria-describedby": described.clone(), value: "{value}", oninput: move |e| on.call(e.value()),
                    }
                } else {
                    input {
                        id: "{id}", class: "input", r#type: "{kind}", placeholder: "{example}", autocomplete: if kind == "password" { "new-password" } else { "off" },
                        "aria-describedby": described.clone(), value: "{value}", oninput: move |e| on.call(e.value()),
                    }
                }
                if let Some(id) = described {
                    p { id: "{id}", class: "remark", "{help}" }
                }
            }
        }
    }
}

/// A switch with its words beside it.
#[component]
pub fn CheckRow(id: String, label: String, checked: bool, on: EventHandler<bool>) -> Element {
    rsx! {
        label { class: "check", r#for: "{id}",
            input { id: "{id}", r#type: "checkbox", checked, onchange: move |e| on.call(e.checked()) }
            span { "{label}" }
        }
    }
}

/// One of a few things to choose from.
#[derive(Debug, Clone, PartialEq)]
pub struct Choice {
    pub value: String,
    pub name: String,
    pub about: String,
}

pub fn choice(value: &str, name: &str, about: &str) -> Choice {
    Choice { value: value.into(), name: name.into(), about: about.into() }
}

#[component]
pub fn Choices(name: String, label: String, chosen: String, choices: Vec<Choice>, on: EventHandler<String>) -> Element {
    rsx! {
        fieldset { class: "choices",
            legend { class: "visually-hidden", "{label}" }
            for c in choices {
                label { key: "{c.value}",
                    input { r#type: "radio", name: "{name}", value: "{c.value}", checked: c.value == chosen, onchange: { let value = c.value.clone(); move |_| on.call(value.clone()) } }
                    span { strong { "{c.name}" } if !c.about.is_empty() { span { "{c.about}" } } }
                }
            }
        }
    }
}

/// Under a form: save, or put it back. With `sure`, saving asks once more, and
/// `sure` is the reason to look twice and the words of the yes.
#[component]
pub fn SaveFoot(
    changed: bool,
    busy: bool,
    #[props(default)] trouble: Option<String>,
    #[props(default)] sure: Option<(String, String)>,
    #[props(default = "Save".to_string())] save: String,
    on_save: EventHandler<()>,
    on_back: EventHandler<()>,
    children: Element,
) -> Element {
    let mut asked = use_signal(|| None::<(String, String)>);
    // A yes counts for the choice it was asked about, and for no other.
    let asking = asked().filter(|a| sure.as_ref() == Some(a));
    rsx! {
        div { class: "foot plain",
            if let Some(why) = trouble {
                p { class: "warning trouble", role: "alert", {aivyx_line::visible(&why).into_owned()} }
            }
            if let Some((why, _)) = &asking {
                p { class: "warning", role: "alert", "{why}" }
            }
            div { class: "answers",
                if let Some((_, yes)) = &asking {
                    button { class: "answer first", disabled: busy, onclick: move |_| { asked.set(None); on_save.call(()); }, "{yes}" }
                    button { class: "answer", onclick: move |_| asked.set(None), "No, leave it" }
                } else {
                    button {
                        class: "answer first", disabled: !changed || busy,
                        onclick: move |_| match &sure {
                            Some(question) => asked.set(Some(question.clone())),
                            None => on_save.call(()),
                        },
                        if busy { "Saving" } else { "{save}" }
                    }
                    if changed {
                        button { class: "answer", disabled: busy, onclick: move |_| on_back.call(()), "Put it back" }
                    }
                    {children}
                }
            }
        }
    }
}

/// A whole number, or why the text isn't one.
pub fn number(text: &str, what: &str) -> Result<u64, String> {
    text.trim().parse().map_err(|_| format!("{what} must be a whole number."))
}

/// The lines of a text that say something.
pub fn lines_of(text: &str) -> Vec<String> {
    text.lines().map(str::trim).filter(|l| !l.is_empty()).map(String::from).collect()
}

/// A field that may be empty.
pub fn filled(text: &str) -> Option<String> {
    Some(text.trim().to_string()).filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_and_lines_are_read_or_refused() {
        assert_eq!(number(" 768 ", "Size"), Ok(768));
        assert_eq!(number("7x", "Size"), Err("Size must be a whole number.".into()));
        assert!(number("", "Size").is_err() && number("-1", "Size").is_err());
        assert_eq!(lines_of(" a \n\n b"), ["a", "b"]);
        assert_eq!((filled("  "), filled(" x ")), (None, Some("x".into())));
    }
}
