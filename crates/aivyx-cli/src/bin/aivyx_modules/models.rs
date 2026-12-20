//! The model registry (`aivyx-models`) in pa: load it once at start-up from
//! the built-in catalog and the operator file, and resolve `[agent]
//! reasoning_effort` against the `[agent]` model.

use aivyx_models::{EffortError, Registry, ResolveError, Resolution};

/// The built-in catalog merged with `<config_home>/aivyx/models.toml`.
pub fn load_registry() -> Result<Registry, String> {
    let file = aivyx_instance::InstancePaths::current()
        .ok()
        .and_then(|p| p.models_registry_file());
    Registry::load(file.as_deref()).map_err(|e| format!("model registry: {e}"))
}

/// `[agent] reasoning_effort` (`effort`) and `[agent] model_entry` (`entry`)
/// resolved for `model`, the `[agent]` model. Takes the two raw values
/// rather than the whole config: `run_async` has already destructured it.
#[cfg(test)]
pub fn resolve(
    model: &str,
    entry: Option<&str>,
    effort: Option<&str>,
    registry: &Registry,
) -> Result<Resolution, String> {
    resolve_with_note(model, entry, effort, registry).map(|(r, _)| r)
}

/// [`resolve`], and the note to show when the model's entry takes no effort
/// setting at all: nothing is sent then, and the note says so. Every other
/// refusal stays an error.
pub fn resolve_with_note(
    model: &str,
    entry: Option<&str>,
    effort: Option<&str>,
    registry: &Registry,
) -> Result<(Resolution, Option<String>), String> {
    match registry.resolve_effort(model, entry, effort) {
        Ok(r) => Ok((r, None)),
        Err(ResolveError::Effort(EffortError::NotSupported { requested, .. })) => {
            let entry_id = entry
                .and_then(|id| registry.get(id))
                .or_else(|| registry.lookup(model))
                .map(|e| e.id.clone());
            let note = format!(
                "model `{model}` takes no reasoning_effort setting; `{requested}` is not sent"
            );
            Ok((Resolution { entry: entry_id, effort: None }, Some(note)))
        }
        // The error names `model_entry` itself; it is a config error even
        // with no effort set.
        Err(e @ ResolveError::UnknownEntry { .. }) => Err(format!("[agent] {e}")),
        Err(e) => Err(format!("[agent] reasoning_effort: {e}")),
    }
}

/// The doctor's "Model registry" section and whether it passed. `provider`
/// is the lowercase provider name (`llamacpp`, `ollama`, ...).
pub fn doctor_section(
    model: &str,
    entry: Option<&str>,
    effort: Option<&str>,
    provider: &str,
    registry: &Registry,
) -> (String, bool) {
    let mut out = String::from("\nModel registry:\n");
    match resolve_with_note(model, entry, effort, registry) {
        Err(e) => {
            out.push_str(&format!("  ✗ {e}\n"));
            (out, false)
        }
        Ok((r, note)) => {
            match (&r.entry, effort) {
                (Some(id), _) => {
                    out.push_str(&format!("  ✓ `{model}` is registry entry `{id}`\n"))
                }
                (None, Some(_)) => out.push_str(&format!(
                    "  • no registry entry for `{model}`; reasoning_effort is sent as written\n"
                )),
                (None, None) => {
                    out.push_str(&format!("  • no registry entry for `{model}`\n"))
                }
            }
            if let Some(note) = note {
                out.push_str(&format!("  • {note}\n"));
            } else if let (Some(asked), Some(sent)) = (effort, r.effort.as_deref()) {
                out.push_str(&format!("  • reasoning effort {asked} → {sent}\n"));
            }
            if effort.is_some() && matches!(provider, "ollama" | "mistralrs") {
                out.push_str(&format!(
                    "  • reasoning_effort is not sent with provider `{provider}`\n"
                ));
            }
            (out, true)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const QWEN4: &str = "qwen4-35b-a3b-ud-q4_k_xl";

    #[test]
    fn qwen4_medium_resolves_to_high() {
        let r = resolve(QWEN4, None, Some("medium"), &Registry::builtin()).unwrap();
        assert_eq!(r.effort.as_deref(), Some("high"));
        assert_eq!(r.entry.as_deref(), Some(QWEN4));
    }

    #[test]
    fn a_template_value_passes_through() {
        let r = resolve(QWEN4, None, Some("xhigh"), &Registry::builtin()).unwrap();
        assert_eq!(r.effort.as_deref(), Some("xhigh"));
    }

    #[test]
    fn an_unknown_value_fails_with_the_choices() {
        let err = resolve(QWEN4, None, Some("extreme"), &Registry::builtin()).unwrap_err();
        assert!(err.starts_with("[agent] reasoning_effort:"), "{err}");
        assert!(err.contains("xhigh, high, low, off"), "{err}");
    }

    #[test]
    fn an_unknown_model_entry_is_reported_under_model_entry() {
        for effort in [Some("medium"), None] {
            let err = resolve(QWEN4, Some("nope"), effort, &Registry::builtin()).unwrap_err();
            assert!(err.starts_with("[agent] `model_entry = \"nope\"`"), "{err}");
            assert!(!err.contains("reasoning_effort"), "{err}");
        }
    }

    #[test]
    fn a_model_without_an_entry_is_sent_verbatim() {
        let r = resolve("my-own-model", None, Some("medium"), &Registry::builtin()).unwrap();
        assert_eq!(r.effort.as_deref(), Some("medium"));
        assert_eq!(r.entry, None);
    }

    #[test]
    fn unset_sends_nothing() {
        let r = resolve(QWEN4, None, None, &Registry::builtin()).unwrap();
        assert_eq!(r.effort, None);
    }

    #[test]
    fn doctor_names_the_entry_and_the_value_sent() {
        let (text, ok) =
            doctor_section(QWEN4, None, Some("medium"), "llamacpp", &Registry::builtin());
        assert!(ok);
        assert!(text.contains(QWEN4), "{text}");
        assert!(text.contains("reasoning effort medium → high"), "{text}");
    }

    #[test]
    fn doctor_says_when_no_entry_was_found() {
        let (text, ok) =
            doctor_section("my-own-model", None, None, "llamacpp", &Registry::builtin());
        assert!(ok);
        assert!(text.contains("no registry entry for `my-own-model`"), "{text}");
    }

    #[test]
    fn doctor_fails_a_refused_effort() {
        let (text, ok) =
            doctor_section(QWEN4, None, Some("extreme"), "llamacpp", &Registry::builtin());
        assert!(!ok);
        assert!(text.contains("✗"), "{text}");
    }

    const NO_EFFORT: &str = "Qwen3.5-9B-Q4_K_M";

    #[test]
    fn a_model_that_takes_no_effort_sends_nothing_and_says_so() {
        let (r, note) =
            resolve_with_note(NO_EFFORT, None, Some("low"), &Registry::builtin()).unwrap();
        assert_eq!(r.effort, None);
        assert!(r.entry.is_some(), "{r:?}");
        assert_eq!(
            note.as_deref(),
            Some(&*format!(
                "model `{NO_EFFORT}` takes no reasoning_effort setting; `low` is not sent"
            ))
        );
        let plain = resolve(NO_EFFORT, None, Some("low"), &Registry::builtin()).unwrap();
        assert_eq!(plain.effort, None);
    }

    #[test]
    fn extreme_on_qwen4_and_an_unknown_entry_stay_errors() {
        assert!(resolve_with_note(QWEN4, None, Some("extreme"), &Registry::builtin()).is_err());
        assert!(
            resolve_with_note(QWEN4, Some("no-such-entry"), Some("low"), &Registry::builtin())
                .is_err()
        );
    }

    #[test]
    fn doctor_shows_the_no_effort_note_as_a_bullet_and_passes() {
        let (text, ok) =
            doctor_section(NO_EFFORT, None, Some("low"), "llamacpp", &Registry::builtin());
        assert!(ok);
        assert!(text.contains("• model `"), "{text}");
        assert!(text.contains("takes no reasoning_effort setting; `low` is not sent"), "{text}");
        assert!(!text.contains('✗'), "{text}");
    }

    #[test]
    fn doctor_with_no_entry_and_no_effort_claims_nothing_about_sending() {
        let (text, _) =
            doctor_section("my-own-model", None, None, "llamacpp", &Registry::builtin());
        assert!(text.contains("no registry entry for `my-own-model`"), "{text}");
        assert!(!text.contains("sent as written"), "{text}");
    }

    #[test]
    fn doctor_with_no_entry_and_an_effort_says_it_is_sent_as_written() {
        let (text, _) =
            doctor_section("my-own-model", None, Some("low"), "llamacpp", &Registry::builtin());
        assert!(text.contains("reasoning_effort is sent as written"), "{text}");
    }

    #[test]
    fn doctor_says_when_the_provider_does_not_send_the_effort() {
        for provider in ["ollama", "mistralrs"] {
            let (text, ok) =
                doctor_section(QWEN4, None, Some("low"), provider, &Registry::builtin());
            assert!(ok);
            assert!(
                text.contains(&format!("reasoning_effort is not sent with provider `{provider}`")),
                "{text}"
            );
        }
        let (text, _) = doctor_section(QWEN4, None, Some("low"), "llamacpp", &Registry::builtin());
        assert!(!text.contains("is not sent with provider"), "{text}");
        let (text, _) = doctor_section(QWEN4, None, None, "ollama", &Registry::builtin());
        assert!(!text.contains("is not sent with provider"), "{text}");
    }
}
