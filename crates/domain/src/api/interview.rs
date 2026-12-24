use chrono::{DateTime, Utc};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::{
    Channel, Difficulty, FollowUpDepth, InterviewKind, InterviewStatus, QuestionKind, Tone, ValidationErrors,
    Validator,
};

pub const MAX_QUESTIONS: usize = 60;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InterviewSettings {
    pub ai_name: String,
    #[serde(default)]
    pub ai_persona: String,
    pub ai_tone: Tone,
    pub follow_up_depth: FollowUpDepth,
    /// Guides pacing. It never ends an interview.
    #[serde(default)]
    pub target_minutes: Option<i32>,
    pub chat_enabled: bool,
    pub voice_enabled: bool,
    pub video_enabled: bool,
    #[serde(default)]
    pub invite_only: bool,
    #[serde(default)]
    pub recording_enabled: bool,
    #[serde(default)]
    pub integrity_enabled: bool,
    #[serde(default)]
    pub require_fullscreen: bool,
    /// Camera, microphone and screen sharing are mandatory, and pasting from outside is blocked.
    #[serde(default)]
    pub anti_cheating_enabled: bool,
}

impl Default for InterviewSettings {
    fn default() -> Self {
        Self {
            ai_name: "Evalora".into(),
            ai_persona: String::new(),
            ai_tone: Tone::Professional,
            follow_up_depth: FollowUpDepth::Moderate,
            target_minutes: Some(30),
            chat_enabled: true,
            voice_enabled: true,
            video_enabled: false,
            invite_only: false,
            recording_enabled: false,
            integrity_enabled: false,
            require_fullscreen: false,
            anti_cheating_enabled: false,
        }
    }
}

impl InterviewSettings {
    pub fn allows(&self, channel: Channel) -> bool {
        match channel {
            Channel::Chat => self.chat_enabled,
            Channel::Voice => self.voice_enabled,
            Channel::Video => self.video_enabled,
        }
    }

    pub fn channels(&self) -> Vec<Channel> {
        Channel::ALL.iter().copied().filter(|c| self.allows(*c)).collect()
    }

    /// Anti-cheating rests on integrity events, so it always notes them.
    pub fn notes_events(&self) -> bool {
        self.integrity_enabled || self.anti_cheating_enabled
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Criterion {
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "one")]
    pub weight: i32,
}

fn one() -> i32 {
    1
}

fn yes() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct ChoiceOption {
    pub label: String,
    #[serde(default)]
    pub is_correct: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct TestCase {
    pub input: String,
    pub expected_output: String,
    /// Hidden cases count towards the result, but candidates see only pass or fail.
    #[serde(default)]
    pub is_hidden: bool,
}

/// A question as edited in the builder or library.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct QuestionInput {
    /// Set to update an existing question; omit to create one.
    #[serde(default)]
    pub id: Option<Uuid>,
    #[serde(default)]
    pub category_id: Option<Uuid>,
    #[serde(default)]
    pub section: String,
    pub kind: QuestionKind,
    pub difficulty: Difficulty,
    pub text: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub options: Vec<ChoiceOption>,
    #[serde(default)]
    pub expected_answer: String,
    #[serde(default)]
    pub rubric: String,
    #[serde(default)]
    pub follow_up_prompts: Vec<String>,
    #[serde(default)]
    pub starter_language: String,
    #[serde(default)]
    pub starter_code: String,
    #[serde(default)]
    pub test_cases: Vec<TestCase>,
    /// Candidates may skip an optional question. It is scored only when answered.
    #[serde(default = "yes")]
    pub is_required: bool,
}

impl Default for QuestionInput {
    fn default() -> Self {
        Self {
            id: None,
            category_id: None,
            section: String::new(),
            kind: QuestionKind::OpenEnded,
            difficulty: Difficulty::Medium,
            text: String::new(),
            description: String::new(),
            options: Vec::new(),
            expected_answer: String::new(),
            rubric: String::new(),
            follow_up_prompts: Vec::new(),
            starter_language: String::new(),
            starter_code: String::new(),
            test_cases: Vec::new(),
            is_required: true,
        }
    }
}

impl QuestionInput {
    pub fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        self.check(&mut v, "");
        v.finish()
    }

    fn check(&self, v: &mut Validator, prefix: &str) {
        let field = |name: &str| format!("{prefix}{name}");
        v.required(&self.text, field("text"), 4_000)
            .length(&self.description, field("description"), 4_000)
            .length(&self.section, field("section"), 120)
            .length(&self.expected_answer, field("expected_answer"), 8_000)
            .length(&self.rubric, field("rubric"), 4_000)
            .length(&self.starter_code, field("starter_code"), 20_000)
            .length(&self.starter_language, field("starter_language"), 40);
        v.check(
            self.follow_up_prompts.len() <= 10,
            field("follow_up_prompts"),
            "Use 10 or fewer follow-ups.",
        );
        v.check(self.test_cases.len() <= 30, field("test_cases"), "Use 30 or fewer test cases.");
        for prompt in &self.follow_up_prompts {
            v.length(prompt, field("follow_up_prompts"), 1_000);
        }
        for case in &self.test_cases {
            v.length(&case.input, field("test_cases"), 10_000).length(
                &case.expected_output,
                field("test_cases"),
                10_000,
            );
        }
        if self.kind.is_choice() {
            v.check(
                (2..=10).contains(&self.options.len()),
                field("options"),
                "Add between 2 and 10 options.",
            );
            for option in &self.options {
                v.required(&option.label, field("options"), 500);
            }
            let correct = self.options.iter().filter(|o| o.is_correct).count();
            let too_many = self.kind == QuestionKind::SingleChoice && correct > 1;
            v.check(!too_many, field("options"), "A single-choice question has one correct option.");
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Question {
    #[serde(default)]
    pub interview_id: Option<Uuid>,
    #[serde(default)]
    pub interview_title: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    pub created_at: DateTime<Utc>,
    /// Holds the ID too. A second one here would appear twice in the JSON.
    #[serde(flatten)]
    pub content: QuestionInput,
}

impl Question {
    pub fn id(&self) -> Uuid {
        self.content.id.unwrap_or_default()
    }
}

/// Everything the builder edits. Saving replaces the stored interview, so
/// creating, reordering and deleting questions happen in one transaction.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InterviewInput {
    pub project_id: Uuid,
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub objective: String,
    #[serde(default)]
    pub instructions: String,
    pub kind: InterviewKind,
    #[serde(default)]
    pub job_title: String,
    #[serde(default)]
    pub job_description: String,
    #[serde(default)]
    pub experience_level: String,
    #[serde(default)]
    pub skills: Vec<String>,
    pub language: String,
    #[serde(default)]
    pub settings: InterviewSettings,
    #[serde(default)]
    pub criteria: Vec<Criterion>,
    #[serde(default)]
    pub questions: Vec<QuestionInput>,
}

impl InterviewInput {
    pub fn blank(project_id: Uuid) -> Self {
        Self {
            project_id,
            title: String::new(),
            description: String::new(),
            objective: String::new(),
            instructions: String::new(),
            kind: InterviewKind::Technical,
            job_title: String::new(),
            job_description: String::new(),
            experience_level: String::new(),
            skills: Vec::new(),
            language: "en".into(),
            settings: InterviewSettings::default(),
            criteria: Vec::new(),
            questions: Vec::new(),
        }
    }

    pub fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.required(&self.title, "title", 200)
            .length(&self.description, "description", 2_000)
            .length(&self.objective, "objective", 2_000)
            .length(&self.instructions, "instructions", 4_000)
            .length(&self.job_title, "job_title", 200)
            .length(&self.job_description, "job_description", 20_000)
            .length(&self.experience_level, "experience_level", 100)
            .required(&self.language, "language", 20)
            .required(&self.settings.ai_name, "ai_name", 60)
            .length(&self.settings.ai_persona, "ai_persona", 2_000);
        v.check(self.skills.len() <= 40, "skills", "Use 40 or fewer skills.");
        for skill in &self.skills {
            v.required(skill, "skills", 80);
        }
        v.check(!self.settings.channels().is_empty(), "channels", "Turn on at least one channel.");
        v.check(
            self.settings.target_minutes.is_none_or(|m| (5..=240).contains(&m)),
            "target_minutes",
            "Use 5 to 240 minutes, or leave it empty.",
        );
        v.check(self.criteria.len() <= 12, "criteria", "Use 12 or fewer criteria.");
        for (index, criterion) in self.criteria.iter().enumerate() {
            v.required(&criterion.name, format!("criteria[{index}].name"), 120)
                .length(&criterion.description, format!("criteria[{index}].description"), 1_000)
                .check(
                    (1..=10).contains(&criterion.weight),
                    format!("criteria[{index}].weight"),
                    "Use 1 to 10.",
                );
        }
        v.check(
            self.questions.len() <= MAX_QUESTIONS,
            "questions",
            format!("Use {MAX_QUESTIONS} or fewer questions."),
        );
        for (index, question) in self.questions.iter().enumerate() {
            question.check(&mut v, &format!("questions[{index}]."));
        }
        v.finish()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct Interview {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub status: InterviewStatus,
    pub public_slug: String,
    pub sessions: i64,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
    #[serde(flatten)]
    pub content: InterviewInput,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct InterviewSummary {
    pub id: Uuid,
    pub project_id: Uuid,
    pub project_name: String,
    pub title: String,
    pub description: String,
    pub kind: InterviewKind,
    pub status: InterviewStatus,
    pub public_slug: String,
    pub invite_only: bool,
    pub channels: Vec<Channel>,
    pub questions: i64,
    pub sessions: i64,
    pub average_score: Option<f64>,
    pub created_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
pub struct StatusRequest {
    pub status: InterviewStatus,
}

/// A brief for the AI generator.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct GenerateRequest {
    pub project_id: Uuid,
    pub brief: String,
    #[serde(default)]
    pub kind: Option<InterviewKind>,
    #[serde(default)]
    pub job_description: String,
    /// The candidate the interview is for, so that questions fit their experience.
    #[serde(default)]
    pub resume_text: String,
    #[serde(default)]
    pub target_minutes: Option<i32>,
    pub language: String,
    /// The draft gets exactly these. Without them, the AI picks a tone and a follow-up depth.
    #[serde(default)]
    pub settings: Option<InterviewSettings>,
    /// An existing draft to revise according to the brief.
    #[serde(default)]
    pub revise: Option<Box<InterviewInput>>,
}

impl GenerateRequest {
    pub fn validate(&self) -> Result<(), ValidationErrors> {
        let mut v = Validator::new();
        v.required(&self.brief, "brief", 4_000)
            .length(&self.job_description, "job_description", DocumentText::MAX)
            .length(&self.resume_text, "resume_text", DocumentText::MAX)
            .required(&self.language, "language", 20);
        v.check(
            self.target_minutes.is_none_or(|m| (5..=240).contains(&m)),
            "target_minutes",
            "Use 5 to 240 minutes.",
        );
        let settings = self.settings.as_ref();
        v.check(
            settings.is_none_or(|settings| !settings.channels().is_empty()),
            "channels",
            "Turn on at least one channel.",
        );
        v.finish()
    }
}

/// A web page to read, such as a job posting.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct ReadLink {
    pub url: String,
}

/// Text read from a PDF or a web page. Nothing is stored.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct DocumentText {
    pub text: String,
}

impl DocumentText {
    /// Characters kept. Longer documents are cut.
    pub const MAX: usize = 20_000;
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
pub struct CopyQuestion {
    /// The interview to copy into, or `None` for the library.
    #[serde(default)]
    pub interview_id: Option<Uuid>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct QuestionCategory {
    pub id: Uuid,
    pub name: String,
    pub questions: i64,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn choice(correct: usize) -> QuestionInput {
        let options =
            (0..3).map(|i| ChoiceOption { label: format!("o{i}"), is_correct: i < correct }).collect();
        QuestionInput { kind: QuestionKind::SingleChoice, text: "Pick".into(), options, ..Default::default() }
    }

    #[test]
    fn a_question_survives_the_trip_through_json_text() {
        let id = Uuid::from_u128(7);
        let question = Question {
            interview_id: None,
            interview_title: None,
            category: None,
            created_at: DateTime::UNIX_EPOCH,
            content: QuestionInput { id: Some(id), ..choice(1) },
        };
        let text = serde_json::to_string(&question).unwrap();
        assert_eq!(text.matches("\"id\"").count(), 1);
        assert_eq!(serde_json::from_str::<Question>(&text).unwrap().id(), id);
    }

    #[test]
    fn choice_questions_need_sane_options() {
        assert!(choice(1).validate().is_ok());
        assert!(choice(2).validate().is_err());
        assert!(QuestionInput { options: vec![], ..choice(1) }.validate().is_err());
    }

    #[test]
    fn errors_point_at_the_question() {
        let mut interview = InterviewInput::blank(Uuid::nil());
        interview.title = "T".into();
        interview.questions =
            vec![QuestionInput { text: "ok".into(), ..Default::default() }, QuestionInput::default()];
        let errors = interview.validate().unwrap_err();
        assert_eq!(errors.keys().collect::<Vec<_>>(), ["questions[1].text"]);
    }

    #[test]
    fn at_least_one_channel_is_required() {
        let mut interview = InterviewInput::blank(Uuid::nil());
        interview.title = "T".into();
        interview.settings.chat_enabled = false;
        interview.settings.voice_enabled = false;
        assert!(interview.validate().unwrap_err().contains_key("channels"));
    }
}
