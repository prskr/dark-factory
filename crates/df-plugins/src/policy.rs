//! Which outgoing HTTP requests a plugin instance may make, and the credential they carry.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU16};

use df_core::AuthScheme;
use http::header::{AUTHORIZATION, HeaderMap, HeaderValue};
use http::uri::{Authority, Scheme, Uri};
use secrecy::{ExposeSecret, SecretString};

/// Outgoing requests of one plugin instance: HTTPS to one authority, with the host's credential,
/// or, for a secret store plugin, without one.
pub(crate) struct HttpPolicy {
    authority: Authority,
    /// The credential to send with its scheme; `None` leaves every header as the plugin set it.
    credential: Option<(SecretString, AuthScheme)>,
    /// Test servers speak plain HTTP; production policies never set this.
    allow_plain_http: bool,
    /// The base URL is `http://`: plain HTTP to its authority, and no other host. Only
    /// [`HttpPolicy::for_base_url_without_credential`] sets it; the configuration decides whether
    /// an `http://` base URL is acceptable.
    plain_http_to_authority: bool,
    /// Further HTTPS hosts, reached without the credential: see [`matches_extra_host`].
    extra_hosts: Vec<String>,
    /// Set when a request that carried the credential got HTTP `401`.
    unauthorized: Option<Arc<AtomicBool>>,
    /// Receives the HTTP status of the last answer to a request that carried the credential.
    last_status: Option<Arc<AtomicU16>>,
}

impl HttpPolicy {
    /// Allows requests to the authority of `base_url`, sending `credential` with `auth_scheme`.
    pub(crate) fn for_base_url(
        base_url: &str,
        credential: SecretString,
        auth_scheme: AuthScheme,
    ) -> Result<Self, String> {
        Ok(Self {
            credential: Some((credential, auth_scheme)),
            ..Self::new(base_url)?
        })
    }

    /// Allows requests to the authority of `base_url` and leaves all headers as the plugin set
    /// them: the plugin logs in itself. A `base_url` with `http://` also admits plain HTTP to that
    /// authority.
    pub(crate) fn for_base_url_without_credential(base_url: &str) -> Result<Self, String> {
        Ok(Self {
            plain_http_to_authority: base_url.starts_with("http://"),
            ..Self::new(base_url)?
        })
    }

    fn new(base_url: &str) -> Result<Self, String> {
        let uri: Uri = base_url
            .parse()
            .map_err(|e| format!("invalid base URL `{base_url}`: {e}"))?;
        let authority = uri
            .authority()
            .cloned()
            .ok_or_else(|| format!("base URL `{base_url}` has no host"))?;
        Ok(Self {
            authority,
            credential: None,
            allow_plain_http: false,
            plain_http_to_authority: false,
            extra_hosts: Vec::new(),
            unauthorized: None,
            last_status: None,
        })
    }

    /// Stores the HTTP status of the answer to each request that carries the credential in `sink`.
    pub(crate) fn recording_status(mut self, sink: Arc<AtomicU16>) -> Self {
        self.last_status = Some(sink);
        self
    }

    /// The sink for the status of the answer to a request to `uri`: only for a request that
    /// carries the credential.
    pub(crate) fn status_sink_for(&self, uri: &Uri) -> Option<Arc<AtomicU16>> {
        let carries_credential = self.credential.is_some() && self.is_own_authority(uri);
        self.last_status.clone().filter(|_| carries_credential)
    }

    /// Sets `flag` when a request that carried the credential gets HTTP `401`.
    pub(crate) fn flagging_unauthorized(mut self, flag: Arc<AtomicBool>) -> Self {
        self.unauthorized = Some(flag);
        self
    }

    /// The flag to set when the answer to a request to `uri` is HTTP `401`: only for a request
    /// that carries the credential.
    pub(crate) fn unauthorized_flag_for(&self, uri: &Uri) -> Option<Arc<AtomicBool>> {
        let carries_credential = self.credential.is_some() && self.is_own_authority(uri);
        self.unauthorized.clone().filter(|_| carries_credential)
    }

    fn is_own_authority(&self, uri: &Uri) -> bool {
        let scheme = uri.scheme().cloned().unwrap_or(Scheme::HTTPS);
        let default_port = if scheme == Scheme::HTTP { 80 } else { 443 };
        uri.authority().is_some_and(|target| {
            target.host().eq_ignore_ascii_case(self.authority.host())
                && target.port_u16().unwrap_or(default_port)
                    == self.authority.port_u16().unwrap_or(default_port)
        })
    }

    /// Also allows HTTPS requests to `hosts` (`host`, `*.suffix` or `prefix*.suffix`), which carry
    /// no credential.
    pub(crate) fn with_extra_hosts(mut self, hosts: &[String]) -> Self {
        self.extra_hosts = hosts.iter().map(|h| h.to_ascii_lowercase()).collect();
        self
    }

    fn is_extra_host(&self, host: &str) -> bool {
        let host = host.to_ascii_lowercase();
        self.extra_hosts
            .iter()
            .any(|allowed| matches_extra_host(allowed, &host))
    }

    /// Also allows `http` (for tests against a local mock server).
    pub(crate) fn allow_plain_http(mut self) -> Self {
        self.allow_plain_http = true;
        self
    }

    /// Checks scheme and authority of `uri`, then sets `Authorization` in `headers`, replacing
    /// whatever the plugin sent. Without a credential the headers stay as they are.
    pub(crate) fn admit(&self, uri: &Uri, headers: &mut HeaderMap) -> Result<(), Denied> {
        let scheme = uri.scheme().cloned().unwrap_or(Scheme::HTTPS);
        let target = uri.authority().ok_or(Denied::Host)?;
        let default_port = if scheme == Scheme::HTTP { 80 } else { 443 };
        let port = |a: &Authority| a.port_u16().unwrap_or(default_port);
        let own_authority = target.host().eq_ignore_ascii_case(self.authority.host())
            && port(target) == port(&self.authority);
        let plain_http = scheme == Scheme::HTTP
            && (self.allow_plain_http || (self.plain_http_to_authority && own_authority));
        if scheme != Scheme::HTTPS && !plain_http {
            return Err(Denied::Scheme);
        }
        if !own_authority {
            // Another host gets no credential, whatever the plugin sent.
            if scheme == Scheme::HTTPS && port(target) == 443 && self.is_extra_host(target.host()) {
                if self.credential.is_some() {
                    headers.remove(AUTHORIZATION);
                }
                return Ok(());
            }
            return Err(Denied::Host);
        }
        let Some((credential, auth_scheme)) = &self.credential else {
            return Ok(());
        };
        let prefix = match auth_scheme {
            AuthScheme::Token => "token",
            AuthScheme::Bearer => "Bearer",
        };
        let mut value = HeaderValue::try_from(format!("{prefix} {}", credential.expose_secret()))
            .map_err(|_invalid_header| Denied::Credential)?;
        value.set_sensitive(true);
        headers.insert(AUTHORIZATION, value);
        Ok(())
    }
}

/// Whether `host` matches the `extraHosts` entry `allowed`: `*.suffix` (any depth below
/// `suffix`), `prefix*.suffix` (one label starting with `prefix`, then `suffix`) or a host name.
fn matches_extra_host(allowed: &str, host: &str) -> bool {
    if let Some(suffix) = allowed.strip_prefix("*.") {
        return host
            .strip_suffix(suffix)
            .is_some_and(|head| head.ends_with('.'));
    }
    match allowed.split_once("*.") {
        Some((prefix, suffix)) if !prefix.contains('.') => host
            .split_once('.')
            .is_some_and(|(label, rest)| label.starts_with(prefix) && rest == suffix),
        _ => host == allowed,
    }
}

/// Why a request was refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Denied {
    Scheme,
    Host,
    Credential,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn policy_with(scheme: AuthScheme) -> HttpPolicy {
        HttpPolicy::for_base_url(
            "https://git.example.org",
            SecretString::from("s3cret"),
            scheme,
        )
        .unwrap()
    }

    fn policy() -> HttpPolicy {
        policy_with(AuthScheme::Token)
    }

    fn uri(s: &str) -> Uri {
        s.parse().unwrap()
    }

    #[test]
    fn admits_the_configured_host_and_injects_the_credential() {
        let mut headers = HeaderMap::new();
        policy()
            .admit(&uri("https://git.example.org/api/v1/x"), &mut headers)
            .unwrap();
        assert_eq!(headers[AUTHORIZATION], "token s3cret");
        assert!(headers[AUTHORIZATION].is_sensitive());
    }

    #[test]
    fn bearer_scheme_injects_a_sensitive_bearer_credential() {
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, HeaderValue::from_static("token fake"));
        policy_with(AuthScheme::Bearer)
            .admit(&uri("https://git.example.org/api/v3/x"), &mut headers)
            .unwrap();
        assert_eq!(headers.get_all(AUTHORIZATION).iter().count(), 1);
        assert_eq!(headers[AUTHORIZATION], "Bearer s3cret");
        assert!(headers[AUTHORIZATION].is_sensitive());
    }

    #[test]
    fn replaces_an_authorization_header_set_by_the_plugin() {
        let mut headers = HeaderMap::new();
        headers.insert(AUTHORIZATION, HeaderValue::from_static("Bearer fake"));
        policy()
            .admit(&uri("https://git.example.org:443/"), &mut headers)
            .unwrap();
        assert_eq!(headers.get_all(AUTHORIZATION).iter().count(), 1);
        assert_eq!(headers[AUTHORIZATION], "token s3cret");
    }

    #[test]
    fn denies_other_hosts_ports_and_plain_http() {
        let mut headers = HeaderMap::new();
        let p = policy();
        assert_eq!(
            p.admit(&uri("https://evil.example.com/"), &mut headers),
            Err(Denied::Host)
        );
        assert_eq!(
            p.admit(&uri("https://git.example.org:8443/"), &mut headers),
            Err(Denied::Host)
        );
        assert_eq!(
            p.admit(&uri("http://git.example.org/"), &mut headers),
            Err(Denied::Scheme)
        );
        assert!(headers.is_empty());
    }

    #[test]
    fn extra_hosts_are_admitted_without_a_credential() {
        let p = policy().with_extra_hosts(&[
            "*.actions.githubusercontent.com".to_string(),
            "logs.example.com".to_string(),
        ]);
        for url in [
            "https://pipelines.actions.githubusercontent.com/x?sig=1",
            "https://a.b.actions.githubusercontent.com/",
            "https://LOGS.example.com/x",
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(AUTHORIZATION, HeaderValue::from_static("Bearer fake"));
            p.admit(&uri(url), &mut headers).unwrap();
            assert!(headers.get(AUTHORIZATION).is_none(), "{url}");
        }
    }

    #[test]
    fn extra_hosts_do_not_match_the_suffix_itself_lookalikes_ports_or_plain_http() {
        let p = policy().with_extra_hosts(&["*.example.com".to_string()]);
        for url in [
            "https://example.com/",
            "https://evilexample.com/",
            "https://a.example.com.evil.org/",
            "https://a.example.com:8443/",
            "http://a.example.com/",
        ] {
            assert!(p.admit(&uri(url), &mut HeaderMap::new()).is_err(), "{url}");
        }
    }

    #[test]
    fn an_extra_host_with_a_label_prefix_matches_only_that_first_label() {
        let p =
            policy().with_extra_hosts(&["productionresultssa*.blob.core.windows.net".to_string()]);
        let admit = |url: &str| p.admit(&uri(url), &mut HeaderMap::new());
        admit("https://productionresultssa7.blob.core.windows.net/x").unwrap();
        for url in [
            "https://other.blob.core.windows.net/",
            "https://a.productionresultssa7.blob.core.windows.net/",
            "https://productionresultssa7.blob.core.windows.net.evil.org/",
        ] {
            assert!(admit(url).is_err(), "{url}");
        }
    }

    #[test]
    fn plain_http_only_when_enabled() {
        let mut headers = HeaderMap::new();
        let p = HttpPolicy::for_base_url(
            "http://127.0.0.1:8080",
            SecretString::from("t"),
            AuthScheme::Token,
        )
        .unwrap()
        .allow_plain_http();
        p.admit(&uri("http://127.0.0.1:8080/x"), &mut headers)
            .unwrap();
    }

    fn without_credential(base_url: &str) -> HttpPolicy {
        HttpPolicy::for_base_url_without_credential(base_url)
            .unwrap()
            .with_extra_hosts(&["login.example.org".to_string()])
    }

    #[test]
    fn without_a_credential_the_headers_of_the_plugin_stay_unchanged() {
        let p = without_credential("https://bao.example.org");
        for url in [
            "https://bao.example.org/v1/secret/data/df",
            "https://login.example.org/token",
        ] {
            let mut headers = HeaderMap::new();
            headers.insert(AUTHORIZATION, HeaderValue::from_static("Bearer plugin"));
            headers.insert("x-vault-token", HeaderValue::from_static("t1"));
            p.admit(&uri(url), &mut headers).unwrap();
            assert_eq!(headers[AUTHORIZATION], "Bearer plugin", "{url}");
            assert_eq!(headers["x-vault-token"], "t1", "{url}");
            assert_eq!(headers.len(), 2, "no header added: {url}");
        }
    }

    #[test]
    fn plain_http_goes_to_the_authority_of_an_http_base_url_only() {
        let p = without_credential("http://openbao.openbao.svc.cluster.local:8200");
        p.admit(
            &uri("http://openbao.openbao.svc.cluster.local:8200/v1/x"),
            &mut HeaderMap::new(),
        )
        .unwrap();
        for url in [
            "http://openbao.openbao.svc.cluster.local:8201/",
            "http://other.openbao.svc.cluster.local:8200/",
            "http://login.example.org/",
        ] {
            assert!(p.admit(&uri(url), &mut HeaderMap::new()).is_err(), "{url}");
        }
        // The extra host still needs HTTPS.
        assert!(
            p.admit(&uri("https://login.example.org/"), &mut HeaderMap::new())
                .is_ok()
        );
    }

    #[test]
    fn an_https_base_url_without_credential_denies_plain_http() {
        let p = without_credential("https://bao.example.org");
        assert_eq!(
            p.admit(&uri("http://bao.example.org/"), &mut HeaderMap::new()),
            Err(Denied::Scheme)
        );
    }

    #[test]
    fn rejects_base_url_without_host() {
        assert!(
            HttpPolicy::for_base_url("/relative", SecretString::from("t"), AuthScheme::Token)
                .is_err()
        );
    }
}
