use chrono::Utc;
use jsonwebtoken::{Algorithm, DecodingKey, EncodingKey, Header, Validation, decode, encode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

const ISSUER: &str = "evalora";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AccessClaims {
    pub sub: Uuid,
    /// The refresh-token family, so revoking a device also ends its access tokens.
    pub sid: Uuid,
    pub iss: String,
    pub aud: String,
    pub exp: i64,
}

/// Carries an OAuth round trip through the browser.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StateClaims {
    pub nonce: String,
    pub provider: String,
    pub verifier: String,
    /// From the app that started the sign-in and will finish it.
    pub challenge: String,
    pub iss: String,
    pub aud: String,
    pub exp: i64,
}

/// Signs and checks HS256 tokens. The audience keeps an OAuth state from ever
/// being accepted as an access token.
#[derive(Clone)]
pub struct JwtKeys {
    encoding: EncodingKey,
    decoding: DecodingKey,
}

impl JwtKeys {
    pub const ACCESS_SECONDS: i64 = 15 * 60;
    const ACCESS: &'static str = "access";
    const STATE: &'static str = "oauth-state";

    /// Fails when the secret is too short for HS256.
    pub fn new(secret: &[u8]) -> Result<Self, jsonwebtoken::errors::Error> {
        Ok(Self { encoding: EncodingKey::from_secret(secret)?, decoding: DecodingKey::from_secret(secret)? })
    }

    pub fn access(&self, user: Uuid, family: Uuid) -> Result<String, jsonwebtoken::errors::Error> {
        self.sign(&AccessClaims {
            sub: user,
            sid: family,
            iss: ISSUER.into(),
            aud: Self::ACCESS.into(),
            exp: Utc::now().timestamp() + Self::ACCESS_SECONDS,
        })
    }

    pub fn verify_access(&self, token: &str) -> Option<AccessClaims> {
        self.verify(token, Self::ACCESS)
    }

    pub fn state(
        &self,
        provider: &str,
        nonce: &str,
        verifier: &str,
        challenge: &str,
    ) -> Result<String, jsonwebtoken::errors::Error> {
        self.sign(&StateClaims {
            nonce: nonce.into(),
            provider: provider.into(),
            verifier: verifier.into(),
            challenge: challenge.into(),
            iss: ISSUER.into(),
            aud: Self::STATE.into(),
            exp: Utc::now().timestamp() + 600,
        })
    }

    pub fn verify_state(&self, token: &str) -> Option<StateClaims> {
        self.verify(token, Self::STATE)
    }

    fn sign<T: Serialize>(&self, claims: &T) -> Result<String, jsonwebtoken::errors::Error> {
        encode(&Header::new(Algorithm::HS256), claims, &self.encoding)
    }

    fn verify<T: DeserializeOwned + Clone>(&self, token: &str, audience: &str) -> Option<T> {
        let mut validation = Validation::new(Algorithm::HS256);
        validation.set_issuer(&[ISSUER]);
        validation.set_audience(&[audience]);
        validation.set_required_spec_claims(&["exp", "iss", "aud"]);
        validation.leeway = 5;
        decode::<T>(token, &self.decoding, &validation).ok().map(|data| data.claims)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn access_tokens_round_trip() {
        let keys = JwtKeys::new(b"0123456789abcdef0123456789abcdef").unwrap();
        let (user, family) = (Uuid::now_v7(), Uuid::now_v7());
        let claims = keys.verify_access(&keys.access(user, family).unwrap()).unwrap();
        assert_eq!((claims.sub, claims.sid), (user, family));
    }

    #[test]
    fn rejects_other_keys_other_audiences_and_expired_tokens() {
        let keys = JwtKeys::new(b"0123456789abcdef0123456789abcdef").unwrap();
        let other = JwtKeys::new(b"another secret that is long enough").unwrap();
        assert!(keys.verify_access(&other.access(Uuid::nil(), Uuid::nil()).unwrap()).is_none());
        assert!(keys.verify_access(&keys.state("github", "n", "v", "c").unwrap()).is_none());
        let expired = AccessClaims {
            sub: Uuid::nil(),
            sid: Uuid::nil(),
            iss: ISSUER.into(),
            aud: JwtKeys::ACCESS.into(),
            exp: Utc::now().timestamp() - 60,
        };
        assert!(keys.verify_access(&keys.sign(&expired).unwrap()).is_none());
    }
}
