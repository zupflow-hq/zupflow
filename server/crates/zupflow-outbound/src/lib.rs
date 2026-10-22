//! [`SafeHttpClient`]: the basic [`OutboundHttp`], on reqwest with rustls.
//!
//! - **Only HTTPS**, to an absolute URL with no user name or password in it.
//! - **Only public addresses.** An IP-literal host is checked as written; a
//!   name is resolved by our own resolver, which refuses the whole name if any
//!   address it resolves to isn't public (`zupflow_core::outbound::is_public`),
//!   and hands the connector only the addresses it checked. So the connection
//!   goes exactly where the check looked: a name that resolves to a public
//!   address for the check and a private one for the connection (DNS
//!   rebinding) can't slip between the two. No proxy is used, so nothing else
//!   resolves names on our behalf.
//! - **No redirects.** A `3xx` answer is [`OutboundError::Redirected`].
//! - **Bounded:** the whole exchange within `Limits::timeout`, the body read
//!   up to `Limits::max_response_bytes` and no further.
//! - **Failures by kind,** never by the other side's words.
//! - **The credential** is set after every other header, and every exact
//!   occurrence of it is scrubbed from the body and header values returned.
//!
//! Development only, behind the `local-apps` feature, off by default and
//! turned on only by the development contract server's own opt-in feature
//! (CI fails if `zupflow-server`'s tree ever has it):
//! [`SafeHttpClient::for_local_apps`] builds a client that reaches a few apps
//! served on this machine, such as the fake Taskboard app the end-to-end
//! test signs in to, and nothing else. Each is named under the reserved
//! `.example` domain, which never resolves on the internet, is pinned to
//! loopback and one port without asking DNS, and is trusted only through the
//! certificates given. Every other rule above still holds. The `zupflow`
//! binary never builds one.
//!
//! Development only too, behind the `local-receivers` feature (off by
//! default, turned on only by `zupflow-server`'s own opt-in feature of the
//! same name): [`SafeHttpClient::with_local_receivers`] builds the
//! production client that also reaches a few loopback ports named exactly,
//! as `http://127.0.0.1:<port>` or `http://[::1]:<port>`, over plain HTTP,
//! for a custom chat someone runs on this machine while they integrate it.
//! No name is resolved for them; any other loopback port, private address
//! or plain-HTTP host is refused as before.

use std::error::Error as _;
use std::net::{IpAddr, SocketAddr};

use async_trait::async_trait;
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use reqwest::header::{HeaderName, HeaderValue};
use reqwest::{Client, Url};
use zupflow_core::outbound::{
    Limits, MAX_CREDENTIAL_BYTES, Method, OutboundError, OutboundHttp, OutboundRequest, OutboundResponse,
    RESERVED_HEADERS, Refusal, is_public, scrub,
};

/// Raised by the resolver; found again in the error chain to say why.
#[derive(Debug)]
struct NotPublic;

impl std::fmt::Display for NotPublic {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("resolves to a non-public address")
    }
}

impl std::error::Error for NotPublic {}

#[derive(Debug)]
struct Unresolvable;

impl std::fmt::Display for Unresolvable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("doesn't resolve")
    }
}

impl std::error::Error for Unresolvable {}

// A second guard behind the feature itself: a release build with it is a mistake.
#[cfg(all(feature = "local-apps", not(debug_assertions)))]
compile_error!("the `local-apps` feature is for development only and is never built for release");
#[cfg(all(feature = "local-receivers", not(debug_assertions)))]
compile_error!("the `local-receivers` feature is for development only and is never built for release");

/// Which destinations are allowed. Production allows public HTTPS only; the
/// tests below also reach plain HTTP on loopback, which nothing else can ask for.
#[derive(Debug, Clone)]
struct Policy {
    loopback_for_tests: bool,
    /// Development only: the `.example` names served on this machine, each
    /// with its port. When set, these are reached at loopback, and nothing
    /// else is reached.
    #[cfg(feature = "local-apps")]
    local_apps: Option<std::sync::Arc<[(String, u16)]>>,
    /// Development only: loopback addresses and ports reached over plain
    /// HTTP, by literal address, besides everything production reaches.
    #[cfg(feature = "local-receivers")]
    local_receivers: std::sync::Arc<[SocketAddr]>,
}

impl Policy {
    fn production() -> Self {
        Self {
            loopback_for_tests: false,
            #[cfg(feature = "local-apps")]
            local_apps: None,
            #[cfg(feature = "local-receivers")]
            local_receivers: std::sync::Arc::new([]),
        }
    }

    /// Whether the client may speak plain HTTP at all: the checks on each
    /// URL still decide where.
    fn plain_http(&self) -> bool {
        #[cfg(feature = "local-receivers")]
        if !self.local_receivers.is_empty() {
            return true;
        }
        self.loopback_for_tests
    }

    #[cfg(test)]
    fn loopback_for_tests() -> Self {
        let mut policy = Self::production();
        policy.loopback_for_tests = true;
        policy
    }

    fn allows(&self, ip: IpAddr) -> bool {
        // A client for local apps reaches them by name only.
        #[cfg(feature = "local-apps")]
        if self.local_apps.is_some() {
            return false;
        }
        is_public(ip) || (self.loopback_for_tests && ip.is_loopback())
    }
}

/// Whether a name may be called: only if every address it resolves to is
/// allowed. One bad address refuses the name: a host that resolves to both
/// public and private addresses is an attempt, not an accident.
fn all_allowed(policy: &Policy, addresses: &[SocketAddr]) -> bool {
    addresses.iter().all(|address| policy.allows(address.ip()))
}

/// Whether a header is one only the client sets. `HeaderName` is lowercase.
fn reserved(name: &HeaderName) -> bool {
    RESERVED_HEADERS.contains(&name.as_str())
}

/// Resolves a name and refuses it unless every address it resolves to is allowed.
struct CheckedResolver {
    policy: Policy,
}

impl Resolve for CheckedResolver {
    fn resolve(&self, name: Name) -> Resolving {
        let policy = self.policy.clone();
        let host = name.as_str().to_owned();
        Box::pin(async move {
            // Development only: a local app is pinned to loopback, without
            // asking DNS; any other name is refused.
            #[cfg(feature = "local-apps")]
            if let Some(apps) = &policy.local_apps {
                if apps.iter().any(|(app, _)| app.eq_ignore_ascii_case(&host)) {
                    let loopback = SocketAddr::from((std::net::Ipv4Addr::LOCALHOST, 0));
                    return Ok(Box::new(std::iter::once(loopback)) as Addrs);
                }
                tracing::warn!(event = "outbound.not_a_local_app", host = %host);
                return Err(Box::new(NotPublic) as Box<dyn std::error::Error + Send + Sync>);
            }
            let addresses: Vec<SocketAddr> = tokio::net::lookup_host((host.as_str(), 0))
                .await
                .map_err(|_| Box::new(Unresolvable) as Box<dyn std::error::Error + Send + Sync>)?
                .collect();
            if addresses.is_empty() {
                return Err(Box::new(Unresolvable) as Box<dyn std::error::Error + Send + Sync>);
            }
            if !all_allowed(&policy, &addresses) {
                tracing::warn!(event = "outbound.not_public", host = %host);
                return Err(Box::new(NotPublic) as Box<dyn std::error::Error + Send + Sync>);
            }
            Ok(Box::new(addresses.into_iter()) as Addrs)
        })
    }
}

pub struct SafeHttpClient {
    client: Client,
    policy: Policy,
}

impl SafeHttpClient {
    pub fn new() -> Result<Self, ClientError> {
        Self::with_policy(Policy::production())
    }

    fn with_policy(policy: Policy) -> Result<Self, ClientError> {
        let client = Self::builder(&policy).build().map_err(|_| ClientError)?;
        Ok(Self { client, policy })
    }

    fn builder(policy: &Policy) -> reqwest::ClientBuilder {
        Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .https_only(!policy.plain_http())
            .dns_resolver(CheckedResolver { policy: policy.clone() })
    }

    /// Development only: a client that reaches `apps`, served on this
    /// machine, and nothing else. Each app's name must be under the reserved
    /// `.example` domain; it's pinned to `127.0.0.1` and its port, trusted
    /// only through the certificates given, and still reached over HTTPS
    /// alone.
    #[cfg(feature = "local-apps")]
    pub fn for_local_apps(apps: &[LocalApp]) -> Result<Self, LocalAppError> {
        if apps.is_empty() {
            return Err(LocalAppError::NoApps);
        }
        let mut hosts = Vec::new();
        let mut certificates = Vec::new();
        for app in apps {
            if !reserved_example_name(&app.host) {
                return Err(LocalAppError::NotReserved(app.host.clone()));
            }
            certificates.push(
                reqwest::Certificate::from_pem(&app.certificate_pem)
                    .map_err(|_| LocalAppError::InvalidCertificate(app.host.clone()))?,
            );
            hosts.push((app.host.clone(), app.port));
        }
        tracing::warn!(
            event = "outbound.local_apps",
            hosts = ?hosts,
            "Development only: outbound calls reach these local apps and nothing else"
        );
        let policy = Policy {
            local_apps: Some(hosts.into()),
            ..Policy::production()
        };
        let client = Self::builder(&policy)
            // Only these certificates are trusted, never the system's roots.
            // They share one root store, so each is a root for every local
            // app; hostname verification still holds each to the names it
            // was issued for (Taskboard's names only itself), and the names
            // are pinned to loopback, so no app answers for another or for
            // anything outside this machine.
            .tls_certs_only(certificates)
            .build()
            .map_err(|_| LocalAppError::Client)?;
        Ok(Self { client, policy })
    }

    /// Development only: the production client that also reaches
    /// `receivers`, loopback addresses with their ports, over plain HTTP
    /// (see the module's notes). Each must be loopback, with a port.
    #[cfg(feature = "local-receivers")]
    pub fn with_local_receivers(receivers: &[SocketAddr]) -> Result<Self, LocalReceiverError> {
        if receivers.is_empty() {
            return Err(LocalReceiverError::NoReceivers);
        }
        if let Some(refused) = receivers
            .iter()
            .find(|receiver| !receiver.ip().is_loopback() || receiver.port() == 0)
        {
            return Err(LocalReceiverError::NotLoopback(*refused));
        }
        tracing::warn!(
            event = "outbound.local_receivers",
            receivers = ?receivers,
            "Development only: outbound calls also reach these loopback ports over plain HTTP"
        );
        let policy = Policy {
            local_receivers: receivers.into(),
            ..Policy::production()
        };
        let client = Self::builder(&policy).build().map_err(|_| LocalReceiverError::Client)?;
        Ok(Self { client, policy })
    }

    /// Checks the URL before anything is resolved or sent.
    fn checked_url(&self, url: &str) -> Result<Url, OutboundError> {
        let url = Url::parse(url).map_err(|_| OutboundError::Refused(Refusal::InvalidUrl))?;
        if !url.username().is_empty() || url.password().is_some() {
            return Err(OutboundError::Refused(Refusal::InvalidUrl));
        }
        // Development only: a named loopback port, by its literal address.
        #[cfg(feature = "local-receivers")]
        if local_receiver(&self.policy.local_receivers, &url) {
            return Ok(url);
        }
        let allowed_scheme = url.scheme() == "https" || (self.policy.loopback_for_tests && url.scheme() == "http");
        if !allowed_scheme {
            return Err(OutboundError::Refused(Refusal::NotHttps));
        }
        let Some(host) = url.host_str() else {
            return Err(OutboundError::Refused(Refusal::InvalidUrl));
        };
        // A literal address is never resolved, so it's checked here.
        let literal = host.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>();
        if let Ok(ip) = literal
            && !self.policy.allows(ip)
        {
            return Err(OutboundError::Refused(Refusal::NotPublic));
        }
        // Development only: a local app is reached at its own port alone.
        #[cfg(feature = "local-apps")]
        if let Some(apps) = &self.policy.local_apps
            && !apps
                .iter()
                .any(|(app, port)| app.eq_ignore_ascii_case(host) && url.port_or_known_default() == Some(*port))
        {
            return Err(OutboundError::Refused(Refusal::NotPublic));
        }
        Ok(url)
    }
}

/// Development only: an app served on this machine, by the name it's reached
/// at (under `.example`), the loopback port it listens on, and the PEM
/// certificate it serves.
#[cfg(feature = "local-apps")]
#[derive(Debug, Clone)]
pub struct LocalApp {
    pub host: String,
    pub port: u16,
    pub certificate_pem: Vec<u8>,
}

/// Why a client for local apps wasn't built.
#[cfg(feature = "local-apps")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalAppError {
    NoApps,
    /// Not a lowercase name under the reserved `.example` domain.
    NotReserved(String),
    InvalidCertificate(String),
    Client,
}

#[cfg(feature = "local-apps")]
impl std::fmt::Display for LocalAppError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoApps => f.write_str("no local apps named"),
            Self::NotReserved(host) => write!(
                f,
                "{host} isn't a lowercase name under .example: a local app must use the reserved domain, so it can never stand in for a real host"
            ),
            Self::InvalidCertificate(host) => write!(f, "the certificate for {host} isn't PEM"),
            Self::Client => f.write_str("can't build the HTTP client"),
        }
    }
}

#[cfg(feature = "local-apps")]
impl std::error::Error for LocalAppError {}

/// Whether `url` is one of `receivers`: plain HTTP to a literal loopback
/// address and port in the list, never a name.
#[cfg(any(feature = "local-receivers", test))]
fn local_receiver(receivers: &[SocketAddr], url: &Url) -> bool {
    if url.scheme() != "http" {
        return false;
    }
    let Some(Ok(ip)) = url
        .host_str()
        .map(|host| host.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>())
    else {
        return false;
    };
    let Some(port) = url.port() else {
        return false;
    };
    ip.is_loopback() && receivers.contains(&SocketAddr::new(ip, port))
}

/// Why a client for local receivers wasn't built.
#[cfg(feature = "local-receivers")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LocalReceiverError {
    NoReceivers,
    /// Not a loopback address with a port.
    NotLoopback(SocketAddr),
    Client,
}

#[cfg(feature = "local-receivers")]
impl std::fmt::Display for LocalReceiverError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NoReceivers => f.write_str("no local receivers named"),
            Self::NotLoopback(address) => write!(f, "{address} isn't a loopback address with a port"),
            Self::Client => f.write_str("can't build the HTTP client"),
        }
    }
}

#[cfg(feature = "local-receivers")]
impl std::error::Error for LocalReceiverError {}

/// A DNS name of at least two labels ending in `.example` (RFC 2606), which
/// never resolves on the internet: lowercase letters, digits and inner hyphens.
#[cfg(any(feature = "local-apps", test))]
fn reserved_example_name(host: &str) -> bool {
    let Some(rest) = host.strip_suffix(".example") else {
        return false;
    };
    !rest.is_empty()
        && host.len() <= 253
        && rest.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
        })
}

/// The client couldn't be built (no TLS roots, say).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ClientError;

impl std::fmt::Display for ClientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("can't build the HTTP client")
    }
}

impl std::error::Error for ClientError {}

/// What to scrub for a credential: its whole value and, for a value with a
/// scheme (`Bearer abc…`), the token alone, which is what a provider that
/// echoes it is likely to repeat.
fn secrets(value: &str) -> Vec<&[u8]> {
    let mut secrets = vec![value.as_bytes()];
    if let Some((_, token)) = value.rsplit_once(' ')
        && token.len() >= 8
    {
        secrets.push(token.as_bytes());
    }
    secrets
}

/// What a reqwest error was, by kind, never by message.
fn classify(error: &reqwest::Error) -> OutboundError {
    let mut source: Option<&(dyn std::error::Error + 'static)> = error.source();
    while let Some(cause) = source {
        if cause.is::<NotPublic>() {
            return OutboundError::Refused(Refusal::NotPublic);
        }
        if cause.is::<Unresolvable>() {
            return OutboundError::Refused(Refusal::Unresolvable);
        }
        source = cause.source();
    }
    if error.is_timeout() {
        OutboundError::TimedOut
    } else if error.is_connect() {
        OutboundError::Unreachable
    } else {
        OutboundError::Failed
    }
}

#[async_trait]
impl OutboundHttp for SafeHttpClient {
    async fn send(&self, request: OutboundRequest, limits: Limits) -> Result<OutboundResponse, OutboundError> {
        let url = self.checked_url(&request.url)?;
        let method = match request.method {
            Method::Get => reqwest::Method::GET,
            Method::Post => reqwest::Method::POST,
            Method::Put => reqwest::Method::PUT,
            Method::Patch => reqwest::Method::PATCH,
            Method::Delete => reqwest::Method::DELETE,
        };
        let mut headers = reqwest::header::HeaderMap::new();
        let invalid = || OutboundError::Refused(Refusal::InvalidHeader);
        for (name, value) in &request.headers {
            let name = HeaderName::try_from(name.as_str()).map_err(|_| invalid())?;
            if reserved(&name) {
                continue;
            }
            let value = HeaderValue::try_from(value.as_str()).map_err(|_| invalid())?;
            headers.append(name, value);
        }
        // Last, replacing any header of the same name. The `HeaderValue` copy
        // reqwest keeps isn't zeroized; the `Credential` is.
        if let Some(credential) = &request.credential {
            if credential.value.is_empty() || credential.value.len() > MAX_CREDENTIAL_BYTES {
                return Err(invalid());
            }
            let name = HeaderName::try_from(credential.header.as_str()).map_err(|_| invalid())?;
            if reserved(&name) {
                return Err(invalid());
            }
            let mut value = HeaderValue::try_from(credential.value.as_str()).map_err(|_| invalid())?;
            value.set_sensitive(true);
            headers.insert(name, value);
        }
        let mut builder = self
            .client
            .request(method, url)
            .headers(headers)
            .timeout(limits.timeout);
        if let Some(body) = request.body {
            builder = builder.body(body);
        }

        let exchange = async {
            let mut response = builder.send().await.map_err(|error| classify(&error))?;
            if [301, 302, 303, 307, 308].contains(&response.status().as_u16()) {
                return Err(OutboundError::Redirected);
            }
            if response
                .content_length()
                .is_some_and(|length| length > limits.max_response_bytes as u64)
            {
                return Err(OutboundError::TooLarge);
            }
            let status = response.status().as_u16();
            let headers: Vec<(String, String)> = response
                .headers()
                .iter()
                .map(|(name, value)| {
                    (
                        name.as_str().to_owned(),
                        String::from_utf8_lossy(value.as_bytes()).into_owned(),
                    )
                })
                .collect();
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|error| classify(&error))? {
                if body.len() + chunk.len() > limits.max_response_bytes {
                    return Err(OutboundError::TooLarge);
                }
                body.extend_from_slice(&chunk);
            }
            Ok(OutboundResponse { status, headers, body })
        };
        let mut response = tokio::time::timeout(limits.timeout, exchange)
            .await
            .map_err(|_| OutboundError::TimedOut)??;

        if let Some(credential) = &request.credential {
            for secret in secrets(&credential.value) {
                // A header named after the credential is dropped: names can't be rewritten.
                let lowered = String::from_utf8_lossy(secret).to_ascii_lowercase();
                response.headers.retain(|(name, _)| !name.contains(lowered.as_str()));
                scrub(&mut response.body, secret);
                for (_, value) in &mut response.headers {
                    let mut bytes = std::mem::take(value).into_bytes();
                    scrub(&mut bytes, secret);
                    *value = String::from_utf8_lossy(&bytes).into_owned();
                }
            }
        }
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use axum::body::Body;
    use axum::http::{HeaderMap, StatusCode};
    use axum::response::IntoResponse;
    use axum::routing::{get, post};
    use zeroize::Zeroizing;
    use zupflow_core::outbound::Credential;

    use super::*;

    fn request(method: Method, url: &str) -> OutboundRequest {
        OutboundRequest {
            method,
            url: url.to_owned(),
            headers: Vec::new(),
            body: None,
            credential: None,
        }
    }

    #[tokio::test]
    async fn refuses_every_destination_that_isnt_public_https() {
        let client = SafeHttpClient::new().unwrap();
        let refused = [
            ("not a url", Refusal::InvalidUrl),
            ("/relative", Refusal::InvalidUrl),
            ("https://user:secret@api.example/", Refusal::InvalidUrl),
            ("http://api.example/", Refusal::NotHttps),
            ("ftp://api.example/", Refusal::NotHttps),
            ("https://10.0.0.1/", Refusal::NotPublic),
            ("https://127.0.0.1:8080/", Refusal::NotPublic),
            ("https://[::1]/", Refusal::NotPublic),
            ("https://169.254.169.254/latest/meta-data/", Refusal::NotPublic),
            ("https://[::ffff:127.0.0.1]/", Refusal::NotPublic),
            ("https://[fd00::1]/", Refusal::NotPublic),
            // Shorthand IPv4 forms, normalised by the URL parser and then refused.
            ("https://2130706433/", Refusal::NotPublic),
            ("https://0x7f.1/", Refusal::NotPublic),
            ("https://127.1/", Refusal::NotPublic),
            ("https://0177.0.0.1/", Refusal::NotPublic),
            // Names are checked after resolution.
            ("https://localhost:9/", Refusal::NotPublic),
            ("https://nowhere.invalid/", Refusal::Unresolvable),
        ];
        for (url, refusal) in refused {
            assert_eq!(
                client.send(request(Method::Get, url), Limits::default()).await,
                Err(OutboundError::Refused(refusal)),
                "{url}"
            );
        }
    }

    #[test]
    fn refuses_a_name_with_any_address_that_isnt_public() {
        let production = Policy::production();
        let address = |text: &str| -> SocketAddr { text.parse().unwrap() };
        assert!(all_allowed(
            &production,
            &[address("8.8.8.8:443"), address("1.1.1.1:443")]
        ));
        assert!(
            !all_allowed(&production, &[address("8.8.8.8:443"), address("10.0.0.1:443")]),
            "mixed"
        );
        assert!(
            !all_allowed(&production, &[address("[::1]:443"), address("8.8.8.8:443")]),
            "mixed, private first"
        );
    }

    #[tokio::test]
    async fn refuses_bad_headers_and_oversized_credentials() {
        let client = SafeHttpClient::new().unwrap();
        let mut bad_name = request(Method::Get, "https://api.example/");
        bad_name.headers.push(("bad header".to_owned(), "x".to_owned()));
        let mut huge = request(Method::Get, "https://api.example/");
        huge.credential = Some(Credential {
            header: "authorization".to_owned(),
            value: Zeroizing::new("x".repeat(MAX_CREDENTIAL_BYTES + 1)),
        });
        let mut empty = request(Method::Get, "https://api.example/");
        empty.credential = Some(Credential {
            header: "authorization".to_owned(),
            value: Zeroizing::new(String::new()),
        });
        let mut as_host = request(Method::Get, "https://api.example/");
        as_host.credential = Some(Credential {
            header: "Host".to_owned(),
            value: Zeroizing::new("tok_test_s3cret0123".to_owned()),
        });
        for call in [bad_name, huge, empty, as_host] {
            assert_eq!(
                client.send(call, Limits::default()).await,
                Err(OutboundError::Refused(Refusal::InvalidHeader))
            );
        }
    }

    /// A loopback server, and a client allowed to reach it over plain HTTP.
    async fn server() -> (SafeHttpClient, String, Arc<Mutex<Vec<String>>>) {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorded = seen.clone();
        let app = axum::Router::new()
            .route(
                "/echo",
                post(move |headers: HeaderMap, body: String| async move {
                    let authorization = headers
                        .get("authorization")
                        .map(|value| value.to_str().unwrap().to_owned())
                        .unwrap_or_default();
                    recorded.lock().unwrap().push(authorization.clone());
                    let token = authorization.rsplit(' ').next().unwrap_or_default().to_owned();
                    let host = headers
                        .get("host")
                        .map(|value| value.to_str().unwrap().to_owned())
                        .unwrap_or_default();
                    let encoding = headers.get("accept-encoding").is_some();
                    let mut answer = HeaderMap::new();
                    for (name, value) in [
                        ("x-echo".to_owned(), format!("you sent {authorization}")),
                        (format!("x-{}", token.to_ascii_lowercase()), "named after it".to_owned()),
                        ("x-host".to_owned(), host),
                        ("x-encoding".to_owned(), encoding.to_string()),
                    ] {
                        answer.insert(
                            axum::http::HeaderName::try_from(name).unwrap(),
                            axum::http::HeaderValue::try_from(value).unwrap(),
                        );
                    }
                    (answer, format!("{body} / {authorization} / just {token}"))
                }),
            )
            .route(
                "/redirect",
                get(|| async { (StatusCode::FOUND, [("location", "https://elsewhere.example/")]) }),
            )
            .route("/big", get(|| async { vec![b'x'; 2 << 20] }))
            .route(
                "/big-stream",
                get(|| async {
                    let chunks = (0..64).map(|_| Ok::<_, std::io::Error>(vec![b'y'; 64 << 10]));
                    Body::from_stream(futures_util::stream::iter(chunks))
                }),
            )
            .route(
                "/slow",
                get(|| async {
                    tokio::time::sleep(Duration::from_secs(3)).await;
                    "late"
                }),
            )
            .route("/not-modified", get(|| async { StatusCode::NOT_MODIFIED }))
            .route(
                "/error",
                get(|| async { (StatusCode::INTERNAL_SERVER_ERROR, "the provider's own words").into_response() }),
            );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        tokio::spawn(async move { axum::serve(listener, app).await });
        let client = SafeHttpClient::with_policy(Policy::loopback_for_tests()).unwrap();
        (client, base, seen)
    }

    #[tokio::test]
    async fn injects_the_credential_last_and_scrubs_it_from_the_answer() {
        let (client, base, seen) = server().await;
        let mut call = request(Method::Post, &format!("{base}/echo"));
        call.body = Some(b"hello".to_vec());
        // The caller's own header of the same name never wins.
        call.headers
            .push(("authorization".to_owned(), "Bearer not-the-credential".to_owned()));
        // Headers a caller can't set are dropped.
        call.headers.push(("host".to_owned(), "internal.example".to_owned()));
        call.headers.push(("accept-encoding".to_owned(), "gzip".to_owned()));
        call.credential = Some(Credential {
            header: "authorization".to_owned(),
            value: Zeroizing::new("Bearer tok_test_s3cret0123".to_owned()),
        });
        let response = client.send(call, Limits::default()).await.unwrap();
        assert_eq!(
            seen.lock().unwrap().as_slice(),
            ["Bearer tok_test_s3cret0123"],
            "sent once, last"
        );
        assert_eq!(response.status, 200);
        assert_eq!(
            String::from_utf8(response.body).unwrap(),
            "hello / [redacted] / just [redacted]",
            "the whole value and the bare token"
        );
        let header = |name: &str| {
            response
                .headers
                .iter()
                .find(|(header, _)| header == name)
                .map(|(_, value)| value.as_str())
        };
        assert_eq!(header("x-echo"), Some("you sent [redacted]"));
        assert!(
            response.headers.iter().all(|(name, _)| !name.contains("s3cret")),
            "a header named after the credential is dropped"
        );
        assert!(
            header("x-host").unwrap().starts_with("127.0.0.1"),
            "the caller's Host isn't sent"
        );
        assert_eq!(header("x-encoding"), Some("false"), "nor its Accept-Encoding");
    }

    #[tokio::test]
    async fn bounds_what_comes_back() {
        let (client, base, _) = server().await;
        let call = |path: &str| request(Method::Get, &format!("{base}{path}"));
        assert_eq!(
            client.send(call("/redirect"), Limits::default()).await,
            Err(OutboundError::Redirected)
        );
        assert_eq!(
            client.send(call("/big"), Limits::default()).await,
            Err(OutboundError::TooLarge)
        );
        assert_eq!(
            client.send(call("/big-stream"), Limits::default()).await,
            Err(OutboundError::TooLarge),
            "a body with no length is cut off as it streams"
        );
        let quick = Limits {
            timeout: Duration::from_millis(300),
            ..Limits::default()
        };
        assert_eq!(client.send(call("/slow"), quick).await, Err(OutboundError::TimedOut));
        let unchanged = client.send(call("/not-modified"), Limits::default()).await.unwrap();
        assert_eq!(unchanged.status, 304, "a 304 is an answer, not a redirect");
        let error = client.send(call("/error"), Limits::default()).await.unwrap();
        assert_eq!(error.status, 500, "any status is an answer for the caller to classify");
        assert_eq!(
            client
                .send(request(Method::Get, "http://127.0.0.1:1/"), Limits::default())
                .await,
            Err(OutboundError::Unreachable)
        );
    }

    #[tokio::test]
    async fn passes_the_conformance_suite() {
        zupflow_conformance::outbound_http::refusals(&SafeHttpClient::new().unwrap()).await;
        let loopback = SafeHttpClient::with_policy(Policy::loopback_for_tests()).unwrap();
        zupflow_conformance::outbound_http::answers(&loopback).await;
    }

    #[cfg(feature = "local-receivers")]
    #[tokio::test]
    async fn reaches_the_named_local_receivers_and_nothing_else() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let app = axum::Router::new().route("/in", post(|| async { "ok" }));
        tokio::spawn(async move { axum::serve(listener, app).await });
        let client = SafeHttpClient::with_local_receivers(&[address]).unwrap();
        let answered = client
            .send(
                request(Method::Post, &format!("http://{address}/in")),
                Limits::default(),
            )
            .await
            .unwrap();
        assert_eq!((answered.status, answered.body), (200, b"ok".to_vec()));
        for (url, refusal) in [
            (
                format!("http://127.0.0.1:{}/in", address.port().wrapping_add(1)),
                Refusal::NotHttps,
            ),
            (format!("https://{address}/in"), Refusal::NotPublic),
            (format!("http://localhost:{}/in", address.port()), Refusal::NotHttps),
            ("http://10.1.2.3/in".to_owned(), Refusal::NotHttps),
        ] {
            assert_eq!(
                client.send(request(Method::Post, &url), Limits::default()).await,
                Err(OutboundError::Refused(refusal)),
                "{url}"
            );
        }
        assert_eq!(
            SafeHttpClient::with_local_receivers(&["10.0.0.1:80".parse().unwrap()]).err(),
            Some(LocalReceiverError::NotLoopback("10.0.0.1:80".parse().unwrap()))
        );
        assert_eq!(
            SafeHttpClient::with_local_receivers(&[]).err(),
            Some(LocalReceiverError::NoReceivers)
        );
    }

    #[test]
    fn a_local_receiver_is_plain_http_to_a_named_loopback_port_by_address() {
        let receivers: [SocketAddr; 2] = ["127.0.0.1:8787".parse().unwrap(), "[::1]:8788".parse().unwrap()];
        let receiver = |url: &str| local_receiver(&receivers, &Url::parse(url).unwrap());
        assert!(receiver("http://127.0.0.1:8787/zupflow"));
        assert!(receiver("http://[::1]:8788/"));
        for refused in [
            "http://127.0.0.1:8788/",
            "http://127.0.0.1/",
            "https://127.0.0.1:8787/",
            "http://localhost:8787/",
            "http://127.0.0.2:8787/",
            "http://10.0.0.1:8787/",
            "http://chat.northwind.example:8787/",
        ] {
            assert!(!receiver(refused), "{refused}");
        }
        assert!(!local_receiver(&[], &Url::parse("http://127.0.0.1:8787/").unwrap()));
    }

    #[test]
    fn local_apps_must_use_the_reserved_example_domain() {
        for (host, reserved) in [
            ("taskboard.example", true),
            ("a.b-c.example", true),
            ("example", false),
            (".example", false),
            ("taskboard.example.com", false),
            ("taskboard.com", false),
            ("localhost", false),
            ("taskboard.localhost", false),
            ("Taskboard.example", false),
            ("-x.example", false),
            ("x..example", false),
            ("x_y.example", false),
            ("taskboard.example.", false),
            (format!("{}example", "a.".repeat(123)).as_str(), true),
            (format!("{}example", "a.".repeat(124)).as_str(), false),
        ] {
            assert_eq!(reserved_example_name(host), reserved, "{host}");
        }
    }
}
