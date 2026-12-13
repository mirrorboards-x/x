//! The network port over reqwest with rustls. The host sets the time limits and the largest
//! answer here, in one place ([`SystemNetworkOptions`]). A call trusts the webpki roots and,
//! when its network has `tls_roots` (decision X-10), those besides them, and no other call does:
//! the port keeps one client for the calls without extra roots and one for each set of roots it
//! met, made once. The roots of the system are never read. A reading call whose failure is
//! transient is tried again after a pause, at most [`READ_ATTEMPTS`] times in all. A failure is
//! transient when the connection cannot be made (`connection_failed`, except for a server
//! certificate that is not trusted) or the call fails otherwise (`request_failed`), and that
//! includes a body that broke off after the status came. It is not transient when the call timed
//! out, was redirected, has no http address, has an answer that is too large, has no client
//! that can be built, or meets a certificate that is not trusted. A changing call is sent once,
//! unless the call was cancelled before it left.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use async_trait::async_trait;
use reqwest::{Client, Method, Response, redirect};
use rustls::RootCertStore;
use rustls::pki_types::CertificateDer;
use x_core::{CallContext, Failure};
use x_ports::network::effects::report_command_sent;
use x_ports::network::failures::{
    ADDRESS_INVALID, ANSWER_TOO_LARGE, CONNECTION_FAILED, HTTP_CLIENT_UNAVAILABLE,
    REDIRECT_NOT_FOLLOWED, REQUEST_FAILED, REQUEST_TIMED_OUT,
};
use x_ports::network::{HttpAnswer, HttpCommand, HttpMethod, HttpRead, Network, NetworkRead};

/// How many times a reading call is tried before its failure is given back.
pub const READ_ATTEMPTS: usize = 3;

/// The pause before a reading call is tried again.
const RETRY_PAUSE: Duration = Duration::from_millis(200);

/// The limits of the network port, set by the host.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SystemNetworkOptions {
    /// How long a connection may take to open.
    pub connect_timeout: Duration,
    /// How long a whole call may take.
    pub request_timeout: Duration,
    /// The largest answer taken, in bytes.
    pub answer_limit_bytes: usize,
}

impl Default for SystemNetworkOptions {
    fn default() -> Self {
        Self {
            connect_timeout: Duration::from_secs(10),
            request_timeout: Duration::from_secs(30),
            answer_limit_bytes: 16 * 1024 * 1024,
        }
    }
}

/// The network port of the operating system.
pub struct SystemNetwork {
    options: SystemNetworkOptions,
    /// The client of the calls without extra roots.
    client: Client,
    /// The clients of the calls with extra roots, by the whole PEM text of the roots: never a
    /// prefix of it, so networks whose bundles share a first certificate do not share a client.
    rooted_clients: Mutex<HashMap<String, Client>>,
}

/// One call, read or command, as the client sends it.
struct Call<'a> {
    method: Method,
    address: &'a str,
    content_type: &'a str,
    headers: &'a [(String, String)],
    body: &'a [u8],
    tls_roots: Option<&'a str>,
}

/// One attempt of a call: the status once the answer's head arrived, the whole answer or the
/// failure, and whether a failure is worth another attempt of a reading call.
struct Attempt {
    status: Option<u16>,
    outcome: Result<HttpAnswer, Failure>,
    transient: bool,
}

impl Attempt {
    /// A failure that is final: no answer came and trying again changes nothing.
    fn refused(failure: Failure) -> Self {
        Self {
            status: None,
            outcome: Err(failure),
            transient: false,
        }
    }
}

impl SystemNetwork {
    pub fn new(options: SystemNetworkOptions) -> Result<Self, Failure> {
        let client = client_of(&options, None)?;

        Ok(Self {
            options,
            client,
            rooted_clients: Mutex::new(HashMap::new()),
        })
    }

    /// The client for a call with `tls_roots`: the one without extra roots for none, else the
    /// one made for these roots, made once.
    fn client_for(&self, tls_roots: Option<&str>) -> Result<Client, Failure> {
        let Some(roots) = tls_roots else {
            return Ok(self.client.clone());
        };
        let mut clients = self
            .rooted_clients
            .lock()
            .expect("no thread panics while it holds the clients");
        if let Some(client) = clients.get(roots) {
            return Ok(client.clone());
        }

        let client = client_of(&self.options, Some(roots))?;
        clients.insert(roots.to_owned(), client.clone());

        Ok(client)
    }

    /// One attempt of `call`: the answer's status once it arrived, and the whole answer or the
    /// failure. A failure after the status (a body that broke off or is too large) still gives
    /// the status, so a command reports it.
    async fn send(&self, call: &Call<'_>) -> Attempt {
        let is_http = call.address.starts_with("http://") || call.address.starts_with("https://");
        if !is_http {
            let invalid = ADDRESS_INVALID.failure(format!(
                "{:?} is no http:// or https:// address",
                call.address
            ));

            return Attempt::refused(invalid);
        }

        let client = match self.client_for(call.tls_roots) {
            Ok(client) => client,
            Err(failure) => return Attempt::refused(failure),
        };
        let mut request = client.request(call.method.clone(), call.address);
        for (name, value) in call.headers {
            request = request.header(name, value);
        }
        if !call.body.is_empty() {
            request = request
                .header("content-type", call.content_type)
                .body(call.body.to_vec());
        }

        let response = match request.send().await {
            Ok(response) => response,
            Err(error) => {
                let (failure, transient) = failure_of(call.address, &error);

                return Attempt {
                    status: None,
                    outcome: Err(failure),
                    transient,
                };
            }
        };
        let status = response.status().as_u16();
        if response.status().is_redirection() {
            let redirect = REDIRECT_NOT_FOLLOWED.failure(format!(
                "{} answered with the redirect {status}, which x does not follow",
                call.address
            ));

            return Attempt {
                status: Some(status),
                outcome: Err(redirect),
                transient: false,
            };
        }

        let outcome = self.answer_of(call.address, response).await;
        let transient = outcome
            .as_ref()
            .is_err_and(|failure| failure.code == REQUEST_FAILED.code);

        Attempt {
            status: Some(status),
            outcome,
            transient,
        }
    }

    async fn answer_of(
        &self,
        address: &str,
        mut response: Response,
    ) -> Result<HttpAnswer, Failure> {
        let status = response.status().as_u16();
        let mut body = Vec::new();

        while let Some(chunk) = response
            .chunk()
            .await
            .map_err(|error| failure_of(address, &error).0)?
        {
            if body.len() + chunk.len() > self.options.answer_limit_bytes {
                return Err(ANSWER_TOO_LARGE.failure(format!(
                    "the answer of {address} is larger than {} bytes",
                    self.options.answer_limit_bytes
                )));
            }
            body.extend_from_slice(&chunk);
        }

        Ok(HttpAnswer { status, body })
    }
}

/// The trust anchors of a call with `tls_roots`: every webpki root and, added to them, each
/// certificate of the PEM text. Never the roots of the system. The text is read by
/// [`x_core::tls_roots::parse`], the one reading that `Network::check` and `x network list` use
/// too, so the port trusts exactly the roots that are listed. A text that reading refuses is
/// `http_client_unavailable`: the call trusts nothing it was not given.
fn root_store(tls_roots: &str) -> Result<RootCertStore, Failure> {
    let unavailable = |problem: String| {
        HTTP_CLIENT_UNAVAILABLE.failure(format!("the tls_roots of the network {problem}"))
    };
    let mut roots = RootCertStore {
        roots: webpki_roots::TLS_SERVER_ROOTS.to_vec(),
    };

    for der in x_core::tls_roots::parse(tls_roots).map_err(unavailable)? {
        roots
            .add(CertificateDer::from(der))
            .map_err(|error| unavailable(format!("have a root that rustls refuses: {error}")))?;
    }

    Ok(roots)
}

/// A client with the port's limits, trusting the webpki roots of reqwest's `rustls-tls` or, with
/// `tls_roots`, the webpki roots and the certificates of the PEM text besides them, on ring.
fn client_of(options: &SystemNetworkOptions, tls_roots: Option<&str>) -> Result<Client, Failure> {
    let mut builder = Client::builder()
        .connect_timeout(options.connect_timeout)
        .timeout(options.request_timeout)
        .redirect(redirect::Policy::none());
    if let Some(text) = tls_roots {
        let roots = root_store(text)?;
        #[allow(deprecated)]
        let provider = std::sync::Arc::new(rustls::crypto::ring::default_provider());
        let mut config = rustls::ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|error| HTTP_CLIENT_UNAVAILABLE.failure(error.to_string()))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        // The protocols that reqwest's own client offers with its `http2` feature, in its order.
        config.alpn_protocols = vec![b"h2".to_vec(), b"http/1.1".to_vec()];
        builder = builder.use_preconfigured_tls(config);
    }

    builder
        .build()
        .map_err(|error| HTTP_CLIENT_UNAVAILABLE.failure(error.to_string()))
}

/// The port's failure for an error of the client, and whether a reading call that failed so is
/// tried again. A refused certificate is `connection_failed` that names its cause and is not
/// transient: x-spec "Porty" retries only transient failures, and no attempt makes a server's
/// certificate trusted.
fn failure_of(address: &str, error: &reqwest::Error) -> (Failure, bool) {
    if error.is_timeout() {
        let failure = REQUEST_TIMED_OUT.failure(format!("{address} did not answer in time"));

        return (failure, false);
    }
    if let Some(refused) = certificate_error(error) {
        let failure = CONNECTION_FAILED.failure(format!(
            "{address} cannot be reached: the server's certificate is not trusted: {refused}"
        ));

        return (failure, false);
    }
    if error.is_connect() {
        let failure = CONNECTION_FAILED.failure(format!("{address} cannot be reached: {error}"));

        return (failure, true);
    }

    let failure = REQUEST_FAILED.failure(format!("the call to {address} failed: {error}"));

    (failure, true)
}

/// The rustls error that an `io::Error` carries as its payload, also inside another one.
fn rustls_in_io(io: &std::io::Error) -> Option<&rustls::Error> {
    let inner = io.get_ref()?;

    inner.downcast_ref::<rustls::Error>().or_else(|| {
        inner
            .downcast_ref::<std::io::Error>()
            .and_then(rustls_in_io)
    })
}

/// The certificate error of rustls in the chain of `error`, if there is one. The chain's
/// `io::Error` carries it as its payload, which `source` of `io::Error` skips, so the payload is
/// looked at on its own.
fn certificate_error(error: &reqwest::Error) -> Option<&rustls::Error> {
    let mut link: Option<&(dyn std::error::Error + 'static)> = Some(error);
    while let Some(current) = link {
        let found = current
            .downcast_ref::<rustls::Error>()
            .or_else(|| {
                current
                    .downcast_ref::<std::io::Error>()
                    .and_then(rustls_in_io)
            })
            .filter(|error| matches!(error, rustls::Error::InvalidCertificate(_)));
        if found.is_some() {
            return found;
        }
        link = current.source();
    }

    None
}

#[async_trait(?Send)]
impl NetworkRead for SystemNetwork {
    async fn read(&self, request: HttpRead) -> Result<HttpAnswer, Failure> {
        let method = match request.method {
            HttpMethod::Get => Method::GET,
            HttpMethod::Post => Method::POST,
        };
        let call = Call {
            method,
            address: &request.address,
            content_type: &request.content_type,
            headers: &request.headers,
            body: &request.body,
            tls_roots: request.tls_roots.as_deref(),
        };

        let mut attempt = 1;
        loop {
            let sent = self.send(&call).await;
            if sent.outcome.is_err() && sent.transient && attempt < READ_ATTEMPTS {
                attempt += 1;
                tokio::time::sleep(RETRY_PAUSE).await;
                continue;
            }

            return sent.outcome;
        }
    }

    async fn pause(&self, duration: Duration) {
        tokio::time::sleep(duration).await;
    }
}

#[async_trait(?Send)]
impl Network for SystemNetwork {
    async fn command(
        &self,
        context: &CallContext,
        request: HttpCommand,
    ) -> Result<HttpAnswer, Failure> {
        // Ctrl-C up to here sends nothing: the call's cancellation is checked right before the
        // connection is made and the request leaves, with no wait between.
        if context.cancellation().is_cancelled() {
            return Err(Failure::cancelled());
        }

        let call = Call {
            method: Method::POST,
            address: &request.address,
            content_type: &request.content_type,
            headers: &request.headers,
            body: &request.body,
            tls_roots: request.tls_roots.as_deref(),
        };

        let Attempt {
            status, outcome, ..
        } = self.send(&call).await;

        // A call that failed before it left (no connection, no http address, no client) reached
        // nothing;
        // any other may have reached the server, with the status when it arrived.
        let never_left = outcome.as_ref().is_err_and(|failure| {
            failure.code == CONNECTION_FAILED.code
                || failure.code == ADDRESS_INVALID.code
                || failure.code == HTTP_CLIENT_UNAVAILABLE.code
        });
        if !never_left {
            report_command_sent(context, &request.address, status);
        }

        outcome
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A self-signed certificate that can be a trust anchor, as PEM text.
    fn certificate() -> String {
        let params = rcgen::CertificateParams::new(Vec::<String>::new()).unwrap();
        let key = rcgen::KeyPair::generate().unwrap();

        params.self_signed(&key).unwrap().pem()
    }

    #[test]
    fn the_store_holds_every_webpki_root_and_each_extra_root() {
        let text = format!("{}\n{}", certificate(), certificate());

        let store = root_store(&text).unwrap();

        assert_eq!(store.roots.len(), webpki_roots::TLS_SERVER_ROOTS.len() + 2);
        for anchor in webpki_roots::TLS_SERVER_ROOTS {
            assert!(
                store.roots.iter().any(|held| held.subject == anchor.subject
                    && held.subject_public_key_info == anchor.subject_public_key_info),
                "a webpki root is missing"
            );
        }
    }

    #[test]
    fn roots_that_are_no_certificate_make_no_store() {
        for text in [
            "",
            "not a certificate",
            "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n",
        ] {
            let refused = root_store(text).unwrap_err();
            assert_eq!(refused.code, HTTP_CLIENT_UNAVAILABLE.code, "{text:?}");
        }
    }

    /// The network that lists `text` as its roots, as the terminal and the engine hold it.
    fn network_with(text: &str) -> x_core::Network {
        let mut network = x_core::Network::built_in(x_core::network::LOCALNET).unwrap();
        network.tls_roots = Some(text.to_owned());

        network
    }

    /// The anchors of `store` after the webpki roots: the extra roots.
    fn extras(store: &RootCertStore) -> &[rustls::pki_types::TrustAnchor<'static>] {
        &store.roots[webpki_roots::TLS_SERVER_ROOTS.len()..]
    }

    /// The anchor that rustls makes of the DER of a root.
    fn anchor_of(der: &[u8]) -> rustls::pki_types::TrustAnchor<'static> {
        let mut store = RootCertStore::empty();
        store.add(CertificateDer::from(der.to_vec())).unwrap();

        store.roots.remove(0)
    }

    /// One reading of the text decides what is checked, listed and trusted: the roots the port
    /// trusts are, one by one and in order, the roots `x network list` shows by fingerprint,
    /// also for PEM that is indented as it is inside a TOML string.
    #[test]
    fn the_port_trusts_exactly_the_roots_the_network_lists() {
        let plain = format!("{}\n{}", certificate(), certificate());
        let indented: String = plain.lines().map(|line| format!("    {line}\n")).collect();

        for text in [plain, indented] {
            let network = network_with(&text);
            let listed = network.tls_root_summaries().unwrap();
            let ders = network.tls_root_ders().unwrap();

            let store = root_store(&text).unwrap();

            assert_eq!(listed.len(), 2);
            assert_eq!(extras(&store).len(), listed.len());
            for ((anchor, root), der) in extras(&store).iter().zip(&listed).zip(&ders) {
                assert_eq!(root.fingerprint, x_core::tls_roots::fingerprint(der));
                assert_eq!(anchor, &anchor_of(der), "the root {}", root.fingerprint);
            }
        }
    }

    /// What `Network::check` refuses, the port makes no store of: the texts that the pem reader of
    /// rustls-pki-types takes differently from the walk of x-core.
    #[test]
    fn the_port_refuses_the_texts_that_check_refuses() {
        let (first, second) = (certificate(), certificate());
        let end = "-----END CERTIFICATE-----";
        for (what, text) in [
            (
                "an end line with trailing text before another block",
                first.replace(end, &format!("{end} trailing")) + &second,
            ),
            ("a lone CR", first.replacen("\n", "\r", 1)),
            ("two files glued", format!("{}{second}", first.trim_end())),
        ] {
            assert!(network_with(&text).check().is_err(), "{what}: check");

            let refused = root_store(&text).unwrap_err();

            assert_eq!(refused.code, HTTP_CLIENT_UNAVAILABLE.code, "{what}");
        }
    }
}
