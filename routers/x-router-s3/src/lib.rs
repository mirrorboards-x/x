//! The router `s3`: the buckets of XS3 and, in later steps, their objects (x-spec X-48,
//! `xs3-spec` XS-39). This step has the reads of the chain and the first part of `mb`:
//!
//! - `s3 ls` gives the buckets of the organization of the identity whose active key is the acting
//!   key, those of every identity in its space included (`BucketsByOrganization`);
//! - `s3 bucket show xs3://<target>` gives a bucket's state, leader, term, epoch, replicas, expiry
//!   rules and the end of its grace (XS-10, XS-64's chain part);
//! - `s3 bucket replicas xs3://<target>` gives its replicas and their states (`Replicas`);
//! - `s3 bucket keys xs3://<target>` gives what the chain holds of the keys of a bucket of custody
//!   `owner` (`EpochKeys`, `WrappedKeys`): the record of each epoch and the tags of the wrapped
//!   keys of the current one. A bucket of custody `platform` is refused with
//!   `bucket_custody_not_owner`.
//!
//! - `s3 mb xs3://<name>.<organization> --quota …` makes a bucket (XS-39, XS-59). Its plan, the
//!   query of the same name, resolves every flag and shows the address boundary, the defaults of
//!   XS-75, the notes and warnings of XS-29 and XS-30 and the grant that opens the organization's
//!   hosting account to the acting key, and the swap of AKT for ACT that makes up what the hosting
//!   account lacks in ACT, sized as the chain's `bme` computes a mint. The command makes that swap
//!   when the plan has one, waits for the module to settle it, and creates the bucket through
//!   `MsgHostingExec` (ID-74). Then, for each replica, it makes the deployment of the fixed group
//!   (XS-12, at `--max-price`, named after the replica's place), waits at most 60 s for bids,
//!   leases the bid of each (the named provider's, or the cheapest of another provider for the
//!   default backup) and closes the deployment of a replica that got none, which returns its
//!   deposit. Once every replica has its lease it declares them (`MsgDeclareReplica` through
//!   `MsgHostingExec`), sets the primary with a `MsgUpdateBucket` that the active key of the
//!   bucket's identity signs, itself or through its grant ([`update`]), and waits at most
//!   `vote_wait` for the replicas' votes. It says in `unfinished` what is left to do.
//!
//!   Repeating the command with the same request completes an unfinished `mb` ([`continuation`]):
//!   the plan reads the bucket of the name, the deployments of the hosting account that carry its
//!   hash, their leases and the bucket's replicas, matches each deployment to its place by the name
//!   of its group, and plans only the steps that are left; a finished `mb` sends nothing. A bucket
//!   of the organization with other settings is `bucket_settings_differ`, another organization's
//!   `bucket_name_taken`, a lease or replica the request does not place `bucket_placement_differs`.
//!   A grant the steps left need must outlast their longest run (`grant_expires_too_soon`).
//!
//! A bucket is named in one form, `xs3://<target>`, where `<target>` is an address
//! `<name>.<organization>` (XS-5) or a ref (XS-68); the module [`reference`] reads it with the
//! format's parser and refuses a bare address or ref with a hint. None of the reads needs a port
//! a host may lack but the chain's; `port_unavailable` comes with the first command that needs a
//! file or a tunnel.
//!
//! [`key_check::S3KeyCheck`] is the key check of the format of XS3 that the hosts install in their
//! port set, since this is the only router that depends on `xs3-format` (decision X-5).

#![forbid(unsafe_code)]

pub mod bucket;
pub mod continuation;
pub mod funding;
pub mod gas;
pub mod hosting;
pub mod key_check;
pub mod placement;
pub mod ports;
pub mod price;
pub mod quota;
pub mod reference;
pub mod replica;
pub mod swap;
pub mod update;

korea_core::neutral_router! {
    router: XS3Router,
    context: x_core::CallContext,
    ports: ports::S3PortsRead,
    command_ports: ports::S3Ports,
    namespace: "s3",
    description: "List the buckets of XS3, show their state, replicas and keys, and make one.",
    groups: {
        "bucket": "One bucket of XS3: its state, its replicas and the keys the chain holds of it.",
    },
}
