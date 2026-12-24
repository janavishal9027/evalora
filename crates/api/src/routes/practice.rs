use axum::Json;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::StatusCode;
use axum::http::header::CONTENT_TYPE;
use axum::response::{IntoResponse, Response};
use evalora_database::PracticeRow;
use evalora_domain::api::{
    InterviewInput, Page, PracticeAttempt, PracticeDetail, PracticeSummary, QuestionInput, StartPractice,
    SubmitAttempt, SuggestAnswer, SuggestedAnswer, Transcript,
};
use evalora_domain::rbac::Permission;
use evalora_interview_engine::{PracticeContext, coach, suggest_answer};
use evalora_voice_engine::Audio;
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::extract::{Actor, Body};
use crate::live::live_question;
use crate::openapi::{Endpoint, delete, get, post};
use crate::policy::On;
use crate::rate_limit::Bucket;
use crate::state::AppState;

pub fn endpoints() -> Vec<Endpoint> {
    vec![
        get("/practice-sessions", "Your practice history", list)
            .query::<ListQuery>()
            .returns::<Page<PracticeSummary>>(),
        post("/practice-sessions", "Start practising an interview", start)
            .body::<StartPractice>()
            .returns::<PracticeDetail>(),
        get("/practice-sessions/{id}", "Read a practice session with its attempts", read)
            .returns::<PracticeDetail>(),
        delete("/practice-sessions/{id}", "Delete a practice session", remove),
        post("/practice-sessions/{id}/attempts", "Answer a question and get coaching", attempt)
            .body::<SubmitAttempt>()
            .returns::<PracticeAttempt>(),
        post("/practice-sessions/{id}/suggest", "Write a sample answer from your background", suggest)
            .body::<SuggestAnswer>()
            .returns::<SuggestedAnswer>(),
        post("/practice-sessions/{id}/complete", "Finish a practice session", complete),
        post("/orgs/{org}/speech/transcribe", "Turn recorded speech into text", transcribe)
            .query::<SpeechQuery>()
            .upload("audio/webm")
            .returns::<Transcript>()
            .with(|router| router.layer(DefaultBodyLimit::max(25 * 1024 * 1024))),
        post("/orgs/{org}/speech/synthesize", "Turn text into speech. Returns audio", synthesize)
            .body::<SpeechText>(),
    ]
}

#[derive(Deserialize, JsonSchema)]
struct ListQuery {
    #[serde(default)]
    interview_id: Option<Uuid>,
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    offset: Option<i64>,
}

async fn list(
    State(state): State<AppState>,
    actor: Actor,
    Query(query): Query<ListQuery>,
) -> ApiResult<Json<Page<PracticeSummary>>> {
    let (limit, offset) = (query.limit.unwrap_or(20).clamp(1, 100), query.offset.unwrap_or(0).max(0));
    Ok(Json(state.db().practice_sessions(actor.user_id, query.interview_id, limit, offset).await?))
}

async fn detail(state: &AppState, actor: &Actor, id: Uuid) -> ApiResult<Json<PracticeDetail>> {
    let row = state.db().practice_row(actor.user_id, id).await?;
    let interview = state.db().interview(row.interview_id).await?.content;
    let models = state.models(row.organization_id).await?;
    Ok(Json(PracticeDetail {
        summary: state.db().practice_summary(actor.user_id, id).await?,
        organization_id: row.organization_id,
        language: interview.language,
        company: row.company,
        job_description: row.job_description,
        resume_text: row.resume_text,
        questions: interview.questions.iter().map(live_question).collect(),
        attempts: state.db().practice_attempts(id).await?,
        coaching_available: models.chat.is_some(),
        speech_to_text: models.speech_to_text.is_some(),
        text_to_speech: models.text_to_speech.is_some(),
    }))
}

async fn start(
    State(state): State<AppState>,
    actor: Actor,
    Body(input): Body<StartPractice>,
) -> ApiResult<Json<PracticeDetail>> {
    state.require(&actor, On::Interview(input.interview_id), Permission::ViewInterviews).await?;
    input.validate()?;
    if state.db().interview(input.interview_id).await?.content.questions.is_empty() {
        return Err(ApiError::field("interview_id", "This interview has no questions yet."));
    }
    let id = state.db().start_practice(actor.user_id, &input).await?;
    detail(&state, &actor, id).await
}

async fn read(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<PracticeDetail>> {
    detail(&state, &actor, id).await
}

async fn remove(State(state): State<AppState>, actor: Actor, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    state.db().delete_practice(actor.user_id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn complete(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    state.db().complete_practice(actor.user_id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Loads a practice session and one of its questions. Access is checked again,
/// because it may have been withdrawn since the session started.
async fn load(
    state: &AppState,
    actor: &Actor,
    id: Uuid,
    question: Uuid,
) -> ApiResult<(PracticeRow, InterviewInput, QuestionInput)> {
    let row = state.db().practice_row(actor.user_id, id).await?;
    state.require(actor, On::Interview(row.interview_id), Permission::ViewInterviews).await?;
    let interview = state.db().interview(row.interview_id).await?.content;
    let question = interview.questions.iter().find(|q| q.id == Some(question)).cloned();
    Ok((row, interview, question.ok_or(ApiError::NotFound)?))
}

fn context<'a>(row: &'a PracticeRow, interview: &'a InterviewInput) -> PracticeContext<'a> {
    let own = &row.job_description;
    PracticeContext {
        job_title: &interview.job_title,
        company: &row.company,
        job_description: if own.is_empty() { &interview.job_description } else { own },
        resume: &row.resume_text,
        language: &interview.language,
    }
}

async fn attempt(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Body(input): Body<SubmitAttempt>,
) -> ApiResult<Json<PracticeAttempt>> {
    input.validate()?;
    state.limit(Bucket::Expensive, &actor.user_id.to_string())?;
    let (row, interview, question) = load(&state, &actor, id, input.question_id).await?;
    let models = state.models(row.organization_id).await?;
    // Without a provider the attempt is still kept, just without a score.
    let feedback = match models.chat() {
        Ok(model) => {
            let mut earlier = state.db().practice_attempts(id).await?;
            earlier.retain(|attempt| attempt.question_id == input.question_id);
            Some(coach(model, &context(&row, &interview), &question, &input.answer, &earlier).await?)
        }
        Err(_) => None,
    };
    let answer = input.answer.trim();
    Ok(Json(state.db().add_attempt(id, input.question_id, answer, feedback.as_ref()).await?))
}

async fn suggest(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Body(input): Body<SuggestAnswer>,
) -> ApiResult<Json<SuggestedAnswer>> {
    state.limit(Bucket::Expensive, &actor.user_id.to_string())?;
    if input.instruction.chars().count() > 500 {
        return Err(ApiError::field("instruction", "Use 500 characters or fewer."));
    }
    let (row, interview, question) = load(&state, &actor, id, input.question_id).await?;
    let models = state.models(row.organization_id).await?;
    let answer =
        suggest_answer(models.chat()?, &context(&row, &interview), &question, &input.instruction).await?;
    Ok(Json(answer))
}

#[derive(Deserialize, JsonSchema)]
struct SpeechQuery {
    /// ISO 639-1 code. The default is `en`.
    #[serde(default)]
    language: Option<String>,
}

async fn transcribe(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
    Query(query): Query<SpeechQuery>,
    headers: axum::http::HeaderMap,
    bytes: Bytes,
) -> ApiResult<Json<Transcript>> {
    state.member(&actor, org).await?;
    state.limit(Bucket::Expensive, &actor.user_id.to_string())?;
    let content_type = headers.get(CONTENT_TYPE).and_then(|value| value.to_str().ok()).unwrap_or_default();
    if !content_type.starts_with("audio/") || bytes.is_empty() {
        return Err(ApiError::bad("Send recorded audio."));
    }
    let models = state.models(org).await?;
    let provider = models.speech_to_text.ok_or(ApiError::Unavailable("No speech provider is configured."))?;
    let audio = Audio { bytes, content_type: content_type.to_owned() };
    let language = query.language.unwrap_or_else(|| "en".into());
    let text = provider.transcribe(audio, language.split('-').next().unwrap_or("en")).await?;
    Ok(Json(Transcript { text }))
}

#[derive(Deserialize, JsonSchema)]
struct SpeechText {
    text: String,
}

async fn synthesize(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
    Body(input): Body<SpeechText>,
) -> ApiResult<Response> {
    state.member(&actor, org).await?;
    state.limit(Bucket::Expensive, &actor.user_id.to_string())?;
    let text = input.text.trim();
    if text.is_empty() || text.chars().count() > 4_000 {
        return Err(ApiError::field("text", "Use 1 to 4000 characters."));
    }
    let models = state.models(org).await?;
    let provider = models.text_to_speech.ok_or(ApiError::Unavailable("No speech provider is configured."))?;
    let audio = provider.synthesize(text).await?;
    Ok(([(CONTENT_TYPE, audio.content_type)], audio.bytes).into_response())
}
