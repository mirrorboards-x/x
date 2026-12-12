//! The router `s3`.

#![forbid(unsafe_code)]

pub mod ports;

korea_core::neutral_router! {
    router: XS3Router,
    context: x_core::CallContext,
    ports: ports::S3PortsRead,
    namespace: "s3",
    description: "The buckets.",
    groups: {},
}
