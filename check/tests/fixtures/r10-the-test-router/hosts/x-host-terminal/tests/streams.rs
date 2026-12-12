//! A test of the host mounts the test router of the streams, which no rule refuses.

#[test]
fn the_test_router_is_mounted_in_a_test() {
    let _ = x_flow::CallFlow::new().mount::<XFixtureRouter>();
}
