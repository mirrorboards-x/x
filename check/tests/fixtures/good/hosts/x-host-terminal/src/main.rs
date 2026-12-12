//! The program x.

use x_router_account::XAccountRouter;
use x_router_chain::XChainRouter;
use x_router_grant::XGrantRouter;
use x_router_identity::XIdentityRouter;
use x_router_key::XKeyRouter;
use x_router_s3::XS3Router;
use x_router_service::XServiceRouter;

fn main() {
    let flow = x_flow::CallFlow::new()
        .mount::<XChainRouter>()
        .mount::<XKeyRouter>()
        .mount::<XAccountRouter>()
        .mount::<XIdentityRouter>()
        .mount::<XServiceRouter>()
        .mount::<XGrantRouter>()
        .mount::<XS3Router>();
    flow.run();
}
