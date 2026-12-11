//! The connection port: a connection to an address that carries bytes both ways until either
//! side closes it (decision X-36). `x` opens the mesh tunnel with it (MS-44, XS-61) for `x s3`,
//! the S3 host, `x sql`, `x xai chat` and `x jobs`; the port knows nothing of the tunnel.
//!
//! It comes in two interfaces (decision X-7). [`ConnectionRead`] opens a connection whose
//! requests only read: the tunnel of a request with `READ` only. [`Connection`] extends it with
//! opening one whose requests change: a tunnel with `WRITE` or `PURGE`, which only a command
//! gets, and which reports its effect ([`effects`]). The port cannot see what runs through a
//! connection; the interface the caller holds is the promise that a reading connection carries
//! only reads, and the effect is what an agent reads after a failure.
//!
//! The transport is the one the specs give the entry without a sidecar (MS-44, XS-43): the
//! terminal and Flutter open HTTP/2 over TLS 1.3, a POST whose request body carries the bytes
//! that are sent and whose response body the bytes that are received, to a gateway whose
//! certificate they pin. The address is `https://host[:port]/path`; a request is checked by
//! [`ConnectionRequest::check`] on every host. A browser cannot do this (MS-76 gives it a
//! WebSocket, which XS3 1b builds), so it puts [`unavailable_connection::UnavailableConnection`]
//! in the port's place until then.
//!
//! A server may refuse the opening: its answer is a status other than 200, and the port gives it
//! as data, [`ConnectionRefusal`] (the status, the headers such as `retry-after`, and at most
//! [`REFUSAL_BODY_BYTES`] of its body), as the network port gives an answer, so the caller reads
//! the mesh's code (MS-22, MS-24) without parsing text. A refusal opens nothing and reports no
//! effect.
//!
//! A connection is two halves, as the files port's streams:
//!
//! - [`OpenConnection::chunks`] gives the received bytes, in order, in chunks of 1 to
//!   [`MAX_CHUNK_BYTES`]. When the server closes the connection, every byte it sent before is
//!   still given, then the stream ends with `None`, whatever the caller's sends met meanwhile: a
//!   server's close ends the sending half only. It ends with one failure when the connection
//!   broke ([`failures::CONNECTION_BROKEN`]), idled ([`failures::CONNECTION_IDLE`]) or the call
//!   was cancelled, and with `None` after it. The port reads from the network only when the
//!   stream is polled and holds a few chunks (the transport's window is four), so a caller that
//!   reads slowly slows the server down instead of filling memory.
//! - [`OpenConnection::sender`] takes chunks of 1 to [`MAX_CHUNK_BYTES`] bytes: a larger one is
//!   [`failures::CONNECTION_CHUNK_TOO_LARGE`] and an empty one
//!   [`failures::CONNECTION_CHUNK_EMPTY`], and neither sends anything. It is a sink with a
//!   bound: once the port holds a few chunks the server has not taken, it stops being ready, and
//!   the caller waits, for at most the idle time. Its `close` closes the whole connection: the
//!   request body ends after what was queued (END_STREAM), the bytes the server sent and the
//!   caller has not read are dropped, and `chunks` ends; the system port lets go of the stream
//!   (RST_STREAM with CANCEL) once the server has ended its side, or after three seconds. A send
//!   on a connection the other side closed, or the caller closed, is
//!   [`failures::CONNECTION_CLOSED`].
//!
//! Dropping the sender, or both halves, closes the connection. So does the cancellation of the
//! call: both halves end with `cancelled` at once, also while they wait, and the server sees the
//! stream reset, not a request that was finished cleanly. A connection that broke or idled ends
//! with that failure, and a send after it gets the same one. The port's limits are the host's
//! (the system port sets them in one place, beside the network's): a time to connect, which ends
//! with [`failures::CONNECTION_TIMED_OUT`], a time to wait for the server's answer to the opening
//! once the secure channel is up, which ends with the same code, and an idle time, after which
//! the port closes a connection with no byte either way ([`failures::CONNECTION_IDLE`]), also
//! while a send waits for the server.
//!
//! A router never gets the host's port. It gets the port of its call, [`CallConnectionRead`] and
//! [`CallConnection`], which the port set builds for the call
//! ([`PortSet::for_call`](crate::port_set::PortSet::for_call)); once the call has ended, its
//! connections end with `call_ended`.

pub mod effects;
pub mod failures;
mod guard;
pub mod unavailable_connection;

use std::pin::Pin;
use std::rc::Rc;

use async_trait::async_trait;
use futures::{Sink, Stream};
use x_core::{CallContext, Cancellation, Failure};

use self::failures::CONNECTION_REQUEST_INVALID;
use crate::port_set::BoundCall;

/// The largest chunk a connection gives or takes, in bytes: 64 KiB, the largest message of the
/// tunnel's Noise channel.
pub const MAX_CHUNK_BYTES: usize = 64 * 1024;

/// The bytes a connection received, in chunks; the first failure ends it. Not `Send`, as every
/// future of a port.
pub type ConnectionChunks = Pin<Box<dyn Stream<Item = Result<Vec<u8>, Failure>>>>;

/// Where the bytes to send go. A sink with a bound: see the module.
pub type ConnectionSender = Pin<Box<dyn Sink<Vec<u8>, Error = Failure>>>;

/// What to open: an address, the headers of the opening and the certificate the server must
/// present.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionRequest {
    /// `https://host[:port]/path`, e.g. `https://gateway.example:15010/aura/mesh/v1/client-tunnels`.
    pub address: String,
    /// Headers sent with the opening: the tunnel's signed request (MS-14). Names and values as
    /// [`ConnectionRequest::check`] allows.
    pub headers: Vec<(String, String)>,
    /// The DER of the certificate the server must present, and the only check of the secure
    /// channel: no chain and no name are verified (MS-44, `x/cert`).
    pub pinned_certificate: Vec<u8>,
}

/// An open connection: what the server answered the opening with, and the two halves.
pub struct OpenConnection {
    /// The headers of the server's answer to the opening (`Aura-Service`, `Aura-Identity`),
    /// names in lower case.
    pub answer_headers: Vec<(String, String)>,
    pub sender: ConnectionSender,
    pub chunks: ConnectionChunks,
}

/// A server's refusal of the opening, as data: its status, its headers (`Retry-After`) and the
/// start of its answer, at most [`REFUSAL_BODY_BYTES`] bytes, from which the caller reads the
/// code of the mesh's table (MS-22, MS-24). Like the network port's answer, a refusal is no
/// failure of the port: nothing was opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConnectionRefusal {
    pub status: u16,
    /// Names in lower case.
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

/// The most of a refusal's answer the port reads, in bytes.
pub const REFUSAL_BODY_BYTES: usize = 1024;

/// What a server answers an opening with: the connection, or its refusal.
pub enum OpeningAnswer {
    Opened(OpenConnection),
    Refused(ConnectionRefusal),
}

impl OpeningAnswer {
    /// The connection, or the refusal.
    pub fn into_result(self) -> Result<OpenConnection, ConnectionRefusal> {
        match self {
            Self::Opened(open) => Ok(open),
            Self::Refused(refusal) => Err(refusal),
        }
    }
}

impl ConnectionRequest {
    /// Refuses a request no host takes, with [`failures::CONNECTION_REQUEST_INVALID`], before
    /// anything is sent: an address that is not `https://host[:port]/path`, with a host of
    /// letters, digits, `.` and `-` (or an IPv6 address in brackets), no user, a port from 1 to
    /// 65535 and no query or fragment; a header that is not a plain name and value, or that the
    /// connection sets itself; an empty certificate.
    pub fn check(&self) -> Result<(), Failure> {
        let invalid =
            |what: &str| CONNECTION_REQUEST_INVALID.failure(format!("{what}; nothing was sent"));

        check_address(&self.address).map_err(|what| invalid(&what))?;
        if self.headers.len() > MAX_HEADERS {
            return Err(invalid(&format!("more than {MAX_HEADERS} headers")));
        }
        for (name, value) in &self.headers {
            check_header(name, value).map_err(|what| invalid(&what))?;
        }
        if self.pinned_certificate.is_empty() {
            return Err(invalid("the pinned certificate is empty"));
        }

        Ok(())
    }
}

/// The most headers an opening carries.
const MAX_HEADERS: usize = 16;

/// The longest value of a header, in bytes: the base64 of the 16 KiB a `SignedTunnelRequest`
/// of the browser's entry may have (MS-76), 21,848 characters.
const MAX_HEADER_VALUE_BYTES: usize = (16 * 1024_usize).div_ceil(3) * 4;

/// The headers the connection sets itself or that name a hop, never the caller's.
const RESERVED_HEADERS: &[&str] = &[
    "host",
    "content-length",
    "transfer-encoding",
    "connection",
    "upgrade",
    "te",
    "keep-alive",
    "proxy-connection",
];

/// `https://host[:port]/path`: what is wrong with `address`, if anything.
fn check_address(address: &str) -> Result<(), String> {
    let rest = address
        .strip_prefix("https://")
        .ok_or_else(|| format!("{address:?} is no https:// address"))?;
    let (authority, path) = rest.find('/').map_or((rest, ""), |at| rest.split_at(at));

    let (host, port) = match authority.strip_prefix('[') {
        Some(bracketed) => {
            let (inside, after) = bracketed
                .split_once(']')
                .ok_or_else(|| format!("{address:?} has an IPv6 address without its `]`"))?;
            if inside.parse::<std::net::Ipv6Addr>().is_err() {
                return Err(format!(
                    "{address:?} has {inside:?}, which is no IPv6 address"
                ));
            }

            let port = match after {
                "" => None,
                after => Some(
                    after
                        .strip_prefix(':')
                        .ok_or_else(|| format!("{address:?} has {after:?} after its host"))?,
                ),
            };

            (inside, port)
        }
        None => match authority.rsplit_once(':') {
            Some((host, port)) => (host, Some(port)),
            None => (authority, None),
        },
    };

    // An IPv6 address was checked above; any other host is a name or an IPv4 address.
    if !authority.starts_with('[') {
        let labels_are_names = host.split('.').all(|label| {
            !label.is_empty()
                && !label.starts_with('-')
                && !label.ends_with('-')
                && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
        });
        if !labels_are_names {
            return Err(format!(
                "{address:?} has the host {host:?}, which is no name or IPv4 address"
            ));
        }
    }
    if let Some(port) = port {
        let digits = !port.is_empty() && port.chars().all(|c| c.is_ascii_digit());
        if !digits || !port.parse::<u16>().is_ok_and(|port| port != 0) {
            return Err(format!(
                "{address:?} has the port {port:?}, which is no number from 1 to 65535"
            ));
        }
    }
    if !path
        .chars()
        .all(|c| c.is_ascii_graphic() && c != '?' && c != '#')
    {
        return Err(format!(
            "{address:?} has a path with a space, a control or non-ASCII character, a query or a \
             fragment"
        ));
    }

    // A client reads a host that ends in a number (`12345`, `0x7f.1`, `999.1.1.1`) as an IPv4
    // address, not as the name it spells: such a host is valid only as the dotted decimal
    // address it already is.
    if !authority.starts_with('[') && ends_in_a_number(host) {
        let canonical = ipv4_of(host).map(|ip| {
            format!(
                "{}.{}.{}.{}",
                ip >> 24,
                (ip >> 16) & 255,
                (ip >> 8) & 255,
                ip & 255
            )
        });
        if canonical.as_deref() != Some(host) {
            return Err(format!(
                "{address:?} has the host {host:?}, which a client reads as the number {canonical:?}, not as the name it spells"
            ));
        }
    }

    Ok(())
}

/// The WHATWG "ends in a number" check of a host: its last label (not counting one empty label
/// after a final dot) is all decimal digits or a number in the forms of an IPv4 part.
fn ends_in_a_number(host: &str) -> bool {
    let mut labels: Vec<&str> = host.split('.').collect();
    if labels.last() == Some(&"") {
        if labels.len() == 1 {
            return false;
        }
        labels.pop();
    }
    let Some(last) = labels.last() else {
        return false;
    };

    (!last.is_empty() && last.chars().all(|c| c.is_ascii_digit())) || ipv4_number(last).is_some()
}

/// One part of an IPv4 address as a client reads it: decimal, `0x` hexadecimal or leading-zero
/// octal.
fn ipv4_number(part: &str) -> Option<u64> {
    if part.is_empty() {
        return None;
    }
    let (digits, radix) =
        if let Some(hex) = part.strip_prefix("0x").or_else(|| part.strip_prefix("0X")) {
            (hex, 16)
        } else if part.len() > 1 && part.starts_with('0') {
            (&part[1..], 8)
        } else {
            (part, 10)
        };
    if digits.is_empty() {
        return Some(0);
    }

    if !digits.chars().all(|c| c.is_digit(radix)) {
        return None;
    }

    // A number too large for a `u64` is still a number, which no address holds (WHATWG): it
    // saturates, so the host that ends in it is read as an address and refused.
    Some(u64::from_str_radix(digits, radix).unwrap_or(u64::MAX))
}

/// The IPv4 address a client reads `host` as, if it reads one.
fn ipv4_of(host: &str) -> Option<u64> {
    let mut labels: Vec<&str> = host.split('.').collect();
    if labels.last() == Some(&"") && labels.len() > 1 {
        labels.pop();
    }
    if labels.len() > 4 {
        return None;
    }
    let numbers: Option<Vec<u64>> = labels.iter().map(|label| ipv4_number(label)).collect();
    let numbers = numbers?;
    let (last, leading) = numbers.split_last()?;
    if leading.iter().any(|number| *number > 255) {
        return None;
    }
    let room = 256_u64.pow(5 - u32::try_from(labels.len()).ok()?);
    if *last >= room {
        return None;
    }

    Some(
        leading
            .iter()
            .enumerate()
            .fold(*last, |ip, (index, number)| {
                ip + number * 256_u64.pow(3 - u32::try_from(index).unwrap_or(0))
            }),
    )
}

/// A header the opening may carry: a plain name that is not the connection's own, and a plain
/// value.
fn check_header(name: &str, value: &str) -> Result<(), String> {
    const NAME_SYMBOLS: &str = "!#$%&'*+-.^_`|~";

    let plain_name = !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || NAME_SYMBOLS.contains(c));
    if !plain_name {
        return Err(format!("the header name {name:?} is no plain name"));
    }
    if RESERVED_HEADERS.contains(&name.to_ascii_lowercase().as_str()) {
        return Err(format!("the header {name:?} is the connection's own"));
    }
    let plain_value = value.len() <= MAX_HEADER_VALUE_BYTES
        && value.chars().all(|c| c == '\t' || (' '..='~').contains(&c));
    if !plain_value {
        return Err(format!(
            "the value of the header {name:?} is over {MAX_HEADER_VALUE_BYTES} bytes or holds a \
             control or non-ASCII character"
        ));
    }

    Ok(())
}

#[async_trait(?Send)]
pub trait ConnectionRead {
    /// Opens a connection whose requests only read. Waits for the server's answer to the opening
    /// for at most the host's limit; ends with `cancelled` as soon as `cancellation` comes, and
    /// the connection it gives ends so too. It gets no call context, so it cannot report an
    /// effect: a reading connection reports none, by type.
    async fn open_reading(
        &self,
        cancellation: &Cancellation,
        request: ConnectionRequest,
    ) -> Result<OpeningAnswer, Failure>;
}

#[async_trait(?Send)]
pub trait Connection: ConnectionRead {
    /// Opens a connection whose requests change what the server holds. As
    /// [`ConnectionRead::open_reading`], and reports [`effects::CONNECTION_OPENED`] to `context`
    /// once, exactly once, as soon as the connection may be open: once the secure channel is set
    /// up and the request may have left, also when the call is cancelled or the answer never
    /// comes; not when the request was invalid, the server could not be reached, presented
    /// another certificate or key, or refused the opening.
    async fn open_changing(
        &self,
        context: &CallContext,
        request: ConnectionRequest,
    ) -> Result<OpeningAnswer, Failure>;
}

/// The one guard of a connection, which the call's port puts on the raw halves a host's port gives
/// (a host's port does not guard its own: two guards would end each other's halves): both halves
/// end with `cancelled` as soon as `cancellation` comes, also while they wait, drop what the port
/// holds and close the connection; a send of more than [`MAX_CHUNK_BYTES`], or of none, is
/// refused; a server's close or reset ends the sending half only. `check` is asked before every
/// operation and ends the connection with its failure when it gives one (the call's port puts
/// `call_ended` there).
pub fn ending_with_the_call(
    open: OpenConnection,
    cancellation: Cancellation,
    check: impl Fn() -> Result<(), Failure> + 'static,
) -> OpenConnection {
    guard::guarded(open, cancellation, check)
}

/// The connection port of a call, reading: the host's port with the call's context.
pub struct CallConnectionRead {
    connection: Rc<dyn ConnectionRead>,
    call: Rc<BoundCall>,
}

impl CallConnectionRead {
    /// The port of the call `call`; only the port set builds one.
    pub(crate) fn bound(connection: Rc<dyn ConnectionRead>, call: Rc<BoundCall>) -> Self {
        Self { connection, call }
    }

    /// Opens a connection that reads ([`ConnectionRead::open_reading`]): `call_ended` once the
    /// call ended, `cancelled` as soon as it is cancelled, and a connection that ends with the
    /// call.
    pub async fn open_reading(&self, request: ConnectionRequest) -> Result<OpeningAnswer, Failure> {
        self.call.refuse_an_ended_call()?;

        let cancellation = self.call.context().cancellation();
        let answer = cancellation
            .until_cancelled(self.connection.open_reading(cancellation, request))
            .await?;

        Ok(self.call.bind_answer(answer))
    }
}

/// The connection port of a call, full: the reading port and the host's changing open, with the
/// call's context.
pub struct CallConnection {
    read: Rc<CallConnectionRead>,
    connection: Rc<dyn Connection>,
}

impl CallConnection {
    /// The port on the reading port `read`, whose call it shares; only the port set builds one.
    pub(crate) fn bound(read: Rc<CallConnectionRead>, connection: Rc<dyn Connection>) -> Self {
        Self { read, connection }
    }

    /// The reading port this one is built on.
    pub fn reading(&self) -> Rc<CallConnectionRead> {
        self.read.clone()
    }

    /// Opens a connection that changes ([`Connection::open_changing`]) with the call's context,
    /// which gets its effect: `call_ended` once the call ended, before anything is sent.
    pub async fn open_changing(
        &self,
        request: ConnectionRequest,
    ) -> Result<OpeningAnswer, Failure> {
        let call = &self.read.call;
        call.refuse_an_ended_call()?;

        let answer = call
            .context()
            .until_cancelled(self.connection.open_changing(call.context(), request))
            .await?;

        Ok(call.bind_answer(answer))
    }
}
