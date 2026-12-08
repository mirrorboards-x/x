//! The router `chat`.

#![forbid(unsafe_code)]

pub mod ports;

korea_core::neutral_router! {
    router: XChatRouter,
    context: x_core::CallContext,
    ports: ports::ChatPortsRead,
    namespace: "chat",
    description: "The chat.",
    groups: {},
}
