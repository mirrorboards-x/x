//! The file of a delegated key the tests write, and the transaction of its one shape.

use std::os::unix::fs::PermissionsExt as _;
use std::path::{Path, PathBuf};

use aura_chain_sdk::aura::service::v1::MsgCreateService;
use aura_chain_sdk::cosmos::authz::v1beta1::MsgExec;
use aura_chain_sdk::cosmos::base::v1beta1::Coin;
use aura_chain_sdk::cosmos::tx::v1beta1::{Fee, TxBody};
use pbjson_types::Any;
use prost::{Message, Name};
use serde_json::{Value, json};
use x_core::{Address, PublicKey};
use x_ports_conformance::signer::SuiteTransaction;

/// The chain of the file.
pub const CHAIN_ID: &str = "aura-local-1";

/// The label of the file's key.
pub const LABEL: &str = "ci-demo";

/// The private key of the file: the vault's vector `ci-demo`, 0x66…66.
pub const PRIVATE_KEY: &str = "6666666666666666666666666666666666666666666666666666666666666666";

/// The address of [`PRIVATE_KEY`].
pub const ADDRESS: &str = "aura1j2spud8qnkvexw0wnuhyny0pcft3ul54u9feye";

/// The identity of the file's scope.
pub const IDENTITY: &str = "demo-7";

/// The one type of the file's scope.
pub const CREATE_SERVICE: &str = "/aura.service.v1.MsgCreateService";

/// The active key the delegated key acts for: the secp256k1 generator point's address.
pub fn active_key() -> Address {
    PublicKey::parse_hex("0279be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798")
        .unwrap()
        .address()
}

/// The JSON of the file `xvault key export` writes.
pub fn file_json() -> Value {
    json!({
        "format": "xvault/delegated-key/v3",
        "chain_id": CHAIN_ID,
        "label": LABEL,
        "address": ADDRESS,
        "identity": IDENTITY,
        "messages": [CREATE_SERVICE],
        "hosting_exec_messages": [],
        "mesh": null,
        "delegation": null,
        "private_key": PRIVATE_KEY,
    })
}

/// Writes `json` to the file `name` in `directory` with the permissions `mode`.
pub fn write_file(directory: &Path, name: &str, json: &Value, mode: u32) -> PathBuf {
    let path = directory.join(name);
    std::fs::write(&path, serde_json::to_vec_pretty(json).unwrap()).unwrap();
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(mode)).unwrap();

    path
}

pub fn any_of<M: Message + Name>(message: &M) -> Any {
    Any {
        type_url: M::type_url(),
        value: message.encode_to_vec().into(),
    }
}

/// The transaction of the delegated key `grantee` as the chain port builds it: one `MsgExec` of
/// `MsgCreateService` from the active key, its fee paid by the active key's fee grant.
pub fn delegated_transaction(grantee: &PublicKey) -> SuiteTransaction {
    let create = MsgCreateService {
        signer: active_key().to_string(),
        name: "agent".to_owned(),
        kind: "xmcp".to_owned(),
        capabilities_hash: vec![7; 32].into(),
        sealed: false,
    };
    let exec = MsgExec {
        grantee: grantee.address().to_string(),
        msgs: vec![any_of(&create)],
    };

    SuiteTransaction {
        body: TxBody {
            messages: vec![any_of(&exec)],
            ..Default::default()
        },
        fee: Fee {
            amount: vec![Coin {
                denom: "uakt".to_owned(),
                amount: "3750".to_owned(),
            }],
            gas_limit: 150_000,
            granter: active_key().to_string(),
            ..Default::default()
        },
    }
}
