//! The connection port of a call (x-spec, decision X-36) on the substitute connection, the
//! checks of a request, and the refusal in the place of a connection port that a host without
//! one uses (decision X-6). Natively and as WASM:
//! `bin/test-scenarios.sh framework/x-ports connection`.

use std::rc::Rc;

use futures::{SinkExt as _, StreamExt as _};
use x_core::network::LOCALNET;
use x_core::{CallContext, CallContextOptions, Cancellation, Network};
use x_ports::connection::unavailable_connection::UnavailableConnection;
use x_ports::connection::{Connection, ConnectionRead, ConnectionRequest};
use x_ports::port_set::{CallBinding, CallLife, CallPorts, PortSet};
use x_ports_substitute::ExampleWorld;
use x_ports_substitute::connection::SubstituteGateway;
use x_scenario::scenario;

const ADDRESS: &str = "https://gateway.test:15010/aura/mesh/v1/client-tunnels";
const CERTIFICATE: &[u8] = b"the gateway's certificate";

fn request() -> ConnectionRequest {
    ConnectionRequest {
        address: ADDRESS.to_owned(),
        headers: vec![("aura-tunnel".to_owned(), "c2lnbmVk".to_owned())],
        pinned_certificate: CERTIFICATE.to_vec(),
    }
}

fn context() -> (Rc<CallContext>, Cancellation) {
    let cancellation = Cancellation::new();
    let context = Rc::new(CallContext::new(CallContextOptions {
        acting_key: None,
        named_keys: Vec::new(),
        cancellation: cancellation.clone(),
    }));

    (context, cancellation)
}

/// The refusal is no connection port to run the conformance suite on: every call of it ends with
/// `port_unavailable`, naming the port and the host, before the address is looked at and with no
/// effect (decision X-6).
#[scenario]
async fn the_refusal_refuses_every_call_before_anything_is_sent() {
    let refusal = UnavailableConnection::new("browser");
    let (context, _) = context();
    let invalid = ConnectionRequest {
        address: "not an address".to_owned(),
        ..request()
    };

    for request in [request(), invalid] {
        let reading = refusal
            .open_reading(context.cancellation(), request.clone())
            .await
            .err()
            .unwrap();
        let changing = refusal
            .open_changing(&context, request)
            .await
            .err()
            .unwrap();

        for failure in [reading, changing] {
            assert_eq!(failure.code, "port_unavailable");
            assert_eq!(
                failure.message,
                "the connection port is not available on the browser host; nothing was read, \
                 written or sent"
            );
        }
    }
    assert!(context.effects().is_empty());
}

fn call_on(world: &ExampleWorld) -> (CallPorts, Rc<CallContext>, Cancellation, CallLife) {
    let (context, cancellation) = context();
    let (ports, life) = PortSet::new(world.simple_ports()).for_call(CallBinding {
        network: Network::built_in(LOCALNET),
        context: context.clone(),
    });

    (ports, context, cancellation, life)
}

/// The port of a call gives the host's connection the call's context: the effect of a changing
/// connection lands on the call, a reading connection reports none, and the bytes go both ways.
#[scenario]
async fn a_call_opens_connections_and_the_changing_one_reports_its_effect_to_the_call() {
    let world = ExampleWorld::new();
    world
        .connection
        .place(ADDRESS, CERTIFICATE, SubstituteGateway::Echoes);
    let (ports, context, _cancellation, _life) = call_on(&world);

    let mut reading = ports
        .connection
        .reading()
        .open_reading(request())
        .await
        .unwrap()
        .into_result()
        .unwrap();
    assert!(context.effects().is_empty());

    reading.sender.send(b"read".to_vec()).await.unwrap();
    assert_eq!(reading.chunks.next().await.unwrap().unwrap(), b"read");

    let mut changing = ports
        .connection
        .open_changing(request())
        .await
        .unwrap()
        .into_result()
        .unwrap();
    changing.sender.send(b"change".to_vec()).await.unwrap();
    assert_eq!(changing.chunks.next().await.unwrap().unwrap(), b"change");

    assert_eq!(
        context.effects_as_json(),
        vec![serde_json::json!({"kind": "connection_opened", "address": ADDRESS})]
    );
}

/// A connection a router kept, and a call's port, are worth nothing once the call ended.
#[scenario]
async fn a_connection_and_a_port_of_an_ended_call_are_call_ended() {
    let world = ExampleWorld::new();
    world
        .connection
        .place(ADDRESS, CERTIFICATE, SubstituteGateway::Echoes);
    let (ports, context, _cancellation, life) = call_on(&world);
    let mut open = ports
        .connection
        .open_changing(request())
        .await
        .unwrap()
        .into_result()
        .unwrap();
    open.sender.send(b"early".to_vec()).await.unwrap();
    assert_eq!(open.chunks.next().await.unwrap().unwrap(), b"early");

    drop(life);

    assert_eq!(
        open.sender.send(vec![1]).await.unwrap_err().code,
        "call_ended"
    );
    assert_eq!(
        open.chunks.next().await.unwrap().unwrap_err().code,
        "call_ended"
    );
    assert!(open.chunks.next().await.is_none());
    assert_eq!(
        ports
            .connection
            .reading()
            .open_reading(request())
            .await
            .err()
            .unwrap()
            .code,
        "call_ended"
    );
    assert_eq!(
        ports
            .connection
            .open_changing(request())
            .await
            .err()
            .unwrap()
            .code,
        "call_ended"
    );
    assert_eq!(world.connection.observed(ADDRESS).openings, 1);
    assert_eq!(
        context.effects().len(),
        1,
        "only the first opening reported"
    );
}

/// A connection ends with `cancelled` as soon as the call is cancelled, and the server sees it
/// closed; an opening of a cancelled call sends nothing.
#[scenario]
async fn a_connection_of_a_cancelled_call_ends_with_cancelled() {
    let world = ExampleWorld::new();
    world
        .connection
        .place(ADDRESS, CERTIFICATE, SubstituteGateway::Echoes);
    let (ports, context, cancellation, _life) = call_on(&world);
    let mut open = ports
        .connection
        .open_changing(request())
        .await
        .unwrap()
        .into_result()
        .unwrap();
    open.sender.send(b"early".to_vec()).await.unwrap();
    assert_eq!(open.chunks.next().await.unwrap().unwrap(), b"early");

    cancellation.cancel();

    assert_eq!(
        open.chunks.next().await.unwrap().unwrap_err().code,
        "cancelled"
    );
    assert!(open.chunks.next().await.is_none());
    assert_eq!(
        open.sender.send(vec![1]).await.unwrap_err().code,
        "cancelled"
    );
    assert!(world.connection.observed(ADDRESS).closed_by_client);

    let late = ports.connection.open_changing(request()).await;
    assert_eq!(late.err().unwrap().code, "cancelled");
    assert_eq!(world.connection.observed(ADDRESS).openings, 1);
    assert_eq!(context.effects().len(), 1);
}

/// What a request must be, and what no host takes.
#[scenario]
fn a_request_is_checked_before_it_goes_anywhere() {
    for address in [
        "https://gateway.test/aura/mesh/v1/client-tunnels",
        "https://gateway.test:15010/",
        "https://127.0.0.1:443/tunnel",
        "https://[::1]:15010/tunnel",
        "https://a-b.c-d.example:65535/x/y/z",
        "https://gateway.test",
        "https://127.0.0.1:443/x",
        "https://[2001:db8::1]:15010/x",
        "https://[::ffff:1.2.3.4]/x",
        "https://[1:2:3:4:5:6:7:8]/x",
        "https://gateway-1.test.x1/x",
    ] {
        let good = ConnectionRequest {
            address: address.to_owned(),
            ..request()
        };
        assert_eq!(good.check(), Ok(()), "{address}");
    }

    for address in [
        "",
        "gateway.test:15010/x",
        "http://gateway.test/x",
        "HTTPS://gateway.test/x",
        "wss://gateway.test/x",
        "https://",
        "https:///x",
        "https://:443/x",
        "https://gateway.test:0/x",
        "https://gateway.test:65536/x",
        "https://gateway.test:/x",
        "https://gateway.test:15a/x",
        "https://user@gateway.test/x",
        "https://gate way/x",
        "https://gate_way/x",
        "https://-gateway/x",
        "https://[::1/x",
        "https://[gateway]/x",
        "https://gateway.test/x?query",
        "https://gateway.test/x#fragment",
        "https://gateway.test/a b",
        "https://gateway.test/\u{e9}",
        // Hosts a client reads as numbers, not as the names they spell.
        "https://12345/x",
        "https://0x7f.1/x",
        "https://999.1.1.1/x",
        "https://1.2.3/x",
        "https://0177.0.0.1/x",
        "https://1.2.3.4.5/x",
        "https://0xffffffffffffffffffffff/x",
        "https://1.0xffffffffffffffffffffff/x",
        "https://[1::2::3]/x",
        "https://[:::1]/x",
        "https://[1:2:3:4:5:6:7:8:9]/x",
        "https://[::1.2.3]/x",
        "https://[12345::]/x",
        "https://a.1/x",
        "https://0x/x",
        "https://256.1.1.1/x",
    ] {
        let bad = ConnectionRequest {
            address: address.to_owned(),
            ..request()
        };
        assert_eq!(
            bad.check().unwrap_err().code,
            "connection_request_invalid",
            "{address}"
        );
    }

    for (name, value) in [
        ("host", "x"),
        ("Content-Length", "1"),
        ("transfer-encoding", "chunked"),
        ("connection", "close"),
        ("upgrade", "websocket"),
        ("te", "trailers"),
        ("keep-alive", "1"),
        ("proxy-connection", "x"),
        (":authority", "x"),
        ("", "x"),
        ("a b", "x"),
        ("a:b", "x"),
        ("x-value", "a\nb"),
        ("x-value", "a\rb"),
        ("x-value", "a\0b"),
        ("x-value", "\u{e9}"),
    ] {
        let mut bad = request();
        bad.headers.push((name.to_owned(), value.to_owned()));
        assert_eq!(
            bad.check().unwrap_err().code,
            "connection_request_invalid",
            "{name:?}: {value:?}"
        );
    }

    let mut many = request();
    many.headers = (0..17)
        .map(|n| (format!("x-{n}"), "v".to_owned()))
        .collect();
    assert_eq!(many.check().unwrap_err().code, "connection_request_invalid");

    let mut large = request();
    large.headers = vec![("x-large".to_owned(), "v".repeat(21_849))];
    assert_eq!(
        large.check().unwrap_err().code,
        "connection_request_invalid"
    );

    let mut at_the_limit = request();
    at_the_limit.headers = vec![("x-large".to_owned(), "v".repeat(21_848))];
    assert_eq!(at_the_limit.check(), Ok(()));

    let mut unpinned = request();
    unpinned.pinned_certificate = Vec::new();
    assert_eq!(
        unpinned.check().unwrap_err().code,
        "connection_request_invalid"
    );

    let _: &dyn Connection = &UnavailableConnection::new("browser");
}

/// The substitute is the other side, which the test drives: it sends and receives chunks by
/// hand, and closes.
#[scenario]
async fn a_test_plays_the_server_through_its_peer() {
    let world = ExampleWorld::new();
    world
        .connection
        .place(ADDRESS, CERTIFICATE, SubstituteGateway::Opens);
    let (ports, _context, _cancellation, _life) = call_on(&world);
    let mut open = ports
        .connection
        .open_changing(request())
        .await
        .unwrap()
        .into_result()
        .unwrap();
    let peer = world.connection.peer(ADDRESS).unwrap();

    open.sender.send(b"request".to_vec()).await.unwrap();
    assert_eq!(peer.receive().unwrap(), b"request");
    assert_eq!(peer.receive(), None);

    assert!(peer.send(b"first".to_vec()));
    assert!(peer.send(b"second".to_vec()));
    peer.close();
    assert_eq!(open.chunks.next().await.unwrap().unwrap(), b"first");
    assert_eq!(open.chunks.next().await.unwrap().unwrap(), b"second");
    assert!(open.chunks.next().await.is_none());
    assert_eq!(
        open.sender.send(vec![1]).await.unwrap_err().code,
        "connection_closed"
    );

    // The client let the connection go once it had seen the end.
    assert!(peer.closed_by_client());
}

/// What the server sent before it closed reaches a client that met the close with a send and then
/// dropped its sender: through the call's port, the one guard of the connection ends the sending
/// half only, and the reader gives every byte, then `None`.
#[scenario]
async fn the_servers_last_bytes_reach_a_client_that_sent_after_the_close_and_dropped_its_sender() {
    let world = ExampleWorld::new();
    world
        .connection
        .place(ADDRESS, CERTIFICATE, SubstituteGateway::Opens);
    let (ports, _context, _cancellation, _life) = call_on(&world);
    let open = ports
        .connection
        .open_changing(request())
        .await
        .unwrap()
        .into_result()
        .unwrap();
    let peer = world.connection.peer(ADDRESS).unwrap();
    for piece in 0..3_u8 {
        assert!(peer.send(vec![piece; 1000]));
    }
    peer.close();
    let x_ports::connection::OpenConnection {
        mut sender,
        mut chunks,
        ..
    } = open;

    let late = sender.send(b"late".to_vec()).await;
    assert_eq!(late.unwrap_err().code, "connection_closed");
    drop(sender);

    let mut bytes = Vec::new();
    while let Some(chunk) = chunks.next().await {
        bytes.extend_from_slice(&chunk.unwrap());
    }
    assert_eq!(bytes.len(), 3000);
    assert_eq!(&bytes[..1000], &[0; 1000][..]);
    assert_eq!(&bytes[2000..], &[2; 1000][..]);
}

/// A close after the server ended its side ends the whole connection, and succeeds.
#[scenario]
async fn a_close_after_the_server_ended_its_side_ends_the_connection_and_succeeds() {
    let world = ExampleWorld::new();
    world
        .connection
        .place(ADDRESS, CERTIFICATE, SubstituteGateway::Opens);
    let (ports, _context, _cancellation, _life) = call_on(&world);
    let mut open = ports
        .connection
        .open_changing(request())
        .await
        .unwrap()
        .into_result()
        .unwrap();
    let peer = world.connection.peer(ADDRESS).unwrap();
    assert!(peer.send(b"last".to_vec()));
    peer.close();
    assert_eq!(
        open.sender.send(b"late".to_vec()).await.unwrap_err().code,
        "connection_closed"
    );

    open.sender.close().await.unwrap();

    assert!(open.chunks.next().await.is_none());
    assert!(peer.closed_by_client());
}
