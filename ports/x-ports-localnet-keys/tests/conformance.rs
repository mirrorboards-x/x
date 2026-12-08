//! The localnet keys pass the conformance suite of the signer port (decision X-18), refuse a
//! `SignDoc` of a chain of a network that is not local (decision X-13, T-8), and a key file they
//! cannot take makes that key alone unusable.

use std::os::unix::fs::PermissionsExt as _;
use std::path::Path;
use std::rc::Rc;

use async_trait::async_trait;
use futures::executor::block_on;
use x_core::KeyLabel;
use x_ports::signer::{Approval, Signer, SignerRead as _};
use x_ports_conformance::signer::{SignerUnderTest, check_signer, sign_doc};
use x_ports_localnet_keys::LocalnetKeys;

const LOCAL_CHAIN: &str = "aura-local-1";

/// A private key of a test, written as `bin/localnet-key.sh` writes it.
const TENANT_KEY: &str = "4c0883a69102937d6231471b5dbb6204fe5129617082792ae468d01a3f362318";

/// Another private key of a test.
const AGENT_KEY: &str = "8f2a55949038a9610f50fb23b5883af3b4ecb3c3bb792cbcefbd1542c692be63";

fn write_key(directory: &Path, label: &str, mode: u32) {
    write_key_text(directory, label, TENANT_KEY, mode);
}

fn write_key_text(directory: &Path, label: &str, key: &str, mode: u32) {
    let path = directory.join(format!("{label}.key"));
    std::fs::write(&path, format!("{key}\n")).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();
}

struct LocalnetKeysUnderTest {
    directory: tempfile::TempDir,
}

#[async_trait(?Send)]
impl SignerUnderTest for LocalnetKeysUnderTest {
    fn signer(&mut self) -> Rc<dyn Signer> {
        Rc::new(LocalnetKeys::new(
            self.directory.path().to_owned(),
            vec![LOCAL_CHAIN.to_owned()],
        ))
    }

    fn label(&self) -> KeyLabel {
        KeyLabel::parse("tenant").unwrap()
    }

    fn chain_id(&self) -> String {
        LOCAL_CHAIN.to_owned()
    }

    /// The chain of a network that is not local.
    fn another_chain_id(&self) -> String {
        "aura-1".to_owned()
    }

    fn local_chain_ids(&self) -> Vec<String> {
        vec![LOCAL_CHAIN.to_owned()]
    }
}

#[test]
fn the_localnet_keys_conform() {
    let directory = tempfile::tempdir().unwrap();
    write_key(directory.path(), "tenant", 0o600);

    block_on(check_signer(&mut LocalnetKeysUnderTest { directory })).unwrap();
}

/// The chain the localnet keys check is the one the `SignDoc` names, the one its signature
/// covers.
#[test]
fn a_chain_of_a_network_that_is_not_local_is_refused() {
    let directory = tempfile::tempdir().unwrap();
    write_key(directory.path(), "tenant", 0o600);
    let keys = LocalnetKeys::new(directory.path().to_owned(), vec![LOCAL_CHAIN.to_owned()]);
    let key = block_on(keys.key(&KeyLabel::parse("tenant").unwrap())).unwrap();

    let refused = block_on(keys.approve(Approval::Transaction {
        public_key: key.public_key,
        sign_doc: sign_doc(&key.public_key, "aura-1"),
    }))
    .unwrap_err();

    assert_eq!(refused.code, "key_for_another_chain");
}

#[test]
fn a_key_file_open_to_others_makes_that_key_alone_unusable() {
    let directory = tempfile::tempdir().unwrap();
    write_key(directory.path(), "tenant", 0o644);
    write_key_text(directory.path(), "agent", AGENT_KEY, 0o600);
    let keys = LocalnetKeys::new(directory.path().to_owned(), vec![LOCAL_CHAIN.to_owned()]);

    let refused = block_on(keys.key(&KeyLabel::parse("tenant").unwrap())).unwrap_err();
    let listed = block_on(keys.keys()).unwrap();
    let agent = block_on(keys.key(&KeyLabel::parse("agent").unwrap())).unwrap();
    let approved = block_on(keys.approve(Approval::Transaction {
        public_key: agent.public_key,
        sign_doc: sign_doc(&agent.public_key, LOCAL_CHAIN),
    }));

    assert_eq!(refused.code, "key_unreadable");
    assert_eq!(listed, vec![agent.clone()]);
    assert!(approved.is_ok(), "{approved:?}");
}
