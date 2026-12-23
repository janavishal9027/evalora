use axum::Json;
use axum::extract::{DefaultBodyLimit, Multipart, Path, Query, State};
use axum::http::StatusCode;
use axum::response::Response;
use evalora_domain::InvitationStatus;
use evalora_domain::api::{Candidate, CandidateInput, ImportResult, Page, ParsedResume, SkippedRow};
use evalora_domain::rbac::Permission;
use evalora_intake::{find_contact_details, pdf_text, read_candidates};
use evalora_interview_engine::parse_resume as read_resume;
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use super::{blocking, download, uploaded_file};
use crate::error::ApiResult;
use crate::extract::{Actor, Body};
use crate::openapi::{Endpoint, delete, get, post, put};
use crate::policy::{On, scope};
use crate::rate_limit::Bucket;
use crate::state::AppState;

const UPLOAD_LIMIT: usize = 10 * 1024 * 1024;
/// Resume text sent to a model and stored for search. Longer resumes are cut.
const RESUME_CHARS: usize = 40_000;

pub fn endpoints() -> Vec<Endpoint> {
    let large =
        |router: axum::routing::MethodRouter<AppState>| router.layer(DefaultBodyLimit::max(UPLOAD_LIMIT));
    vec![
        get("/orgs/{org}/candidates", "List candidates with their invitations", list)
            .query::<ListQuery>()
            .returns::<Page<Candidate>>(),
        post("/orgs/{org}/candidates", "Add a candidate", create)
            .body::<CandidateInput>()
            .returns::<Candidate>(),
        post("/orgs/{org}/candidates/import", "Import candidates from CSV or XLSX", import)
            .upload("multipart/form-data")
            .returns::<ImportResult>()
            .with(large),
        post(
            "/orgs/{org}/candidates/parse-resume",
            "Read fields from a PDF resume. Nothing is saved",
            parse_resume,
        )
        .upload("multipart/form-data")
        .returns::<ParsedResume>()
        .with(large),
        get("/candidates/{id}", "Read a candidate", read).returns::<Candidate>(),
        put("/candidates/{id}", "Update a candidate", update).body::<CandidateInput>().returns::<Candidate>(),
        delete("/candidates/{id}", "Delete a candidate and their resume", remove),
        get("/candidates/{id}/resume", "Download the resume", resume),
        post("/candidates/{id}/resume", "Upload a PDF resume", upload_resume)
            .upload("multipart/form-data")
            .returns::<Candidate>()
            .with(large),
    ]
}

#[derive(Deserialize, JsonSchema)]
struct ListQuery {
    #[serde(default)]
    search: String,
    /// Only candidates with an invitation in this state.
    #[serde(default)]
    status: Option<InvitationStatus>,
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
) -> ApiResult<Json<Page<Candidate>>> {
    state.require(&actor, On::Organization(org), Permission::ViewCandidates).await?;
    let scope = scope(&actor, org, Permission::ViewCandidates);
    let (limit, offset) = (query.limit.unwrap_or(20).clamp(1, 100), query.offset.unwrap_or(0).max(0));
    Ok(Json(state.db().candidates(scope, &query.search, query.status, limit, offset).await?))
}

async fn find(state: &AppState, actor: &Actor, org: Uuid, id: Uuid) -> ApiResult<Json<Candidate>> {
    let scope = scope(actor, org, Permission::ViewCandidates);
    let invitations = state.open_invitations(state.db().candidate_invitations(id, scope).await?)?;
    Ok(Json(Candidate { invitations, ..state.db().candidate(id).await? }))
}

async fn create(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
    Body(input): Body<CandidateInput>,
) -> ApiResult<Json<Candidate>> {
    state.require(&actor, On::Organization(org), Permission::ManageCandidates).await?;
    input.validate()?;
    let id = state.db().create_candidate(org, &input).await?;
    find(&state, &actor, org, id).await
}

async fn import(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
    mut form: Multipart,
) -> ApiResult<Json<ImportResult>> {
    state.require(&actor, On::Organization(org), Permission::ManageCandidates).await?;
    let (name, bytes) = uploaded_file(&mut form).await?;
    let rows = blocking(move || read_candidates(&name, &bytes)).await??;
    let mut skipped = Vec::new();
    let mut valid = Vec::new();
    for row in rows {
        match row.candidate.validate() {
            Ok(()) => valid.push((row.row, row.candidate)),
            Err(errors) => {
                let reason = errors.into_iter().map(|(field, message)| format!("{field}: {message}"));
                skipped.push(SkippedRow { row: row.row, reason: reason.collect::<Vec<_>>().join(" ") });
            }
        }
    }
    let (created, duplicates) = state.db().import_candidates(org, &valid).await?;
    skipped.extend(duplicates);
    skipped.sort_by_key(|row| row.row);
    state.audit(&actor, Some(org), "candidates.imported", ("organization", Some(org))).await;
    Ok(Json(ImportResult { created, skipped }))
}

async fn parse_resume(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
    mut form: Multipart,
) -> ApiResult<Json<ParsedResume>> {
    // Nothing is stored, and people also read their own resume to practise with it.
    state.member(&actor, org).await?;
    state.limit(Bucket::Expensive, &actor.user_id.to_string())?;
    let (_, bytes) = uploaded_file(&mut form).await?;
    let text = resume_text(bytes).await?;
    let models = state.models(org).await?;
    if let Ok(model) = models.chat() {
        match read_resume(model, &text).await {
            Ok(candidate) => return Ok(Json(ParsedResume { candidate, text, used_ai: true })),
            Err(error) => {
                tracing::warn!(%error, "could not read the resume with AI, using contact details only")
            }
        }
    }
    Ok(Json(ParsedResume { candidate: find_contact_details(&text), text, used_ai: false }))
}

async fn resume_text(bytes: axum::body::Bytes) -> ApiResult<String> {
    let text = blocking(move || pdf_text(&bytes)).await??;
    // PostgreSQL text cannot hold NUL, which some PDFs contain.
    Ok(text.chars().filter(|c| *c != '\0').take(RESUME_CHARS).collect())
}

async fn read(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Candidate>> {
    let access = state.require(&actor, On::Candidate(id), Permission::ViewCandidates).await?;
    find(&state, &actor, access.organization_id, id).await
}

async fn update(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Body(input): Body<CandidateInput>,
) -> ApiResult<Json<Candidate>> {
    let access = state.require(&actor, On::Candidate(id), Permission::ManageCandidates).await?;
    input.validate()?;
    state.db().update_candidate(id, &input).await?;
    find(&state, &actor, access.organization_id, id).await
}

async fn remove(State(state): State<AppState>, actor: Actor, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let access = state.require(&actor, On::Candidate(id), Permission::ManageCandidates).await?;
    let resume = state.db().delete_candidate(id).await?;
    state.services().storage.delete_all(resume.into_iter().collect()).await;
    state.audit(&actor, Some(access.organization_id), "candidate.deleted", ("candidate", Some(id))).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn resume(State(state): State<AppState>, actor: Actor, Path(id): Path<Uuid>) -> ApiResult<Response> {
    let access = state.require(&actor, On::Candidate(id), Permission::ViewCandidates).await?;
    let key = state.db().resume_key(id).await?;
    state.audit(&actor, Some(access.organization_id), "resume.downloaded", ("candidate", Some(id))).await;
    download(&state, &key, "application/pdf", "resume.pdf").await
}

async fn upload_resume(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
    mut form: Multipart,
) -> ApiResult<Json<Candidate>> {
    let access = state.require(&actor, On::Candidate(id), Permission::ManageCandidates).await?;
    let (_, bytes) = uploaded_file(&mut form).await?;
    // Reading the text first also proves the file really is a PDF.
    let text = resume_text(bytes.clone()).await?;
    let key = state.services().storage.put("resumes", bytes).await?;
    let old = state.db().set_resume(id, &key, &text).await?;
    state.services().storage.delete_all(old.into_iter().collect()).await;
    find(&state, &actor, access.organization_id, id).await
}
