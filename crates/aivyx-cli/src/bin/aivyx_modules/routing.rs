//! Model routing Part 3a — builds the `RoutedProvider` from `[routing]` at
//! startup. With routing off (`[routing]` absent or `enabled = false`),
//! `wrap_with_routing` hands back the configured provider untouched.
//!
//! The default endpoint (`default`) is `[agent] provider` + `model`. Extra
//! `[routing.endpoints.*]` may count as cloud (aivyx-route's effective
//! locality: `locality = "shared"`, or an address local only by DNS without a
//! verified `locality = "local"`) only when `[routing.escalation] mode`
//! isn't `never` (Part 3b). 2.0 (local-only): every endpoint URL must pass
//! `require_local` (checked at config load and again here, with
//! `verify_local`), so "cloud" now only means a server the operator trusts
//! less. Their models are kept out of the local router: shared candidates
//! there stay limited to the default endpoint, and only when the `[agent]`
//! backend is itself cloud by the same rule.
//!
//! Also the offline `aivyx-pa routing status|explain` subcommand: `status`
//! runs the same discovery + merge without a daemon; `explain` scans the
//! audit chain's `ModelRouted` entries like `aivyx-pa cost` scans `LlmCost`.

use std::sync::{Arc, Weak};
use std::time::{Duration, SystemTime};

use aivyx_audit::{AuditEvent, PersistentAuditLog, SignedEntry};
use aivyx_config::{ClassifierConfig, EscalationConfig, EscalationMode, ProviderKind};
use aivyx_llm::ollama::{AUTO_NUM_CTX_CAP, DEFAULT_OLLAMA_BASE_URL, OllamaConfig, OllamaProvider};
use aivyx_llm::openai::{OpenAiConfig, OpenAiProvider};
use aivyx_llm::{
    ClassifierSetup, LlmProvider, ProfileRefresher, ProviderFactory, RouteObserver, RoutedProvider,
};
use aivyx_route::{
    Availability, Capability, ConfigIssue, DefaultEndpoint, EndpointConfig, EndpointKind, EndpointRef, Locality,
    ModelKey, ModelProfile, ResidencyNote, ResidencySnapshot, RosterEntry, Router,
    RoutingConfig, find,
};
use aivyx_storage::Storage;

/// The `[agent] provider` + `model`, as a routing endpoint name.
pub(crate) const DEFAULT_ENDPOINT: &str = "default";

/// The default endpoint: `[agent] provider` as an aivyx-route kind, with
/// the address the provider actually talks to. `base_url` is the
/// configured backend URL — `[openai] base_url`, or `[broker] base_url` for
/// the broker — and `None` falls back to the provider's own default. Its
/// locality follows aivyx-route's one rule
/// ([`DefaultEndpoint::effective_locality`]): a
/// local provider is local only at a local address, and the in-process
/// mistral.rs backend (no address at all) is aivyx-route's in-process
/// endpoint, local by construction. That locality
/// decides every roster entry without an `endpoint`, and whether routing
/// may choose less-trusted (`locality = "shared"`) endpoints at all.
pub(crate) fn default_endpoint(kind: ProviderKind, base_url: Option<&str>) -> DefaultEndpoint {
    let url = backend_url(kind, base_url);
    // 2.0 (local-only): `provider = "openai"` is an OpenAI-compatible local
    // server, like llama-server.
    let endpoint_kind = match kind {
        ProviderKind::Ollama => EndpointKind::Ollama,
        ProviderKind::Lemonade => EndpointKind::Lemonade,
        ProviderKind::OpenAi
        | ProviderKind::LlamaCpp
        | ProviderKind::Jan
        | ProviderKind::MistralRs
        | ProviderKind::Broker => EndpointKind::OpenaiCompat,
    };
    // The in-process backend (mistral.rs) has no URL and is never
    // contacted: aivyx-route's in-process endpoint is local by construction.
    if kind.is_in_process() {
        return DefaultEndpoint::in_process(DEFAULT_ENDPOINT);
    }
    let mut default = DefaultEndpoint::new(DEFAULT_ENDPOINT, endpoint_kind);
    if let Some(url) = url {
        default = default.with_base_url(url);
    }
    default
}

/// The backend URL the operator configured for `kind`: `[broker] base_url`
/// for the broker, `[openai] base_url` for every other provider.
pub(crate) fn configured_backend_url<'a>(
    kind: ProviderKind,
    openai_base_url: Option<&'a str>,
    broker_base_url: Option<&'a str>,
) -> Option<&'a str> {
    match kind {
        ProviderKind::Broker => broker_base_url,
        _ => openai_base_url,
    }
}

/// The URL the `[agent]` provider connects to: the configured one, else
/// the provider's own default (the same defaults the provider is built
/// with). `None` for the in-process backend, and for a provider on
/// its built-in address.
pub(crate) fn backend_url(kind: ProviderKind, configured: Option<&str>) -> Option<String> {
    let default = match kind {
        ProviderKind::Ollama => Some(DEFAULT_OLLAMA_BASE_URL),
        ProviderKind::LlamaCpp => Some(DEFAULT_LLAMACPP_BASE_URL),
        ProviderKind::Jan => return Some(crate::jan_base_url(configured.map(str::to_owned))),
        ProviderKind::Lemonade => Some(crate::DEFAULT_LEMONADE_BASE_URL),
        ProviderKind::Broker => Some(crate::DEFAULT_BROKER_BASE_URL),
        ProviderKind::MistralRs => return None,
        // No built-in address: the config loader requires `[openai] base_url`.
        ProviderKind::OpenAi => None,
    };
    configured.or(default).map(str::to_owned)
}

// llama-server's default address (shared with the config crate).
use aivyx_config::DEFAULT_LLAMACPP_BASE_URL;

/// 2.0 (local-only) — the load-time pass aivyx-route requires:
/// `verify_local` (records verified `locality = "local"` overrides), then
/// `validate`. Any [`ConfigIssue::NotLocal`] is fatal: aivyx is local-only
/// and must not talk to that endpoint. Otherwise the warnings, worded for
/// aivyx-pa ([`word_issues`]). Blocking DNS: call it off the async
/// runtime ([`prepare`] uses `spawn_blocking`).
pub(crate) fn verify_local_issues_with(
    config: &mut RoutingConfig,
    default: &mut DefaultEndpoint,
    resolver: &dyn aivyx_route::Resolve,
) -> Result<Vec<String>, String> {
    let verified = config.verify_local_with(default, resolver);
    let validated = config.validate_with(default, resolver);
    if let Some(fatal) = verified
        .iter()
        .chain(&validated)
        .find(|issue| matches!(issue, ConfigIssue::NotLocal { .. }))
    {
        return Err(format!("[routing] {fatal}"));
    }
    Ok(word_issues(validated, default))
}

/// `validate`'s issues, worded for aivyx-pa: the `default` endpoint is the
/// `[agent]` backend, which has no `locality` setting of its own, and the
/// in-process backend has no address to be missing.
fn word_issues(issues: Vec<ConfigIssue>, default: &DefaultEndpoint) -> Vec<String> {
    let is_default = |endpoint: &str| endpoint == default.name.as_str();
    issues
        .into_iter()
        .filter_map(|issue| match issue {
            ConfigIssue::MissingBaseUrl { endpoint }
                if is_default(&endpoint) && default.locality == Some(Locality::Local) =>
            {
                None
            }
            ConfigIssue::NonLocalAddress { endpoint, host } if is_default(&endpoint) => {
                Some(format!(
                    "the [agent] backend at `{host}` is not a local address, so routing counts \
                     its models as shared (shared-tagged [[routing.models]] entries on it may be \
                     chosen) — expected if it is your own server with a public-looking name"
                ))
            }
            issue => Some(issue.to_string()),
        })
        .collect()
}

/// The operator's own `[agent]` backend as an endpoint for doctor, `init`
/// and residency to read. aivyx-route never contacts an endpoint it counts
/// as cloud, but this is the backend every request already goes to, so it
/// is marked local and read whatever its address.
pub(crate) fn operator_backend(kind: EndpointKind, base_url: String) -> EndpointConfig {
    EndpointConfig::new(kind, Some(base_url)).with_locality(Locality::Local)
}

/// `[routing.escalation]` and the escalation wiring: what a
/// `[routing.endpoints.*]` endpoint counted as cloud needs. (2.0: no cloud
/// API keys any more — the shared endpoint kinds are gone.)
#[derive(Clone, Default)]
pub(crate) struct SharedAccess {
    pub escalation: EscalationConfig,
    /// The daemon's one routing guard (taint + consent), when escalation is
    /// active. Without it no escalation layer is built — the offline
    /// `routing status` path and tests leave it `None`.
    pub escalation_guard: Option<Arc<dyn aivyx_llm::EscalationGuard>>,
    /// Receives every escalation decision (the daemon audits through it).
    pub escalation_observer: Option<aivyx_llm::EscalationObserver>,
    /// Routing classifier — `[routing.classifier]`, defaulted (off) same
    /// as every other sub-table here.
    pub classifier: ClassifierConfig,
}

/// Shared endpoints only under escalation (`mode` not `never`), and
/// `default` names `[agent]`.
pub(crate) fn check_routing_config(
    cfg: &RoutingConfig,
    escalation: &EscalationConfig,
) -> Result<(), String> {
    for (name, endpoint) in &cfg.endpoints {
        if name == DEFAULT_ENDPOINT {
            return Err(format!(
                "[routing.endpoints.{DEFAULT_ENDPOINT}] is reserved — it means the [agent] \
                 provider and model; give this endpoint another name"
            ));
        }
        if endpoint.effective_locality() == Locality::Shared
            && escalation.mode == EscalationMode::Never
        {
            return Err(format!(
                "[routing.endpoints.{name}] is a less-trusted endpoint{why}, but [routing.escalation] \
                 mode is \"never\" — set it to \"ask\" or \"auto\" to allow escalating to it, \
                 or remove the endpoint",
                why = why_shared(endpoint),
            ));
        }
    }
    Ok(())
}

/// Why an endpoint counts as shared, for the startup error: marked so, no
/// address, or an address that isn't local.
fn why_shared(endpoint: &EndpointConfig) -> String {
    match endpoint.base_url() {
        _ if endpoint.locality == Some(Locality::Shared) => " (marked locality = \"shared\")".into(),
        None => " (it has no base_url, so it counts as shared)".into(),
        Some(url) => format!(
            " (`{host}` is not a local address — set locality = \"local\" on it if it is on \
             your own network)",
            host = url_host(url),
        ),
    }
}

/// The host (and port) of `url`, without scheme, credentials, path or
/// query, so an error can name the address without echoing a secret.
fn url_host(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    authority.rsplit_once('@').map_or(authority, |(_, host)| host)
}

/// Model routing Part 3b — shared escalation is live: `[routing]` is
/// enabled, `[routing.escalation] mode` isn't `never`, and at least one
/// `[routing.endpoints.*]` is a shared endpoint. Only then does the daemon
/// run the taint machinery; otherwise nothing is marked (the
/// compatibility invariant — behaviour stays byte-identical to 3a).
pub(crate) fn escalation_active(
    cfg: Option<&RoutingConfig>,
    escalation: &EscalationConfig,
) -> bool {
    escalation.mode != EscalationMode::Never
        && cfg.filter(|c| c.enabled).is_some_and(|c| {
            c.endpoints
                .values()
                .any(|e| e.effective_locality() == Locality::Shared)
        })
}

/// Model routing Part 3b (A16) — does the autonomous loop arm its
/// iterations for `on_failure` escalation? Only in `auto` mode (the loop
/// runs unattended, so no one is there to send `/allow-shared`), with
/// `on_failure` on, and with an arming actually built (`arming_present`).
/// This is the sole enforcement of A16's "in `ask` the loop never arms".
pub(crate) fn loop_escalates_on_failure(
    escalation: &EscalationConfig,
    arming_present: bool,
) -> bool {
    escalation.mode == EscalationMode::Auto && escalation.on_failure && arming_present
}

/// `cfg` plus an implicit roster entry for `[agent] model` on the default
/// endpoint, unless an entry names it already.
pub(crate) fn effective_routing_config(cfg: &RoutingConfig, model: &str) -> RoutingConfig {
    let mut config = cfg.clone();
    let named = config
        .models
        .iter()
        .any(|m| m.id == model && m.endpoint.as_deref().is_none_or(|e| e == DEFAULT_ENDPOINT));
    if !named {
        config.models.push(RosterEntry {
            id: model.to_string(),
            endpoint: None,
            locality: None,
            tier: None,
            strengths: None,
            priority: None,
            capabilities: Default::default(),
            capabilities_deny: Default::default(),
            context_window: None,
        });
    }
    config
}

/// Routing endpoints are configured like discovery sees them; the providers
/// append `/v1/chat/completions` (or `/api/chat`) themselves.
pub(crate) fn provider_base_url(base: &str) -> String {
    let base = base.trim_end_matches('/');
    base.strip_suffix("/v1").unwrap_or(base).to_string()
}

/// Builds the provider for one `[routing.endpoints.*]` entry. The default
/// endpoint never reaches here (`RoutedProvider` serves it with the
/// configured provider). No endpoint gets an API key (2.0: every kind is a
/// local server).
pub(crate) fn provider_factory(cfg: &RoutingConfig) -> ProviderFactory {
    let endpoints = cfg.endpoints.clone();
    Box::new(move |endpoint: &EndpointRef| {
        let config = endpoints
            .get(endpoint.as_str())
            .ok_or_else(|| format!("no [routing.endpoints.{endpoint}] is configured"))?;
        let err = |e| format!("[routing.endpoints.{endpoint}]: {e}");
        let base = provider_base_url(
            config
                .base_url()
                .ok_or_else(|| format!("[routing.endpoints.{endpoint}] has no base_url"))?,
        );
        // Every kind listed explicitly: a new cloud kind must not fall into
        // the keyless local branch.
        let provider: Arc<dyn LlmProvider> = match config.kind {
            EndpointKind::Ollama => Arc::new(
                OllamaProvider::new(OllamaConfig::default_local().with_base_url(base))
                    .map_err(err)?,
            ),
            EndpointKind::LlamaRouter | EndpointKind::OpenaiCompat | EndpointKind::Lemonade => {
                Arc::new(
                    OpenAiProvider::new(OpenAiConfig::without_api_key().with_base_url(base))
                        .map_err(err)?,
                )
            }
        };
        Ok(provider)
    })
}

/// A warning when the `[agent] model`'s tool support is undeclared while
/// another candidate's is known: aivyx-route ranks unknown capabilities
/// below known ones, so it would lose every tool-using call.
pub(crate) fn backend_caps_undeclared_warning(
    profiles: &[ModelProfile],
    default: &ModelKey,
) -> Option<String> {
    let configured = find(profiles, default)?;
    if !configured.unknown_capabilities.contains(&Capability::Tools) {
        return None;
    }
    let others_known = profiles
        .iter()
        .any(|p| p.key() != *default && p.capabilities.contains(&Capability::Tools));
    others_known.then(|| {
        format!(
            "the [agent] model `{}` has no declared capabilities, so routing ranks it below \
             every model known to call tools — add a [[routing.models]] entry for it with \
             capabilities = [\"tools\", ...] and context_window = <its served window>",
            default.id
        )
    })
}

/// Discovery (when `[routing] discover`) + merge, for startup and refresh.
struct DiscoveryRefresher {
    config: RoutingConfig,
    default_endpoint: DefaultEndpoint,
    /// `None` when the local-only client couldn't be built: discovery is
    /// skipped (the roster and default still merge) rather than run on a
    /// client that would follow redirects or use a proxy.
    client: Option<aivyx_route::discovery::reqwest::Client>,
    /// The model registry, loaded once in `prepare`: fills unset context
    /// windows and capabilities in every merge.
    registry: aivyx_models::Registry,
}

#[async_trait::async_trait]
impl ProfileRefresher for DiscoveryRefresher {
    async fn refresh(&self) -> Vec<ModelProfile> {
        let reports = match (&self.client, self.config.discover) {
            (Some(client), true) => aivyx_route::discovery::discover_all(&self.config, client).await,
            _ => Vec::new(),
        };
        let mut profiles = aivyx_route::merge_with_registry(
            &self.config,
            &self.default_endpoint,
            &reports,
            Some(&self.registry),
        );
        clamp_ollama_windows(&mut profiles, &self.config);
        without_shared_endpoints(&mut profiles, &self.config);
        profiles
    }
}

/// The models on `[routing.endpoints.*]` shared endpoints — the escalation
/// candidates. Shared endpoints are never probed, so these are exactly the
/// roster entries naming them (merged as unverified).
pub(crate) fn shared_candidates(
    config: &RoutingConfig,
    default: &DefaultEndpoint,
    registry: Option<&aivyx_models::Registry>,
) -> Vec<ModelProfile> {
    aivyx_route::merge_with_registry(config, default, &[], registry)
        .into_iter()
        .filter(|p| {
            config
                .endpoints
                .get(p.endpoint.as_str())
                .is_some_and(|e| e.effective_locality() == Locality::Shared)
        })
        .collect()
}

fn llm_mode(mode: EscalationMode) -> aivyx_llm::EscalationMode {
    match mode {
        EscalationMode::Never => aivyx_llm::EscalationMode::Never,
        EscalationMode::Ask => aivyx_llm::EscalationMode::Ask,
        EscalationMode::Auto => aivyx_llm::EscalationMode::Auto,
    }
}

/// Keeps only local-router candidates: models on the `default` endpoint
/// or on a configured local `[routing.endpoints.*]` entry. Shared-endpoint
/// models are escalation targets, never local candidates (so the local
/// router behaves exactly as 3a's whether or not a shared endpoint is
/// configured), and a model naming an endpoint that isn't configured at
/// all is dropped too — `merge` marks it cloud (fail closed), and on a
/// cloud `[agent]` provider the local router would otherwise allow it.
fn without_shared_endpoints(profiles: &mut Vec<ModelProfile>, config: &RoutingConfig) {
    profiles.retain(|p| {
        p.endpoint.as_str() == DEFAULT_ENDPOINT
            || config
                .endpoints
                .get(p.endpoint.as_str())
                .is_some_and(|e| e.effective_locality() != Locality::Shared)
    });
}

/// Model routing Part 4 — how often the router's residency snapshot is
/// refreshed. Cheap endpoints; never polled per call.
pub(crate) const RESIDENCY_REFRESH: Duration = Duration::from_secs(5);

/// What the `default` endpoint can tell residency, by `[agent] provider`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum DefaultResidency {
    /// No signal (cloud; Jan and other OpenAI-compatible servers that list
    /// many models and load on demand).
    None,
    /// Ollama at this base URL: `/api/ps` + `/api/tags`.
    Ollama(String),
    /// llama-server: `/models` (router-mode statuses), and resident — a
    /// single-model server has its model loaded whatever it calls it.
    LlamaServer(String),
    /// A single-model server with nothing to ask.
    Resident,
    /// `aivyx-broker` at this base URL, fronting a single llama-server.
    Broker(String),
    /// Lemonade Server at this base URL (the `.../api` form):
    /// `/v1/health` + `/v1/models`. Never resident — Lemonade loads one
    /// LLM at a time and says which.
    Lemonade(String),
}

pub(crate) fn default_residency(
    kind: ProviderKind,
    base_url: Option<&str>,
    broker_base_url: &str,
) -> DefaultResidency {
    match kind {
        ProviderKind::Ollama => {
            DefaultResidency::Ollama(provider_base_url(base_url.unwrap_or(DEFAULT_OLLAMA_BASE_URL)))
        }
        ProviderKind::LlamaCpp => DefaultResidency::LlamaServer(provider_base_url(
            base_url.unwrap_or(DEFAULT_LLAMACPP_BASE_URL),
        )),
        ProviderKind::MistralRs => DefaultResidency::Resident,
        ProviderKind::Broker => DefaultResidency::Broker(provider_base_url(broker_base_url)),
        ProviderKind::Lemonade => DefaultResidency::Lemonade(provider_base_url(
            base_url.unwrap_or(crate::DEFAULT_LEMONADE_BASE_URL),
        )),
        ProviderKind::Jan | ProviderKind::OpenAi => DefaultResidency::None,
    }
}

/// Everything one residency poll reads.
pub(crate) struct ResidencySources {
    endpoints: Vec<(EndpointRef, EndpointConfig)>,
    default: DefaultResidency,
    vram_bytes: Option<u64>,
}

impl ResidencySources {
    pub(crate) fn new(config: &RoutingConfig, default: DefaultResidency) -> Self {
        let mut endpoints = aivyx_route::discovery::residency::endpoints_of(config);
        let own = match &default {
            DefaultResidency::Ollama(url) => Some((EndpointKind::Ollama, url)),
            DefaultResidency::LlamaServer(url) => Some((EndpointKind::LlamaRouter, url)),
            DefaultResidency::Lemonade(url) => Some((EndpointKind::Lemonade, url)),
            _ => None,
        };
        if let Some((kind, url)) = own {
            endpoints.push((
                EndpointRef::new(DEFAULT_ENDPOINT),
                operator_backend(kind, url.clone()),
            ));
        }
        ResidencySources {
            endpoints,
            default,
            vram_bytes: config.vram_bytes,
        }
    }

    /// Anything to read at all? Without a source no refresh task runs.
    pub(crate) fn is_active(&self) -> bool {
        self.default != DefaultResidency::None
            || self.vram_bytes.is_some()
            || self
                .endpoints
                .iter()
                .any(|(_, c)| {
                    matches!(
                        c.kind,
                        EndpointKind::Ollama | EndpointKind::LlamaRouter | EndpointKind::Lemonade
                    )
                })
    }

    pub(crate) async fn poll(
        &self,
        client: &aivyx_route::discovery::reqwest::Client,
    ) -> ResidencySnapshot {
        let default = EndpointRef::new(DEFAULT_ENDPOINT);
        let broker = match &self.default {
            DefaultResidency::Broker(url) => Some(aivyx_route::discovery::residency::BrokerSource {
                endpoint: default.clone(),
                base_url: url.clone(),
            }),
            _ => None,
        };
        let mut snap = aivyx_route::discovery::residency::collect(
            &self.endpoints,
            broker.as_ref(),
            self.vram_bytes,
            client,
        )
        .await;
        if matches!(
            self.default,
            DefaultResidency::LlamaServer(_) | DefaultResidency::Resident | DefaultResidency::Broker(_)
        ) {
            snap.resident_endpoints.insert(default);
        }
        snap
    }
}

/// The client for discovery, residency and `doctor`'s Lemonade check:
/// aivyx-route's, which follows no redirects, never uses a proxy, and
/// resolves only to local addresses (these only ask local servers;
/// aivyx-vision audit 2026-11-11, X1). `None` when it can't be built (a
/// TLS-init failure): callers skip discovery rather than fall back to a
/// plain client.
pub(crate) fn discovery_client() -> Option<aivyx_route::discovery::reqwest::Client> {
    match aivyx_route::discovery::client() {
        Ok(c) => Some(c),
        Err(e) => {
            eprintln!("aivyx-pa: model discovery skipped: couldn't build its client ({e})");
            None
        }
    }
}

/// Polls `sources` every [`RESIDENCY_REFRESH`] (first poll immediately)
/// and hands each snapshot to `routed`'s router; exits once `routed` is
/// gone. Returns the task's `JoinHandle` so the exit is observable (Final
/// review M1) — production callers detach it (a regression that held a
/// strong `Arc` instead of `Weak` would otherwise pass unnoticed). With no
/// discovery client the task exits at once (no residency).
pub(crate) fn spawn_residency_refresh(
    routed: Weak<RoutedProvider>,
    sources: ResidencySources,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        let Some(client) = crate::routing::discovery_client() else {
            return;
        };
        let mut tick = tokio::time::interval(RESIDENCY_REFRESH);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            tick.tick().await;
            let snapshot = sources.poll(&client).await;
            let Some(routed) = routed.upgrade() else {
                break;
            };
            routed.router().set_residency(snapshot);
        }
    })
}

/// Routed Ollama endpoints run with `OllamaConfig::default_local()`, whose
/// provider sends `num_ctx = min(native, AUTO_NUM_CTX_CAP)` per request —
/// so that, not the trained window discovery reports, is what the model
/// actually gets. A roster `context_window` (already merged into the
/// profile) can only lower it. An unknown window stays unknown.
fn clamp_ollama_windows(profiles: &mut [ModelProfile], config: &RoutingConfig) {
    for p in profiles {
        let ollama = config
            .endpoints
            .get(p.endpoint.as_str())
            .is_some_and(|e| e.kind == EndpointKind::Ollama);
        if ollama {
            p.context_window = p.context_window.map(|w| w.min(AUTO_NUM_CTX_CAP));
        }
    }
}

/// What `wrap_with_routing` and `aivyx-pa routing status` both build from
/// `[routing]`: the effective config, the discovered + merged candidates,
/// and the refresher that re-runs that discovery.
struct Prepared {
    config: RoutingConfig,
    default: DefaultEndpoint,
    default_key: ModelKey,
    refresher: Arc<DiscoveryRefresher>,
    profiles: Vec<ModelProfile>,
}

/// Checks `routing` (enabled), reports config issues, and runs discovery +
/// merge once.
async fn prepare(
    routing: &RoutingConfig,
    access: &SharedAccess,
    kind: ProviderKind,
    base_url: Option<&str>,
    model: &str,
) -> Result<Prepared, String> {
    let mut config = effective_routing_config(routing, model);
    let mut default = default_endpoint(kind, base_url);
    // 2.0 (local-only): verify_local + validate, NotLocal fatal. Blocking
    // DNS, so off the runtime.
    let (config, default, issues) = tokio::task::spawn_blocking(move || {
        verify_local_issues_with(&mut config, &mut default, &aivyx_route::SystemResolver)
            .map(|issues| (config, default, issues))
    })
    .await
    .map_err(|e| format!("routing config check failed: {e}"))??;
    // After verify_local: a DNS-verified `locality = "local"` is local here.
    check_routing_config(&config, &access.escalation)?;
    for issue in issues {
        eprintln!("aivyx-pa: routing config: {issue}");
    }
    let refresher = Arc::new(DiscoveryRefresher {
        config: config.clone(),
        default_endpoint: default.clone(),
        client: crate::routing::discovery_client(),
        registry: crate::models::load_registry()?,
    });
    let profiles = refresher.refresh().await;
    let default_key = ModelKey {
        endpoint: default.name.clone(),
        id: model.to_string(),
    };
    Ok(Prepared {
        config,
        default,
        default_key,
        refresher,
        profiles,
    })
}

/// Routing off (`None` or `enabled = false`) ⇒ `(provider, None)` with
/// `provider` untouched. Routing on ⇒ a `RoutedProvider` whose default
/// endpoint is `provider` serving `model`.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn wrap_with_routing(
    routing: Option<&RoutingConfig>,
    access: &SharedAccess,
    kind: ProviderKind,
    base_url: Option<&str>,
    model: &str,
    provider: Arc<dyn LlmProvider>,
    observer: Option<RouteObserver>,
    default_residency: DefaultResidency,
) -> Result<(Arc<dyn LlmProvider>, Option<Arc<RoutedProvider>>), String> {
    let Some(routing) = routing.filter(|r| r.enabled) else {
        return Ok((provider, None));
    };
    let Prepared {
        config,
        default,
        default_key,
        refresher,
        profiles,
    } = prepare(routing, access, kind, base_url, model).await?;
    if let Some(warning) = backend_caps_undeclared_warning(&profiles, &default_key) {
        eprintln!("aivyx-pa: routing: {warning}");
    }
    let router = Router::new(profiles, config.tasks.clone())
        .with_allow_shared(default.effective_locality() == Locality::Shared);
    let mut routed = RoutedProvider::new(
        default_key,
        provider,
        router,
        provider_factory(&config),
    )
    .with_refresher(refresher.clone());
    if let Some(observer) = observer {
        routed = routed.with_observer(observer);
    }
    // Routing classifier — a fresh chat conversation's tier, via a side
    // call through the local router. Off by default.
    if access.classifier.enabled {
        routed = routed.with_classifier(ClassifierSetup {
            timeout: Duration::from_millis(access.classifier.timeout_ms),
        });
    }
    // Part 3b — escalation only when it's active and the daemon handed us
    // its guard; the less-trusted endpoints live on their own router, never the
    // local one.
    if escalation_active(Some(routing), &access.escalation)
        && let Some(guard) = &access.escalation_guard
    {
        let cloud = shared_candidates(&config, &default, Some(&refresher.registry));
        if cloud.is_empty() {
            eprintln!(
                "aivyx-pa: routing: a shared [routing.endpoints] entry is configured but no \
                 [[routing.models]] entry names it — nothing to escalate to"
            );
        } else {
            let esc = &access.escalation;
            routed = routed.with_escalation(aivyx_llm::EscalationSetup {
                router: Router::new(cloud, config.tasks.clone()).with_allow_shared(true),
                mode: llm_mode(esc.mode),
                no_local_candidate: esc.no_local_candidate,
                tiers: esc
                    .tiers
                    .iter()
                    .map(|t| t.parse().unwrap_or_else(|never| match never {}))
                    .collect(),
                on_failure: access.escalation.on_failure,
                guard: Arc::clone(guard),
                observer: access
                    .escalation_observer
                    .clone()
                    .unwrap_or_else(|| Arc::new(|_: &aivyx_llm::EscalationRecord| {})),
            });
        }
    }
    let routed = Arc::new(routed);
    let residency = ResidencySources::new(&config, default_residency);
    if residency.is_active() {
        // Detached: the loop holds only a `Weak` and exits on its own once
        // `routed` is dropped, so nothing here needs the handle.
        drop(spawn_residency_refresh(Arc::downgrade(&routed), residency));
    }
    Ok((Arc::clone(&routed) as Arc<dyn LlmProvider>, Some(routed)))
}

// ---------------------------------------------------------------------------
// `aivyx-pa routing status|explain` (offline)
// ---------------------------------------------------------------------------

/// One `ModelRouted` audit entry, for `aivyx-pa routing explain`.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct RoutedEntry {
    pub seq: u64,
    pub appended_at: SystemTime,
    pub session_id: Option<String>,
    pub model: String,
    pub task: String,
    pub reason: String,
}

/// `aivyx-pa routing status` output, in aivyx-coder's `/models` shape:
/// one line per candidate, `* ` marking the `[agent] model`, unknown
/// capabilities carrying a `?`. Pure.
pub(crate) fn render_status(
    profiles: &[ModelProfile],
    default: &ModelKey,
    warning: Option<&str>,
) -> String {
    let mut out = String::from("Routing candidates (* = the [agent] model):\n");
    for p in profiles {
        let key = p.key();
        let marker = if key == *default { "* " } else { "  " };
        let mut caps: Vec<String> = p.capabilities.iter().map(ToString::to_string).collect();
        caps.extend(p.unknown_capabilities.iter().map(|c| format!("{c}?")));
        let caps = if caps.is_empty() {
            "no known capabilities".to_string()
        } else {
            caps.join(" ")
        };
        let ctx = p
            .context_window
            .map_or_else(|| "?".to_string(), |n| n.to_string());
        let availability = match p.availability {
            Availability::Available => "available",
            Availability::Unverified => "unverified",
            Availability::Unavailable => "unavailable",
        };
        out.push_str(&format!(
            "{marker}{key} — {}, {caps}, ctx {ctx}, {availability}\n",
            p.tier
        ));
    }
    if let Some(warning) = warning {
        out.push_str(&format!("\n\u{26a0} {warning}\n"));
    }
    out
}

/// `aivyx-pa routing status` residency section, from the same poll that
/// feeds the router (Part 4). An all-default snapshot means no source
/// has answered yet (or none is configured) — residency has no opinion,
/// so every candidate ranks as if it needs a load, same as before Part 4.
/// Pure.
pub(crate) fn render_residency(snapshot: &ResidencySnapshot, profiles: &[ModelProfile]) -> String {
    let mut loaded = Vec::new();
    let mut needs_load = Vec::new();
    let mut wont_fit = Vec::new();
    for p in profiles {
        match snapshot.cost(p).1 {
            Some(ResidencyNote::Loaded) => loaded.push(p.key().to_string()),
            Some(ResidencyNote::NeedsLoad) => needs_load.push(p.key().to_string()),
            Some(ResidencyNote::WontFit) => wont_fit.push(p.key().to_string()),
            None => {}
        }
    }
    // Final review M2 — build the body first: a snapshot can be non-empty
    // (roster-only Ollama entries, or only `slots` set) yet say nothing
    // about any candidate here and carry no VRAM figure. Print the
    // no-signal sentence rather than a bare "Residency:" header in that
    // case too, same as a genuinely empty snapshot.
    let mut body = String::new();
    if !loaded.is_empty() {
        body.push_str(&format!("  loaded: {}\n", loaded.join(", ")));
    }
    if !needs_load.is_empty() {
        body.push_str(&format!("  needs load: {}\n", needs_load.join(", ")));
    }
    if !wont_fit.is_empty() {
        body.push_str(&format!("  may not fit: {}\n", wont_fit.join(", ")));
    }
    if let Some(vram) = snapshot.vram {
        let gib = |b: u64| b as f64 / (1u64 << 30) as f64;
        let available = snapshot.available_vram().unwrap_or(0);
        body.push_str(&format!(
            "VRAM: {:.1} GiB used of {:.1} GiB ({:.1} GiB available for a load)\n",
            gib(vram.used_bytes),
            gib(vram.total_bytes),
            gib(available)
        ));
    }
    if body.is_empty() {
        return "Residency: no signal — every model ranks as if it needs a load.\n".to_string();
    }
    format!("Residency:\n{body}")
}

/// `aivyx-pa routing explain` output: `entries` in the order given
/// (the caller passes newest first), each with its age relative to `now`
/// and the router's reason. Pure.
pub(crate) fn render_explain(entries: &[RoutedEntry], now: SystemTime) -> String {
    if entries.is_empty() {
        return "Routing decisions\n  no routing decisions recorded yet (is [routing] enabled?)\n"
            .to_string();
    }
    let mut out = String::from("Routing decisions (newest first)\n");
    for e in entries {
        let age = now.duration_since(e.appended_at).map_or_else(
            |_| "just now".to_string(),
            |d| format!("{} ago", fmt_age(d)),
        );
        out.push_str(&format!(
            "  #{:<6} {age:<9} {:<10} → {}",
            e.seq, e.task, e.model
        ));
        if let Some(session) = &e.session_id {
            out.push_str(&format!("  (session {session})"));
        }
        out.push_str(&format!("\n          {}\n", e.reason));
    }
    out
}

/// Coarse age: `30s`, `5m`, `2h`, `3d`.
fn fmt_age(d: Duration) -> String {
    let secs = d.as_secs();
    match secs {
        0..60 => format!("{secs}s"),
        60..3_600 => format!("{}m", secs / 60),
        3_600..86_400 => format!("{}h", secs / 3_600),
        _ => format!("{}d", secs / 86_400),
    }
}

/// `aivyx-pa routing status` — offline: load `[routing]`, run the same
/// discovery + merge the daemon runs at startup (no daemon, no store),
/// and print the candidates.
pub(crate) async fn run_routing_status(
    routing: Option<&RoutingConfig>,
    access: &SharedAccess,
    kind: ProviderKind,
    base_url: Option<&str>,
    model: &str,
    default_residency: DefaultResidency,
) -> Result<(), String> {
    let Some(routing) = routing.filter(|r| r.enabled) else {
        println!(
            "Model routing is off — every call uses the [agent] model `{model}`. Add \
             [routing] enabled = true to aivyx-pa.toml to turn it on."
        );
        return Ok(());
    };
    let prepared = prepare(routing, access, kind, base_url, model).await?;
    let warning = backend_caps_undeclared_warning(&prepared.profiles, &prepared.default_key);
    print!(
        "{}",
        render_status(
            &prepared.profiles,
            &prepared.default_key,
            warning.as_deref()
        )
    );
    print!("{}", render_classifier(&access.classifier));
    if escalation_active(Some(routing), &access.escalation) {
        let cloud = shared_candidates(
            &prepared.config,
            &prepared.default,
            Some(&prepared.refresher.registry),
        );
        print!("{}", render_escalation(&access.escalation, &cloud));
    }
    // Model routing Part 4 — one residency poll (no background task: this
    // process exits right after), only when there's a source to read.
    let residency = ResidencySources::new(&prepared.config, default_residency);
    if residency.is_active()
        && let Some(client) = crate::routing::discovery_client()
    {
        let snapshot = residency.poll(&client).await;
        print!("{}", render_residency(&snapshot, &prepared.profiles));
    }
    Ok(())
}

/// `aivyx-pa routing explain [--limit N]` — offline, the same cold-start
/// posture as `aivyx-pa cost`: scan the audit chain's routing entries
/// (`ModelRouted`, and Part 3b's escalation / consent / taint entries) and
/// print the newest `limit` of them.
pub(crate) async fn run_routing_explain(
    storage: Arc<dyn Storage>,
    audit_chain_key: [u8; 32],
    limit: usize,
) -> Result<(), String> {
    const PAGE_SIZE: usize = 1024;
    let log = PersistentAuditLog::open(storage, audit_chain_key)
        .await
        .map_err(|e| format!("failed to open audit chain: {e}"))?;
    let mut entries: Vec<RoutedEntry> = Vec::new();
    let mut cursor = 0u64;
    loop {
        let batch = log
            .entries_range(cursor, PAGE_SIZE)
            .map_err(|e| format!("audit-chain read failed at seq={cursor}: {e}"))?;
        if batch.is_empty() {
            break;
        }
        entries.extend(batch.iter().filter_map(routed_entry));
        cursor = batch.last().map(|e| e.seq + 1).unwrap_or(cursor);
    }
    entries.reverse();
    entries.truncate(limit);
    print!("{}", render_explain(&entries, SystemTime::now()));
    Ok(())
}

/// A routing-related entry — `ModelRouted`, or (Part 3b/3c)
/// `CloudEscalation` / `CloudConsentGranted` / `ConversationTainted` /
/// `EscalationArmed` shown with `escalation` / `consent` / `taint` /
/// `armed` in the task column — else `None`. Never includes content
/// (escalations carry only a hash).
fn routed_entry(entry: &SignedEntry) -> Option<RoutedEntry> {
    let (session_id, model, task, reason) = match &entry.event {
        AuditEvent::ModelRouted {
            session_id,
            model,
            task,
            reason,
        } => (session_id.clone(), model.clone(), task.clone(), reason.clone()),
        AuditEvent::CloudEscalation {
            session_id,
            model,
            trigger,
            mode,
            outcome,
            payload_hash,
        } => (
            session_id.clone(),
            model.clone().unwrap_or_else(|| "-".to_string()),
            "escalation".to_string(),
            format!(
                "{outcome} (trigger {trigger}, mode {mode}; payload {})",
                &payload_hash[..payload_hash.len().min(12)]
            ),
        ),
        AuditEvent::CloudConsentGranted { session_id, via } => (
            Some(session_id.clone()),
            "-".to_string(),
            "consent".to_string(),
            format!("less-trusted endpoint allowed via {via}"),
        ),
        AuditEvent::ConversationTainted { session_id, reason } => (
            Some(session_id.clone()),
            "-".to_string(),
            "taint".to_string(),
            format!("tainted by {reason} — never escalates to a shared endpoint"),
        ),
        AuditEvent::EscalationArmed { session_id, signal } => (
            Some(session_id.clone()),
            "-".to_string(),
            "armed".to_string(),
            format!("armed for on_failure escalation (signal {signal})"),
        ),
        _ => return None,
    };
    Some(RoutedEntry {
        seq: entry.seq,
        appended_at: entry.appended_at,
        session_id,
        model,
        task,
        reason,
    })
}

/// The classifier line of `aivyx-pa routing status`, shown whether it's
/// on or off (unlike escalation, which prints nothing when inactive —
/// the classifier has no "active" precondition beyond its own toggle).
/// Pure.
pub(crate) fn render_classifier(cfg: &ClassifierConfig) -> String {
    if cfg.enabled {
        format!("classifier: on (timeout {}ms)\n", cfg.timeout_ms)
    } else {
        "classifier: off\n".to_string()
    }
}

/// Part 3b — the escalation section of `aivyx-pa routing status`. Pure.
pub(crate) fn render_escalation(esc: &EscalationConfig, cloud: &[ModelProfile]) -> String {
    let mode = match esc.mode {
        EscalationMode::Never => "never",
        EscalationMode::Ask => "ask",
        EscalationMode::Auto => "auto",
    };
    let on_failure = if esc.on_failure { "on" } else { "off" };
    let mut out = format!(
        "\nEscalation to a less-trusted endpoint: mode {mode}; on_failure: {on_failure}; triggers: {}{}\n",
        if esc.no_local_candidate {
            "no_local_candidate"
        } else {
            "(no_local_candidate off)"
        },
        if esc.tiers.is_empty() {
            String::new()
        } else {
            format!(", tiers [{}]", esc.tiers.join(", "))
        }
    );
    for p in cloud {
        out.push_str(&format!("  {} (shared)\n", p.key()));
    }
    if esc.mode == EscalationMode::Ask {
        out.push_str(
            "  In `ask` mode a turn that needs a shared server stops and asks; send /allow-shared in \
             that conversation (or `aivyx-pa routing allow-shared <session>`), then resend.\n",
        );
    }
    out.push_str(
        "  A conversation that touched sensitive data never escalates, in any mode.\n",
    );
    out
}

/// `aivyx-pa routing allow-shared <session>` — allow shared escalation for
/// one conversation on the running daemon (in-memory there; a daemon
/// restart re-asks). Never overrides a routing taint.
pub(crate) async fn run_allow_shared(session: &str) -> Result<(), String> {
    let socket_path = aivyx_channel::daemon_ipc::default_socket_path()?;
    if !aivyx_channel::daemon_client::daemon_is_running(&socket_path).await {
        return Err("the daemon isn't running — start it, then allow a less-trusted endpoint for the \
                    conversation (or send /allow-shared in it)"
            .to_string());
    }
    match aivyx_channel::daemon_client::allow_shared_escalation(&socket_path, session).await {
        Ok(true) => {
            println!("Escalation to a less-trusted endpoint allowed for conversation {session} (until the daemon restarts).");
            Ok(())
        }
        Ok(false) => Err("escalation to a less-trusted endpoint is not enabled on the running daemon".to_string()),
        Err(e) => Err(format!("failed to reach the daemon: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aivyx_route::{EndpointConfig, RouteQuery, TaskKind};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    #[test]
    fn the_loop_escalates_on_failure_only_in_auto_with_on_failure_and_arming() {
        // A16 — the sole enforcement of "in `ask` the loop never arms".
        use EscalationMode::{Ask, Auto, Never};
        let table = [
            // (mode, on_failure, arming present, expected)
            (Auto, true, true, true),
            (Auto, true, false, false),
            (Auto, false, true, false),
            (Auto, false, false, false),
            (Ask, true, true, false),
            (Ask, true, false, false),
            (Ask, false, true, false),
            (Never, true, true, false),
            (Never, false, false, false),
        ];
        for (mode, on_failure, arming, want) in table {
            let esc = EscalationConfig {
                mode,
                on_failure,
                ..EscalationConfig::default()
            };
            assert_eq!(
                loop_escalates_on_failure(&esc, arming),
                want,
                "mode {mode:?}, on_failure {on_failure}, arming {arming}"
            );
        }
    }

    fn parse(toml_src: &str) -> RoutingConfig {
        #[derive(serde::Deserialize)]
        struct Doc {
            #[serde(default)]
            routing: RoutingConfig,
        }
        toml::from_str::<Doc>(toml_src).unwrap().routing
    }

    fn key(endpoint: &str, id: &str) -> ModelKey {
        ModelKey {
            endpoint: EndpointRef::new(endpoint),
            id: id.into(),
        }
    }

    fn endpoint(kind: EndpointKind, base_url: Option<&str>) -> EndpointConfig {
        EndpointConfig::new(kind, base_url.map(str::to_string))
    }

    /// A provider that never gets called (routing only holds it).
    fn unused_provider() -> Arc<dyn LlmProvider> {
        Arc::new(
            OpenAiProvider::new(
                OpenAiConfig::without_api_key().with_base_url("http://127.0.0.1:9"),
            )
            .unwrap(),
        )
    }

    #[test]
    fn provider_base_url_drops_v1_and_trailing_slashes() {
        assert_eq!(provider_base_url("http://h:11434"), "http://h:11434");
        assert_eq!(provider_base_url("http://h:11434/"), "http://h:11434");
        assert_eq!(provider_base_url("http://h:1337/v1"), "http://h:1337");
        assert_eq!(provider_base_url("http://h:1337/v1/"), "http://h:1337");
    }

    #[test]
    fn default_endpoint_kind_follows_the_provider() {
        let kind = |p, url| default_endpoint(p, url).kind;
        // 2.0: `openai` is always an OpenAI-compatible (local) server.
        assert_eq!(kind(ProviderKind::OpenAi, None), EndpointKind::OpenaiCompat);
        for local in [
            "http://localhost:8000",
            "http://127.0.0.1:8000/v1",
            "http://[::1]:8000",
        ] {
            assert_eq!(
                kind(ProviderKind::OpenAi, Some(local)),
                EndpointKind::OpenaiCompat,
                "{local}"
            );
        }
        assert_eq!(kind(ProviderKind::Ollama, None), EndpointKind::Ollama);
        assert_eq!(kind(ProviderKind::Lemonade, None), EndpointKind::Lemonade);
        for p in [
            ProviderKind::LlamaCpp,
            ProviderKind::Jan,
            ProviderKind::MistralRs,
            ProviderKind::Broker,
        ] {
            assert_eq!(kind(p, None), EndpointKind::OpenaiCompat, "{p:?}");
        }
        assert_eq!(
            default_endpoint(ProviderKind::Ollama, None).name.as_str(),
            DEFAULT_ENDPOINT
        );
    }

    #[test]
    fn default_endpoint_carries_the_backends_real_address() {
        let url = |p, u| default_endpoint(p, u).base_url;
        assert_eq!(url(ProviderKind::Ollama, None).as_deref(), Some(DEFAULT_OLLAMA_BASE_URL));
        assert_eq!(
            url(ProviderKind::Ollama, Some("http://gpu:11434")).as_deref(),
            Some("http://gpu:11434")
        );
        assert_eq!(url(ProviderKind::LlamaCpp, None).as_deref(), Some("http://127.0.0.1:8080"));
        assert_eq!(url(ProviderKind::OpenAi, None), None, "no built-in address");
        assert_eq!(url(ProviderKind::Jan, None).as_deref(), Some("http://localhost:1337"));
        assert_eq!(
            url(ProviderKind::Lemonade, None).as_deref(),
            Some(crate::DEFAULT_LEMONADE_BASE_URL)
        );
        assert_eq!(
            url(ProviderKind::Broker, None).as_deref(),
            Some(crate::DEFAULT_BROKER_BASE_URL)
        );
        assert_eq!(
            url(ProviderKind::Broker, Some("http://10.0.0.2:8899")).as_deref(),
            Some("http://10.0.0.2:8899")
        );
        assert_eq!(
            url(ProviderKind::OpenAi, Some("http://192.168.1.5:8000/v1")).as_deref(),
            Some("http://192.168.1.5:8000/v1")
        );
        assert_eq!(url(ProviderKind::MistralRs, None), None);
    }

    #[test]
    fn the_broker_is_addressed_by_its_own_base_url() {
        let openai = Some("https://ollama.example.com");
        let broker = Some("http://127.0.0.1:9900");
        assert_eq!(configured_backend_url(ProviderKind::Broker, openai, broker), broker);
        assert_eq!(configured_backend_url(ProviderKind::Broker, openai, None), None);
        assert_eq!(configured_backend_url(ProviderKind::Ollama, openai, broker), openai);
    }

    #[test]
    fn the_default_endpoints_locality_comes_from_its_address() {
        use ProviderKind as P;
        let loc = |p, u| default_endpoint(p, u).effective_locality();
        for p in [P::Ollama, P::LlamaCpp, P::Jan, P::Lemonade, P::Broker] {
            assert_eq!(loc(p, None), Locality::Local, "{p:?}");
        }
        // The in-process backend: aivyx-route's in-process endpoint, local
        // by construction (no URL, never contacted).
        assert_eq!(loc(P::MistralRs, None), Locality::Local);
        assert!(default_endpoint(P::MistralRs, None).is_in_process());
        assert_eq!(loc(P::Ollama, Some("http://192.168.1.20:11434")), Locality::Local);
        assert_eq!(loc(P::Ollama, Some("https://ollama.example.com")), Locality::Shared);
        assert_eq!(loc(P::LlamaCpp, Some("https://llm.example.com")), Locality::Shared);
        assert_eq!(loc(P::Broker, Some("https://broker.example.com")), Locality::Shared);
        // `provider = "openai"` on a LAN server is local, not just on loopback.
        assert_eq!(loc(P::OpenAi, Some("http://192.168.1.5:8000/v1")), Locality::Local);
        assert_eq!(
            default_endpoint(P::OpenAi, Some("http://192.168.1.5:8000/v1")).kind,
            EndpointKind::OpenaiCompat
        );
        assert_eq!(loc(P::OpenAi, Some("https://api.groq.com/openai/v1")), Locality::Shared);
        assert_eq!(loc(P::OpenAi, None), Locality::Shared, "no address: fails closed");
    }

    /// Fixed DNS answers (no network in tests).
    struct Stub;
    impl aivyx_route::Resolve for Stub {
        fn resolve(&self, host: &str, _port: u16) -> std::io::Result<Vec<std::net::IpAddr>> {
            match host {
                "llm.home.example" | "gpu.example.com" => Ok(vec!["192.168.1.30".parse().unwrap()]),
                "ollama.example.com" => Ok(vec!["93.184.216.34".parse().unwrap()]),
                _ => Err(std::io::Error::other("no such host")),
            }
        }
    }

    fn issues(cfg: &RoutingConfig, kind: ProviderKind, url: Option<&str>) -> Result<Vec<String>, String> {
        let mut cfg = cfg.clone();
        verify_local_issues_with(&mut cfg, &mut default_endpoint(kind, url), &Stub)
    }

    #[test]
    fn config_issues_name_the_agent_backend_and_skip_the_in_process_one() {
        let cfg = RoutingConfig::default();
        assert!(
            issues(&cfg, ProviderKind::MistralRs, None).unwrap().is_empty(),
            "an in-process backend has no address to report"
        );
        assert!(issues(&cfg, ProviderKind::Ollama, None).unwrap().is_empty());
        // Local only by DNS: a warning, not an error.
        let remote = issues(&cfg, ProviderKind::Ollama, Some("http://llm.home.example:11434"))
            .unwrap();
        assert_eq!(remote.len(), 1, "{remote:?}");
        assert!(remote[0].contains("[agent]"), "{}", remote[0]);
        assert!(remote[0].contains("llm.home.example"), "{}", remote[0]);
        // The default endpoint has no `locality` setting to point at.
        assert!(!remote[0].contains("locality = "), "{}", remote[0]);
    }

    /// 2.0 (local-only): a non-local URL on the default or any endpoint is
    /// fatal, with aivyx-route's text.
    #[test]
    fn a_non_local_routing_url_is_fatal() {
        let err = issues(
            &RoutingConfig::default(),
            ProviderKind::Ollama,
            Some("https://ollama.example.com"),
        )
        .unwrap_err();
        assert!(err.starts_with("[routing] endpoint `default`: https://ollama.example.com/ is not local (resolves to a public address 93.184.216.34)"), "{err}");
        assert!(err.contains("aivyx is local-only"), "{err}");
        let cfg = parse(
            "[routing]\n[routing.endpoints.groq]\nkind = \"openai_compat\"\n\
             base_url = \"https://api.groq.com/openai/v1\"\n",
        );
        let err = issues(&cfg, ProviderKind::Ollama, None).unwrap_err();
        assert!(err.contains("endpoint `groq`") && err.contains("(cloud host)"), "{err}");
        let cfg = parse(
            "[routing]\n[routing.endpoints.lan]\nkind = \"ollama\"\n\
             base_url = \"http://llm.home.example:11434\"\nlocality = \"local\"\n",
        );
        let mut checked = cfg.clone();
        let mut default = default_endpoint(ProviderKind::Ollama, None);
        verify_local_issues_with(&mut checked, &mut default, &Stub).unwrap();
        assert_eq!(
            checked.endpoints["lan"].effective_locality(),
            Locality::Local,
            "a DNS-local override is verified"
        );
    }

    #[test]
    fn a_local_kind_at_a_hosted_address_is_a_shared_endpoint() {
        let groq = parse(
            "[routing]\nenabled = true\n[routing.endpoints.groq]\nkind = \"openai_compat\"\n\
             base_url = \"https://api.groq.com/openai/v1\"\n",
        );
        let err = check_routing_config(&groq, &escalation(EscalationMode::Never)).unwrap_err();
        assert!(err.contains("groq"), "{err}");
        assert!(err.contains("api.groq.com"), "{err}");
        assert!(err.contains("[routing.escalation] mode"), "{err}");
        assert!(escalation_active(Some(&groq), &escalation(EscalationMode::Ask)));

        let urlless = parse("[routing.endpoints.box]\nkind = \"openai_compat\"\n");
        let err = check_routing_config(&urlless, &escalation(EscalationMode::Never)).unwrap_err();
        assert!(err.contains("no base_url"), "{err}");

        // The operator marks a LAN box with a public-looking name local.
        // (2.0: honoured once `verify_local` confirmed it resolves local.)
        let mut marked = parse(
            "[routing]\nenabled = true\n[routing.endpoints.gpu]\nkind = \"ollama\"\n\
             base_url = \"http://gpu.example.com:11434\"\nlocality = \"local\"\n",
        );
        assert!(check_routing_config(&marked, &escalation(EscalationMode::Never)).is_err());
        verify_local_issues_with(
            &mut marked,
            &mut default_endpoint(ProviderKind::Ollama, None),
            &Stub,
        )
        .unwrap();
        assert!(check_routing_config(&marked, &escalation(EscalationMode::Never)).is_ok());
        assert!(!escalation_active(Some(&marked), &escalation(EscalationMode::Ask)));
    }

    #[test]
    fn the_cloud_endpoint_error_names_only_the_host() {
        let cfg = parse(
            "[routing]\nenabled = true\n[routing.endpoints.gw]\nkind = \"openai_compat\"\n\
             base_url = \"https://user:s3cret@api.example.com/v1?key=abc\"\n",
        );
        let err = check_routing_config(&cfg, &escalation(EscalationMode::Never)).unwrap_err();
        assert!(err.contains("`api.example.com`"), "{err}");
        for leaked in ["s3cret", "user", "key=abc", "/v1"] {
            assert!(!err.contains(leaked), "{leaked} leaked: {err}");
        }
    }

    #[test]
    fn the_operators_own_backend_is_probed_at_a_local_address() {
        let backend =
            operator_backend(EndpointKind::Lemonade, "http://192.168.1.4:13305/api".into());
        assert_eq!(backend.base_url(), Some("http://192.168.1.4:13305/api"));
        assert_eq!(backend.effective_locality(), Locality::Local);
        // aivyx-route 0.2.0: a `local` override on a name that is not local
        // by spelling is honoured only after `verify_local`, so it fails
        // closed here (and discovery refuses a non-local one anyway).
        let named =
            operator_backend(EndpointKind::Lemonade, "https://lemonade.example.com/api".into());
        assert_eq!(named.effective_locality(), Locality::Shared);
    }

    fn escalation(mode: EscalationMode) -> EscalationConfig {
        EscalationConfig {
            mode,
            ..EscalationConfig::default()
        }
    }

    /// Escalation at its default (`ask`).
    fn shared_access() -> SharedAccess {
        SharedAccess {
            escalation: EscalationConfig::default(),
            ..SharedAccess::default()
        }
    }

    #[test]
    fn escalation_is_active_only_with_a_shared_endpoint_and_a_non_never_mode() {
        let cloud =
            parse("[routing]\nenabled = true\n[routing.endpoints.claude]\nkind = \"openai_compat\"\nbase_url = \"http://10.0.0.7:8000\"\nlocality = \"shared\"\n");
        let local = parse(
            "[routing]\nenabled = true\n[routing.endpoints.box]\nkind = \"ollama\"\n\
             base_url = \"http://127.0.0.1:11434\"\n",
        );
        for mode in [EscalationMode::Ask, EscalationMode::Auto] {
            assert!(
                escalation_active(Some(&cloud), &escalation(mode)),
                "{mode:?}"
            );
            assert!(
                !escalation_active(Some(&local), &escalation(mode)),
                "{mode:?}"
            );
            assert!(!escalation_active(None, &escalation(mode)), "{mode:?}");
        }
        assert!(!escalation_active(
            Some(&cloud),
            &escalation(EscalationMode::Never)
        ));
        let disabled = RoutingConfig {
            enabled: false,
            ..cloud.clone()
        };
        assert!(!escalation_active(
            Some(&disabled),
            &escalation(EscalationMode::Ask)
        ));
    }

    #[test]
    fn shared_endpoints_need_escalation_and_the_reserved_name_is_rejected() {
        let never = escalation(EscalationMode::Never);
        // 2.0: "cloud" is an endpoint the operator marked `locality = "shared"`.
        let cfg = parse(
            "[routing.endpoints.claude]\nkind = \"openai_compat\"\n\
             base_url = \"http://10.0.0.7:8000\"\nlocality = \"shared\"\n",
        );
        let err = check_routing_config(&cfg, &never).unwrap_err();
        assert!(err.contains("claude"), "{err}");
        assert!(err.contains("[routing.escalation] mode"), "{err}");
        for mode in [EscalationMode::Ask, EscalationMode::Auto] {
            assert!(check_routing_config(&cfg, &escalation(mode)).is_ok(), "{mode:?}");
        }

        for mode in [EscalationMode::Never, EscalationMode::Ask] {
            let cfg = parse("[routing.endpoints.default]\nkind = \"ollama\"\n");
            let err = check_routing_config(&cfg, &escalation(mode)).unwrap_err();
            assert!(err.contains("reserved"), "{err}");

            // Local endpoints never need escalation.
            let cfg = parse("[routing.endpoints.gpu]\nkind = \"ollama\"\n");
            assert!(check_routing_config(&cfg, &escalation(mode)).is_ok());
        }
    }

    #[test]
    fn the_configured_model_becomes_an_implicit_roster_entry() {
        let cfg = parse("[[routing.models]]\nid = \"other\"\n");
        let c = effective_routing_config(&cfg, "qwen3:8b");
        let ids: Vec<(&str, Option<&str>)> = c
            .models
            .iter()
            .map(|m| (m.id.as_str(), m.endpoint.as_deref()))
            .collect();
        assert_eq!(ids, vec![("other", None), ("qwen3:8b", None)]);
    }

    #[test]
    fn an_existing_entry_for_the_configured_model_is_not_duplicated() {
        for endpoint in ["", "endpoint = \"default\"\n"] {
            let cfg = parse(&format!(
                "[[routing.models]]\nid = \"qwen3:8b\"\n{endpoint}tier = \"small\"\n"
            ));
            assert_eq!(
                effective_routing_config(&cfg, "qwen3:8b").models.len(),
                1,
                "{endpoint:?}"
            );
        }
        // The same id on another endpoint is a different model.
        let cfg = parse("[[routing.models]]\nid = \"qwen3:8b\"\nendpoint = \"gpu\"\n");
        assert_eq!(effective_routing_config(&cfg, "qwen3:8b").models.len(), 2);
    }

    /// Sends one request through `provider` to a one-shot local HTTP
    /// listener and returns the request line it received.
    async fn request_line(
        listener: tokio::net::TcpListener,
        provider: Arc<dyn LlmProvider>,
    ) -> String {
        let server = tokio::spawn(async move {
            let (mut sock, _) = listener.accept().await.unwrap();
            let mut buf = Vec::new();
            let mut chunk = [0u8; 4096];
            while !buf.windows(4).any(|w| w == b"\r\n\r\n") {
                let n = sock.read(&mut chunk).await.unwrap();
                if n == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            sock.write_all(
                b"HTTP/1.1 400 Bad Request\r\ncontent-length: 0\r\nconnection: close\r\n\r\n",
            )
            .await
            .unwrap();
            let text = String::from_utf8_lossy(&buf).into_owned();
            text.lines().next().unwrap_or_default().to_string()
        });
        let messages = [aivyx_llm::LlmMessage::user_text("hi")];
        let request = aivyx_llm::LlmRequest {
            model: "m",
            system: None,
            messages: &messages,
            tools: &[],
            max_tokens: 8,
            temperature: None,
            id_slot: None,
            slot_hint: None,
            route: None,
            no_thinking: false,
        };
        let _ = provider
            .chat_stream(request, &aivyx_core::CancellationToken::new())
            .await;
        server.await.unwrap()
    }

    #[tokio::test]
    async fn the_factory_builds_a_provider_per_endpoint_kind() {
        for (kind, suffix, expected) in [
            // Native Ollama API (`/api/show` for auto num_ctx, then `/api/chat`).
            (EndpointKind::Ollama, "", "POST /api/"),
            (
                EndpointKind::OpenaiCompat,
                "/v1",
                "POST /v1/chat/completions ",
            ),
            (EndpointKind::LlamaRouter, "/", "POST /v1/chat/completions "),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let base = format!("http://{}{suffix}", listener.local_addr().unwrap());
            let mut cfg = RoutingConfig::default();
            cfg.endpoints
                .insert("gpu".into(), endpoint(kind, Some(&base)));
            let provider =
                provider_factory(&cfg)(&EndpointRef::new("gpu")).unwrap();
            let line = request_line(listener, provider).await;
            assert!(line.starts_with(expected), "{kind:?}: {line}");
        }
    }

    /// Lemonade's base URL is the `.../api` form discovery and residency
    /// use; the OpenAI-compatible provider appends `/v1/chat/completions`.
    #[tokio::test]
    async fn the_factory_builds_a_lemonade_provider_under_its_api_prefix() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}/api", listener.local_addr().unwrap());
        let mut cfg = RoutingConfig::default();
        cfg.endpoints
            .insert("npu".into(), endpoint(EndpointKind::Lemonade, Some(&base)));
        let provider =
            provider_factory(&cfg)(&EndpointRef::new("npu")).unwrap();
        let line = request_line(listener, provider).await;
        assert!(line.starts_with("POST /api/v1/chat/completions "), "{line}");
    }

    #[test]
    fn the_factory_errors_for_unknown_or_urlless_endpoints() {
        let mut cfg = RoutingConfig::default();
        cfg.endpoints
            .insert("bare".into(), endpoint(EndpointKind::OpenaiCompat, None));
        let factory = provider_factory(&cfg);
        let err = factory(&EndpointRef::new("nowhere")).err().unwrap();
        assert!(err.contains("nowhere"), "{err}");
        let err = factory(&EndpointRef::new("bare")).err().unwrap();
        assert!(err.contains("bare") && err.contains("base_url"), "{err}");
    }

    fn profiles(entries: &[(&str, &str, &[Capability], &[Capability])]) -> Vec<ModelProfile> {
        entries
            .iter()
            .map(|(ep, id, known, unknown)| {
                let mut p = ModelProfile::new(*id, EndpointRef::new(*ep));
                p.capabilities.extend(known.iter().copied());
                p.unknown_capabilities.extend(unknown.iter().copied());
                p
            })
            .collect()
    }

    #[test]
    fn an_undeclared_default_model_is_warned_about() {
        use Capability::{Completion, Tools};
        let default = key("default", "qwen3:8b");
        let ps = profiles(&[
            ("default", "qwen3:8b", &[], &[Completion, Tools]),
            ("gpu", "coder", &[Completion, Tools], &[]),
        ]);
        let warning = backend_caps_undeclared_warning(&ps, &default).expect("should warn");
        assert!(warning.contains("qwen3:8b"), "{warning}");
        assert!(warning.contains("[[routing.models]]"), "{warning}");
        assert!(warning.contains("capabilities"), "{warning}");

        let ps = profiles(&[
            ("default", "qwen3:8b", &[Completion, Tools], &[]),
            ("gpu", "coder", &[Completion, Tools], &[]),
        ]);
        assert_eq!(backend_caps_undeclared_warning(&ps, &default), None);

        let ps = profiles(&[
            ("default", "qwen3:8b", &[], &[Completion, Tools]),
            ("gpu", "coder", &[], &[Tools]),
        ]);
        assert_eq!(backend_caps_undeclared_warning(&ps, &default), None);
    }

    #[tokio::test]
    async fn routing_off_returns_the_same_provider() {
        let provider = unused_provider();
        let (wrapped, routed) = wrap_with_routing(
            None,
            &SharedAccess::default(),
            ProviderKind::Ollama,
            None,
            "qwen3:8b",
            Arc::clone(&provider),
            None,
            DefaultResidency::None,
        )
        .await
        .unwrap();
        assert!(Arc::ptr_eq(&wrapped, &provider));
        assert!(routed.is_none());

        // Present but disabled is the same as absent.
        let cfg = parse("[routing]\n[[routing.models]]\nid = \"x\"\n");
        assert!(!cfg.enabled);
        let (wrapped, routed) = wrap_with_routing(
            Some(&cfg),
            &SharedAccess::default(),
            ProviderKind::Ollama,
            None,
            "qwen3:8b",
            Arc::clone(&provider),
            None,
            DefaultResidency::None,
        )
        .await
        .unwrap();
        assert!(Arc::ptr_eq(&wrapped, &provider));
        assert!(routed.is_none());
    }

    #[tokio::test]
    async fn routing_on_without_discovery_offers_the_roster() {
        let cfg = parse(
            "[routing]\nenabled = true\ndiscover = false\n\
             [[routing.models]]\nid = \"qwen3:32b\"\ntier = \"large\"\n",
        );
        let provider = unused_provider();
        let (wrapped, routed) = wrap_with_routing(
            Some(&cfg),
            &SharedAccess::default(),
            ProviderKind::Ollama,
            None,
            "qwen3:8b",
            Arc::clone(&provider),
            None,
            DefaultResidency::None,
        )
        .await
        .unwrap();
        let routed = routed.expect("routing is on");
        assert!(!Arc::ptr_eq(&wrapped, &provider));
        assert_eq!(routed.default_key(), &key("default", "qwen3:8b"));
        let keys: Vec<String> = routed
            .router()
            .profiles()
            .iter()
            .map(|p| p.key().to_string())
            .collect();
        assert_eq!(keys, vec!["qwen3:32b@default", "qwen3:8b@default"]);
    }

    async fn plan_on_default(kind: ProviderKind, base_url: Option<&str>) -> Result<ModelKey, String> {
        let cfg = parse(
            "[routing]\nenabled = true\ndiscover = false\n\
             [[routing.models]]\nid = \"claude-big\"\ntier = \"large\"\nlocality = \"shared\"\n\
             capabilities = [\"completion\", \"tools\"]\ncontext_window = 200000\n",
        );
        let (_, routed) = wrap_with_routing(
            Some(&cfg),
            &SharedAccess::default(),
            kind,
            base_url,
            "claude-small",
            unused_provider(),
            None,
            DefaultResidency::None,
        )
        .await?;
        let routed = routed.unwrap();
        routed
            .router()
            .plan(&RouteQuery::new(TaskKind::Plan), std::time::Instant::now())
            .map(|plan| plan.chain[0].clone())
            .map_err(|e| e.to_string())
    }

    #[tokio::test]
    async fn a_local_provider_never_picks_a_shared_tagged_entry() {
        // 2.0: there is no cloud provider any more; on the local default a
        // cloud-tagged entry is never chosen — routing adds no cloud
        // destination the operator lacks.
        assert_ne!(
            plan_on_default(ProviderKind::Ollama, None).await,
            Ok(key("default", "claude-big"))
        );
    }

    #[tokio::test]
    async fn a_shared_endpoint_fails_startup_under_mode_never() {
        let cfg =
            parse("[routing]\nenabled = true\n[routing.endpoints.claude]\nkind = \"openai_compat\"\nbase_url = \"http://10.0.0.7:8000\"\nlocality = \"shared\"\n");
        let never = SharedAccess {
            escalation: escalation(EscalationMode::Never),
            ..shared_access()
        };
        for (access, expected) in [(&never, "[routing.escalation] mode")] {
            let err = wrap_with_routing(
                Some(&cfg),
                access,
                ProviderKind::Ollama,
                None,
                "qwen3:8b",
                unused_provider(),
                None,
                DefaultResidency::None,
            )
            .await
            .err()
            .unwrap();
            assert!(err.contains(expected), "{err}");
        }
    }

    /// Until escalation dispatch lands (a separate escalation router), a
    /// configured shared endpoint's models stay out of the local router:
    /// routing behaves exactly as 3a's.
    struct NoTaint;

    #[async_trait::async_trait]
    impl aivyx_llm::EscalationGuard for NoTaint {
        async fn taint(&self, _session: &str) -> Option<String> {
            None
        }
        fn consented(&self, _session: &str) -> bool {
            false
        }
    }

    #[tokio::test]
    async fn a_roster_entry_on_an_unconfigured_endpoint_never_reaches_the_local_router() {
        // A typo'd endpoint's model (fail-closed Cloud locality from merge)
        // must not be a candidate.
        let cfg = parse(
            "[routing]\nenabled = true\ndiscover = false\n\
             [[routing.models]]\nid = \"mystery\"\nendpoint = \"nowhere\"\ntier = \"large\"\n",
        );
        let (_, routed) = wrap_with_routing(
            Some(&cfg),
            &shared_access(),
            ProviderKind::Ollama,
            None,
            "claude-small",
            unused_provider(),
            None,
            DefaultResidency::None,
        )
        .await
        .unwrap();
        let keys: Vec<String> = routed
            .expect("routing is on")
            .router()
            .profiles()
            .iter()
            .map(|p| p.key().to_string())
            .collect();
        assert_eq!(keys, vec!["claude-small@default"]);
    }

    #[tokio::test]
    async fn without_a_shared_endpoint_no_escalation_is_attached_even_with_a_guard() {
        let cfg = parse(
            "[routing]\nenabled = true\ndiscover = false\n\
             [[routing.models]]\nid = \"qwen3:32b\"\ntier = \"large\"\n",
        );
        let access = SharedAccess {
            escalation_guard: Some(Arc::new(NoTaint)),
            ..shared_access()
        };
        let (_, routed) = wrap_with_routing(
            Some(&cfg),
            &access,
            ProviderKind::Ollama,
            None,
            "qwen3:8b",
            unused_provider(),
            None,
            DefaultResidency::None,
        )
        .await
        .unwrap();
        let routed = routed.expect("routing is on");
        assert!(routed.escalation_settings().is_none());
        assert!(routed.escalation_candidates().is_empty());
    }

    #[tokio::test]
    async fn escalation_gets_the_shared_endpoint_models_only_with_a_guard() {
        let cfg = parse(
            "[routing]\nenabled = true\ndiscover = false\n\
             [routing.endpoints.claude]\nkind = \"openai_compat\"\nbase_url = \"http://10.0.0.7:8000\"\nlocality = \"shared\"\n\
             [[routing.models]]\nid = \"claude-big\"\nendpoint = \"claude\"\ntier = \"large\"\n\
             capabilities = [\"completion\", \"tools\"]\n",
        );
        let with_guard = SharedAccess {
            escalation_guard: Some(Arc::new(NoTaint)),
            ..shared_access()
        };
        for (access, expected) in [
            (with_guard, vec!["claude-big@claude".to_string()]),
            (shared_access(), vec![]),
        ] {
            let (_, routed) = wrap_with_routing(
                Some(&cfg),
                &access,
                ProviderKind::Ollama,
                None,
                "qwen3:8b",
                unused_provider(),
                None,
                DefaultResidency::None,
            )
            .await
            .unwrap();
            let routed = routed.expect("routing is on");
            let cloud: Vec<String> = routed
                .escalation_candidates()
                .iter()
                .map(|p| p.key().to_string())
                .collect();
            assert_eq!(cloud, expected);
            // Never on the local router.
            assert!(
                routed
                    .router()
                    .profiles()
                    .iter()
                    .all(|p| p.endpoint.as_str() != "claude")
            );
        }
    }

    #[tokio::test]
    async fn escalation_on_failure_reflects_the_configured_flag() {
        let cfg = parse(
            "[routing]\nenabled = true\ndiscover = false\n\
             [routing.endpoints.claude]\nkind = \"openai_compat\"\nbase_url = \"http://10.0.0.7:8000\"\nlocality = \"shared\"\n\
             [[routing.models]]\nid = \"claude-big\"\nendpoint = \"claude\"\ntier = \"large\"\n\
             capabilities = [\"completion\", \"tools\"]\n",
        );
        for (on_failure, expected) in [(true, Some(true)), (false, Some(false))] {
            let access = SharedAccess {
                escalation: EscalationConfig {
                    on_failure,
                    ..EscalationConfig::default()
                },
                escalation_guard: Some(Arc::new(NoTaint)),
                ..shared_access()
            };
            let (_, routed) = wrap_with_routing(
                Some(&cfg),
                &access,
                ProviderKind::Ollama,
                None,
                "qwen3:8b",
                unused_provider(),
                None,
                DefaultResidency::None,
            )
            .await
            .unwrap();
            let routed = routed.expect("routing is on");
            assert_eq!(
                routed.escalation_on_failure(),
                expected,
                "on_failure={on_failure}"
            );
        }
    }

    #[tokio::test]
    async fn shared_endpoint_models_are_kept_out_of_the_local_router() {
        let local = "[routing]\nenabled = true\ndiscover = false\n\
             [[routing.models]]\nid = \"qwen3:32b\"\ntier = \"large\"\n";
        let with_cloud = format!(
            "{local}[routing.endpoints.claude]\nkind = \"openai_compat\"\nbase_url = \"http://10.0.0.7:8000\"\nlocality = \"shared\"\n\
             [[routing.models]]\nid = \"claude-big\"\nendpoint = \"claude\"\ntier = \"large\"\n\
             capabilities = [\"completion\", \"tools\"]\ncontext_window = 200000\n"
        );
        let mut keys_per_config = Vec::new();
        for src in [local.to_string(), with_cloud] {
            let cfg = parse(&src);
            let (_, routed) = wrap_with_routing(
                Some(&cfg),
                &shared_access(),
                ProviderKind::Ollama,
                None,
                "qwen3:8b",
                unused_provider(),
                None,
                DefaultResidency::None,
            )
            .await
            .unwrap();
            let routed = routed.expect("routing is on");
            let keys: Vec<String> = routed
                .router()
                .profiles()
                .iter()
                .map(|p| p.key().to_string())
                .collect();
            keys_per_config.push(keys);
        }
        assert_eq!(
            keys_per_config[0],
            vec!["qwen3:32b@default", "qwen3:8b@default"]
        );
        assert_eq!(keys_per_config[1], keys_per_config[0]);
    }

    /// 2.0 (local-only): a hosted endpoint is no escalation target any more —
    /// startup refuses it with aivyx-route's text.
    #[tokio::test]
    async fn a_hosted_endpoint_fails_startup() {
        let cfg = parse(
            "[routing]\nenabled = true\ndiscover = false\n\
             [routing.endpoints.groq]\nkind = \"openai_compat\"\n\
             base_url = \"https://api.groq.com/openai/v1\"\n\
             [[routing.models]]\nid = \"llama-3.3-70b\"\nendpoint = \"groq\"\ntier = \"large\"\n",
        );
        let err = wrap_with_routing(
            Some(&cfg),
            &shared_access(),
            ProviderKind::Ollama,
            None,
            "qwen3:8b",
            unused_provider(),
            None,
            DefaultResidency::None,
        )
        .await
        .err()
        .unwrap();
        assert!(err.contains("endpoint `groq`"), "{err}");
        assert!(err.contains("(cloud host)"), "{err}");
        assert!(err.contains("aivyx is local-only"), "{err}");
    }

    #[tokio::test]
    async fn a_public_default_backend_fails_startup() {
        // An IP literal, so no lookup is made.
        let err = plan_on_default(ProviderKind::Ollama, Some("http://93.184.216.34:11434"))
            .await
            .unwrap_err();
        assert!(err.contains("endpoint `default`"), "{err}");
        assert!(err.contains("resolves to a public address 93.184.216.34"), "{err}");
        assert_ne!(
            plan_on_default(ProviderKind::Ollama, Some("http://192.168.1.20:11434")).await,
            Ok(key("default", "claude-big"))
        );
    }

    #[test]
    fn render_status_prints_one_line_per_candidate_and_marks_the_default() {
        use Capability::{Completion, Tools, Vision};
        let mut ps = profiles(&[
            ("default", "qwen3:8b", &[Completion], &[Tools]),
            ("gpu", "coder", &[Completion, Tools], &[Vision]),
        ]);
        ps[1].tier = aivyx_route::Tier::Large;
        ps[1].context_window = Some(32_768);
        ps[1].availability = aivyx_route::Availability::Available;
        let text = render_status(&ps, &key("default", "qwen3:8b"), Some("heads up"));

        let default = text
            .lines()
            .find(|l| l.contains("qwen3:8b@default"))
            .unwrap();
        assert!(default.starts_with("* "), "{default}");
        assert!(default.contains("completion tools?"), "{default}");
        assert!(default.contains("ctx ?"), "{default}");
        let coder = text.lines().find(|l| l.contains("coder@gpu")).unwrap();
        assert!(coder.starts_with("  "), "{coder}");
        assert!(coder.contains("large"), "{coder}");
        assert!(coder.contains("completion tools vision?"), "{coder}");
        assert!(coder.contains("ctx 32768"), "{coder}");
        assert!(coder.contains("available"), "{coder}");
        assert_eq!(
            text.lines().filter(|l| l.contains('@')).count(),
            2,
            "{text}"
        );
        assert!(text.contains("heads up"), "{text}");
    }

    #[test]
    fn render_status_says_when_no_capability_is_known() {
        let ps = profiles(&[("default", "m", &[], &[])]);
        let text = render_status(&ps, &key("default", "m"), None);
        assert!(text.contains("no known capabilities"), "{text}");
    }

    #[test]
    fn render_residency_says_no_signal_when_snapshot_is_empty() {
        let ps = profiles(&[("default", "m", &[], &[])]);
        let text = render_residency(&ResidencySnapshot::default(), &ps);
        assert_eq!(
            text,
            "Residency: no signal — every model ranks as if it needs a load.\n"
        );
    }

    /// Final review M2 — a non-empty snapshot (roster-only entries, or
    /// only `slots` set) that still says nothing about any candidate here
    /// and carries no VRAM figure must print the same "no signal" sentence,
    /// not a bare "Residency:" header.
    #[test]
    fn render_residency_says_no_signal_when_nothing_matches_a_candidate() {
        let ps = profiles(&[("default", "m", &[], &[])]);
        let mut snapshot = ResidencySnapshot::default();
        snapshot
            .models
            .insert(key("gpu", "other"), aivyx_route::ModelResidency::Loaded { vram_bytes: None });
        let text = render_residency(&snapshot, &ps);
        assert_eq!(
            text,
            "Residency: no signal — every model ranks as if it needs a load.\n"
        );
    }

    #[test]
    fn render_residency_groups_candidates_and_reports_vram() {
        use aivyx_route::Vram;

        let ps = profiles(&[
            ("default", "small", &[], &[]),
            ("gpu", "big", &[], &[]),
            ("gpu", "huge", &[], &[]),
        ]);
        let mut snapshot = ResidencySnapshot::default();
        snapshot
            .resident_endpoints
            .insert(EndpointRef::new("default"));
        snapshot.models.insert(
            key("gpu", "big"),
            aivyx_route::ModelResidency::NotLoaded {
                size_bytes: Some(4 << 30),
            },
        );
        snapshot.models.insert(
            key("gpu", "huge"),
            aivyx_route::ModelResidency::NotLoaded {
                size_bytes: Some(64 << 30),
            },
        );
        snapshot.vram = Some(Vram {
            total_bytes: 24u64 << 30,
            used_bytes: 9u64 << 30,
        });

        let text = render_residency(&snapshot, &ps);
        assert!(text.contains("small@default"), "{text}");
        let loaded = text.lines().find(|l| l.contains("small@default")).unwrap();
        assert!(loaded.contains("loaded"), "{loaded}");
        let needs = text.lines().find(|l| l.contains("big@gpu")).unwrap();
        assert!(needs.contains("needs load"), "{needs}");
        let wont_fit = text.lines().find(|l| l.contains("huge@gpu")).unwrap();
        assert!(wont_fit.contains("may not fit"), "{wont_fit}");
        assert!(
            text.contains("VRAM: 9.0 GiB used of 24.0 GiB (15.0 GiB available for a load)"),
            "{text}"
        );
    }

    fn sample_entry(seq: u64, secs_ago: u64, session: Option<&str>) -> RoutedEntry {
        RoutedEntry {
            seq,
            appended_at: std::time::UNIX_EPOCH + std::time::Duration::from_secs(10_000 - secs_ago),
            session_id: session.map(str::to_string),
            model: format!("m{seq}@gpu"),
            task: "chat".into(),
            reason: format!("reason {seq}"),
        }
    }

    #[test]
    fn render_explain_lists_decisions_in_the_given_order_with_reasons() {
        let now = std::time::UNIX_EPOCH + std::time::Duration::from_secs(10_000);
        let text = render_explain(
            &[
                sample_entry(9, 30, Some("sess-1")),
                sample_entry(4, 7_200, None),
            ],
            now,
        );
        let first = text.find("m9@gpu").expect("newest listed");
        let second = text.find("m4@gpu").expect("older listed");
        assert!(first < second, "{text}");
        assert!(text.contains("#9"), "{text}");
        assert!(text.contains("30s ago"), "{text}");
        assert!(text.contains("2h ago"), "{text}");
        assert!(text.contains("chat"), "{text}");
        assert!(
            text.contains("reason 9") && text.contains("reason 4"),
            "{text}"
        );
        assert!(text.contains("sess-1"), "{text}");
    }

    #[test]
    fn render_explain_with_no_decisions_says_so() {
        let text = render_explain(&[], std::time::SystemTime::now());
        assert!(text.contains("no routing decisions recorded"), "{text}");
    }
    #[test]
    fn only_model_routed_entries_are_extracted() {
        let entry = |seq, event| SignedEntry {
            seq,
            appended_at: std::time::UNIX_EPOCH,
            event,
            prev_mac: [0; 32],
            mac: [0; 32],
        };
        let routed = entry(
            3,
            AuditEvent::ModelRouted {
                session_id: None,
                model: "big@gpu".into(),
                task: "plan".into(),
                reason: "plan prefers a large model".into(),
            },
        );
        let got = routed_entry(&routed).expect("ModelRouted is extracted");
        assert_eq!(got.seq, 3);
        assert_eq!(got.model, "big@gpu");
        assert_eq!(got.task, "plan");
        assert_eq!(got.session_id, None);

        let other = entry(
            4,
            AuditEvent::ModelRouted {
                session_id: Some("s".into()),
                model: "m".into(),
                task: "chat".into(),
                reason: "r".into(),
            },
        );
        assert_eq!(
            routed_entry(&other).unwrap().session_id.as_deref(),
            Some("s")
        );
        let unrelated = entry(
            5,
            AuditEvent::LlmCost {
                turn_id: aivyx_core::TurnId::new(),
                model: "m".into(),
                usage: Default::default(),
            },
        );
        assert_eq!(routed_entry(&unrelated), None);
    }

    #[test]
    fn escalation_consent_and_taint_entries_are_extracted_without_content() {
        let entry = |seq, event| SignedEntry {
            seq,
            appended_at: std::time::UNIX_EPOCH,
            event,
            prev_mac: [0; 32],
            mac: [0; 32],
        };
        let esc = routed_entry(&entry(
            7,
            AuditEvent::CloudEscalation {
                session_id: Some("s".into()),
                model: Some("claude@cloud".into()),
                trigger: "no_local_candidate".into(),
                mode: "ask".into(),
                outcome: "consent_requested".into(),
                payload_hash: "ab".repeat(32),
            },
        ))
        .expect("CloudEscalation is extracted");
        assert_eq!(esc.task, "escalation");
        assert_eq!(esc.model, "claude@cloud");
        assert_eq!(esc.session_id.as_deref(), Some("s"));
        assert!(esc.reason.contains("consent_requested"), "{}", esc.reason);
        assert!(esc.reason.contains("no_local_candidate"), "{}", esc.reason);
        assert!(esc.reason.contains("ask"), "{}", esc.reason);

        let blocked = routed_entry(&entry(
            8,
            AuditEvent::CloudEscalation {
                session_id: Some("s".into()),
                model: None,
                trigger: "tier".into(),
                mode: "auto".into(),
                outcome: "blocked_taint".into(),
                payload_hash: "cd".repeat(32),
            },
        ))
        .unwrap();
        assert_eq!(blocked.model, "-");

        let consent = routed_entry(&entry(
            9,
            AuditEvent::CloudConsentGranted {
                session_id: "s".into(),
                via: "chat".into(),
            },
        ))
        .unwrap();
        assert_eq!(consent.task, "consent");
        assert!(consent.reason.contains("chat"), "{}", consent.reason);

        let taint = routed_entry(&entry(
            10,
            AuditEvent::ConversationTainted {
                session_id: "s".into(),
                reason: "gmail.search output".into(),
            },
        ))
        .unwrap();
        assert_eq!(taint.task, "taint");
        assert!(taint.reason.contains("gmail.search output"), "{}", taint.reason);
    }

    #[test]
    fn render_status_lists_escalation_settings_and_shared_candidates() {
        let mut claude = ModelProfile::new("claude-big", EndpointRef::new("claude"));
        claude.capabilities.insert(Capability::Tools);
        for (on_failure, marker) in [(false, "on_failure: off"), (true, "on_failure: on")] {
            let esc = EscalationConfig {
                mode: EscalationMode::Ask,
                no_local_candidate: true,
                tiers: vec!["plan".into()],
                on_failure,
            };
            let text = render_escalation(&esc, &[claude.clone()]);
            assert!(text.contains("mode ask"), "{text}");
            assert!(text.contains("no_local_candidate"), "{text}");
            assert!(text.contains("plan"), "{text}");
            assert!(text.contains("claude-big@claude"), "{text}");
            assert!(text.contains("/allow-shared"), "{text}");
            assert!(text.contains(marker), "{text}");
        }
    }

    #[test]
    fn render_classifier_shows_on_with_its_timeout_or_off() {
        let on = ClassifierConfig {
            enabled: true,
            timeout_ms: 2000,
        };
        assert!(render_classifier(&on).contains("classifier: on (timeout 2000ms)"));
        let off = ClassifierConfig {
            enabled: false,
            ..on
        };
        assert!(render_classifier(&off).contains("classifier: off"));
    }

    #[tokio::test]
    async fn wrap_with_routing_enables_the_classifier_only_when_configured() {
        let cfg = parse("[routing]\nenabled = true\ndiscover = false\n");
        for (enabled, expected) in [(true, true), (false, false)] {
            let access = SharedAccess {
                classifier: ClassifierConfig {
                    enabled,
                    timeout_ms: 1500,
                },
                ..SharedAccess::default()
            };
            let (_, routed) = wrap_with_routing(
                Some(&cfg),
                &access,
                ProviderKind::Ollama,
                None,
                "qwen3:8b",
                unused_provider(),
                None,
                DefaultResidency::None,
            )
            .await
            .unwrap();
            assert_eq!(
                routed.expect("routing is on").classifier_enabled(),
                expected,
                "enabled = {enabled}"
            );
        }
    }

    #[test]
    fn routed_ollama_windows_declared_or_not_are_capped_at_the_served_num_ctx() {
        let cfg = parse(
            "[routing.endpoints.box]\nkind = \"ollama\"\nbase_url = \"http://127.0.0.1:11434\"\n\
             [routing.endpoints.gpu]\nkind = \"openai_compat\"\nbase_url = \"http://127.0.0.1:8080\"\n\
             [[routing.models]]\nid = \"declared\"\nendpoint = \"box\"\ncontext_window = 65536\n\
             [[routing.models]]\nid = \"lowered\"\nendpoint = \"box\"\ncontext_window = 4096\n",
        );
        let with_window = |endpoint: &str, id: &str, window: Option<u32>| {
            let mut p = ModelProfile::new(id, EndpointRef::new(endpoint));
            p.context_window = window;
            p
        };
        let mut profiles = vec![
            with_window("box", "big", Some(131_072)),
            with_window("box", "small", Some(8_192)),
            with_window("box", "unknown", None),
            // Roster windows arrive merged into the profile.
            with_window("box", "declared", Some(65_536)),
            with_window("box", "lowered", Some(4_096)),
            with_window("gpu", "big", Some(131_072)),
            with_window("default", "big", Some(131_072)),
        ];
        clamp_ollama_windows(&mut profiles, &cfg);

        let windows: Vec<Option<u32>> = profiles.iter().map(|p| p.context_window).collect();
        let cap = aivyx_llm::ollama::AUTO_NUM_CTX_CAP;
        assert_eq!(
            windows,
            vec![
                Some(cap),
                Some(8_192),
                None,
                Some(cap),
                Some(4_096),
                Some(131_072),
                Some(131_072),
            ]
        );
    }

    #[test]
    fn default_residency_follows_the_provider() {
        use DefaultResidency as D;
        let d = |kind, url| default_residency(kind, url, "http://127.0.0.1:8899/");
        assert_eq!(d(ProviderKind::Ollama, None), D::Ollama("http://localhost:11434".into()));
        assert_eq!(
            d(ProviderKind::Ollama, Some("http://gpu:11434/v1")),
            D::Ollama("http://gpu:11434".into())
        );
        assert_eq!(d(ProviderKind::LlamaCpp, None), D::LlamaServer("http://127.0.0.1:8080".into()));
        assert_eq!(d(ProviderKind::MistralRs, None), D::Resident);
        assert_eq!(d(ProviderKind::Broker, None), D::Broker("http://127.0.0.1:8899".into()));
        assert_eq!(d(ProviderKind::Jan, None), D::None);
        assert_eq!(
            d(ProviderKind::Lemonade, None),
            D::Lemonade("http://127.0.0.1:13305/api".into())
        );
        assert_eq!(
            d(ProviderKind::Lemonade, Some("http://npu:13305/api/")),
            D::Lemonade("http://npu:13305/api".into())
        );
        assert_eq!(d(ProviderKind::OpenAi, Some("http://127.0.0.1:1234/v1")), D::None);
    }

    #[test]
    fn residency_sources_add_the_default_endpoints_own_signal() {
        let mut config = RoutingConfig::default();
        config.endpoints.insert("gpu".into(), endpoint(EndpointKind::Ollama, Some("http://gpu:11434")));
        let s = ResidencySources::new(&config, DefaultResidency::LlamaServer("http://x:8080".into()));
        let names: Vec<(String, EndpointKind)> =
            s.endpoints.iter().map(|(e, c)| (e.to_string(), c.kind)).collect();
        assert_eq!(
            names,
            [("gpu".to_string(), EndpointKind::Ollama), ("default".to_string(), EndpointKind::LlamaRouter)]
        );
        assert!(s.is_active());
        // Nothing to read ⇒ inactive: no task is spawned.
        let idle = ResidencySources::new(&RoutingConfig::default(), DefaultResidency::None);
        assert!(!idle.is_active());
        // An OpenAI-compatible routing endpoint is not a residency source.
        let mut compat = RoutingConfig::default();
        compat.endpoints.insert("c".into(), endpoint(EndpointKind::OpenaiCompat, Some("http://c")));
        assert!(!ResidencySources::new(&compat, DefaultResidency::None).is_active());
        // vram_bytes alone is a source.
        let vram = RoutingConfig {
            vram_bytes: Some(24 << 30),
            ..RoutingConfig::default()
        };
        assert!(ResidencySources::new(&vram, DefaultResidency::None).is_active());
    }

    #[tokio::test]
    async fn a_lemonade_default_is_a_residency_source_but_never_marked_resident() {
        // Port 1: nothing listens, so the poll reads nothing.
        let s = ResidencySources::new(
            &RoutingConfig::default(),
            DefaultResidency::Lemonade("http://127.0.0.1:1/api".into()),
        );
        let sources: Vec<(String, EndpointConfig)> =
            s.endpoints.iter().map(|(e, c)| (e.to_string(), c.clone())).collect();
        assert_eq!(
            sources,
            [(
                DEFAULT_ENDPOINT.to_string(),
                operator_backend(EndpointKind::Lemonade, "http://127.0.0.1:1/api".into())
            )]
        );
        assert!(s.is_active());
        let snap = s.poll(&crate::routing::discovery_client().unwrap()).await;
        assert!(!snap.resident_endpoints.contains(&EndpointRef::new(DEFAULT_ENDPOINT)));
        // A Lemonade routing endpoint is a residency source too.
        let mut npu = RoutingConfig::default();
        npu.endpoints.insert("npu".into(), endpoint(EndpointKind::Lemonade, None));
        assert!(ResidencySources::new(&npu, DefaultResidency::None).is_active());
    }

    #[tokio::test]
    async fn a_single_model_default_is_marked_resident_without_any_network() {
        let s = ResidencySources::new(&RoutingConfig::default(), DefaultResidency::Resident);
        let snap = s.poll(&crate::routing::discovery_client().unwrap()).await;
        assert!(snap.resident_endpoints.contains(&EndpointRef::new(DEFAULT_ENDPOINT)));
        assert!(snap.models.is_empty());
    }

    async fn routed_provider_for_residency_test() -> Arc<RoutedProvider> {
        let cfg = parse(
            "[routing]\nenabled = true\ndiscover = false\n\
             [[routing.models]]\nid = \"qwen3:32b\"\ntier = \"large\"\n",
        );
        let (_, routed) = wrap_with_routing(
            Some(&cfg),
            &SharedAccess::default(),
            ProviderKind::Ollama,
            None,
            "qwen3:8b",
            unused_provider(),
            None,
            DefaultResidency::None,
        )
        .await
        .unwrap();
        routed.expect("routing is on")
    }

    #[tokio::test(start_paused = true)]
    async fn the_refresh_loop_feeds_the_router_and_stops_with_it() {
        let routed = routed_provider_for_residency_test().await;
        let sources = ResidencySources::new(&RoutingConfig::default(), DefaultResidency::Resident);
        let handle = spawn_residency_refresh(Arc::downgrade(&routed), sources);
        let default = EndpointRef::new(DEFAULT_ENDPOINT);
        // The first poll runs immediately, before any tick fires, so it
        // lands as soon as the spawned task gets to run at all.
        let mut fed = false;
        for _ in 0..50 {
            if routed.router().residency().resident_endpoints.contains(&default) {
                fed = true;
                break;
            }
            tokio::task::yield_now().await;
        }
        assert!(fed, "the first poll runs immediately");

        // Final review M1 — a regression that held a strong `Arc` instead
        // of a `Weak` would pass the assertion above but never let this
        // task finish. Dropping every external `Arc` and advancing one
        // interval must be enough to observe the loop's own exit.
        drop(routed);
        tokio::time::advance(RESIDENCY_REFRESH * 2).await;
        tokio::time::timeout(Duration::from_secs(1), handle)
            .await
            .expect("the refresh task should exit once the router is dropped")
            .expect("the refresh task should not panic");
    }
}
