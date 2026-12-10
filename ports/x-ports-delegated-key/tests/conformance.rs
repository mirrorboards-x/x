//! The signer of a delegated key's file passes the signer's conformance suite (decision X-18)
//! through the suite's hook for a signer that approves only some transactions: the suite asks
//! it to approve the one shape of a delegated key's transaction, and as a signer of one key it
//! lists that key alone.

mod common;

use std::rc::Rc;

use async_trait::async_trait;
use tempfile::TempDir;
use x_core::{KeyLabel, PublicKey};
use x_ports::signer::Signer;
use x_ports_conformance::signer::{SignerUnderTest, SuiteTransaction, check_signer};
use x_ports_delegated_key::DelegatedKeyFileSigner;

use common::{CHAIN_ID, LABEL, delegated_transaction, file_json, write_file};

struct FileUnderTest {
    directory: TempDir,
}

#[async_trait(?Send)]
impl SignerUnderTest for FileUnderTest {
    fn signer(&mut self) -> Rc<dyn Signer> {
        let path = write_file(self.directory.path(), "key.json", &file_json(), 0o600);

        Rc::new(DelegatedKeyFileSigner::new(path))
    }

    fn label(&self) -> KeyLabel {
        KeyLabel::parse(LABEL).unwrap()
    }

    fn second_label(&self) -> Option<KeyLabel> {
        None
    }

    fn chain_id(&self) -> String {
        CHAIN_ID.to_owned()
    }

    fn another_chain_id(&self) -> String {
        "aura-1".to_owned()
    }

    fn local_chain_ids(&self) -> Vec<String> {
        vec![CHAIN_ID.to_owned()]
    }

    fn transaction(&self, signers: &[PublicKey]) -> SuiteTransaction {
        delegated_transaction(&signers[0])
    }
}

#[test]
fn the_delegated_key_s_file_conforms() {
    let mut under_test = FileUnderTest {
        directory: TempDir::new().unwrap(),
    };

    futures::executor::block_on(check_signer(&mut under_test)).unwrap();
}
