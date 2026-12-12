//! The key check of the format of XS3, the one the hosts install in their port set
//! (`PortSet::with_key_check`, decision X-6): only this router depends on `xs3-format` (decision
//! X-5), and the framework opens a bucket's keys only after it confirmed each one against its
//! record.

use x_ports::data_keys::{DataKey, DataKeyId};
use x_ports::signer::KeyCheck;
use xs3_format::{ChainId, Domain, EpochKey};

/// `key_check = HKDF(K_e, "xs3/key-check/v1" ‖ D)` of FORMAT.md §5, compared in constant time.
#[derive(Debug, Clone, Copy, Default)]
pub struct S3KeyCheck;

impl KeyCheck for S3KeyCheck {
    fn confirms(&self, chain_id: &str, id: DataKeyId, key: &DataKey, key_check: &[u8; 32]) -> bool {
        // A chain id or an epoch the format forbids has no domain, so no key it confirms.
        let Ok(chain_id) = ChainId::parse(chain_id) else {
            return false;
        };
        let Ok(domain) = Domain::new(&chain_id, id.bucket.get(), id.epoch.get()) else {
            return false;
        };

        EpochKey::copy_of(key.as_bytes()).checks(&domain, key_check)
    }
}
