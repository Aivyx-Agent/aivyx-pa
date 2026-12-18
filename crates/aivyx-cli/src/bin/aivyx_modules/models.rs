//! The model registry (`aivyx-models`) in pa: load it once at start-up from
//! the built-in catalog and the operator file, and resolve `[agent]
//! reasoning_effort` against the `[agent]` model.

use aivyx_models::{Registry, Resolution};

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
pub fn resolve(
    model: &str,
    entry: Option<&str>,
    effort: Option<&str>,
    registry: &Registry,
) -> Result<Resolution, String> {
    registry
        .resolve_effort(model, entry, effort)
        .map_err(|e| format!("[agent] reasoning_effort: {e}"))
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
}
