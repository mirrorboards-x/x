//! The router `account`: an account of the chain.
//!
//! - `account show <ADDRESS>` gives the account's number, sequence and balances
//!   (`/cosmos.auth.v1beta1.Query/Account`, `/cosmos.bank.v1beta1.Query/AllBalances`).

#![forbid(unsafe_code)]

pub mod ports;

korea_core::neutral_router! {
    router: XAccountRouter,
    context: x_core::CallContext,
    ports: ports::AccountPortsRead,
    namespace: "account",
    description: "Show an account of the chain: its number, sequence and balances.",
    groups: {},
}
