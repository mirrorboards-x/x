//! The contract of the router `chain`: the snapshot in `contracts/` at the root of the repository.

use x_router_chain::XChainRouter;

korea_core::neutral_contract_tests!(XChainRouter, snapshots: "../../contracts");
