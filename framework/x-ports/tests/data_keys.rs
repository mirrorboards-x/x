//! The data keys' memory (x-spec, decision X-6) as a router sees it, on the substitute ports: a
//! router reads with `with_key` and can do nothing else, since only the framework puts a key, so
//! these scenarios touch only what a router touches. The lifetime, the two clocks, the networks
//! and the wipes are unit tests of `x-ports` (`src/data_keys/tests.rs`), where a key can be put.
//! Natively and as WASM: `bin/test-scenarios.sh framework/x-ports data_keys`.

use std::rc::Rc;

use x_core::network::LOCALNET;
use x_core::{CallContext, CallContextOptions, Cancellation, Network};
use x_ports::data_keys::{BucketId, DataKeyId, Epoch};
use x_ports::port_set::{CallBinding, CallLife, CallPorts, PortSet};
use x_ports_substitute::ExampleWorld;
use x_scenario::scenario;

fn id(bucket: u64, epoch: u64) -> DataKeyId {
    DataKeyId::new(BucketId::new(bucket), Epoch::new(epoch).unwrap())
}

fn call_on(port_set: &PortSet, network: Option<Network>) -> (CallPorts, CallLife) {
    port_set.for_call(CallBinding {
        network,
        context: Rc::new(CallContext::new(CallContextOptions {
            acting_key: None,
            named_keys: Vec::new(),
            cancellation: Cancellation::new(),
        })),
    })
}

#[scenario]
async fn a_router_finds_no_key_nobody_put() {
    let world = ExampleWorld::new();
    let port_set = PortSet::new(world.simple_ports());
    let (ports, _life) = call_on(&port_set, Network::built_in(LOCALNET));

    let full = ports.data_keys.with_key(id(7, 1), |_| ()).unwrap();
    let reading = ports.read().data_keys.with_key(id(7, 1), |_| ()).unwrap();

    assert_eq!(full, None);
    assert_eq!(reading, None);
}

#[scenario]
async fn epoch_0_has_no_key() {
    let refused = Epoch::new(0).unwrap_err();

    assert_eq!(refused.code, "data_key_epoch_invalid");
}

#[scenario]
async fn a_call_that_reaches_no_network_reads_no_key() {
    let world = ExampleWorld::new();
    let port_set = PortSet::new(world.simple_ports());
    let (ports, _life) = call_on(&port_set, None);

    let refused = ports.data_keys.with_key(id(7, 1), |_| ()).unwrap_err();

    assert_eq!(refused.code, "network_required");
}

#[scenario]
async fn the_ports_of_an_ended_call_refuse_to_read_a_key() {
    let world = ExampleWorld::new();
    let port_set = PortSet::new(world.simple_ports());
    let (ports, life) = call_on(&port_set, Network::built_in(LOCALNET));

    drop(life);

    let refused = ports.data_keys.with_key(id(7, 1), |_| ()).unwrap_err();
    assert_eq!(refused.code, "call_ended");
}

#[scenario]
async fn the_ports_of_a_dropped_port_set_refuse_to_read_a_key() {
    let world = ExampleWorld::new();
    let port_set = PortSet::new(world.simple_ports());
    let (ports, _life) = call_on(&port_set, Network::built_in(LOCALNET));

    drop(port_set);

    let refused = ports.data_keys.with_key(id(7, 1), |_| ()).unwrap_err();
    assert_eq!(refused.code, "call_ended");
}
