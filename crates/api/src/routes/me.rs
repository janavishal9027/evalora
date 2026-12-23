use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use evalora_domain::Validator;
use evalora_domain::api::{
    ChangePasswordRequest, Device, Me, Notification, Page, SupportRequest, TokenRequest, UpdateProfile,
};
use evalora_security::{hash_token, verify_password};
use uuid::Uuid;

use super::auth::hash;
use super::blocking;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Actor, Body, Person};
use crate::openapi::{Endpoint, delete, get, post, put};
use crate::rate_limit::Bucket;
use crate::state::AppState;

pub fn endpoints() -> Vec<Endpoint> {
    vec![
        get("/me", "The signed-in person and their organizations", me).returns::<Me>(),
        put("/me", "Update name, headline and theme", update).body::<UpdateProfile>().returns::<Me>(),
        delete("/me", "Delete the account", remove),
        put("/me/password", "Change the password and sign out other devices", change_password)
            .body::<ChangePasswordRequest>(),
        get("/me/devices", "Devices that are signed in", devices).returns::<Vec<Device>>(),
        delete("/me/devices/{id}", "Sign out a device", revoke_device),
        get("/notifications", "Recent notifications. `total` counts the unread ones", notifications)
            .returns::<Page<Notification>>(),
        post("/notifications/read", "Mark every notification as read", read_all),
        post("/notifications/{id}/read", "Mark one notification as read", read_one),
        post("/team-invitations/accept", "Join an organization with an emailed token", accept_invitation)
            .body::<TokenRequest>()
            .returns::<Me>(),
        post("/support", "Send a message to the people who run this server", support)
            .body::<SupportRequest>(),
    ]
}

async fn profile(state: &AppState, actor: &Actor) -> ApiResult<Json<Me>> {
    let mut me = state.db().me(actor.user_id).await?.ok_or(ApiError::Unauthorized)?;
    me.organizations.retain(|organization| actor.may_enter(organization.id));
    Ok(Json(me))
}

async fn me(State(state): State<AppState>, actor: Actor) -> ApiResult<Json<Me>> {
    profile(&state, &actor).await
}

async fn update(
    State(state): State<AppState>,
    Person(actor): Person,
    Body(input): Body<UpdateProfile>,
) -> ApiResult<Json<Me>> {
    input.validate()?;
    state.db().update_profile(actor.user_id, &input).await?;
    profile(&state, &actor).await
}

async fn remove(State(state): State<AppState>, Person(actor): Person) -> ApiResult<StatusCode> {
    let files = state.db().delete_user(actor.user_id).await?;
    state.services().storage.delete_all(files).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn change_password(
    State(state): State<AppState>,
    Person(actor): Person,
    Body(input): Body<ChangePasswordRequest>,
) -> ApiResult<StatusCode> {
    state.limit(Bucket::Credentials, &actor.user_id.to_string())?;
    let mut validator = Validator::new();
    validator.password(&input.new_password, "new_password");
    validator.finish()?;
    if let Some(stored) = state.db().password_hash(actor.user_id).await? {
        let current = input.current_password;
        if !blocking(move || verify_password(&current, Some(&stored))).await? {
            return Err(ApiError::field("current_password", "This is not your current password."));
        }
    }
    state.db().set_password(actor.user_id, &hash(input.new_password).await?, actor.family).await?;
    state.audit(&actor, None, "password.changed", ("user", Some(actor.user_id))).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn devices(State(state): State<AppState>, Person(actor): Person) -> ApiResult<Json<Vec<Device>>> {
    Ok(Json(state.db().devices(actor.user_id).await?))
}

async fn revoke_device(
    State(state): State<AppState>,
    Person(actor): Person,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    state.db().revoke_family(actor.user_id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn notifications(State(state): State<AppState>, actor: Actor) -> ApiResult<Json<Page<Notification>>> {
    Ok(Json(state.db().notifications(actor.user_id, 30).await?))
}

async fn read_all(State(state): State<AppState>, actor: Actor) -> ApiResult<StatusCode> {
    state.db().read_notifications(actor.user_id, None).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn read_one(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    state.db().read_notifications(actor.user_id, Some(id)).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn accept_invitation(
    State(state): State<AppState>,
    Person(actor): Person,
    Body(input): Body<TokenRequest>,
) -> ApiResult<Json<Me>> {
    let organization = state.db().accept_team_invitation(&hash_token(&input.token), actor.user_id).await?;
    state.audit(&actor, Some(organization), "member.joined", ("user", Some(actor.user_id))).await;
    profile(&state, &actor).await
}

async fn support(
    State(state): State<AppState>,
    Person(actor): Person,
    Body(input): Body<SupportRequest>,
) -> ApiResult<StatusCode> {
    state.limit(Bucket::Credentials, &actor.user_id.to_string())?;
    input.validate()?;
    state.db().create_support_ticket(actor.user_id, &input).await?;
    if let Some(address) = &state.0.config.support_email {
        let me = state.db().me(actor.user_id).await?.ok_or(ApiError::Unauthorized)?;
        let message =
            evalora_notify::templates::support_request(&me.name, &me.email, &input.topic, &input.message);
        state.db().queue_mail(&crate::worker::mail(address, message)).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}
