//! Enumerations stored as text in PostgreSQL and sent as strings in the API.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, thiserror::Error)]
#[error("unknown {kind}: {value:?}")]
pub struct UnknownVariant {
    pub kind: &'static str,
    pub value: String,
}

/// What every enumeration here offers, for code that works with any of them.
pub trait Variants: Copy + PartialEq + 'static {
    const VARIANTS: &'static [Self];
    fn text(self) -> &'static str;
    fn name(self) -> &'static str;
}

macro_rules! string_enum {
    ($(#[$meta:meta])* $name:ident { $($variant:ident = $text:literal, $label:literal;)+ }) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize, JsonSchema)]
        pub enum $name { $(#[serde(rename = $text)] $variant,)+ }

        impl $name {
            pub const ALL: &'static [Self] = &[$(Self::$variant,)+];

            /// The stored and transmitted form.
            pub const fn as_str(self) -> &'static str {
                match self { $(Self::$variant => $text,)+ }
            }

            /// The form shown to people.
            pub const fn label(self) -> &'static str {
                match self { $(Self::$variant => $label,)+ }
            }
        }

        impl Variants for $name {
            const VARIANTS: &'static [Self] = Self::ALL;
            fn text(self) -> &'static str {
                self.as_str()
            }
            fn name(self) -> &'static str {
                self.label()
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str(self.as_str())
            }
        }

        impl std::str::FromStr for $name {
            type Err = UnknownVariant;
            fn from_str(value: &str) -> Result<Self, Self::Err> {
                match value {
                    $($text => Ok(Self::$variant),)+
                    _ => Err(UnknownVariant { kind: stringify!($name), value: value.to_owned() }),
                }
            }
        }

        impl TryFrom<String> for $name {
            type Error = UnknownVariant;
            fn try_from(value: String) -> Result<Self, Self::Error> { value.parse() }
        }
    };
}

string_enum!(
    /// A person's role in an organization or a restricted project.
    Role {
        Owner = "owner", "Owner";
        Administrator = "administrator", "Administrator";
        Interviewer = "interviewer", "Interviewer";
        Reviewer = "reviewer", "Reviewer";
        Member = "member", "Member";
    }
);
string_enum!(Visibility {
    Organization = "organization", "Everyone in the organization";
    Restricted = "restricted", "Only people added to the project";
});
string_enum!(Theme { Dark = "dark", "Dark"; Light = "light", "Light"; });
string_enum!(InterviewKind {
    Technical = "technical", "Technical";
    Behavioral = "behavioral", "Behavioral";
    Hr = "hr", "HR";
    Managerial = "managerial", "Managerial";
    Research = "research", "Research";
    Custom = "custom", "Custom";
});
string_enum!(InterviewStatus {
    Draft = "draft", "Draft";
    Published = "published", "Published";
    Archived = "archived", "Archived";
});
string_enum!(QuestionKind {
    OpenEnded = "open_ended", "Open Ended";
    SingleChoice = "single_choice", "Single Choice";
    MultipleChoice = "multiple_choice", "Multiple Choice";
    Coding = "coding", "Coding";
    SystemDesign = "system_design", "System Design";
    Whiteboard = "whiteboard", "Whiteboard";
    Behavioral = "behavioral", "Behavioral";
    Scenario = "scenario", "Scenario";
});
string_enum!(Difficulty { Easy = "easy", "Easy"; Medium = "medium", "Medium"; Hard = "hard", "Hard"; });
string_enum!(Tone {
    Casual = "casual", "Casual";
    Professional = "professional", "Professional";
    Formal = "formal", "Formal";
    Friendly = "friendly", "Friendly";
});
string_enum!(FollowUpDepth {
    Light = "light", "Light (no follow-up)";
    Moderate = "moderate", "Moderate (1-2 follow-ups)";
    Deep = "deep", "Deep (3-5 follow-ups)";
});
string_enum!(Channel { Chat = "chat", "Chat"; Voice = "voice", "Voice"; Video = "video", "Video"; });
string_enum!(InvitationStatus {
    Invited = "invited", "Invited";
    NotStarted = "not_started", "Not started";
    InProgress = "in_progress", "In progress";
    Completed = "completed", "Completed";
    Reviewed = "reviewed", "Reviewed";
    Rejected = "rejected", "Rejected";
});
string_enum!(SessionStatus {
    InProgress = "in_progress", "In progress";
    Completed = "completed", "Completed";
    Abandoned = "abandoned", "Abandoned";
});
string_enum!(
    /// How far someone on an interview's list has come.
    Progress {
        NotStarted = "not_started", "Not started";
        InProgress = "in_progress", "In progress";
        Completed = "completed", "Completed";
        Abandoned = "abandoned", "Abandoned";
    }
);
string_enum!(Phase {
    Greeting = "greeting", "Greeting";
    Asking = "asking", "Asking";
    Closing = "closing", "Closing";
    Completed = "completed", "Completed";
});
string_enum!(Speaker { Interviewer = "interviewer", "Interviewer"; Candidate = "candidate", "Candidate"; });
string_enum!(MessageSource { Text = "text", "Text"; Voice = "voice", "Voice"; });
string_enum!(ReportStatus {
    Pending = "pending", "Queued";
    Running = "running", "Evaluating";
    Ready = "ready", "Ready";
    Failed = "failed", "Unavailable";
});
string_enum!(Recommendation {
    StrongYes = "strong_yes", "Strong yes";
    Yes = "yes", "Yes";
    Mixed = "mixed", "Mixed";
    No = "no", "No";
});
string_enum!(Decision { Advance = "advance", "Advance"; Hold = "hold", "Hold"; Reject = "reject", "Reject"; });
string_enum!(ScoreScope { Question = "question", "Question"; Criterion = "criterion", "Criterion"; });
string_enum!(RecordingKind { Audio = "audio", "Audio"; Video = "video", "Camera"; Screen = "screen", "Screen"; });
string_enum!(ProviderKind {
    OpenAi = "openai", "OpenAI";
    Gemini = "gemini", "Google Gemini";
    Claude = "claude", "Anthropic Claude";
    OpenRouter = "openrouter", "OpenRouter";
    HuggingFace = "huggingface", "Hugging Face";
    Ollama = "ollama", "Ollama";
    OpenAiCompatible = "openai_compatible", "OpenAI-compatible";
});
string_enum!(
    /// Integrity signals. They describe what the app saw, not intent.
    IntegrityEvent {
        PageHidden = "page_hidden", "Switched tab or minimized";
        FocusLost = "focus_lost", "Window lost focus";
        Paste = "paste", "Pasted text";
        PasteBlocked = "paste_blocked", "Pasting from outside was blocked";
        MultipleScreens = "multiple_screens", "More than one screen connected";
        FullscreenExit = "fullscreen_exit", "Left full screen";
        CameraOff = "camera_off", "Camera unavailable";
        MicrophoneOff = "microphone_off", "Microphone unavailable";
        ScreenShareOff = "screen_share_off", "Screen sharing stopped";
        Reconnected = "reconnected", "Reconnected";
    }
);

impl QuestionKind {
    pub const fn is_choice(self) -> bool {
        matches!(self, Self::SingleChoice | Self::MultipleChoice)
    }

    /// Whether the candidate gets a drawing canvas.
    pub const fn uses_whiteboard(self) -> bool {
        matches!(self, Self::Whiteboard | Self::SystemDesign)
    }
}

impl FollowUpDepth {
    /// How many follow-ups may be asked on one scripted question.
    pub const fn budget(self, interview: InterviewKind) -> usize {
        let base = match self {
            Self::Light => return 0,
            Self::Moderate => 2,
            Self::Deep => 5,
        };
        // Research interviews exist to explore, so they get more room.
        if matches!(interview, InterviewKind::Research) { base * 2 } else { base }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_forms_round_trip() {
        for kind in QuestionKind::ALL {
            assert_eq!(kind.as_str().parse::<QuestionKind>().ok(), Some(*kind));
            assert_eq!(serde_json::to_value(kind).ok(), Some(serde_json::json!(kind.as_str())));
        }
        assert!("nope".parse::<Role>().is_err());
    }

    #[test]
    fn follow_up_budget_doubles_for_research() {
        assert_eq!(FollowUpDepth::Light.budget(InterviewKind::Research), 0);
        assert_eq!(FollowUpDepth::Moderate.budget(InterviewKind::Technical), 2);
        assert_eq!(FollowUpDepth::Moderate.budget(InterviewKind::Research), 4);
    }
}
