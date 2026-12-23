use aes_gcm::aead::{Aead, Generate, KeyInit, Payload};
use aes_gcm::{Aes256Gcm, Nonce};
use base64::Engine;
use base64::engine::general_purpose::STANDARD;

const NONCE_BYTES: usize = 12;

#[derive(Debug, thiserror::Error)]
pub enum CipherError {
    #[error("the encryption key must be 32 bytes, base64 encoded")]
    BadKey,
    #[error("the value could not be encrypted")]
    Encrypt,
    #[error("the value could not be decrypted: wrong key, wrong context or corrupted data")]
    Decrypt,
}

/// AES-256-GCM for values the server must be able to read back.
#[derive(Clone)]
pub struct Cipher(Aes256Gcm);

impl Cipher {
    pub fn from_base64(key: &str) -> Result<Self, CipherError> {
        let bytes = STANDARD.decode(key.trim()).map_err(|_| CipherError::BadKey)?;
        Aes256Gcm::new_from_slice(&bytes).map(Self).map_err(|_| CipherError::BadKey)
    }

    /// `context` binds the ciphertext to its purpose, so a value copied into
    /// another column or row does not decrypt.
    pub fn encrypt(&self, plaintext: &str, context: &str) -> Result<Vec<u8>, CipherError> {
        let nonce = Nonce::generate();
        let payload = Payload { msg: plaintext.as_bytes(), aad: context.as_bytes() };
        let sealed = self.0.encrypt(&nonce, payload).map_err(|_| CipherError::Encrypt)?;
        Ok([nonce.as_slice(), &sealed].concat())
    }

    pub fn decrypt(&self, sealed: &[u8], context: &str) -> Result<String, CipherError> {
        let (nonce, body) = sealed.split_at_checked(NONCE_BYTES).ok_or(CipherError::Decrypt)?;
        let nonce = Nonce::try_from(nonce).map_err(|_| CipherError::Decrypt)?;
        let payload = Payload { msg: body, aad: context.as_bytes() };
        let plain = self.0.decrypt(&nonce, payload).map_err(|_| CipherError::Decrypt)?;
        String::from_utf8(plain).map_err(|_| CipherError::Decrypt)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cipher(byte: u8) -> Cipher {
        Cipher::from_base64(&STANDARD.encode([byte; 32])).unwrap()
    }

    #[test]
    fn round_trips_with_a_fresh_nonce() {
        let c = cipher(1);
        let (a, b) = (c.encrypt("sk-secret", "x").unwrap(), c.encrypt("sk-secret", "x").unwrap());
        assert_ne!(a, b);
        assert_eq!(c.decrypt(&a, "x").unwrap(), "sk-secret");
    }

    #[test]
    fn rejects_the_wrong_key_context_or_bytes() {
        let sealed = cipher(1).encrypt("secret", "provider:1").unwrap();
        assert!(cipher(2).decrypt(&sealed, "provider:1").is_err());
        assert!(cipher(1).decrypt(&sealed, "provider:2").is_err());
        assert!(cipher(1).decrypt(&sealed[..5], "provider:1").is_err());
        assert!(Cipher::from_base64("c2hvcnQ=").is_err());
    }
}
