//! The contract of the router `fixture`: the snapshot in `contracts/` of this crate, not of the
//! routers' `contracts/` at the root of the repository, which holds the routers of x only.

use x_fixture_router::XFixtureRouter;

korea_core::neutral_contract_tests!(XFixtureRouter, snapshots: "contracts");
