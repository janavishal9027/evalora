use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{Role, Theme, ValidationErrors, Validator};

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct RegisterRequest {
    pub name: String,
    pub email: String,
    pub password: String,
}

impl RegisterRequest {
    pub fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.required(&self.name, "name", 100)
            .email(self.email.trim(), "email")
            .password(&self.password, "password");
        v.finish()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct LoginRequest {
    pub email: String,
    pub password: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct RefreshRequest {
    pub refresh_token: String,
}

/// Finishes signing in with Google or GitHub.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct CodeRequest {
    /// From the link that the browser returned to.
    pub code: String,
    /// The secret whose SHA-256 started the sign-in.
    pub verifier: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct TokenResponse {
    pub access_token: String,
    /// Seconds until the access token expires.
    pub expires_in: i64,
    /// Exchange it once for new tokens. It works for 30 days.
    pub refresh_token: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct EmailRequest {
    pub email: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct TokenRequest {
    pub token: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ResetPasswordRequest {
    pub token: String,
    pub password: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ChangePasswordRequest {
    /// Not needed for accounts created through Google or GitHub.
    #[serde(default)]
    pub current_password: String,
    pub new_password: String,
}

/// Which sign-in options the server has configured.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AuthOptions {
    pub google: bool,
    pub github: bool,
    /// False when the server has no mail provider, so links go to its log instead.
    pub email_delivery: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Me {
    pub id: Uuid,
    pub email: String,
    pub email_verified: bool,
    pub has_password: bool,
    pub name: String,
    pub headline: String,
    pub theme: Theme,
    pub organizations: Vec<Membership>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Membership {
    pub id: Uuid,
    pub name: String,
    pub role: Role,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct UpdateProfile {
    pub name: String,
    pub headline: String,
    pub theme: Theme,
}

impl UpdateProfile {
    pub fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.required(&self.name, "name", 100).length(&self.headline, "headline", 160);
        v.finish()
    }
}

/// A signed-in device.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Device {
    pub id: Uuid,
    pub user_agent: String,
    pub ip_address: String,
    pub signed_in_at: DateTime<Utc>,
    pub last_used_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Notification {
    pub id: Uuid,
    pub kind: String,
    pub title: String,
    pub body: String,
    pub link: String,
    pub is_read: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct SupportRequest {
    pub topic: String,
    pub message: String,
}

impl SupportRequest {
    pub fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.required(&self.topic, "topic", 120).required(&self.message, "message", 5_000);
        v.finish()
    }
}
