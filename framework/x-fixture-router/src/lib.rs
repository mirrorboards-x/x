//! The test router of the framework: the streams of x (decision X-33, test T-26).
//!
//! - `fixture stream count` counts from 1 to a number, one item each, and answers with how many
//!   it gave; given a number to fail at, it ends with an error after the items before it;
//! - `fixture stream tail` counts from a number without an end: it ends by cancellation or by
//!   an error only, and its `Response` is never sent;
//! - `fixture stream record` writes a file once for each number up to a count and gives an item
//!   per write, which reports the effect `file_written`; its plan is `fixture query record`,
//!   so it changes, needs consent and takes the digest of its plan;
//! - `fixture open <BUCKET>` opens the keys of a bucket through the call's own ports and gives the
//!   epochs it put in memory: what a host's test uses to see that the host installed the key
//!   check of the format (decision X-6), without the s3 router, which a host's test does not
//!   mount alone.
//!
//! No host mounts it, and `x-check` does not count it among the routers.

#![forbid(unsafe_code)]

pub mod ports;

korea_core::neutral_router! {
    router: XFixtureRouter,
    context: x_core::CallContext,
    ports: ports::FixturePortsRead,
    command_ports: ports::FixturePorts,
    namespace: "fixture",
    description: "Count, tail, record and open: the streams of x and the opening of keys, for its tests.",
    groups: {},
}
