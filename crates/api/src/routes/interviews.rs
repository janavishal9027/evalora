use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{Duration, Utc};
use evalora_database::{InterviewFilter, InvitationRow, NewInvitation, NewSession, Sort};
use evalora_domain::api::{
    CandidateInvitation, GenerateRequest, Interview, InterviewInput, InterviewSummary, InviteCandidates,
    Page, SessionAccess, StartSession, StatusRequest,
};
use evalora_domain::rbac::Permission;
use evalora_domain::{InterviewKind, InterviewStatus};
use evalora_interview_engine::generate_interview;
use evalora_security::{hash_token, new_token};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::extract::{Actor, Body};
use crate::openapi::{Endpoint, delete, get, post, put};
use crate::policy::{On, scope};
use crate::rate_limit::Bucket;
use crate::state::AppState;
use crate::worker::mail;

pub fn endpoints() -> Vec<Endpoint> {
    vec![
        get("/orgs/{org}/interviews", "List interviews", list)
            .query::<ListQuery>()
            .returns::<Page<InterviewSummary>>(),
        post("/orgs/{org}/interviews", "Create an interview with its questions", create)
            .body::<InterviewInput>()
            .returns::<Interview>(),
        post(
            "/orgs/{org}/interviews/generate",
            "Draft an interview from a brief. Nothing is saved",
            generate,
        )
        .body::<GenerateRequest>()
        .returns::<InterviewInput>(),
        get("/interviews/{id}", "Read an interview", read).returns::<Interview>(),
        put("/interviews/{id}", "Replace an interview's content", update)
            .body::<InterviewInput>()
            .returns::<Interview>(),
        delete("/interviews/{id}", "Delete an interview with its sessions and recordings", remove),
        put("/interviews/{id}/status", "Publish, unpublish or archive", set_status)
            .body::<StatusRequest>()
            .returns::<Interview>(),
        post("/interviews/{id}/duplicate", "Copy an interview as a new draft", duplicate)
            .returns::<Interview>(),
        post(
            "/interviews/{id}/preview",
            "Try an interview as a candidate. Previews are not counted",
            preview,
        )
        .body::<StartSession>()
        .returns::<SessionAccess>(),
        get("/interviews/{id}/invitations", "List candidate invitations", invitations)
            .returns::<Vec<CandidateInvitation>>(),
        post("/interviews/{id}/invitations", "Invite candidates", invite)
            .body::<InviteCandidates>()
            .returns::<Vec<CandidateInvitation>>(),
        post("/invitations/{id}/resend", "Extend an invitation by 7 days and email it again", resend)
            .returns::<CandidateInvitation>(),
        delete("/invitations/{id}", "Withdraw an invitation", revoke),
    ]
}

#[derive(Deserialize, JsonSchema)]
struct ListQuery {
    #[serde(default)]
    search: String,
    #[serde(default)]
    project_id: Option<Uuid>,
    #[serde(default)]
    status: Option<InterviewStatus>,
    #[serde(default)]
    kind: Option<InterviewKind>,
    /// `newest` (default), `oldest` or `title`.
    #[serde(default)]
    sort: String,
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
) -> ApiResult<Json<Page<InterviewSummary>>> {
    state.member(&actor, org).await?;
    let filter = InterviewFilter {
        search: query.search,
        project_id: query.project_id,
        status: query.status,
        kind: query.kind,
        sort: match query.sort.as_str() {
            "oldest" => Sort::Oldest,
            "title" => Sort::Title,
            _ => Sort::Newest,
        },
        limit: query.limit.unwrap_or(20).clamp(1, 100),
        offset: query.offset.unwrap_or(0).max(0),
    };
    Ok(Json(state.db().interviews(scope(&actor, org, Permission::ViewInterviews), &filter).await?))
}

/// A short public address: 96 random bits, so it cannot be guessed.
fn new_slug() -> String {
    new_token().chars().take(16).collect()
}

async fn create(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
    Body(input): Body<InterviewInput>,
) -> ApiResult<Json<Interview>> {
    let access = state.require(&actor, On::Project(input.project_id), Permission::ManageInterviews).await?;
    if access.organization_id != org {
        return Err(ApiError::NotFound);
    }
    input.validate()?;
    let id = state.db().create_interview(org, actor.user_id, &input, &new_slug()).await?;
    state.audit(&actor, Some(org), "interview.created", ("interview", Some(id))).await;
    Ok(Json(state.db().interview(id).await?))
}

async fn generate(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
    Body(input): Body<GenerateRequest>,
) -> ApiResult<Json<InterviewInput>> {
    let access = state.require(&actor, On::Project(input.project_id), Permission::ManageInterviews).await?;
    if access.organization_id != org {
        return Err(ApiError::NotFound);
    }
    input.validate()?;
    state.limit(Bucket::Expensive, &actor.user_id.to_string())?;
    let models = state.models(org).await?;
    Ok(Json(generate_interview(models.chat()?, &input).await?))
}

async fn read(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Interview>> {
    state.require(&actor, On::Interview(id), Permission::ViewInterviews).await?;
    Ok(Json(state.db().interview(id).await?))
}

async fn update(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Body(input): Body<InterviewInput>,
) -> ApiResult<Json<Interview>> {
    let access = state.require(&actor, On::Interview(id), Permission::ManageInterviews).await?;
    // Moving an interview needs the same right in the project it moves to.
    state.require(&actor, On::Project(input.project_id), Permission::ManageInterviews).await?;
    input.validate()?;
    let published = state.db().interview(id).await?.status == InterviewStatus::Published;
    if published && input.questions.is_empty() {
        return Err(ApiError::field("questions", "A published interview needs at least one question."));
    }
    state.db().update_interview(id, access.organization_id, &input).await?;
    Ok(Json(state.db().interview(id).await?))
}

async fn remove(State(state): State<AppState>, actor: Actor, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let access = state.require(&actor, On::Interview(id), Permission::ManageInterviews).await?;
    let files = state.db().delete_interview(id).await?;
    state.services().storage.delete_all(files).await;
    state.audit(&actor, Some(access.organization_id), "interview.deleted", ("interview", Some(id))).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn set_status(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Body(input): Body<StatusRequest>,
) -> ApiResult<Json<Interview>> {
    let access = state.require(&actor, On::Interview(id), Permission::ManageInterviews).await?;
    let interview = state.db().interview(id).await?;
    if input.status == InterviewStatus::Published && interview.content.questions.is_empty() {
        return Err(ApiError::field("questions", "Add at least one question before publishing."));
    }
    state.db().set_interview_status(id, input.status).await?;
    let action = format!("interview.{}", input.status);
    state.audit(&actor, Some(access.organization_id), &action, ("interview", Some(id))).await;
    Ok(Json(state.db().interview(id).await?))
}

async fn duplicate(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Interview>> {
    let access = state.require(&actor, On::Interview(id), Permission::ManageInterviews).await?;
    let mut copy = state.db().interview(id).await?.content;
    copy.title = format!("{} (copy)", copy.title.chars().take(190).collect::<String>());
    copy.questions.iter_mut().for_each(|question| question.id = None);
    let id = state.db().create_interview(access.organization_id, actor.user_id, &copy, &new_slug()).await?;
    Ok(Json(state.db().interview(id).await?))
}

async fn preview(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Body(input): Body<StartSession>,
) -> ApiResult<Json<SessionAccess>> {
    let access = state.require(&actor, On::Interview(id), Permission::ManageInterviews).await?;
    let interview = state.db().interview(id).await?;
    if interview.content.questions.is_empty() {
        return Err(ApiError::bad("Add at least one question first."));
    }
    let me = state.db().me(actor.user_id).await?.ok_or(ApiError::Unauthorized)?;
    let token = new_token();
    let session = NewSession {
        organization_id: access.organization_id,
        interview_id: id,
        candidate_id: None,
        invitation_id: None,
        is_preview: true,
        name: &me.name,
        email: &me.email,
        channel: input.channel,
        token_hash: hash_token(&token),
        consent: true,
    };
    let session_id = state.db().start_session(session).await?;
    Ok(Json(SessionAccess { session_id, token }))
}

impl AppState {
    /// Invitation tokens are sealed under one context because a link must stay
    /// readable for whoever manages the interview.
    const INVITATION: &'static str = "invitation";

    /// `None` for links sealed with an earlier `ENCRYPTION_KEY`.
    pub(crate) fn invitation_link(&self, sealed: &[u8]) -> Option<String> {
        match self.services().cipher.decrypt(sealed, Self::INVITATION) {
            Ok(token) => Some(self.link(&format!("/invite/{token}"))),
            Err(error) => {
                tracing::warn!(%error, "cannot read an invitation link. Has ENCRYPTION_KEY changed?");
                None
            }
        }
    }

    /// Unreadable links are left empty, so the invitation can still be withdrawn.
    pub(super) fn open_invitations(&self, rows: Vec<InvitationRow>) -> Vec<CandidateInvitation> {
        rows.into_iter()
            .map(|row| CandidateInvitation {
                link: self.invitation_link(&row.token_cipher).unwrap_or_default(),
                ..row.data
            })
            .collect()
    }
}

async fn invitations(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<CandidateInvitation>>> {
    state.require(&actor, On::Interview(id), Permission::ViewCandidates).await?;
    Ok(Json(state.open_invitations(state.db().interview_invitations(id).await?)))
}

async fn invite(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Body(input): Body<InviteCandidates>,
) -> ApiResult<Json<Vec<CandidateInvitation>>> {
    let access = state.require(&actor, On::Interview(id), Permission::ManageCandidates).await?;
    input.validate()?;
    let interview = state.db().interview(id).await?;
    if interview.status != InterviewStatus::Published {
        return Err(ApiError::Conflict("Publish the interview before inviting candidates.".into()));
    }
    let organization = state.db().organization_name(access.organization_id).await?;
    let expires_at = Utc::now() + Duration::days(input.expires_in_days);
    let expires = expires_at.format("%e %B %Y").to_string();
    let contacts = state.db().candidate_contacts(access.organization_id, &input.candidate_ids).await?;
    let mut invitations = Vec::with_capacity(contacts.len());
    for (candidate_id, name, email) in contacts {
        let token = new_token();
        let sealed =
            state.services().cipher.encrypt(&token, AppState::INVITATION).map_err(ApiError::internal)?;
        let message = (input.send_email && !email.is_empty()).then(|| {
            let link = state.link(&format!("/invite/{token}"));
            let title = &interview.content.title;
            mail(
                &email,
                evalora_notify::templates::interview_invitation(
                    &name,
                    &organization,
                    title,
                    expires.trim(),
                    &link,
                ),
            )
        });
        invitations.push(NewInvitation {
            candidate_id,
            token_hash: hash_token(&token),
            token_cipher: sealed,
            expires_at,
            mail: message,
        });
    }
    state.db().invite_candidates(id, actor.user_id, &invitations).await?;
    state.audit(&actor, Some(access.organization_id), "candidates.invited", ("interview", Some(id))).await;
    Ok(Json(state.open_invitations(state.db().interview_invitations(id).await?)))
}

async fn resend(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<CandidateInvitation>> {
    let access = state.require(&actor, On::Invitation(id), Permission::ManageCandidates).await?;
    let row = state.db().invitation(id).await?;
    let expires_at = Utc::now() + Duration::days(7);
    let message = if row.data.candidate_email.is_empty() {
        None
    } else {
        let organization = state.db().organization_name(access.organization_id).await?;
        let link = state.invitation_link(&row.token_cipher).ok_or_else(|| {
            ApiError::Conflict("This link can't be read any more. Withdraw it and invite them again.".into())
        })?;
        let expires = expires_at.format("%e %B %Y").to_string();
        let data = &row.data;
        let email = evalora_notify::templates::interview_invitation(
            &data.candidate_name,
            &organization,
            &data.interview_title,
            expires.trim(),
            &link,
        );
        Some(mail(&data.candidate_email, email))
    };
    state.db().resend_invitation(id, expires_at, message.as_ref()).await?;
    let mut rows = state.open_invitations(vec![state.db().invitation(id).await?]);
    rows.pop().map(Json).ok_or(ApiError::NotFound)
}

async fn revoke(State(state): State<AppState>, actor: Actor, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let access = state.require(&actor, On::Invitation(id), Permission::ManageCandidates).await?;
    state.db().revoke_invitation(id).await?;
    state.audit(&actor, Some(access.organization_id), "invitation.revoked", ("invitation", Some(id))).await;
    Ok(StatusCode::NO_CONTENT)
}
