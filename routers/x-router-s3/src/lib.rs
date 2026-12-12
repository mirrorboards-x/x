//! The router `s3`: the buckets of XS3 and, in later steps, their objects (x-spec X-48,
//! `xs3-spec` XS-39). This step has the reads of the chain only:
//!
//! - `s3 ls [--identity <NAME>]` gives the buckets of an identity, by default the identity whose
//!   active key is the acting key (`BucketsByIdentity`);
//! - `s3 bucket show <BUCKET>` gives a bucket's state, leader, term, epoch, replicas, expiry rules
//!   and the end of its grace (XS-10, XS-64's chain part);
//! - `s3 bucket replicas <BUCKET>` gives its replicas and their states (`Replicas`);
//! - `s3 bucket keys <BUCKET>` gives what the chain holds of the keys of a bucket of custody
//!   `owner` (`EpochKeys`, `WrappedKeys`): the record of each epoch and the tags of the wrapped
//!   keys of the current one. A bucket of custody `platform` is refused with
//!   `bucket_custody_not_owner`.
//!
//! `<BUCKET>` is an address `<name>.<organization>` (XS-5) or a ref (XS-68). None of the four
//! reads needs a port a host may lack but the chain's; `port_unavailable` comes with the first
//! command that needs a file or a tunnel.
//!
//! [`key_check::S3KeyCheck`] is the key check of the format of XS3 that the hosts install in their
//! port set, since this is the only router that depends on `xs3-format` (decision X-5).

#![forbid(unsafe_code)]

pub mod bucket;
pub mod key_check;
pub mod ports;

korea_core::neutral_router! {
    router: XS3Router,
    context: x_core::CallContext,
    ports: ports::S3PortsRead,
    namespace: "s3",
    description: "List the buckets of XS3 and show their state, replicas and keys.",
    groups: {
        "bucket": "One bucket of XS3: its state, its replicas and the keys the chain holds of it.",
    },
}
