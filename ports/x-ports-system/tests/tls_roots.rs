//! The extra TLS roots of a network (x-spec, decision X-10) in the system's network port: a local
//! TLS server whose certificate comes from a test CA is trusted by a call that carries the CA as
//! `tls_roots`, and by no other call; the CA's name constraints still hold.

use std::net::{IpAddr, Ipv4Addr};
use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use rcgen::{
    BasicConstraints, CertificateParams, CidrSubnet, DistinguishedName, DnType, GeneralSubtree,
    IsCa, Issuer, KeyPair, KeyUsagePurpose, NameConstraints, SanType,
};
use rustls::pki_types::{CertificateDer, PrivateKeyDer, PrivatePkcs8KeyDer};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio_rustls::LazyConfigAcceptor;
use x_core::{CallContext, CallContextOptions, Cancellation};
use x_ports::network::failures::{CONNECTION_FAILED, HTTP_CLIENT_UNAVAILABLE, REQUEST_FAILED};
use x_ports::network::{HttpCommand, HttpMethod, HttpRead, Network, NetworkRead};
use x_ports_system::{SystemNetwork, SystemNetworkOptions};

const LOOPBACK: Ipv4Addr = Ipv4Addr::new(127, 0, 0, 1);

/// The name constraints of a CA that permits only the IPv4 address `address` (a /32), and also
/// excludes every DNS name when `exclude_dns` is set.
fn only_address(address: [u8; 4], exclude_dns: bool) -> NameConstraints {
    NameConstraints {
        permitted_subtrees: vec![GeneralSubtree::IpAddress(CidrSubnet::from_v4_prefix(
            address, 32,
        ))],
        excluded_subtrees: if exclude_dns {
            vec![GeneralSubtree::DnsName(String::new())]
        } else {
            vec![]
        },
    }
}

/// A test CA, with name constraints when they are given.
struct TestCa {
    params: CertificateParams,
    key: KeyPair,
    pem: String,
}

impl TestCa {
    fn new(name_constraints: Option<NameConstraints>) -> Self {
        let mut params = CertificateParams::new(Vec::<String>::new()).expect("empty names");
        params.distinguished_name = named("x test CA");
        params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        params.key_usages = vec![KeyUsagePurpose::KeyCertSign, KeyUsagePurpose::CrlSign];
        params.name_constraints = name_constraints;
        let key = KeyPair::generate().expect("a key");
        let pem = params.self_signed(&key).expect("a CA").pem();

        Self { params, key, pem }
    }

    /// The same CA (its key and its name) as a root without name constraints: it trusts every
    /// leaf of this CA, so it shows that a refusal comes from the constraints and from nothing
    /// else.
    fn unconstrained_pem(&self) -> String {
        let mut params = self.params.clone();
        params.name_constraints = None;

        params.self_signed(&self.key).expect("a CA").pem()
    }

    /// A server certificate for `sans` and its key.
    fn leaf(&self, sans: Vec<SanType>) -> (CertificateDer<'static>, PrivateKeyDer<'static>) {
        let mut params = CertificateParams::new(Vec::<String>::new()).expect("empty names");
        params.distinguished_name = named("leaf");
        params.subject_alt_names = sans;
        let key = KeyPair::generate().expect("a key");
        let issuer = Issuer::from_params(&self.params, &self.key);
        let certificate = params.signed_by(&key, &issuer).expect("a leaf");

        (
            certificate.der().clone(),
            PrivateKeyDer::from(PrivatePkcs8KeyDer::from(key.serialize_der())),
        )
    }
}

fn loopback() -> SanType {
    SanType::IpAddress(IpAddr::V4(LOOPBACK))
}

fn named(common_name: &str) -> DistinguishedName {
    let mut name = DistinguishedName::new();
    name.push(DnType::CommonName, common_name);
    name
}

/// A TLS server on `127.0.0.1:0`.
struct Server {
    port: u16,
    /// How many TCP connections it accepted.
    connections: Arc<AtomicUsize>,
    /// The ALPN protocols each client hello offered, in the order the hellos came.
    offered: Arc<Mutex<Vec<Vec<Vec<u8>>>>>,
}

impl Server {
    /// The address of the server under `host`, a name that reaches 127.0.0.1.
    fn at(&self, host: &str) -> String {
        format!("https://{host}:{}/", self.port)
    }

    fn address(&self) -> String {
        self.at("127.0.0.1")
    }
}

/// A TLS server on `127.0.0.1:0` that answers every request with `ok`; its certificate comes from
/// `ca` and is for `sans`.
async fn tls_server(ca: &TestCa, sans: Vec<SanType>) -> Server {
    let (certificate, key) = ca.leaf(sans);
    #[allow(deprecated)]
    let provider = Arc::new(rustls::crypto::ring::default_provider());
    let config = rustls::ServerConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .expect("TLS versions")
        .with_no_client_auth()
        .with_single_cert(vec![certificate], key)
        .expect("a certificate");
    let config = Arc::new(config);
    let listener = tokio::net::TcpListener::bind((LOOPBACK, 0))
        .await
        .expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let connections = Arc::new(AtomicUsize::new(0));
    let counted = connections.clone();
    let offered = Arc::new(Mutex::new(Vec::new()));
    let recorded = offered.clone();

    tokio::spawn(async move {
        loop {
            let Ok((connection, _)) = listener.accept().await else {
                return;
            };
            counted.fetch_add(1, Ordering::SeqCst);
            let config = config.clone();
            let recorded = recorded.clone();
            tokio::spawn(async move {
                // The client hello is read first, so its ALPN is recorded also for a client that
                // goes on to refuse the certificate.
                let Ok(start) =
                    LazyConfigAcceptor::new(rustls::server::Acceptor::default(), connection).await
                else {
                    return;
                };
                let protocols = start
                    .client_hello()
                    .alpn()
                    .map(|protocols| protocols.map(<[u8]>::to_vec).collect())
                    .unwrap_or_default();
                recorded.lock().unwrap().push(protocols);
                // A client that refuses the certificate ends the handshake with an error.
                let Ok(mut connection) = start.into_stream(config).await else {
                    return;
                };
                let mut request = vec![0; 4096];
                let _ = connection.read(&mut request).await;
                let _ = connection
                    .write_all(
                        b"HTTP/1.1 200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok",
                    )
                    .await;
                let _ = connection.shutdown().await;
            });
        }
    });

    Server {
        port,
        connections,
        offered,
    }
}

fn get(address: &str, tls_roots: Option<String>) -> HttpRead {
    HttpRead {
        method: HttpMethod::Get,
        address: address.to_owned(),
        content_type: String::new(),
        headers: Vec::new(),
        body: Vec::new(),
        tls_roots,
    }
}

fn post(address: &str, tls_roots: Option<String>) -> HttpCommand {
    HttpCommand {
        address: address.to_owned(),
        content_type: "application/json".to_owned(),
        headers: Vec::new(),
        body: b"{}".to_vec(),
        tls_roots,
    }
}

fn context() -> CallContext {
    CallContext::new(CallContextOptions {
        acting_key: None,
        named_keys: Vec::new(),
        cancellation: Cancellation::new(),
    })
}

fn port() -> SystemNetwork {
    SystemNetwork::new(SystemNetworkOptions::default()).expect("the port starts")
}

#[tokio::test]
async fn a_call_with_the_roots_of_its_network_trusts_a_server_of_that_ca() {
    let ca = TestCa::new(None);
    let server = tls_server(&ca, vec![loopback()]).await;

    let answer = port()
        .read(get(&server.address(), Some(ca.pem.clone())))
        .await
        .expect("the call is answered");

    assert_eq!((answer.status, answer.body), (200, b"ok".to_vec()));
}

#[tokio::test]
async fn a_server_of_a_ca_is_trusted_by_the_calls_with_its_roots_and_by_no_other_call() {
    let ca = TestCa::new(None);
    let server = tls_server(&ca, vec![loopback()]).await;
    let address = server.address();
    let port = port();

    let with = port.read(get(&address, Some(ca.pem.clone()))).await;
    let without = port.read(get(&address, None)).await.unwrap_err();
    let other_roots = port
        .read(get(&address, Some(TestCa::new(None).pem)))
        .await
        .unwrap_err();
    let with_again = port.read(get(&address, Some(ca.pem.clone()))).await;

    assert!(with.is_ok());
    assert_eq!(without.code, CONNECTION_FAILED.code, "{without}");
    assert_eq!(other_roots.code, CONNECTION_FAILED.code, "{other_roots}");
    assert!(with_again.is_ok(), "the roots of one call outlive it");
}

#[tokio::test]
async fn a_server_outside_the_name_constraints_of_the_ca_is_not_trusted() {
    let ca = TestCa::new(Some(only_address([10, 0, 0, 1], false)));
    let server = tls_server(&ca, vec![loopback()]).await;
    let port = port();

    // The same server, with the root of the same CA but without its constraints.
    let control = port
        .read(get(&server.address(), Some(ca.unconstrained_pem())))
        .await;
    let failed = port
        .read(get(&server.address(), Some(ca.pem.clone())))
        .await
        .unwrap_err();

    assert!(control.is_ok(), "{control:?}");
    assert_eq!(failed.code, CONNECTION_FAILED.code, "{failed}");
}

#[tokio::test]
async fn a_server_inside_the_name_constraints_of_the_ca_is_trusted() {
    let ca = TestCa::new(Some(only_address([127, 0, 0, 1], false)));
    let server = tls_server(&ca, vec![loopback()]).await;

    let answer = port()
        .read(get(&server.address(), Some(ca.pem.clone())))
        .await;

    assert!(answer.is_ok(), "{answer:?}");
}

#[tokio::test]
async fn the_host_name_of_the_certificate_is_still_checked() {
    let ca = TestCa::new(None);
    // A leaf for 127.0.0.2 served at 127.0.0.1, from the call's CA.
    let wrong = tls_server(
        &ca,
        vec![SanType::IpAddress(IpAddr::V4(Ipv4Addr::new(127, 0, 0, 2)))],
    )
    .await;
    // The same CA's leaf for 127.0.0.1 is trusted at the same address.
    let right = tls_server(&ca, vec![loopback()]).await;
    let port = port();

    let control = port.read(get(&right.address(), Some(ca.pem.clone()))).await;
    let failed = port
        .read(get(&wrong.address(), Some(ca.pem.clone())))
        .await
        .unwrap_err();

    assert!(control.is_ok(), "{control:?}");
    assert_eq!(failed.code, CONNECTION_FAILED.code, "{failed}");
}

#[tokio::test]
async fn a_root_that_excludes_all_dns_names_refuses_a_dns_server_although_it_permits_only_an_address()
 {
    let ca = TestCa::new(Some(only_address([10, 0, 0, 1], true)));
    let server = tls_server(&ca, vec![SanType::DnsName("localhost".try_into().unwrap())]).await;
    let address = server.at("localhost");
    let port = port();

    // The same server, with the root of the same CA but without its constraints.
    let control = port.read(get(&address, Some(ca.unconstrained_pem()))).await;
    let failed = port
        .read(get(&address, Some(ca.pem.clone())))
        .await
        .unwrap_err();

    assert!(control.is_ok(), "{control:?}");
    assert_eq!(failed.code, CONNECTION_FAILED.code, "{failed}");
}

/// RFC 5280 section 4.2.1.10: a name constraint binds only names of its own type. A CA that
/// permits only `iPAddress 10.0.0.1/32` and says nothing about DNS names therefore does NOT
/// restrict the DNS names of its leaves, and a leaf for `localhost` is trusted. A CA for a LAN
/// address must also exclude `dNSName ""` (the test above).
#[tokio::test]
async fn rfc_5280_a_root_that_permits_only_an_address_does_not_restrict_dns_names() {
    let ca = TestCa::new(Some(only_address([10, 0, 0, 1], false)));
    let server = tls_server(&ca, vec![SanType::DnsName("localhost".try_into().unwrap())]).await;

    let answer = port()
        .read(get(&server.at("localhost"), Some(ca.pem.clone())))
        .await;

    assert!(answer.is_ok(), "{answer:?}");
}

#[tokio::test]
async fn a_bundle_of_two_cas_trusts_the_servers_of_both_by_a_read_and_by_a_command() {
    let first = TestCa::new(None);
    let second = TestCa::new(None);
    let one = tls_server(&first, vec![loopback()]).await;
    let two = tls_server(&second, vec![loopback()]).await;
    let bundle = format!("{}\n{}", first.pem, second.pem);
    let port = port();

    for server in [&one, &two] {
        let read = port
            .read(get(&server.address(), Some(bundle.clone())))
            .await;
        assert!(read.is_ok(), "read: {read:?}");
        let command = port
            .command(&context(), post(&server.address(), Some(bundle.clone())))
            .await;
        assert!(command.is_ok(), "command: {command:?}");
    }
}

#[tokio::test]
async fn a_network_whose_bundle_shares_the_first_certificate_does_not_trust_the_second_ca_of_another()
 {
    let shared = TestCa::new(None);
    let only_of_a = TestCa::new(None);
    let only_of_b = TestCa::new(None);
    let server_of_a = tls_server(&only_of_a, vec![loopback()]).await;
    let server_of_b = tls_server(&only_of_b, vec![loopback()]).await;
    let network_a = format!("{}\n{}", shared.pem, only_of_a.pem);
    let network_b = format!("{}\n{}", shared.pem, only_of_b.pem);
    let port = port();

    let a_on_a = port
        .read(get(&server_of_a.address(), Some(network_a.clone())))
        .await;
    let b_on_b = port
        .read(get(&server_of_b.address(), Some(network_b.clone())))
        .await;
    let a_on_b = port
        .read(get(&server_of_a.address(), Some(network_b)))
        .await
        .unwrap_err();
    let a_on_b_command = port
        .command(
            &context(),
            post(
                &server_of_a.address(),
                Some(network_a.replace(&only_of_a.pem, &only_of_b.pem)),
            ),
        )
        .await
        .unwrap_err();

    assert!(a_on_a.is_ok(), "{a_on_a:?}");
    assert!(b_on_b.is_ok(), "{b_on_b:?}");
    assert_eq!(a_on_b.code, CONNECTION_FAILED.code, "{a_on_b}");
    assert_eq!(
        a_on_b_command.code, CONNECTION_FAILED.code,
        "{a_on_b_command}"
    );
}

#[tokio::test]
async fn a_certificate_the_client_does_not_trust_is_named_as_such_and_not_tried_again() {
    let ca = TestCa::new(None);
    let server = tls_server(&ca, vec![loopback()]).await;
    let port = port();

    // The same server answers with the right roots.
    let control = port
        .read(get(&server.address(), Some(ca.pem.clone())))
        .await;
    assert!(control.is_ok(), "{control:?}");
    let before = server.connections.load(Ordering::SeqCst);
    let failed = port.read(get(&server.address(), None)).await.unwrap_err();

    assert_eq!(failed.code, CONNECTION_FAILED.code, "{failed}");
    assert!(
        failed
            .message
            .contains("the server's certificate is not trusted"),
        "{failed}"
    );
    // A bad certificate is not a transient failure: one connection, no retry.
    assert_eq!(server.connections.load(Ordering::SeqCst) - before, 1);
}

#[tokio::test]
async fn a_command_whose_client_cannot_be_built_reports_no_command_sent() {
    let context = context();

    let failed = port()
        .command(
            &context,
            post(
                "https://127.0.0.1:9/",
                Some("-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n".to_owned()),
            ),
        )
        .await
        .unwrap_err();

    assert_eq!(failed.code, HTTP_CLIENT_UNAVAILABLE.code, "{failed}");
    assert!(
        context.effects_as_json().is_empty(),
        "{:?}",
        context.effects_as_json()
    );
}

/// A server of TCP only: it counts the connections it accepts and answers each by `behaviour`.
struct Raw {
    port: u16,
    connections: Arc<AtomicUsize>,
}

enum Behaviour {
    /// Closes the connection at once.
    Close,
    /// Writes bytes that are no TLS and closes.
    NotTls,
    /// Plain HTTP: the status and the head of an answer whose body is cut short, then closes.
    BodyCutShort,
}

async fn raw_server(behaviour: Behaviour) -> Raw {
    let listener = tokio::net::TcpListener::bind((LOOPBACK, 0))
        .await
        .expect("a port");
    let port = listener.local_addr().expect("an address").port();
    let connections = Arc::new(AtomicUsize::new(0));
    let counted = connections.clone();

    tokio::spawn(async move {
        loop {
            let Ok((mut connection, _)) = listener.accept().await else {
                return;
            };
            counted.fetch_add(1, Ordering::SeqCst);
            if matches!(behaviour, Behaviour::BodyCutShort) {
                let mut head = vec![0; 1024];
                let _ = connection.read(&mut head).await;
                let _ = connection
                    .write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 100\r\n\r\nonly this")
                    .await;
                let _ = connection.shutdown().await;
            }
            if matches!(behaviour, Behaviour::NotTls) {
                let _ = connection
                    .write_all(b"HTTP/1.0 400 Bad Request\r\n\r\nno tls here")
                    .await;
                let _ = connection.shutdown().await;
            }
        }
    });

    Raw { port, connections }
}

/// How many attempts a reading call makes (`READ_ATTEMPTS` of the port).
const READ_ATTEMPTS: usize = 3;

/// A reading call that fails with an error of the connection that is no refused certificate is
/// tried again, `READ_ATTEMPTS` times in all: here the server closes at once (S7: a mutant that
/// does not retry a failed connection survived).
#[tokio::test]
async fn a_connection_that_is_closed_is_tried_again() {
    let server = raw_server(Behaviour::Close).await;

    let failed = port()
        .read(get(&format!("https://127.0.0.1:{}/", server.port), None))
        .await
        .unwrap_err();

    assert_eq!(failed.code, CONNECTION_FAILED.code, "{failed}");
    assert_eq!(server.connections.load(Ordering::SeqCst), READ_ATTEMPTS);
}

/// Nothing listens: the connection is refused, and a reading call is tried again after each of
/// the pauses (200 ms), so it takes at least two of them (S7).
#[tokio::test]
async fn a_refused_connection_is_tried_again() {
    let port_without_listener = {
        let listener = std::net::TcpListener::bind((LOOPBACK, 0)).unwrap();
        listener.local_addr().unwrap().port()
    };
    let started = Instant::now();

    let failed = port()
        .read(get(
            &format!("https://127.0.0.1:{port_without_listener}/"),
            None,
        ))
        .await
        .unwrap_err();

    assert_eq!(failed.code, CONNECTION_FAILED.code, "{failed}");
    assert!(
        started.elapsed() >= 2 * Duration::from_millis(200),
        "tried again after each pause: {:?}",
        started.elapsed()
    );
}

/// An error of rustls that is no certificate error (the server speaks no TLS) is no refusal of a
/// certificate: it is told as a failure of the connection and tried again (S8: a mutant that
/// took every rustls error for a certificate error survived).
#[tokio::test]
async fn a_rustls_error_that_is_no_certificate_error_is_tried_again() {
    let server = raw_server(Behaviour::NotTls).await;

    let failed = port()
        .read(get(&format!("https://127.0.0.1:{}/", server.port), None))
        .await
        .unwrap_err();

    assert_eq!(failed.code, CONNECTION_FAILED.code, "{failed}");
    assert!(
        !failed.message.contains("certificate is not trusted"),
        "{failed}"
    );
    assert_eq!(server.connections.load(Ordering::SeqCst), READ_ATTEMPTS);
}

/// A reading call whose body broke off after the status (the server promised 100 bytes, sent 9
/// and closed) is tried again, `READ_ATTEMPTS` times in all, although an answer's status had
/// come: the port's retry follows the kind of the failure, not whether a status arrived (C4: a
/// mutant that did not retry such a call survived). Plain HTTP, so TLS is not in play.
#[tokio::test]
async fn a_body_that_broke_off_after_the_status_is_tried_again() {
    let server = raw_server(Behaviour::BodyCutShort).await;

    let failed = port()
        .read(get(&format!("http://127.0.0.1:{}/", server.port), None))
        .await
        .unwrap_err();

    assert_eq!(failed.code, REQUEST_FAILED.code, "{failed}");
    assert_eq!(server.connections.load(Ordering::SeqCst), READ_ATTEMPTS);
}

/// The client with extra roots speaks the protocols of the client without them: reqwest's
/// default client offers `h2` and `http/1.1` (its `http2` feature), and the client the port
/// builds itself must not lose them.
#[tokio::test]
async fn the_client_with_roots_offers_the_same_alpn_as_the_client_without() {
    let ca = TestCa::new(None);
    let server = tls_server(&ca, vec![loopback()]).await;
    let port = port();

    // The client without extra roots refuses the certificate after its hello was recorded.
    let _ = port.read(get(&server.address(), None)).await;
    let with = port
        .read(get(&server.address(), Some(ca.pem.clone())))
        .await;

    assert!(with.is_ok(), "{with:?}");
    let offered = server.offered.lock().unwrap().clone();
    assert_eq!(offered.len(), 2, "{offered:?}");
    assert_eq!(offered[0], offered[1], "without roots, with roots");
    assert_eq!(offered[0], vec![b"h2".to_vec(), b"http/1.1".to_vec()]);
}
