use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use evalora_database::QuestionFilter;
use evalora_domain::api::{CopyQuestion, NameRequest, Page, Question, QuestionCategory, QuestionInput};
use evalora_domain::rbac::Permission;
use evalora_domain::{Difficulty, QuestionKind};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::extract::{Actor, Body};
use crate::openapi::{Endpoint, delete, get, post, put};
use crate::policy::{On, scope};
use crate::state::AppState;

pub fn endpoints() -> Vec<Endpoint> {
    vec![
        get("/orgs/{org}/questions", "Search questions in interviews and the library", list)
            .query::<ListQuery>()
            .returns::<Page<Question>>(),
        post("/orgs/{org}/questions", "Add a question to the library", create)
            .body::<QuestionInput>()
            .returns::<Question>(),
        put("/questions/{id}", "Update a question", update).body::<QuestionInput>().returns::<Question>(),
        delete("/questions/{id}", "Delete a question. Past answers are kept", remove),
        post("/questions/{id}/copy", "Copy a question to the library or an interview", copy)
            .body::<CopyQuestion>()
            .returns::<Question>(),
        get("/orgs/{org}/question-categories", "List categories", categories)
            .returns::<Vec<QuestionCategory>>(),
        post("/orgs/{org}/question-categories", "Create a category", create_category)
            .body::<NameRequest>()
            .returns::<QuestionCategory>(),
        delete(
            "/orgs/{org}/question-categories/{id}",
            "Delete a category. Its questions stay",
            delete_category,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
struct ListQuery {
    #[serde(default)]
    search: String,
    #[serde(default)]
    kind: Option<QuestionKind>,
    #[serde(default)]
    difficulty: Option<Difficulty>,
    #[serde(default)]
    category_id: Option<Uuid>,
    #[serde(default)]
    interview_id: Option<Uuid>,
    /// Only reusable questions that belong to no interview.
    #[serde(default)]
    library: bool,
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    offset: Option<i64>,
}

async fn list(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
    Query(query): Query<ListQuery>,
) -> ApiResult<Json<Page<Question>>> {
    let role = state.member(&actor, org).await?;
    let filter = QuestionFilter {
        search: query.search,
        kind: query.kind,
        difficulty: query.difficulty,
        category_id: query.category_id,
        interview_id: query.interview_id,
        library_only: query.library,
        limit: query.limit.unwrap_or(20).clamp(1, 100),
        offset: query.offset.unwrap_or(0).max(0),
    };
    let scope = scope(&actor, org, Permission::ViewInterviews);
    Ok(Json(state.db().questions(scope, role.can(Permission::ViewInterviews), &filter).await?))
}

async fn create(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
    Body(input): Body<QuestionInput>,
) -> ApiResult<Json<Question>> {
    state.require(&actor, On::Organization(org), Permission::ManageInterviews).await?;
    input.validate()?;
    let id = state.db().create_question(org, None, &input).await?;
    Ok(Json(state.db().question(id).await?))
}

async fn update(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Body(input): Body<QuestionInput>,
) -> ApiResult<Json<Question>> {
    let access = state.require(&actor, On::Question(id), Permission::ManageInterviews).await?;
    input.validate()?;
    state.db().update_question(id, access.organization_id, &input).await?;
    Ok(Json(state.db().question(id).await?))
}

async fn remove(State(state): State<AppState>, actor: Actor, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    state.require(&actor, On::Question(id), Permission::ManageInterviews).await?;
    state.db().delete_question(id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn copy(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Body(input): Body<CopyQuestion>,
) -> ApiResult<Json<Question>> {
    let source = state.require(&actor, On::Question(id), Permission::ViewInterviews).await?;
    let target = match input.interview_id {
        Some(interview) => On::Interview(interview),
        None => On::Organization(source.organization_id),
    };
    let target = state.require(&actor, target, Permission::ManageInterviews).await?;
    if target.organization_id != source.organization_id {
        return Err(ApiError::NotFound);
    }
    let question = state.db().question(id).await?.content;
    let copied = state.db().create_question(target.organization_id, input.interview_id, &question).await?;
    Ok(Json(state.db().question(copied).await?))
}

async fn categories(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
) -> ApiResult<Json<Vec<QuestionCategory>>> {
    state.member(&actor, org).await?;
    Ok(Json(state.db().question_categories(org).await?))
}

async fn create_category(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
    Body(input): Body<NameRequest>,
) -> ApiResult<Json<QuestionCategory>> {
    state.require(&actor, On::Organization(org), Permission::ManageInterviews).await?;
    input.validate()?;
    Ok(Json(state.db().create_category(org, input.name.trim()).await?))
}

async fn delete_category(
    State(state): State<AppState>,
    actor: Actor,
    Path((org, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    state.require(&actor, On::Organization(org), Permission::ManageInterviews).await?;
    state.db().delete_category(org, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
