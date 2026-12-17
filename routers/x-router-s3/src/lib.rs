//! The router `s3`: the buckets of XS3 and, in later steps, their objects (x-spec X-48,
//! `xs3-spec` XS-39). This step has the reads of the chain and the first part of `mb`:
//!
//! - `s3 ls` gives the buckets of the organization of the identity whose active key is the acting
//!   key, those of every identity in its space included (`BucketsByOrganization`);
//! - `s3 ls xs3://<bucket>[/<prefix>]` gives the objects of a bucket of custody `owner`, every
//!   page of its listing, through the client of XS3 over the call's channel ([`objects`],
//!   [`transport`]). The shipped binary has one channel to a bucket, the mesh tunnel of a later
//!   step, and until then it answers `tunnel_not_available` and tries no other; the in-process
//!   server of XS3 is a development dependency, which only the tests of this router take. A bucket
//!   of custody `platform` is refused until the key service's step;
//! - `s3 cp xs3://<bucket>/<key>[?v=<n>] <path>` downloads an object, or one version of it, of a
//!   bucket of custody `owner` to a file, as a stream with progress items ([`download`]). Exactly
//!   one side is an `xs3://` URI; `-`, an upload and a copy between buckets come in later steps.
//!   The body goes to `<path>.x-part` through the files port, with a small state file beside it, so
//!   a call that stopped is resumed, and a file that went on from a part is checked whole before it
//!   is put in place. Its plan is the query of the same name and asks neither the chain nor the
//!   channel;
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
//!   default backup) and closes the deployment of a replica that got none, which returns what
//!   its escrow still holds. Once every replica has its lease it declares them
//!   (`MsgDeclareReplica` through `MsgHostingExec`), sets the primary with a `MsgUpdateBucket`
//!   that the active key of the bucket's identity signs, itself or through its grant
//!   ([`update`]), and waits at most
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
//! - `s3 rb xs3://<target>` deletes a bucket and closes the deployment of each of its replicas
//!   (XS-39, XS-15). Its plan shows, from the chain's rules (`DeleteBucket`, `leave`,
//!   `destroyBucket`), what is closed and which deposits return; which reserves return at once (a
//!   bucket without a leader) and which go to the providers after the grace period and do not come
//!   back (XS-59, XS-7); and when the bucket's deposit and its name return (XS-5). The command
//!   sends `MsgDeleteBucket`, which the active key of the bucket's identity signs, itself or
//!   through its grant ([`manager`]), and then the closes, at most 16 deployments in a
//!   `MsgHostingExec` ([`closing`]). The first batch of closes is simulated before the delete, so
//!   a refusal of it comes before it. Once the delete is in a block, or may be (a read of the
//!   bucket says), whatever stops the close is an answer that lists the deployments still open
//!   and those that may be. The plan holds no time of a block: the grace period of an active
//!   replica is a duration from the block of the delete.
//! - `s3 bucket update xs3://<target> --<setting> …` replaces the settings the request gives, with
//!   the chain's value for the others and for the primary (`MsgUpdateBucket` replaces the whole set
//!   and has no compare-and-set), after the keeper's own checks ([`settings`]) and the rule of `x`
//!   that the expiry of `runs/` is 8 days at least (`expiry_too_short`); settings equal to the
//!   bucket's own are `nothing_to_update`. The same signer as for `rb`.
//! - `s3 bucket primary xs3://<target> --provider <address>` makes the replica of that provider the
//!   bucket's primary with one `MsgUpdateBucket`: the settings the chain holds go unchanged and
//!   only the primary is replaced, signed and bounded as `bucket update` is. The target must be a
//!   replica in the mode SYNC that is learning or voting (`primary_unusable` names its state and
//!   mode otherwise); the state of the old primary does not matter, and the replica that is the
//!   primary already is `already_primary`, as settings equal to the bucket's own are for
//!   `bucket update`.
//! - `s3 bucket suspend xs3://<target> --provider <address> [--read-only]` suspends the voting
//!   replica of that provider with one `MsgSuspendReplica` (XS-23), which the bucket's manager
//!   signs as for `bucket update`: the replica goes back to learning and, in a bucket that is not
//!   read-only, is voting again when its server confirms it again, which the answer says and the
//!   command does not wait for. A replica that is not voting is `replica_not_voting`, a provider
//!   with no replica `replica_not_found`, and the last leading replica of a bucket with a leader
//!   (term above 0; leading is voting in the mode SYNC, or in any mode with `min_copies` 1) is
//!   `last_leading_replica` unless `--read-only` says the bucket may take reads only. Such a
//!   bucket confirms no write, the chain refuses a server's certificate in it, and only
//!   `x s3 bucket recover` by the manager, after the freshness window of 30 s, ends it; the plan
//!   says so in a step and in the warning `bucket_becomes_read_only`, and it warns with
//!   `writes_wait_for_a_second_copy` when `min_copies` 2 leaves fewer than two replicas voting in
//!   the mode SYNC.
//!
//! The gas of `rb`, `bucket update`, `bucket primary` and `bucket suspend` is the step's bound, the
//! chain's measured limit ([`gas::ManagerStep`]); `rb` closes the deployments in batches of at most 16 per
//! `MsgHostingExec`. A plan shows the gas and the fee of each transaction as the most it takes;
//! the command simulates the transaction right before it signs and signs the gas of that
//! simulation times the network's adjustment, not more than the bound
//! ([`steps::estimate_to_sign`], which `mb` uses too).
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
pub mod closing;
pub mod continuation;
pub mod download;
pub mod escrow;
pub mod failures;
pub mod funding;
pub mod gas;
pub mod hosting;
pub mod key_check;
pub mod made;
pub mod managed;
pub mod manager;
pub mod objects;
pub mod period;
pub mod pipeline;
pub mod placement;
pub mod ports;
pub mod price;
pub mod quota;
pub mod reference;
pub mod replica;
pub mod settings;
pub mod steps;
pub mod swap;
pub mod swapping;
pub mod transport;

korea_core::neutral_router! {
    router: XS3Router,
    context: x_core::CallContext,
    ports: ports::S3PortsRead,
    command_ports: ports::S3Ports,
    namespace: "s3",
    description: "List the buckets of XS3, show their state, replicas and keys, make one, \
                  update its settings and primary and delete it.",
    groups: {
        "bucket": "One bucket of XS3: its state, its replicas and the keys the chain holds of it.",
    },
}
