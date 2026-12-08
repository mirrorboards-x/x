//! The contract of the router `service`: the snapshot in `contracts/` at the root of the repository.

use x_router_service::XServiceRouter;

korea_core::neutral_contract_tests!(XServiceRouter, snapshots: "../../contracts");
