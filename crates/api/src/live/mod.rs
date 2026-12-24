//! Running a live interview session.

mod voice;

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError, Weak};

use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use evalora_database::{NewMessage, SessionRow, TurnWrite};
use evalora_domain::api::{
    ExecutionResult, Interview, LiveQuestion, LiveSession, Message, PublicInterview, QuestionInput, RunCode,
    TurnAction, TurnRequest,
};
use evalora_domain::flow::{FlowState, Move, Options};
use evalora_domain::{MessageSource, Phase, QuestionKind, SessionStatus, Speaker};
use evalora_interview_engine::{TranscriptLine, TurnContext, describe_answer, take_turn};
use evalora_security::hash_token;
use futures::channel::mpsc::UnboundedSender;
use tokio::sync::OwnedMutexGuard;
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::extract::token;
use crate::rate_limit::Bucket;
use crate::state::AppState;

pub use voice::voice;

const MAX_MESSAGE: usize = 20_000;
/// Recent messages sent to the model. The whole script is always in the prompt.
const HISTORY: usize = 40;

/// Serializes turns within a session, so a double click cannot ask two questions.
#[derive(Default)]
pub struct TurnLocks(Mutex<HashMap<Uuid, Weak<tokio::sync::Mutex<()>>>>);

impl TurnLocks {
    async fn lock(&self, session: Uuid) -> OwnedMutexGuard<()> {
        let lock = {
            let mut locks = self.0.lock().unwrap_or_else(PoisonError::into_inner);
            locks.retain(|_, lock| lock.strong_count() > 0);
            let existing = locks.get(&session).and_then(Weak::upgrade);
            existing.unwrap_or_else(|| {
                let lock = Arc::default();
                locks.insert(session, Arc::downgrade(&lock));
                lock
            })
        };
        lock.lock_owned().await
    }
}

/// A candidate holding a session token.
#[derive(Clone)]
pub struct Live {
    pub session: SessionRow,
    token_hash: Vec<u8>,
}

impl FromRequestParts<AppState> for Live {
    type Rejection = ApiError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let token_hash = hash_token(token(&parts.headers).ok_or(ApiError::Unauthorized)?);
        let session = state.db().session_by_token(&token_hash).await?.ok_or(ApiError::Unauthorized)?;
        Ok(Self { session, token_hash })
    }
}

/// A question without anything that would give away the answer.
pub fn live_question(question: &QuestionInput) -> LiveQuestion {
    LiveQuestion {
        id: question.id.unwrap_or_default(),
        kind: question.kind,
        section: question.section.clone(),
        text: question.text.clone(),
        description: question.description.clone(),
        options: question.options.iter().map(|option| option.label.clone()).collect(),
        starter_language: question.starter_language.clone(),
        starter_code: question.starter_code.clone(),
        sample_cases: question
            .test_cases
            .iter()
            .filter(|case| !case.is_hidden)
            .map(|case| (case.input.clone(), case.expected_output.clone()))
            .collect(),
        is_required: question.is_required,
    }
}

pub fn public_interview(interview: &Interview, organization: String) -> PublicInterview {
    let (content, settings) = (&interview.content, &interview.content.settings);
    PublicInterview {
        title: content.title.clone(),
        description: content.description.clone(),
        instructions: content.instructions.clone(),
        organization,
        ai_name: settings.ai_name.clone(),
        language: content.language.clone(),
        questions: i64::try_from(content.questions.len()).unwrap_or(i64::MAX),
        target_minutes: settings.target_minutes,
        channels: settings.channels(),
        invite_only: settings.invite_only,
        recording_enabled: settings.recording_enabled,
        integrity_enabled: settings.notes_events(),
        require_fullscreen: settings.require_fullscreen,
        anti_cheating_enabled: settings.anti_cheating_enabled,
        candidate_name: None,
        resumable: false,
    }
}

/// The stored position, kept inside the script in case it was shortened mid-session.
fn position(session: &SessionRow, questions: usize) -> FlowState {
    let flow = session.flow();
    FlowState { question_index: flow.question_index.min(questions.saturating_sub(1)), ..flow }
}

pub fn transcript(messages: &[Message], questions: &[QuestionInput]) -> Vec<TranscriptLine> {
    messages
        .iter()
        .map(|message| TranscriptLine {
            speaker: message.speaker,
            text: message.content.clone(),
            question_index: message
                .question_id
                .and_then(|id| questions.iter().position(|question| question.id == Some(id))),
        })
        .collect()
}

impl AppState {
    pub(crate) async fn live_view(&self, live: &Live) -> ApiResult<LiveSession> {
        let session = self.db().session_by_token(&live.token_hash).await?.ok_or(ApiError::Unauthorized)?;
        let interview = self.db().interview(session.interview_id).await?;
        let models = self.models(session.organization_id).await?;
        let questions = &interview.content.questions;
        let state = position(&session, questions.len());
        let question = questions.get(state.question_index).filter(|_| state.phase == Phase::Asking);
        let answer = match question.and_then(|q| q.id) {
            Some(id) => self.db().answer(session.id, id).await?,
            None => None,
        };
        Ok(LiveSession {
            id: session.id,
            channel: session.channel,
            status: session.status,
            phase: state.phase,
            question_index: state.question_index,
            question_count: questions.len(),
            question: question.map(live_question),
            answer,
            messages: self.db().messages(session.id).await?,
            scripted: models.chat.is_none(),
            speech_to_text: models.speech_to_text.is_some(),
            text_to_speech: models.text_to_speech.is_some(),
            code_execution: self.services().code_runner.is_some(),
            interview: public_interview(&interview, session.organization),
        })
    }

    /// Runs one turn: stores what the candidate said, lets the interviewer
    /// respond, and stores the response with the new position.
    pub(crate) async fn turn(
        &self,
        live: &Live,
        request: &TurnRequest,
        source: MessageSource,
        sink: Option<&UnboundedSender<String>>,
    ) -> ApiResult<()> {
        self.limit(Bucket::Expensive, &live.session.id.to_string())?;
        let content = request.content.trim();
        if content.chars().count() > MAX_MESSAGE {
            return Err(ApiError::field("content", format!("Use {MAX_MESSAGE} characters or fewer.")));
        }
        let _turn = self.0.turns.lock(live.session.id).await;
        // Read again under the lock: another turn may have just finished.
        let session = self.db().session_by_token(&live.token_hash).await?.ok_or(ApiError::Unauthorized)?;
        if session.status == SessionStatus::Completed {
            return Err(ApiError::Conflict("This interview has ended.".into()));
        }
        let interview = self.db().interview(session.interview_id).await?.content;
        let questions = &interview.questions;
        let state = position(&session, questions.len());
        let current = questions.get(state.question_index).filter(|_| state.phase == Phase::Asking);
        let current_id = current.and_then(|question| question.id);
        let submission = match (current, current_id) {
            (Some(question), Some(id)) => {
                let answer = self.db().answer(session.id, id).await?;
                answer.map(|answer| describe_answer(question, &answer)).filter(|text| !text.is_empty())
            }
            _ => None,
        };

        let budget = interview.settings.follow_up_depth.budget(interview.kind);
        let open = |options: Option<Options>| {
            options.ok_or_else(|| ApiError::Conflict("This interview has ended.".into()))
        };
        let options = match (&request.action, state.phase) {
            (TurnAction::Previous, _) => {
                Options::Only(state.back().ok_or_else(|| ApiError::bad("This is the first question."))?)
            }
            (TurnAction::Next, Phase::Asking) => Options::Only(state.advance(questions.len())),
            (TurnAction::Reply, Phase::Asking) if content.is_empty() && submission.is_none() => {
                return Err(ApiError::field("content", "Write an answer, or go to the next question."));
            }
            _ => open(state.options(Some(content), questions.len(), budget))?,
        };

        if !content.is_empty() {
            let message = NewMessage {
                speaker: Speaker::Candidate,
                source,
                content,
                question_id: current_id,
                is_follow_up: false,
            };
            self.db().add_candidate_message(session.id, message).await?;
        }
        let messages = self.db().messages(session.id).await?;
        let recent = &messages[messages.len().saturating_sub(HISTORY)..];
        let models = self.models(session.organization_id).await?;
        let context = TurnContext {
            interview: &interview,
            organization: &session.organization,
            candidate_name: &session.participant_name,
            state,
            options,
            history: &transcript(recent, questions),
            submission,
            elapsed_minutes: (chrono::Utc::now() - session.started_at).num_minutes(),
        };
        let result = take_turn(models.chat.as_deref(), &context, sink).await;

        let next = state.after(result.made);
        let asked = questions.get(next.question_index).filter(|_| next.phase == Phase::Asking);
        let message = NewMessage {
            speaker: Speaker::Interviewer,
            source,
            content: &result.text,
            question_id: asked.and_then(|question| question.id),
            is_follow_up: result.made == Move::FollowUp,
        };
        let after = messages.last().map(|message| message.id);
        let write = TurnWrite { session_id: session.id, after, message, state: next };
        if self.db().commit_turn(write).await?.is_none() {
            return Err(ApiError::Conflict(
                "This interview continued in another window. Reload the page.".into(),
            ));
        }
        if next.phase == Phase::Completed {
            self.announce_completion(&session).await;
        }
        Ok(())
    }

    /// Ends the interview early at the candidate's request.
    pub(crate) async fn finish(&self, live: &Live) -> ApiResult<()> {
        let _turn = self.0.turns.lock(live.session.id).await;
        if self.db().complete_session(live.session.id).await? {
            self.announce_completion(&live.session).await;
        }
        Ok(())
    }

    /// Tells the team. The interview is already saved, so problems are only logged.
    async fn announce_completion(&self, session: &SessionRow) {
        if session.is_preview {
            return;
        }
        let path = format!("/sessions/{}", session.id);
        let result = async {
            let Some((email, title)) = self.db().completion_contact(session.id).await? else { return Ok(()) };
            let headline = format!("{} finished {title}", session.participant_name);
            self.db().notify_reviewers(session.id, "session_completed", &headline, "", &path).await?;
            let mail = evalora_notify::templates::interview_completed(
                &session.participant_name,
                &title,
                &self.link(&path),
            );
            self.db().queue_mail(&crate::worker::mail(&email, mail)).await
        };
        if let Err(error) = result.await {
            tracing::error!(%error, session = %session.id, "could not announce a finished interview");
        }
    }

    /// Runs code in the sandbox. Test-case results are stored with the answer.
    pub(crate) async fn run_code(&self, live: &Live, request: &RunCode) -> ApiResult<ExecutionResult> {
        self.limit(Bucket::Expensive, &live.session.id.to_string())?;
        if request.code.len() > 50_000 {
            return Err(ApiError::field("code", "Use 50,000 characters or fewer."));
        }
        let runner = self.services().code_runner.as_ref();
        let runner = runner.ok_or(ApiError::Unavailable("Code execution is not set up on this server."))?;
        if let Some(stdin) = &request.stdin {
            let output = runner.run(&request.language, &request.code, stdin).await?;
            return Ok(ExecutionResult {
                stdout: output.stdout,
                stderr: output.stderr,
                exit_code: output.exit_code,
                cases: Vec::new(),
            });
        }
        let interview = self.db().interview(live.session.interview_id).await?.content;
        let state = position(&live.session, interview.questions.len());
        let question = interview.questions.get(state.question_index);
        let question = question.filter(|q| q.kind == QuestionKind::Coding && state.phase == Phase::Asking);
        let question =
            question.ok_or_else(|| ApiError::bad("The current question is not a coding question."))?;
        let result = if question.test_cases.is_empty() {
            let output = runner.run(&request.language, &request.code, "").await?;
            ExecutionResult {
                stdout: output.stdout,
                stderr: output.stderr,
                exit_code: output.exit_code,
                cases: Vec::new(),
            }
        } else {
            runner.run_cases(&request.language, &request.code, &question.test_cases).await?
        };
        if let Some(id) = question.id {
            self.db().save_execution(live.session.id, id, &request.code, &request.language, &result).await?;
        }
        Ok(result)
    }
}
