//! The test vector of RFC 9180, appendix A.2.1 (DHKEM(X25519, HKDF-SHA256), HKDF-SHA256,
//! ChaCha20Poly1305, mode_base), with the encryption of sequence number 0 of A.2.1.1. The one
//! source of its constants: the unit tests of `kem` and `schedule` and `tests/rfc9180_vectors.rs`
//! both include this file.
#![allow(dead_code)]

pub const INFO: &str = "4f6465206f6e2061204772656369616e2055726e";
pub const IKM_E: &str = "909a9b35d3dc4713a5e72a4da274b55d3d3821a37e5d099e74a647db583a904b";
pub const PK_EM: &str = "1afa08d3dec047a643885163f1180476fa7ddb54c6a8029ea33f95796bf2ac4a";
pub const SK_EM: &str = "f4ec9b33b792c372c1d2c2063507b684ef925b8c75a42dbcbf57d63ccd381600";
pub const IKM_R: &str = "1ac01f181fdf9f352797655161c58b75c656a6cc2716dcb66372da835542e1df";
pub const PK_RM: &str = "4310ee97d88cc1f088a5576c77ab0cf5c3ac797f3d95139c6c84b5429c59662a";
pub const SK_RM: &str = "8057991eef8f1f1af18f4a9491d16a1ce333f695d4db8e38da75975c4478e0fb";
pub const SHARED_SECRET: &str = "0bbe78490412b4bbea4812666f7916932b828bba79942424abb65244930d69a7";
pub const KEY: &str = "ad2744de8e17f4ebba575b3f5f5a8fa1f69c2a07f6e7500bc60ca6e3e3ec1c91";
pub const BASE_NONCE: &str = "5c4d98150661b848853b547f";
pub const PLAINTEXT: &str = "4265617574792069732074727574682c20747275746820626561757479";
pub const AAD: &str = "436f756e742d30";
pub const CIPHERTEXT: &str = "1c5250d8034ec2b784ba2cfd69dbdb8af406cfe3ff938e131f0def8c8b60b4db\
                              21993c62ce81883d2dd1b51a28";

pub fn bytes<const N: usize>(text: &str) -> [u8; N] {
    hex_to_vec(text)
        .try_into()
        .expect("the length of the constant")
}

pub fn hex_to_vec(text: &str) -> Vec<u8> {
    hex::decode(text).expect("hex of the constant")
}
