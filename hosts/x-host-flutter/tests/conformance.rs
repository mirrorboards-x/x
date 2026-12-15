//! The signing port of the Flutter host passes the conformance suite of the signer port
//! (decision X-18) on the test vault, over the memory link in one process (decisions X-63,
//! xvault-spec XV-73): the same messages as on the daemon's socket, no Dart and no socket.

mod common;

use std::rc::Rc;

use async_trait::async_trait;
use x_core::KeyLabel;
use x_ports::signer::Signer;
use x_ports_conformance::signer::{OpeningCase, SignerUnderTest, check_signer};
use x_ports_xvault::XvaultSigner;
use xvault_host_test::TestVault;

use common::vault::{run, vault_opening};

/// The chain the vault's keys were not made for.
const ANOTHER_CHAIN: &str = "aura-1";

struct FlutterPortUnderTest {
    vault: TestVault,
    case: Option<OpeningCase>,
}

#[async_trait(?Send)]
impl SignerUnderTest for FlutterPortUnderTest {
    /// The port the app's engine mounts: the vault behind the memory connector the app gives.
    fn signer(&mut self) -> Rc<dyn Signer> {
        Rc::new(x_host_flutter::vault_signer(self.vault.harness().memory()))
    }

    fn label(&self) -> KeyLabel {
        KeyLabel::parse(&self.vault.active_key().label).unwrap()
    }

    fn second_label(&self) -> Option<KeyLabel> {
        Some(KeyLabel::parse(&self.vault.control_key().label).unwrap())
    }

    fn chain_id(&self) -> String {
        self.vault.chain_id().to_owned()
    }

    fn another_chain_id(&self) -> String {
        ANOTHER_CHAIN.to_owned()
    }

    fn local_chain_ids(&self) -> Vec<String> {
        vec![self.vault.chain_id().to_owned()]
    }

    fn opening(&mut self) -> Option<OpeningCase> {
        self.case.clone()
    }
}

/// The port is the vault's signer: the type the suite of the vault's port runs on.
#[test]
fn the_flutter_host_s_port_is_the_vault_s_signer() {
    let vault = TestVault::start().unwrap();
    let port: XvaultSigner = x_host_flutter::vault_signer(vault.harness().memory());

    let keys = x_ports::signer::SignerRead::keys(&port);
    let keys = run(keys).unwrap();

    assert_eq!(keys.len(), 2);
}

#[test]
fn the_flutter_host_s_signing_port_conforms_over_the_memory_link() {
    let vault = TestVault::start().unwrap();
    let case = Some(vault_opening(&vault));

    run(check_signer(&mut FlutterPortUnderTest { vault, case })).unwrap();
}
