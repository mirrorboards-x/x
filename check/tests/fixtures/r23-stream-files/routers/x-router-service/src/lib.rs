//! The router `service`.

#![forbid(unsafe_code)]

pub mod ports;

korea_core::neutral_router! {
    router: XServiceRouter,
    context: x_core::CallContext,
    ports: ports::ServicePortsRead,
    command_ports: ports::ServicePorts,
    namespace: "service",
    description: "The service.",
    groups: {},
}
