use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{Duration, Utc};
use evalora_database::{
    InterviewFilter, InvitationRow, NewInvitation, NewSession, ParticipantFilter, Sort, SortBy,
};
use evalora_domain::api::{
    CandidateInvitation, GenerateRequest, Interview, InterviewInput, InterviewSummary, InviteCandidates,
    Page, Participant, Participants, SessionAccess, StartSession, StatusRequest,
};
use evalora_domain::rbac::Permission;
use evalora_domain::{InterviewKind, InterviewStatus, Progress};
use evalora_interview_engine::{Piece, generate_interview};
use evalora_security::{hash_token, new_token};
use futures::channel::mpsc::unbounded;
use futures::{StreamExt, stream};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::{json_lines, wants_lines};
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
            "Draft an interview from a brief. Nothing is saved. Send `Accept: application/x-ndjson` to watch the AI write",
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
        get("/interviews/{id}/participants", "List everyone invited or interviewed", participants)
            .query::<ParticipantQuery>()
            .returns::<Participants>(),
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
    /// Only interviews created in the last so many days.
    #[serde(default)]
    days: Option<i32>,
    #[serde(default)]
    invite_only: Option<bool>,
    /// `created`, `title`, `status`, `access`, `channels`, `questions` or `sessions`. A `-` in
    /// front sorts from high to low. The default is `-created`.
    #[serde(default)]
    sort: String,
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    offset: Option<i64>,
}

fn sort(key: &str) -> Option<Sort> {
    let (descending, name) = key.strip_prefix('-').map_or((false, key), |name| (true, name));
    let by = match name {
        "created" => SortBy::Created,
        "title" => SortBy::Title,
        "status" => SortBy::Status,
        "access" => SortBy::Access,
        "channels" => SortBy::Channels,
        "questions" => SortBy::Questions,
        "sessions" => SortBy::Sessions,
        _ => return None,
    };
    Some(Sort { by, descending })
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
        days: query.days,
        invite_only: query.invite_only,
        sort: sort(&query.sort).unwrap_or_default(),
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

/// Streams one JSON object per line: `{"delta": "..."}` with text as the model
/// writes it, `{"again": true}` when it starts over, then `{"interview": {...}}`
/// or `{"error": {...}}`.
async fn generate(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
    headers: HeaderMap,
    Body(input): Body<GenerateRequest>,
) -> ApiResult<Response> {
    let access = state.require(&actor, On::Project(input.project_id), Permission::ManageInterviews).await?;
    if access.organization_id != org {
        return Err(ApiError::NotFound);
    }
    input.validate()?;
    state.limit(Bucket::Expensive, &actor.user_id.to_string())?;
    let models = state.models(org).await?;
    models.chat()?;
    if !wants_lines(&headers) {
        return Ok(Json(generate_interview(models.chat()?, &input, None).await?).into_response());
    }
    let (sender, lines) = unbounded();
    let work = async move {
        let report = |piece: Piece<'_>| {
            let _ = sender.unbounded_send(match piece {
                Piece::Text(text) => json!({ "delta": text }),
                Piece::Again => json!({ "again": true }),
            });
        };
        let draft = async { generate_interview(models.chat()?, &input, Some(&report)).await };
        let last = match draft.await {
            Ok(interview) => json!({ "interview": interview }),
            Err(error) => {
                tracing::warn!(%error, "could not draft an interview");
                json!(ApiError::from(error).body())
            }
        };
        let _ = sender.unbounded_send(last);
    };
    // The work runs as part of the response, so it ends when nobody waits for it any more.
    let work = stream::once(work).filter_map(|()| async { None });
    Ok(json_lines(stream::select(lines, work)))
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

    /// `None` for withdrawn invitations and links sealed with an earlier `ENCRYPTION_KEY`.
    pub(crate) fn invitation_link(&self, sealed: &[u8]) -> Option<String> {
        if sealed.is_empty() {
            return None;
        }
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

#[derive(Deserialize, JsonSchema)]
struct ParticipantQuery {
    /// Part of a name or an email address.
    #[serde(default)]
    search: String,
    #[serde(default)]
    status: Option<Progress>,
    /// Only people who were invited or started in the last so many days.
    #[serde(default)]
    days: Option<i32>,
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    offset: Option<i64>,
}

async fn participants(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Query(query): Query<ParticipantQuery>,
) -> ApiResult<Json<Participants>> {
    state.require(&actor, On::Interview(id), Permission::ViewCandidates).await?;
    let filter = ParticipantFilter {
        search: query.search,
        status: query.status,
        days: query.days,
        limit: query.limit.unwrap_or(20).clamp(1, 100),
        offset: query.offset.unwrap_or(0).max(0),
    };
    let page = state.db().participants(id, &filter).await?;
    let ids: Vec<_> = page.items.iter().filter_map(|row| row.invitation_id).collect();
    let invitations = state.open_invitations(state.db().invitations_by_id(&ids).await?);
    let ids: Vec<_> = page.items.iter().filter_map(|row| row.session_id).collect();
    let sessions = state.db().sessions_by_id(&ids).await?;
    let totals = state.db().participant_totals(id).await?;
    let people = page.items.into_iter().map(|row| Participant {
        name: row.name,
        email: row.email,
        status: row.status,
        added_at: row.added_at,
        invitation: invitations.iter().find(|i| Some(i.id) == row.invitation_id).cloned(),
        session: sessions.iter().find(|s| Some(s.id) == row.session_id).cloned(),
    });
    Ok(Json(Participants {
        sessions: totals.sessions,
        completed: totals.completed,
        average_seconds: totals.average_seconds,
        items: people.collect(),
        total: page.total,
    }))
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
    let mut candidates = input.candidate_ids;
    if !input.people.is_empty() {
        // Candidates belong to the organization, so a role in one project isn't enough to add them.
        let organization = On::Organization(access.organization_id);
        state.require(&actor, organization, Permission::ManageCandidates).await?;
        let people: Vec<_> = input.people.into_iter().enumerate().collect();
        candidates.extend(state.db().import_candidates(access.organization_id, &people).await?.candidate_ids);
    }
    let organization = state.db().organization_name(access.organization_id).await?;
    let expires_at = Utc::now() + Duration::days(input.expires_in_days);
    let expires = expires_at.format("%e %B %Y").to_string();
    let contacts = state.db().candidate_contacts(access.organization_id, &candidates).await?;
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
