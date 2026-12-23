use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::LiveQuestion;
use crate::{Channel, ValidationErrors, Validator};

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StartPractice {
    pub interview_id: Uuid,
    pub channel: Channel,
    #[serde(default)]
    pub company: String,
    #[serde(default)]
    pub job_description: String,
    #[serde(default)]
    pub resume_text: String,
}

impl StartPractice {
    pub fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.check(self.channel != Channel::Video, "channel", "Practise by text or voice.");
        v.length(&self.company, "company", 200)
            .length(&self.job_description, "job_description", 20_000)
            .length(&self.resume_text, "resume_text", 30_000);
        v.finish()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PracticeSummary {
    pub id: Uuid,
    pub interview_id: Uuid,
    pub interview_title: String,
    pub channel: Channel,
    pub questions: i64,
    pub answered: i64,
    /// Mean of the best score on each question.
    pub average_score: Option<f64>,
    pub is_complete: bool,
    pub started_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PracticeDetail {
    pub summary: PracticeSummary,
    /// The organization whose providers coach and speak.
    pub organization_id: Uuid,
    pub language: String,
    pub company: String,
    pub job_description: String,
    pub resume_text: String,
    pub questions: Vec<LiveQuestion>,
    pub attempts: Vec<PracticeAttempt>,
    pub coaching_available: bool,
    pub speech_to_text: bool,
    pub text_to_speech: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PracticeAttempt {
    pub id: Uuid,
    pub question_id: Uuid,
    pub attempt_number: i32,
    pub answer_text: String,
    pub score: Option<f64>,
    pub feedback: Option<Feedback>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Feedback {
    pub score: f64,
    pub verdict: String,
    pub summary: String,
    #[serde(default)]
    pub strengths: Vec<String>,
    #[serde(default)]
    pub improvements: Vec<String>,
    #[serde(default)]
    pub missing_signals: Vec<String>,
    #[serde(default)]
    pub follow_up_question: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SubmitAttempt {
    pub question_id: Uuid,
    pub answer: String,
}

impl SubmitAttempt {
    pub fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.required(&self.answer, "answer", 20_000);
        v.finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct SuggestAnswer {
    pub question_id: Uuid,
    /// For example "shorter" or "lead with the outcome".
    #[serde(default)]
    pub instruction: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SuggestedAnswer {
    pub outline: Vec<String>,
    pub answer: String,
    /// Claims to check before saying them aloud.
    #[serde(default)]
    pub verify: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct AnswerBankInput {
    pub question_text: String,
    pub answer_text: String,
    #[serde(default)]
    pub category: String,
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub source_attempt_id: Option<Uuid>,
}

impl AnswerBankInput {
    pub fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.required(&self.question_text, "question_text", 4_000)
            .required(&self.answer_text, "answer_text", 20_000)
            .length(&self.category, "category", 80);
        v.check(self.skills.len() <= 20, "skills", "Use 20 or fewer skills.");
        v.finish()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SavedAnswer {
    pub id: Uuid,
    pub question_text: String,
    pub answer_text: String,
    pub category: String,
    pub skills: Vec<String>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct DraftAnswer {
    /// The organization whose AI provider writes the draft.
    pub organization_id: Uuid,
    pub question_text: String,
    #[serde(default)]
    pub skills: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Transcript {
    pub text: String,
}
