//! The contract of the router `s3`: the snapshot in `contracts/` at the root of the repository.

use x_router_s3::XS3Router;

korea_core::neutral_contract_tests!(XS3Router, snapshots: "../../contracts");
