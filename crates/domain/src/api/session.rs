use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::{CandidateInvitation, ChoiceOption};
use crate::whiteboard::Board;
use crate::{
    Channel, Decision, IntegrityEvent, MessageSource, Phase, Progress, QuestionKind, Recommendation,
    RecordingKind, ReportStatus, ScoreScope, SessionStatus, Speaker, ValidationErrors, Validator,
};

/// What a candidate sees before starting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct PublicInterview {
    pub title: String,
    pub description: String,
    pub instructions: String,
    pub organization: String,
    pub ai_name: String,
    pub language: String,
    pub questions: i64,
    pub target_minutes: Option<i32>,
    pub channels: Vec<Channel>,
    pub invite_only: bool,
    pub recording_enabled: bool,
    pub integrity_enabled: bool,
    pub require_fullscreen: bool,
    pub anti_cheating_enabled: bool,
    /// Prefilled from the invitation.
    #[serde(default)]
    pub candidate_name: Option<String>,
    /// Set when this invitation already has a session that can be resumed.
    #[serde(default)]
    pub resumable: bool,
}

impl PublicInterview {
    /// Whether the candidate is recorded when answering this way. Anti-cheating
    /// needs the devices for typed answers too.
    pub fn records(&self, channel: Channel) -> bool {
        self.recording_enabled && self.uses_devices(channel)
    }

    pub fn uses_devices(&self, channel: Channel) -> bool {
        channel != Channel::Chat || self.anti_cheating_enabled
    }

    /// Whether the candidate has to agree to something before starting.
    pub fn needs_consent(&self, channel: Channel) -> bool {
        self.integrity_enabled || self.records(channel)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct StartSession {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub email: String,
    pub channel: Channel,
    /// Consent to the monitoring and recording shown on the start page.
    #[serde(default)]
    pub consent: bool,
}

/// Grants access to exactly one session.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionAccess {
    pub session_id: Uuid,
    pub token: String,
}

/// A question as the candidate sees it: no expected answers, rubrics or marked options.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LiveQuestion {
    pub id: Uuid,
    pub kind: QuestionKind,
    pub section: String,
    pub text: String,
    pub description: String,
    pub options: Vec<String>,
    pub starter_language: String,
    pub starter_code: String,
    /// Visible cases only.
    pub sample_cases: Vec<(String, String)>,
    pub is_required: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Message {
    pub id: i64,
    pub speaker: Speaker,
    pub source: MessageSource,
    pub content: String,
    pub question_id: Option<Uuid>,
    pub is_follow_up: bool,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct LiveSession {
    pub id: Uuid,
    pub interview: PublicInterview,
    pub channel: Channel,
    pub status: SessionStatus,
    pub phase: Phase,
    pub question_index: usize,
    pub question_count: usize,
    pub question: Option<LiveQuestion>,
    pub answer: Option<Answer>,
    pub messages: Vec<Message>,
    /// True when no AI provider is available and questions are read from the script.
    pub scripted: bool,
    pub speech_to_text: bool,
    pub text_to_speech: bool,
    pub code_execution: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum TurnAction {
    /// Send `content` as the candidate's message.
    #[default]
    Reply,
    /// Leave the current question.
    Next,
    /// Return to the previous question.
    Previous,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct TurnRequest {
    #[serde(default)]
    pub action: TurnAction,
    #[serde(default)]
    pub content: String,
}

/// A structured answer: choices, code or a drawing.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Answer {
    #[serde(default)]
    pub selected_options: Vec<i32>,
    #[serde(default)]
    pub code: String,
    #[serde(default)]
    pub code_language: String,
    #[serde(default)]
    pub whiteboard: Option<Board>,
    #[serde(default)]
    pub execution: Option<ExecutionResult>,
}

impl Answer {
    pub fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.length(&self.code, "code", 50_000).length(&self.code_language, "code_language", 40);
        v.check(self.selected_options.len() <= 10, "selected_options", "Too many options.");
        if let Some(Err(message)) = self.whiteboard.as_ref().map(Board::validate) {
            v.check(false, "whiteboard", message);
        }
        v.finish()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct RunCode {
    pub code: String,
    pub language: String,
    /// Run once with this input instead of the test cases.
    #[serde(default)]
    pub stdin: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ExecutionResult {
    pub stdout: String,
    pub stderr: String,
    pub exit_code: Option<i32>,
    pub cases: Vec<CaseResult>,
}

impl ExecutionResult {
    pub fn passed(&self) -> usize {
        self.cases.iter().filter(|c| c.passed).count()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CaseResult {
    pub name: String,
    pub passed: bool,
    /// Empty for hidden cases.
    pub actual_output: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ReportEvent {
    pub kind: IntegrityEvent,
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionEvent {
    pub kind: IntegrityEvent,
    pub detail: String,
    pub occurred_at: DateTime<Utc>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Recording {
    pub id: Uuid,
    pub kind: RecordingKind,
    pub content_type: String,
    pub size_bytes: i64,
    pub segment_index: i32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionSummary {
    pub id: Uuid,
    pub interview_id: Uuid,
    pub interview_title: String,
    pub participant_name: String,
    pub participant_email: String,
    pub channel: Channel,
    pub status: SessionStatus,
    pub messages: i64,
    pub active_seconds: i32,
    pub overall_score: Option<f64>,
    pub decision: Option<Decision>,
    pub started_at: DateTime<Utc>,
}

/// Someone who was invited to an interview or opened its public link.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Participant {
    pub name: String,
    pub email: String,
    pub status: Progress,
    /// When they were invited, or when they started from the public link.
    pub added_at: DateTime<Utc>,
    /// Missing for people who used the public link.
    pub invitation: Option<CandidateInvitation>,
    /// Missing until they start.
    pub session: Option<SessionSummary>,
}

/// An interview's participants, with totals that no filter changes.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Participants {
    pub sessions: i64,
    pub completed: i64,
    /// Average active time of completed sessions.
    pub average_seconds: Option<f64>,
    pub items: Vec<Participant>,
    /// How many match the filters.
    pub total: i64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SessionDetail {
    pub summary: SessionSummary,
    pub candidate_id: Option<Uuid>,
    pub is_preview: bool,
    pub completed_at: Option<DateTime<Utc>>,
    pub messages: Vec<Message>,
    pub answers: Vec<QuestionAnswer>,
    pub events: Vec<SessionEvent>,
    pub recordings: Vec<Recording>,
    pub report: Option<Report>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct QuestionAnswer {
    pub question_id: Uuid,
    pub kind: QuestionKind,
    pub question: String,
    pub options: Vec<ChoiceOption>,
    pub answer: Answer,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Findings {
    #[serde(default)]
    pub strengths: Vec<String>,
    #[serde(default)]
    pub weaknesses: Vec<String>,
    #[serde(default)]
    pub highlights: Vec<String>,
    #[serde(default)]
    pub missing_concepts: Vec<String>,
    #[serde(default)]
    pub improvements: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Report {
    pub status: ReportStatus,
    pub overall_score: Option<f64>,
    pub summary: String,
    pub findings: Findings,
    /// An AI suggestion. Only `human_decision` records what the team decided.
    pub recommendation: Option<Recommendation>,
    pub recommendation_why: String,
    pub scores: Vec<Score>,
    pub model: String,
    pub error: String,
    pub human_decision: Option<Decision>,
    pub human_notes: String,
    pub reviewed_by: Option<String>,
    pub reviewed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Score {
    pub scope: ScoreScope,
    pub question_id: Option<Uuid>,
    pub label: String,
    /// `None` when the transcript has too little evidence to judge.
    pub score: Option<f64>,
    pub weight: i32,
    pub feedback: String,
    pub evidence: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct ReviewRequest {
    pub decision: Decision,
    #[serde(default)]
    pub notes: String,
}
