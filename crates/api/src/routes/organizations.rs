use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{Duration, Utc};
use evalora_domain::api::{Dashboard, InviteMember, Me, Member, NameRequest, RoleRequest, TeamInvitation};
use evalora_domain::rbac::Permission;
use evalora_domain::validate::normalize_email;
use evalora_domain::{Role, Validator};
use evalora_security::{hash_token, new_token};
use schemars::JsonSchema;
use serde::Deserialize;
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::extract::{Actor, Body, Person};
use crate::openapi::{Endpoint, delete, get, post, put};
use crate::policy::On;
use crate::state::AppState;
use crate::worker::mail;

pub fn endpoints() -> Vec<Endpoint> {
    vec![
        post("/orgs", "Create an organization", create).body::<NameRequest>().returns::<Me>(),
        put("/orgs/{org}", "Rename an organization", rename).body::<NameRequest>(),
        delete("/orgs/{org}", "Delete an organization and everything in it", remove),
        get("/orgs/{org}/dashboard", "Totals, trends and recent activity", dashboard)
            .query::<DashboardQuery>()
            .returns::<Dashboard>(),
        get("/orgs/{org}/members", "List members", members).returns::<Vec<Member>>(),
        put("/orgs/{org}/members/{user}", "Change a member's role", set_role).body::<RoleRequest>(),
        delete("/orgs/{org}/members/{user}", "Remove a member, or leave", remove_member),
        get("/orgs/{org}/invitations", "List pending team invitations", invitations)
            .returns::<Vec<TeamInvitation>>(),
        post("/orgs/{org}/invitations", "Invite someone to the team", invite)
            .body::<InviteMember>()
            .returns::<TeamInvitation>(),
        delete("/orgs/{org}/invitations/{id}", "Withdraw a team invitation", withdraw),
    ]
}

async fn create(
    State(state): State<AppState>,
    Person(actor): Person,
    Body(input): Body<NameRequest>,
) -> ApiResult<Json<Me>> {
    input.validate()?;
    let id = state.db().create_organization(input.name.trim(), actor.user_id).await?;
    state.audit(&actor, Some(id), "organization.created", ("organization", Some(id))).await;
    Ok(Json(state.db().me(actor.user_id).await?.ok_or(ApiError::Unauthorized)?))
}

async fn rename(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
    Body(input): Body<NameRequest>,
) -> ApiResult<StatusCode> {
    state.require(&actor, On::Organization(org), Permission::ManageOrganization).await?;
    input.validate()?;
    state.db().rename_organization(org, input.name.trim()).await?;
    state.audit(&actor, Some(org), "organization.renamed", ("organization", Some(org))).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove(
    State(state): State<AppState>,
    Person(actor): Person,
    Path(org): Path<Uuid>,
) -> ApiResult<StatusCode> {
    state.require(&actor, On::Organization(org), Permission::OwnOrganization).await?;
    let files = state.db().delete_organization(org).await?;
    state.services().storage.delete_all(files).await;
    tracing::info!(%org, user = %actor.user_id, "organization deleted");
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, JsonSchema)]
struct DashboardQuery {
    /// Count only this project.
    #[serde(default)]
    project_id: Option<Uuid>,
    /// Length of the daily trend, 7 to 90. The default is 14.
    #[serde(default)]
    days: Option<i32>,
}

async fn dashboard(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
    Query(query): Query<DashboardQuery>,
) -> ApiResult<Json<Dashboard>> {
    state.member(&actor, org).await?;
    let days = query.days.unwrap_or(14).clamp(7, 90);
    Ok(Json(state.db().dashboard(org, actor.user_id, query.project_id, days).await?))
}

async fn members(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
) -> ApiResult<Json<Vec<Member>>> {
    state.member(&actor, org).await?;
    Ok(Json(state.db().members(org).await?))
}

async fn set_role(
    State(state): State<AppState>,
    actor: Actor,
    Path((org, user)): Path<(Uuid, Uuid)>,
    Body(input): Body<RoleRequest>,
) -> ApiResult<StatusCode> {
    let access = state.require(&actor, On::Organization(org), Permission::ManageMembers).await?;
    let current = state.db().organization_role(org, user).await?.ok_or(ApiError::NotFound)?;
    if !access.role.may_assign(current) || !access.role.may_assign(input.role) {
        return Err(ApiError::Forbidden);
    }
    state.db().set_member(org, user, Some(input.role)).await?;
    state.audit(&actor, Some(org), "member.role_changed", ("user", Some(user))).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_member(
    State(state): State<AppState>,
    actor: Actor,
    Path((org, user)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    if user == actor.user_id {
        state.member(&actor, org).await?;
    } else {
        let access = state.require(&actor, On::Organization(org), Permission::ManageMembers).await?;
        let current = state.db().organization_role(org, user).await?.ok_or(ApiError::NotFound)?;
        if !access.role.may_assign(current) {
            return Err(ApiError::Forbidden);
        }
    }
    state.db().set_member(org, user, None).await?;
    state.audit(&actor, Some(org), "member.removed", ("user", Some(user))).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn invitations(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
) -> ApiResult<Json<Vec<TeamInvitation>>> {
    state.require(&actor, On::Organization(org), Permission::ManageMembers).await?;
    Ok(Json(state.db().team_invitations(org).await?))
}

async fn invite(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
    Body(input): Body<InviteMember>,
) -> ApiResult<Json<TeamInvitation>> {
    let access = state.require(&actor, On::Organization(org), Permission::ManageMembers).await?;
    let mut validator = Validator::new();
    validator.email(input.email.trim(), "email");
    validator.check(input.role != Role::Owner, "role", "Invite them first, then make them an owner.");
    validator.finish()?;
    if !access.role.may_assign(input.role) {
        return Err(ApiError::Forbidden);
    }
    let email = normalize_email(&input.email);
    let (token, expires_at) = (new_token(), Utc::now() + Duration::days(7));
    let link = state.link(&format!("/join?token={token}"));
    let inviter = state.db().me(actor.user_id).await?.ok_or(ApiError::Unauthorized)?.name;
    let organization = state.db().organization_name(org).await?;
    let message =
        evalora_notify::templates::team_invitation(&inviter, &organization, input.role.label(), &link);
    let hash = hash_token(&token);
    let message = mail(&email, message);
    let id = state
        .db()
        .create_team_invitation(org, &email, input.role, &hash, actor.user_id, expires_at, &message)
        .await?;
    state.audit(&actor, Some(org), "member.invited", ("team_invitation", Some(id))).await;
    Ok(Json(TeamInvitation { id, email, role: input.role, expires_at, link: Some(link) }))
}

async fn withdraw(
    State(state): State<AppState>,
    actor: Actor,
    Path((org, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    state.require(&actor, On::Organization(org), Permission::ManageMembers).await?;
    state.db().delete_team_invitation(org, id).await?;
    Ok(StatusCode::NO_CONTENT)
}
