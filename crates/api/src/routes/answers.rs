use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use evalora_domain::api::{AnswerBankInput, DraftAnswer, Page, QuestionInput, SavedAnswer, SuggestedAnswer};
use evalora_interview_engine::{PracticeContext, suggest_answer};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::extract::{Actor, Body};
use crate::openapi::{Endpoint, delete, get, post, put};
use crate::rate_limit::Bucket;
use crate::state::AppState;

pub fn endpoints() -> Vec<Endpoint> {
    vec![
        get("/answer-bank", "Search your saved answers", list)
            .query::<ListQuery>()
            .returns::<Page<SavedAnswer>>(),
        post("/answer-bank", "Save an answer", create).body::<AnswerBankInput>().returns::<SavedAnswer>(),
        put("/answer-bank/{id}", "Update a saved answer", update)
            .body::<AnswerBankInput>()
            .returns::<SavedAnswer>(),
        delete("/answer-bank/{id}", "Delete a saved answer", remove),
        post("/answer-bank/generate", "Draft an answer with AI. Nothing is saved", generate)
            .body::<DraftAnswer>()
            .returns::<SuggestedAnswer>(),
    ]
}

#[derive(Deserialize, JsonSchema)]
struct ListQuery {
    #[serde(default)]
    search: String,
    #[serde(default)]
    category: Option<String>,
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    offset: Option<i64>,
}

async fn list(
    State(state): State<AppState>,
    actor: Actor,
    Query(query): Query<ListQuery>,
) -> ApiResult<Json<Page<SavedAnswer>>> {
    let category = query.category.as_deref().filter(|category| !category.is_empty());
    let (limit, offset) = (query.limit.unwrap_or(20).clamp(1, 100), query.offset.unwrap_or(0).max(0));
    Ok(Json(state.db().saved_answers(actor.user_id, &query.search, category, limit, offset).await?))
}

async fn create(
    State(state): State<AppState>,
    actor: Actor,
    Body(input): Body<AnswerBankInput>,
) -> ApiResult<Json<SavedAnswer>> {
    input.validate()?;
    Ok(Json(state.db().save_answer_bank(actor.user_id, None, &input).await?))
}

async fn update(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Body(input): Body<AnswerBankInput>,
) -> ApiResult<Json<SavedAnswer>> {
    input.validate()?;
    Ok(Json(state.db().save_answer_bank(actor.user_id, Some(id), &input).await?))
}

async fn remove(State(state): State<AppState>, actor: Actor, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    state.db().delete_saved_answer(actor.user_id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn generate(
    State(state): State<AppState>,
    actor: Actor,
    Body(input): Body<DraftAnswer>,
) -> ApiResult<Json<SuggestedAnswer>> {
    state.member(&actor, input.organization_id).await?;
    state.limit(Bucket::Expensive, &actor.user_id.to_string())?;
    let question = QuestionInput { text: input.question_text, ..Default::default() };
    question.validate().map_err(|_| ApiError::field("question_text", "Write the question first."))?;
    let models = state.models(input.organization_id).await?;
    let context =
        PracticeContext { job_title: "", company: "", job_description: "", resume: "", language: "en" };
    let instruction = if input.skills.is_empty() {
        String::new()
    } else {
        format!("Show these skills: {}", input.skills.join(", "))
    };
    Ok(Json(suggest_answer(models.chat()?, &context, &question, &instruction).await?))
}
