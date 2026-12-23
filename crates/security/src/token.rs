use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};

pub const API_KEY_PREFIX: &str = "evk_";

/// 256 bits from the thread-local CSPRNG, URL-safe.
pub fn new_token() -> String {
    URL_SAFE_NO_PAD.encode(rand::random::<[u8; 32]>())
}

pub fn new_api_key() -> String {
    format!("{API_KEY_PREFIX}{}", new_token())
}

/// Tokens carry 256 bits of entropy, so a plain SHA-256 is enough to make a
/// stolen database useless. Passwords need Argon2id instead.
pub fn hash_token(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens_are_long_and_unique() {
        let (a, b) = (new_token(), new_token());
        assert_eq!(a.len(), 43);
        assert_ne!(a, b);
        assert_ne!(hash_token(&a), hash_token(&b));
        assert!(new_api_key().starts_with(API_KEY_PREFIX));
    }
}
