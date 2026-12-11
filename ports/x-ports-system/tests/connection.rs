//! The system's connection beyond what the conformance suite says (x-spec, decision X-36): the
//! host's limits are set beside the network's, a request is checked before anything is opened,
//! and the certificate pinned is the whole check of the server, as the mesh's client pins a
//! gateway's (MS-44).

use std::time::Duration;

use futures::{SinkExt as _, StreamExt as _};
use x_core::{CallContext, CallContextOptions, Cancellation};
use x_ports::connection::{Connection as _, ConnectionRead as _};
use x_ports_conformance::connection::TestEndpoint;
use x_ports_conformance::connection_server::{ConnectionServer, Negotiated, Posture};
use x_ports_system::{SystemConnection, SystemConnectionOptions, SystemNetworkOptions};

fn context() -> CallContext {
    CallContext::new(CallContextOptions {
        acting_key: None,
        named_keys: Vec::new(),
        cancellation: Cancellation::new(),
    })
}

/// The connection's connect limit is the network's, the answer limit is above the gateway's
/// 30 s wait for a sleeping service (MS-21), and the idle time is the gateway's (MS-32).
#[test]
fn the_limits_of_the_connection_follow_those_of_the_network() {
    let network = SystemNetworkOptions::default();
    let connection = SystemConnectionOptions::default();

    assert_eq!(connection.connect_timeout, network.connect_timeout);
    // The gateway holds the tunnel of a sleeping service up to 30 s (MS-21) and then answers
    // `still_waking`: the answer is waited for longer, so the client reads that answer.
    assert!(connection.answer_timeout > Duration::from_secs(30));
    assert_eq!(connection.answer_timeout, Duration::from_secs(35));
    assert_eq!(connection.idle_timeout, Duration::from_secs(300));
    // HTTP/2 keepalive as the mesh's Go client has it, also while idle.
    assert_eq!(connection.keep_alive_interval, Duration::from_secs(30));
    assert_eq!(connection.keep_alive_timeout, Duration::from_secs(15));
}

/// A request is checked before a client is built or a socket is opened: an address that is no
/// `https://` one is `connection_request_invalid` with no server at all.
#[tokio::test(flavor = "current_thread")]
async fn a_request_that_is_no_https_address_never_reaches_the_network() {
    let server = ConnectionServer::start();
    let mut request = server.endpoint(TestEndpoint::Echoes);
    request.address = request.address.replace("https://", "http://");
    let port = SystemConnection::new(SystemConnectionOptions::default()).unwrap();

    let reading = port
        .open_reading(context().cancellation(), request.clone())
        .await;
    let changing = port.open_changing(&context(), request.clone()).await;

    assert_eq!(reading.err().unwrap().code, "connection_request_invalid");
    assert_eq!(changing.err().unwrap().code, "connection_request_invalid");
    assert_eq!(server.observed(&request).openings, 0);
}

/// The server's certificate is the check, and the name in it is not: the test server's
/// certificate names `localhost`, and the port opens it by `127.0.0.1`.
#[tokio::test(flavor = "current_thread")]
async fn the_pinned_certificate_is_the_whole_check_of_the_server() {
    let server = ConnectionServer::start();
    let request = server.endpoint(TestEndpoint::Silent);
    assert!(request.address.contains("127.0.0.1"));
    let port = SystemConnection::new(SystemConnectionOptions::default()).unwrap();

    let open = port
        .open_reading(context().cancellation(), request.clone())
        .await;

    assert!(open.is_ok());
    assert_eq!(server.observed(&request).openings, 1);
}

/// A server that is refused at the secure channel opens nothing and sees no request, whether the
/// call reads or changes, and a changing call reports no effect: the request never left.
async fn is_refused_before_anything_is_sent(posture: Posture) {
    let server = ConnectionServer::start_with(posture);
    let request = server.endpoint(TestEndpoint::Echoes);
    let options = SystemConnectionOptions {
        connect_timeout: Duration::from_secs(5),
        answer_timeout: Duration::from_secs(5),
        idle_timeout: Duration::from_secs(5),
        ..SystemConnectionOptions::default()
    };
    let port = SystemConnection::new(options).unwrap();

    let reading = port
        .open_reading(context().cancellation(), request.clone())
        .await;
    let changing_context = context();
    let changing = port.open_changing(&changing_context, request.clone()).await;

    assert_eq!(reading.err().unwrap().code, "connection_unreachable");
    assert_eq!(changing.err().unwrap().code, "connection_unreachable");
    assert!(changing_context.effects().is_empty());
    assert_eq!(server.observed(&request).openings, 0);
}

/// The pinned certificate is the server's, but another key presents it: the server cannot sign
/// for it, so the channel is not the pinned server's.
#[tokio::test(flavor = "current_thread")]
async fn the_pinned_certificate_presented_with_another_key_is_refused() {
    is_refused_before_anything_is_sent(Posture::PinnedCertificateWithAnotherKey).await;
}

/// TLS 1.3 only: a server that speaks TLS 1.2 is refused.
#[tokio::test(flavor = "current_thread")]
async fn a_server_that_speaks_tls_1_2_only_is_refused() {
    is_refused_before_anything_is_sent(Posture::Tls12Only).await;
}

/// HTTP/2 only: a server that does not offer `h2` is refused.
#[tokio::test(flavor = "current_thread")]
async fn a_server_that_offers_no_h2_is_refused() {
    is_refused_before_anything_is_sent(Posture::NoH2).await;
}

/// What the port negotiates with the gateway: TLS 1.3 and `h2`.
#[tokio::test(flavor = "current_thread")]
async fn the_port_negotiates_tls_1_3_and_h2() {
    let server = ConnectionServer::start();
    let request = server.endpoint(TestEndpoint::Silent);
    let port = SystemConnection::new(SystemConnectionOptions::default()).unwrap();

    let open = port
        .open_reading(context().cancellation(), request.clone())
        .await;

    assert!(open.is_ok());
    assert_eq!(
        server.negotiated(),
        vec![Negotiated {
            alpn: Some("h2".to_owned()),
            version: "TLSv1_3".to_owned(),
        }]
    );
    assert_eq!(server.observed(&request).method, "POST");
}

/// Keepalive finds a dead path: the server opens the connection and then stops serving it, so no
/// pong comes, and the reader ends with `connection_broken` long before the idle time.
#[tokio::test(flavor = "current_thread")]
async fn keepalive_breaks_a_connection_whose_path_stopped_answering() {
    let server = ConnectionServer::start();
    let request = server.freezing_endpoint();
    let options = SystemConnectionOptions {
        connect_timeout: Duration::from_secs(5),
        answer_timeout: Duration::from_secs(5),
        idle_timeout: Duration::from_secs(120),
        keep_alive_interval: Duration::from_millis(150),
        keep_alive_timeout: Duration::from_millis(150),
    };
    let port = SystemConnection::new(options).unwrap();
    let mut open = port
        .open_reading(context().cancellation(), request)
        .await
        .unwrap()
        .into_result()
        .unwrap();

    let next = tokio::time::timeout(Duration::from_secs(5), open.chunks.next())
        .await
        .expect("the keepalive ended the wait");

    assert_eq!(next.unwrap().unwrap_err().code, "connection_broken");
}

/// A close waits at most three seconds in all, also when it waits for the server's window to take
/// a chunk it was handed: against a server that reads nothing, a close returns, and the stream is
/// reset, not left waiting.
#[tokio::test(flavor = "current_thread")]
async fn a_close_waits_three_seconds_in_all_even_for_a_window_that_stays_shut() {
    let server = ConnectionServer::start();
    let request = server.endpoint(TestEndpoint::Silent);
    let options = SystemConnectionOptions {
        idle_timeout: Duration::from_secs(120),
        ..SystemConnectionOptions::default()
    };
    let port = SystemConnection::new(options).unwrap();
    let mut open = port
        .open_reading(context().cancellation(), request.clone())
        .await
        .unwrap()
        .into_result()
        .unwrap();
    // Fill the window until a send waits, with a chunk handed over and not flushed.
    loop {
        let sending = open.sender.send(vec![7; 64 * 1024]);
        if tokio::time::timeout(Duration::from_millis(200), sending)
            .await
            .is_err()
        {
            break;
        }
    }

    let started = std::time::Instant::now();
    let closed = tokio::time::timeout(Duration::from_secs(6), open.sender.close())
        .await
        .expect("the close ended");

    assert!(closed.is_ok());
    assert!(
        started.elapsed() < Duration::from_millis(3600),
        "the close took {:?}",
        started.elapsed()
    );
}
