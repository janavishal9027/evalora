use chrono::{DateTime, NaiveDate, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{InterviewSummary, SessionSummary};
use crate::{ProviderKind, Role, ValidationErrors, Validator, Visibility};

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct NameRequest {
    pub name: String,
}

impl NameRequest {
    pub fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.required(&self.name, "name", 100);
        v.finish()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Member {
    pub user_id: Uuid,
    pub name: String,
    pub email: String,
    pub role: Role,
    pub joined_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct RoleRequest {
    pub role: Role,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct InviteMember {
    pub email: String,
    pub role: Role,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TeamInvitation {
    pub id: Uuid,
    pub email: String,
    pub role: Role,
    pub expires_at: DateTime<Utc>,
    /// Returned once, when the invitation is created.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Project {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub name: String,
    pub description: String,
    pub visibility: Visibility,
    pub is_archived: bool,
    pub interviews: i64,
    /// The caller's role in this project.
    pub role: Role,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ProjectInput {
    pub name: String,
    pub description: String,
    pub visibility: Visibility,
    #[serde(default)]
    pub is_archived: bool,
}

impl ProjectInput {
    pub fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.required(&self.name, "name", 100).length(&self.description, "description", 1_000);
        v.finish()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AiProvider {
    pub id: Uuid,
    pub name: String,
    pub kind: ProviderKind,
    pub base_url: String,
    /// The key itself is never returned.
    pub has_api_key: bool,
    pub chat_model: String,
    pub stt_model: String,
    pub tts_model: String,
    pub tts_voice: String,
    pub priority: i32,
    pub is_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct AiProviderInput {
    pub name: String,
    pub kind: ProviderKind,
    #[serde(default)]
    pub base_url: String,
    /// `None` keeps the stored key.
    #[serde(default)]
    pub api_key: Option<String>,
    #[serde(default)]
    pub chat_model: String,
    #[serde(default)]
    pub stt_model: String,
    #[serde(default)]
    pub tts_model: String,
    #[serde(default)]
    pub tts_voice: String,
    #[serde(default)]
    pub priority: i32,
    pub is_enabled: bool,
}

impl AiProviderInput {
    pub fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.required(&self.name, "name", 80)
            .length(&self.base_url, "base_url", 300)
            .length(&self.chat_model, "chat_model", 120)
            .length(&self.stt_model, "stt_model", 120)
            .length(&self.tts_model, "tts_model", 120)
            .length(&self.tts_voice, "tts_voice", 120)
            .length(self.api_key.as_deref().unwrap_or_default(), "api_key", 500);
        let any_model =
            [&self.chat_model, &self.stt_model, &self.tts_model].iter().any(|m| !m.trim().is_empty());
        v.check(any_model, "chat_model", "Set at least one model.");
        let needs_url = matches!(self.kind, ProviderKind::OpenAiCompatible);
        v.check(
            !needs_url || !self.base_url.trim().is_empty(),
            "base_url",
            "This provider needs a base URL.",
        );
        let speech = !self.stt_model.trim().is_empty() || !self.tts_model.trim().is_empty();
        let has_speech = !matches!(self.kind, ProviderKind::Claude | ProviderKind::Gemini);
        v.check(!speech || has_speech, "stt_model", "Evalora has no speech support for this provider.");
        // Providers list models as "Google: Gemma 4 31B", but only take google/gemma-4-31b-it.
        // Your own server may name its models as it likes.
        if !matches!(self.kind, ProviderKind::Ollama | ProviderKind::OpenAiCompatible) {
            for (model, field) in [
                (&self.chat_model, "chat_model"),
                (&self.stt_model, "stt_model"),
                (&self.tts_model, "tts_model"),
            ] {
                v.check(
                    !model.trim().contains(char::is_whitespace),
                    field,
                    "Enter the model's ID, not its display name. An ID has no spaces.",
                );
            }
        }
        v.finish()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ProviderTest {
    pub ok: bool,
    pub message: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ApiKey {
    pub id: Uuid,
    pub name: String,
    pub prefix: String,
    pub last_used_at: Option<DateTime<Utc>>,
    pub expires_at: Option<DateTime<Utc>>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct CreateApiKey {
    pub name: String,
    #[serde(default)]
    pub expires_in_days: Option<i64>,
}

impl CreateApiKey {
    pub fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.required(&self.name, "name", 80);
        v.check(
            self.expires_in_days.is_none_or(|d| (1..=730).contains(&d)),
            "expires_in_days",
            "Use 1 to 730 days.",
        );
        v.finish()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CreatedApiKey {
    pub api_key: ApiKey,
    /// Shown once. Only its hash is stored.
    pub secret: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct AuditEntry {
    pub id: Uuid,
    pub actor: String,
    pub action: String,
    pub resource_type: String,
    pub resource_id: Option<Uuid>,
    pub ip_address: String,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Dashboard {
    pub interviews: i64,
    pub sessions: i64,
    pub questions: i64,
    pub active_seconds: i64,
    /// 0 to 1, over sessions that have ended or gone quiet.
    pub completion_rate: Option<f64>,
    pub average_score: Option<f64>,
    pub active_candidates: i64,
    pub daily: Vec<DailyActivity>,
    pub sessions_by_status: Vec<Count>,
    pub interviews_by_status: Vec<Count>,
    pub questions_by_kind: Vec<Count>,
    pub recent_interviews: Vec<InterviewSummary>,
    pub recent_sessions: Vec<SessionSummary>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DailyActivity {
    pub date: NaiveDate,
    pub sessions: i64,
    pub minutes: i64,
    pub messages: i64,
    pub interviews: i64,
    pub questions: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Count {
    pub label: String,
    pub count: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_model_is_named_by_its_id() {
        let accepts = |kind, model: &str| {
            let input = serde_json::json!({
                "name": "X", "kind": kind, "base_url": "https://ai.example.com", "chat_model": model, "is_enabled": true
            });
            serde_json::from_value::<AiProviderInput>(input).unwrap().validate().is_ok()
        };
        assert!(!accepts(ProviderKind::OpenRouter, "Google: Gemma 4 26B A4B"));
        assert!(!accepts(ProviderKind::Claude, "Claude Opus 5.6"));
        assert!(accepts(ProviderKind::OpenRouter, " google/gemma-4-26b-a4b-it:free "));
        assert!(accepts(ProviderKind::OpenAiCompatible, "My local model"));
    }
}
