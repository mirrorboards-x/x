//! The assembly of a transaction: its body of messages, its auth info with the signing key in
//! `SIGN_MODE_DIRECT`, the `SignDoc` the signer approves and the `TxRaw` that goes to the node.

use aura_chain_sdk::cosmos::base::v1beta1::Coin as ChainCoin;
use aura_chain_sdk::cosmos::crypto::secp256k1::PubKey;
use aura_chain_sdk::cosmos::tx::signing::v1beta1::SignMode;
use aura_chain_sdk::cosmos::tx::v1beta1::mode_info::{Single, Sum};
use aura_chain_sdk::cosmos::tx::v1beta1::{
    AuthInfo, Fee, ModeInfo, SignDoc, SignerInfo, TxBody, TxRaw,
};
use pbjson_types::Any;
use prost::{Message, Name};
use sha2::{Digest, Sha256};
use x_core::{Coin, PublicKey};

use crate::signer::Signature;

/// One message of a transaction, as the chain's `Any`: its type's address from `prost::Name`
/// and its protobuf.
#[derive(Debug, Clone, PartialEq)]
pub struct TxMessage(Any);

impl TxMessage {
    pub fn of<M: Message + Name>(message: &M) -> Self {
        Self(Any {
            type_url: M::type_url(),
            value: message.encode_to_vec().into(),
        })
    }

    pub fn as_any(&self) -> &Any {
        &self.0
    }
}

/// A transaction before its signature.
pub(crate) struct UnsignedTx {
    body_bytes: Vec<u8>,
    auth_info_bytes: Vec<u8>,
}

impl UnsignedTx {
    /// The transaction of `messages` by `public_key` at `sequence`, with `fee` and its gas
    /// limit, or with no fee for a simulation.
    pub(crate) fn new(
        messages: &[TxMessage],
        public_key: &PublicKey,
        sequence: u64,
        fee: Option<(&Coin, u64)>,
    ) -> Self {
        let body = TxBody {
            messages: messages.iter().map(|message| message.0.clone()).collect(),
            ..Default::default()
        };

        let key = PubKey {
            key: public_key.as_bytes().to_vec().into(),
        };
        let signer_info = SignerInfo {
            public_key: Some(Any {
                type_url: PubKey::type_url(),
                value: key.encode_to_vec().into(),
            }),
            mode_info: Some(ModeInfo {
                sum: Some(Sum::Single(Single {
                    mode: SignMode::Direct as i32,
                })),
            }),
            sequence,
        };
        let fee = match fee {
            Some((coin, gas_limit)) => Fee {
                amount: vec![ChainCoin {
                    denom: coin.denom.clone(),
                    amount: coin.amount.as_str().to_owned(),
                }],
                gas_limit,
                ..Default::default()
            },
            None => Fee::default(),
        };
        let auth_info = AuthInfo {
            signer_infos: vec![signer_info],
            fee: Some(fee),
            ..Default::default()
        };

        Self {
            body_bytes: body.encode_to_vec(),
            auth_info_bytes: auth_info.encode_to_vec(),
        }
    }

    pub(crate) fn sign_doc(&self, chain_id: &str, account_number: u64) -> SignDoc {
        SignDoc {
            body_bytes: self.body_bytes.clone().into(),
            auth_info_bytes: self.auth_info_bytes.clone().into(),
            chain_id: chain_id.to_owned(),
            account_number,
        }
    }

    /// The `TxRaw` with one empty signature, as a simulation takes it.
    pub(crate) fn with_empty_signature(&self) -> Vec<u8> {
        self.raw(Vec::new())
    }

    /// The `TxRaw` with `signature`.
    pub(crate) fn signed(&self, signature: &Signature) -> Vec<u8> {
        self.raw(signature.0.to_vec())
    }

    fn raw(&self, signature: Vec<u8>) -> Vec<u8> {
        TxRaw {
            body_bytes: self.body_bytes.clone().into(),
            auth_info_bytes: self.auth_info_bytes.clone().into(),
            signatures: vec![signature.into()],
        }
        .encode_to_vec()
    }
}

/// The hash of a transaction as the node names it: the SHA-256 of its bytes, upper-case hex.
pub(crate) fn hash_of(tx_bytes: &[u8]) -> String {
    hex::encode_upper(Sha256::digest(tx_bytes))
}
