use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{InvitationStatus, ValidationErrors, Validator};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CandidateInput {
    pub name: String,
    #[serde(default)]
    pub email: String,
    #[serde(default)]
    pub phone: String,
    #[serde(default)]
    pub headline: String,
    #[serde(default)]
    pub education: String,
    #[serde(default)]
    pub work_experience: String,
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub notes: String,
}

impl CandidateInput {
    pub fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.required(&self.name, "name", 160)
            .length(&self.phone, "phone", 40)
            .length(&self.headline, "headline", 300)
            .length(&self.education, "education", 4_000)
            .length(&self.work_experience, "work_experience", 10_000)
            .length(&self.notes, "notes", 10_000);
        v.check(self.skills.len() <= 60, "skills", "Use 60 or fewer skills.");
        for skill in &self.skills {
            v.length(skill, "skills", 80);
        }
        if !self.email.trim().is_empty() {
            v.email(self.email.trim(), "email");
        }
        v.finish()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Candidate {
    pub id: Uuid,
    pub has_resume: bool,
    pub created_at: DateTime<Utc>,
    #[serde(default)]
    pub invitations: Vec<CandidateInvitation>,
    #[serde(flatten)]
    pub content: CandidateInput,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct CandidateInvitation {
    pub id: Uuid,
    pub interview_id: Uuid,
    pub interview_title: String,
    pub candidate_id: Uuid,
    pub candidate_name: String,
    pub candidate_email: String,
    pub status: InvitationStatus,
    pub session_id: Option<Uuid>,
    /// The personal link. Empty if it was made with an encryption key the server no longer has.
    pub link: String,
    pub expires_at: DateTime<Utc>,
    pub emailed_at: Option<DateTime<Utc>>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct InviteCandidates {
    #[serde(default)]
    pub candidate_ids: Vec<Uuid>,
    /// People to add as candidates and invite at once. Someone whose email is
    /// known already is invited as the candidate they are.
    #[serde(default)]
    pub people: Vec<CandidateInput>,
    pub expires_in_days: i64,
    /// Email each candidate that has an address.
    #[serde(default)]
    pub send_email: bool,
}

impl InviteCandidates {
    /// How many can be invited in one request.
    pub const MAX: usize = 200;

    pub fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.check(
            (1..=Self::MAX).contains(&(self.candidate_ids.len() + self.people.len())),
            "candidate_ids",
            format!("Choose 1 to {} candidates.", Self::MAX),
        );
        for (row, person) in self.people.iter().enumerate() {
            for (field, message) in person.validate().err().into_iter().flatten() {
                v.check(false, format!("people[{row}].{field}"), message);
            }
        }
        v.check((1..=90).contains(&self.expires_in_days), "expires_in_days", "Use 1 to 90 days.");
        v.finish()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ImportResult {
    pub created: usize,
    /// Everyone in the file that is now a candidate, whether new or known before.
    #[serde(default)]
    pub candidate_ids: Vec<Uuid>,
    /// Rows that were not imported, with the reason.
    pub skipped: Vec<SkippedRow>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct SkippedRow {
    /// Row number as a spreadsheet shows it.
    pub row: usize,
    pub reason: String,
}

/// Fields read from a resume, for the user to check before saving.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ParsedResume {
    pub candidate: CandidateInput,
    pub text: String,
    /// False when no AI provider is configured and only contact details were found.
    pub used_ai: bool,
}
