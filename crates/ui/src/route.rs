// The router's generated code has a fallback that the catch-all route never reaches.
#![allow(unreachable_code)]

use dioxus::prelude::*;
use uuid::Uuid;

use crate::pages::{
    AnswerBank, CandidatePage, Dashboard, ForgotPassword, InterviewPage, Interviews, InvitedStart, Join,
    LiveRoom, Login, NewInterview, NotFound, PracticeRoom, Practices, Profile, Projects, PublicStart,
    Questions, Register, ResetPassword, SessionPage, Sessions, Settings, Support, VerifyEmail,
};
use crate::shell::Shell;

#[derive(Clone, PartialEq, Debug, Routable)]
#[rustfmt::skip]
pub enum Route {
    #[layout(Shell)]
        #[redirect("/", || Route::Dashboard {})]
        #[route("/dashboard")]
        Dashboard {},
        #[route("/interviews")]
        Interviews {},
        #[route("/interviews/new")]
        NewInterview {},
        #[route("/interviews/:id?:tab")]
        InterviewPage { id: Uuid, tab: String },
        #[route("/sessions?:tab")]
        Sessions { tab: String },
        #[route("/sessions/:id")]
        SessionPage { id: Uuid },
        #[route("/candidates/:id")]
        CandidatePage { id: Uuid },
        #[route("/practices")]
        Practices {},
        #[route("/questions")]
        Questions {},
        #[route("/answers")]
        AnswerBank {},
        #[route("/projects")]
        Projects {},
        #[route("/settings?:tab")]
        Settings { tab: String },
        #[route("/support")]
        Support {},
        #[route("/profile")]
        Profile {},
        #[route("/join?:token")]
        Join { token: String },
        #[route("/practices/:id")]
        PracticeRoom { id: Uuid },
    #[end_layout]
    #[route("/login?:error")]
    Login { error: String },
    #[route("/register")]
    Register {},
    #[route("/forgot-password")]
    ForgotPassword {},
    #[route("/reset-password?:token")]
    ResetPassword { token: String },
    #[route("/verify-email?:token")]
    VerifyEmail { token: String },
    // Candidates reach these without an account.
    #[route("/i/:slug")]
    PublicStart { slug: String },
    #[route("/invite/:token")]
    InvitedStart { token: String },
    /// The interview in progress. Its token is kept by the browser tab.
    #[route("/live")]
    LiveRoom {},
    #[route("/:..path")]
    NotFound { path: Vec<String> },
}

impl Route {
    pub fn sessions() -> Self {
        Self::Sessions { tab: String::new() }
    }

    pub fn candidates() -> Self {
        Self::Sessions { tab: "candidates".into() }
    }

    pub fn interview(id: Uuid, tab: &str) -> Self {
        Self::InterviewPage { id, tab: tab.into() }
    }

    pub fn settings(tab: &str) -> Self {
        Self::Settings { tab: tab.into() }
    }

    pub fn login() -> Self {
        Self::Login { error: String::new() }
    }

    /// Rooms use the whole window, without navigation around them.
    pub fn is_room(&self) -> bool {
        matches!(self, Self::PracticeRoom { .. })
    }

    /// The name in the header, and the section that is highlighted in the sidebar.
    pub fn section(&self) -> &'static str {
        match self {
            Self::Dashboard {} => "Dashboard",
            Self::NewInterview {} => "New Interview",
            Self::Interviews {} | Self::InterviewPage { .. } => "Interviews",
            Self::Sessions { .. } | Self::SessionPage { .. } | Self::CandidatePage { .. } => "Sessions",
            Self::Practices {} | Self::PracticeRoom { .. } => "Practices",
            Self::Questions {} => "Questions",
            Self::AnswerBank {} => "Answer Bank",
            Self::Projects {} => "Projects",
            Self::Settings { .. } => "Project Settings",
            Self::Support {} => "Support",
            Self::Profile {} => "Profile Settings",
            _ => "",
        }
    }
}
