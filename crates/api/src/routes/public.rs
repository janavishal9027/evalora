//! What a candidate can reach before a session exists.

use axum::Json;
use axum::extract::{Path, State};
use chrono::Utc;
use evalora_database::{NewSession, PublicInvitation};
use evalora_domain::api::{Interview, PublicInterview, SessionAccess, StartSession};
use evalora_domain::{Channel, InterviewStatus, InvitationStatus, Validator};
use evalora_security::{hash_token, new_token};

use crate::error::{ApiError, ApiResult};
use crate::extract::{Body, ClientIp};
use crate::live::public_interview;
use crate::openapi::{Auth, Endpoint, get, post};
use crate::rate_limit::Bucket;
use crate::state::AppState;

pub fn endpoints() -> Vec<Endpoint> {
    vec![
        get("/public/interviews/{slug}", "Read a published interview's start page", interview)
            .auth(Auth::None)
            .returns::<PublicInterview>(),
        post("/public/interviews/{slug}/sessions", "Start an interview from its public link", start)
            .auth(Auth::None)
            .body::<StartSession>()
            .returns::<SessionAccess>(),
        get("/public/invitations/{token}", "Open a personal invitation", invitation)
            .auth(Auth::None)
            .returns::<PublicInterview>(),
        post("/public/invitations/{token}/sessions", "Start or resume an invited interview", start_invited)
            .auth(Auth::None)
            .body::<StartSession>()
            .returns::<SessionAccess>(),
    ]
}

fn open(interview: Interview) -> ApiResult<Interview> {
    if interview.status == InterviewStatus::Published {
        Ok(interview)
    } else {
        Err(ApiError::Conflict(
            "This interview is not open right now. Contact the team that invited you.".into(),
        ))
    }
}

async fn interview(
    State(state): State<AppState>,
    Path(slug): Path<String>,
) -> ApiResult<Json<PublicInterview>> {
    let interview = open(state.db().interview_by_slug(&slug).await?)?;
    let organization = state.db().organization_name(interview.organization_id).await?;
    Ok(Json(public_interview(&interview, organization)))
}

/// Candidates agree to recording and monitoring before either can begin.
fn check_consent(interview: &Interview, input: &StartSession) -> ApiResult<()> {
    let settings = &interview.content.settings;
    let mut validator = Validator::new();
    validator.check(settings.allows(input.channel), "channel", "This interview doesn't offer this format.");
    let records = settings.recording_enabled && input.channel != Channel::Chat;
    validator.check(
        input.consent || !(records || settings.integrity_enabled),
        "consent",
        "Please confirm that you have read what is recorded and monitored.",
    );
    Ok(validator.finish()?)
}

async fn start(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Path(slug): Path<String>,
    Body(input): Body<StartSession>,
) -> ApiResult<Json<SessionAccess>> {
    state.limit(Bucket::Credentials, &ip)?;
    let interview = open(state.db().interview_by_slug(&slug).await?)?;
    if interview.content.settings.invite_only {
        return Err(ApiError::Conflict("This interview needs a personal invitation link.".into()));
    }
    let mut validator = Validator::new();
    validator.required(&input.name, "name", 160);
    if !input.email.trim().is_empty() {
        validator.email(input.email.trim(), "email");
    }
    validator.finish()?;
    check_consent(&interview, &input)?;
    let token = new_token();
    let session = NewSession {
        organization_id: interview.organization_id,
        interview_id: interview.id,
        candidate_id: None,
        invitation_id: None,
        is_preview: false,
        name: &input.name,
        email: &input.email,
        channel: input.channel,
        token_hash: hash_token(&token),
        consent: input.consent,
    };
    let session_id = state.db().start_session(session).await?;
    Ok(Json(SessionAccess { session_id, token }))
}

async fn resolve(state: &AppState, token: &str) -> ApiResult<(PublicInvitation, Interview)> {
    let gone =
        || ApiError::Conflict("This invitation is no longer valid. Ask the team for a new link.".into());
    let invitation = state.db().open_invitation(&hash_token(token)).await?.ok_or_else(gone)?;
    if invitation.expires_at < Utc::now() {
        return Err(gone());
    }
    if !matches!(
        invitation.status,
        InvitationStatus::Invited | InvitationStatus::NotStarted | InvitationStatus::InProgress
    ) {
        return Err(ApiError::Conflict("You have already completed this interview. Thank you!".into()));
    }
    let interview = open(state.db().interview(invitation.interview_id).await?)?;
    Ok((invitation, interview))
}

async fn invitation(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Path(token): Path<String>,
) -> ApiResult<Json<PublicInterview>> {
    state.limit(Bucket::Expensive, &ip)?;
    let (invitation, interview) = resolve(&state, &token).await?;
    let organization = state.db().organization_name(interview.organization_id).await?;
    Ok(Json(PublicInterview {
        candidate_name: Some(invitation.candidate_name),
        resumable: invitation.session_id.is_some(),
        ..public_interview(&interview, organization)
    }))
}

async fn start_invited(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Path(token): Path<String>,
    Body(input): Body<StartSession>,
) -> ApiResult<Json<SessionAccess>> {
    state.limit(Bucket::Expensive, &ip)?;
    let (invitation, interview) = resolve(&state, &token).await?;
    check_consent(&interview, &input)?;
    let access = new_token();
    if let Some(session_id) = invitation.session_id {
        state.db().resume_session(session_id, &hash_token(&access), input.channel).await?;
        return Ok(Json(SessionAccess { session_id, token: access }));
    }
    let session = NewSession {
        organization_id: interview.organization_id,
        interview_id: interview.id,
        candidate_id: Some(invitation.candidate_id),
        invitation_id: Some(invitation.id),
        is_preview: false,
        name: &invitation.candidate_name,
        email: &invitation.candidate_email,
        channel: input.channel,
        token_hash: hash_token(&access),
        consent: input.consent,
    };
    let session_id = state.db().start_session(session).await?;
    Ok(Json(SessionAccess { session_id, token: access }))
}
