//! The assembly of a transaction: its body of messages, its auth info with each signing key in
//! `SIGN_MODE_DIRECT`, in the order of the signers, the `SignDoc` of each signer, which the
//! signer approves, and the `TxRaw` that goes to the node.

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
use x_core::{Address, Coin, PublicKey};

use crate::signer::{Signature, TransactionSigner};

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

    /// A message already packed, such as the ones xvault-aura builds.
    pub fn from_any(any: Any) -> Self {
        Self(any)
    }

    pub fn as_any(&self) -> &Any {
        &self.0
    }
}

/// One signer of a transaction: its key and its account's number and sequence.
pub(crate) struct TxSigner {
    pub(crate) public_key: PublicKey,
    pub(crate) account_number: u64,
    pub(crate) sequence: u64,
}

/// A transaction before its signatures.
pub(crate) struct UnsignedTx {
    body_bytes: Vec<u8>,
    auth_info_bytes: Vec<u8>,
    signers: usize,
}

impl UnsignedTx {
    /// The transaction of `messages` by `signers`, in their order, with `fee`, paid by
    /// `fee_granter`'s fee grant when there is one, and the gas limit `gas_limit`; a
    /// simulation's limit is 0, since the node simulates with no limit.
    pub(crate) fn new(
        messages: &[TxMessage],
        signers: &[TxSigner],
        fee: &Coin,
        fee_granter: Option<&Address>,
        gas_limit: u64,
    ) -> Self {
        let body = TxBody {
            messages: messages.iter().map(|message| message.0.clone()).collect(),
            ..Default::default()
        };

        let signer_infos = signers
            .iter()
            .map(|signer| {
                let key = PubKey {
                    key: signer.public_key.as_bytes().to_vec().into(),
                };

                SignerInfo {
                    public_key: Some(Any {
                        type_url: PubKey::type_url(),
                        value: key.encode_to_vec().into(),
                    }),
                    mode_info: Some(ModeInfo {
                        sum: Some(Sum::Single(Single {
                            mode: SignMode::Direct as i32,
                        })),
                    }),
                    sequence: signer.sequence,
                }
            })
            .collect();
        let fee = Fee {
            amount: vec![ChainCoin {
                denom: fee.denom.clone(),
                amount: fee.amount.as_str().to_owned(),
            }],
            gas_limit,
            granter: fee_granter.map(ToString::to_string).unwrap_or_default(),
            ..Default::default()
        };
        let auth_info = AuthInfo {
            signer_infos,
            fee: Some(fee),
            ..Default::default()
        };

        Self {
            body_bytes: body.encode_to_vec(),
            auth_info_bytes: auth_info.encode_to_vec(),
            signers: signers.len(),
        }
    }

    /// The `SignDoc` of each of `signers` for the chain `chain_id`, in their order.
    pub(crate) fn sign_docs(&self, chain_id: &str, signers: &[TxSigner]) -> Vec<TransactionSigner> {
        signers
            .iter()
            .map(|signer| TransactionSigner {
                public_key: signer.public_key,
                sign_doc: SignDoc {
                    body_bytes: self.body_bytes.clone().into(),
                    auth_info_bytes: self.auth_info_bytes.clone().into(),
                    chain_id: chain_id.to_owned(),
                    account_number: signer.account_number,
                },
            })
            .collect()
    }

    /// The `TxRaw` with an empty signature of each signer, as a simulation takes it.
    pub(crate) fn with_empty_signatures(&self) -> Vec<u8> {
        self.raw(vec![Vec::new(); self.signers])
    }

    /// The `TxRaw` with `signatures`, one for each signer, in their order.
    pub(crate) fn signed(&self, signatures: &[Signature]) -> Vec<u8> {
        self.raw(
            signatures
                .iter()
                .map(|signature| signature.0.to_vec())
                .collect(),
        )
    }

    fn raw(&self, signatures: Vec<Vec<u8>>) -> Vec<u8> {
        TxRaw {
            body_bytes: self.body_bytes.clone().into(),
            auth_info_bytes: self.auth_info_bytes.clone().into(),
            signatures: signatures.into_iter().map(Into::into).collect(),
        }
        .encode_to_vec()
    }
}

/// The hash of a transaction as the node names it: the SHA-256 of its bytes, upper-case hex.
pub(crate) fn hash_of(tx_bytes: &[u8]) -> String {
    hex::encode_upper(Sha256::digest(tx_bytes))
}
