//! Which Studio the app shows, and what may load in its window.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, TcpStream, ToSocketAddrs};
use std::path::Path;
use std::time::Duration;

use url::Url;

const DEFAULT_PORT: u16 = 7843;

/// The Studio's address.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Studio {
    url: Url,
    /// It is the one this machine's daemon serves, so the app may start and
    /// stop that daemon and hand it the local sign-in token.
    pub local: bool,
}

impl Studio {
    /// `AIVYX_PA_STUDIO_URL` when it is set, else where the config says the
    /// local daemon serves it.
    pub fn choose(env: Option<&str>, config: Option<&Path>) -> Result<Studio, String> {
        match env.map(str::trim).filter(|v| !v.is_empty()) {
            Some(address) => Studio::parse(address),
            None => {
                let text = config.and_then(|path| std::fs::read_to_string(path).ok());
                Ok(Studio::from_config(text.as_deref().unwrap_or_default()))
            }
        }
    }

    fn parse(address: &str) -> Result<Studio, String> {
        let bad = |why: &str| format!("AIVYX_PA_STUDIO_URL {address:?} is not usable: {why}");
        // `10.0.0.5:7843` and `localhost:7843` are what people type.
        let full = if address.contains("://") { address.to_string() } else { format!("http://{address}") };
        let mut url = Url::parse(&full).map_err(|e| bad(&e.to_string()))?;
        if !matches!(url.scheme(), "http" | "https") {
            return Err(bad("it must start with http:// or https://"));
        }
        if url.host().is_none() {
            return Err(bad("it names no host"));
        }
        url.set_path("/");
        url.set_query(None);
        url.set_fragment(None);
        // The parsed host, not how the text starts: `127.0.0.1.example.org`
        // is somebody else's machine and must not get the local token.
        let local = match url.host() {
            Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
            Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
            Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
            None => false,
        };
        Ok(Studio { url, local })
    }

    /// The `[studio]` address, or the old `[daemon] web_ui_*` spelling. A
    /// config that can't be read gives the default: the daemon reports it.
    fn from_config(text: &str) -> Studio {
        let config: toml::Table = text.parse().unwrap_or_default();
        let get = |section: &str, key: &str| config.get(section).and_then(|s| s.get(key)).cloned();
        let port = get("studio", "port")
            .or_else(|| get("daemon", "web_ui_port"))
            .and_then(|v| v.as_integer())
            .and_then(|v| u16::try_from(v).ok())
            .unwrap_or(DEFAULT_PORT);
        let host = get("studio", "host")
            .or_else(|| get("daemon", "web_ui_host"))
            .and_then(|v| v.as_str()?.parse::<IpAddr>().ok())
            .unwrap_or(IpAddr::V4(Ipv4Addr::LOCALHOST));
        // Served on every address: reached on this machine's own.
        let host = match host {
            IpAddr::V4(ip) if ip.is_unspecified() => IpAddr::V4(Ipv4Addr::LOCALHOST),
            IpAddr::V6(ip) if ip.is_unspecified() => IpAddr::V6(Ipv6Addr::LOCALHOST),
            other => other,
        };
        let url = Url::parse(&format!("http://{}/", std::net::SocketAddr::new(host, port)))
            .expect("an address makes a URL");
        Studio { url, local: true }
    }

    pub fn url(&self) -> &str {
        self.url.as_str()
    }

    /// The one-time sign-in link when there's a token (it plants the cookie
    /// and redirects to `/`), else the Studio itself.
    pub fn entry_url(&self, token: Option<&str>) -> String {
        let mut url = self.url.clone();
        if let Some(token) = token {
            url.query_pairs_mut().append_pair("token", token);
        }
        url.into()
    }

    /// The daemon's WebSocket, encrypted when the Studio is.
    pub fn ws_url(&self) -> String {
        let scheme = if self.url.scheme() == "https" { "wss" } else { "ws" };
        format!("{scheme}{}ws", &self.url.as_str()[self.url.scheme().len()..])
    }

    pub fn is_reachable(&self) -> bool {
        let timeout = Duration::from_millis(if self.local { 300 } else { 2_000 });
        let host = self.url.host_str().unwrap_or_default().trim_matches(['[', ']']);
        let port = self.url.port_or_known_default().unwrap_or(DEFAULT_PORT);
        (host, port)
            .to_socket_addrs()
            .is_ok_and(|mut found| found.any(|addr| TcpStream::connect_timeout(&addr, timeout).is_ok()))
    }

    /// Whether `url` may load in the app's window: the Studio's own origin
    /// (its downloads are `blob:` addresses of it), or `about:`, which is
    /// what the app's own pages have.
    pub fn may_show(&self, url: &str) -> bool {
        Url::parse(url).is_ok_and(|u| u.scheme() == "about" || self.is_origin_of(&u))
    }

    fn is_origin_of(&self, url: &Url) -> bool {
        // `origin` of a `blob:` address is that of the page that made it.
        matches!(url.scheme(), "http" | "https" | "blob") && url.origin() == self.url.origin()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(address: &str) -> Studio {
        Studio::choose(Some(address), None).unwrap()
    }

    #[test]
    fn only_this_machine_is_local() {
        for local in ["http://127.0.0.1:7843/", "localhost:7843", "http://[::1]:7843", "http://LOCALHOST:1/x?y"] {
            assert!(at(local).local, "{local}");
        }
        for remote in ["http://127.0.0.1.evil.example:7843/", "localhost.evil.example", "http://127.0.0.1@evil.example", "10.0.0.5:7843"] {
            assert!(!at(remote).local, "{remote}");
        }
    }

    #[test]
    fn an_address_without_its_scheme_or_port_works_and_nonsense_is_refused() {
        assert_eq!(at("10.0.0.5:7843").url(), "http://10.0.0.5:7843/");
        assert_eq!(at("https://pa.example.org/some/page").url(), "https://pa.example.org/");
        for bad in ["file:///etc/passwd", "http://", "ht tp://x"] {
            assert!(Studio::choose(Some(bad), None).unwrap_err().contains("AIVYX_PA_STUDIO_URL"), "{bad}");
        }
    }

    #[test]
    fn the_local_address_comes_from_the_config() {
        for (config, url) in [
            ("", "http://127.0.0.1:7843/"),
            ("not toml", "http://127.0.0.1:7843/"),
            ("[studio]\nport = 9000", "http://127.0.0.1:9000/"),
            ("[studio]\nhost = \"0.0.0.0\"", "http://127.0.0.1:7843/"),
            ("[studio]\nhost = \"::\"\nport = 81", "http://[::1]:81/"),
            ("[daemon]\nweb_ui_port = 9001", "http://127.0.0.1:9001/"),
            ("[studio]\nhost = \"192.168.1.4\"", "http://192.168.1.4:7843/"),
        ] {
            let studio = Studio::from_config(config);
            assert_eq!((studio.url(), studio.local), (url, true), "{config}");
        }
        assert_eq!(Studio::choose(Some(" "), None).unwrap().url(), "http://127.0.0.1:7843/");
    }

    #[test]
    fn the_socket_is_encrypted_when_the_studio_is() {
        assert_eq!(at("http://10.0.0.5:7843").ws_url(), "ws://10.0.0.5:7843/ws");
        assert_eq!(at("https://pa.example.org").ws_url(), "wss://pa.example.org/ws");
        assert_eq!(at("localhost:1").entry_url(Some("a+b")), "http://localhost:1/?token=a%2Bb");
        assert_eq!(at("localhost:1").entry_url(None), "http://localhost:1/");
    }

    #[test]
    fn a_studio_named_by_host_is_found_when_it_is_up() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        assert!(at(&format!("localhost:{port}")).is_reachable());
        assert!(at(&format!("http://127.0.0.1:{port}/")).is_reachable());
        drop(listener);
        assert!(!at(&format!("localhost:{port}")).is_reachable());
    }

    #[test]
    fn only_the_studio_and_the_apps_own_pages_load_in_the_window() {
        let studio = at("http://127.0.0.1:7843/");
        for url in [
            "http://127.0.0.1:7843/",
            "http://127.0.0.1:7843",
            "http://127.0.0.1:7843/?token=abc",
            "http://127.0.0.1:7843/settings#x",
            "blob:http://127.0.0.1:7843/7a0e-41",
            "about:blank",
        ] {
            assert!(studio.may_show(url), "{url}");
        }
        for url in [
            "https://example.com/",
            "http://127.0.0.1:7843.evil.example/",
            "http://127.0.0.1:78430/",
            "http://127.0.0.1:7844/",
            "https://127.0.0.1:7843/",
            "blob:https://example.com/7a0e-41",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,x",
        ] {
            assert!(!studio.may_show(url), "{url}");
        }
        assert!(at("http://10.0.0.5:7843/").may_show("http://10.0.0.5:7843/x"));
        assert!(!at("http://10.0.0.5:7843/").may_show("http://127.0.0.1:7843/"));
    }
}
