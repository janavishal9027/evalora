use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use evalora_domain::Role;
use evalora_domain::api::{Member, Project, ProjectInput, RoleRequest};
use evalora_domain::rbac::Permission;
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::extract::{Actor, Body};
use crate::openapi::{Endpoint, delete, get, post, put};
use crate::policy::{On, scope};
use crate::state::AppState;

pub fn endpoints() -> Vec<Endpoint> {
    vec![
        get("/orgs/{org}/projects", "List projects you can see", list).returns::<Vec<Project>>(),
        post("/orgs/{org}/projects", "Create a project", create).body::<ProjectInput>().returns::<Project>(),
        get("/projects/{id}", "Read a project", read).returns::<Project>(),
        put("/projects/{id}", "Update or archive a project", update)
            .body::<ProjectInput>()
            .returns::<Project>(),
        delete("/projects/{id}", "Delete an empty project", remove),
        get("/projects/{id}/members", "List people added to a project", members).returns::<Vec<Member>>(),
        put("/projects/{id}/members/{user}", "Add someone or change their project role", set_member)
            .body::<RoleRequest>(),
        delete("/projects/{id}/members/{user}", "Remove someone from a project", remove_member),
    ]
}

async fn list(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
) -> ApiResult<Json<Vec<Project>>> {
    state.member(&actor, org).await?;
    Ok(Json(state.db().projects(scope(&actor, org, Permission::ViewInterviews)).await?))
}

async fn find(state: &AppState, actor: &Actor, id: Uuid) -> ApiResult<Json<Project>> {
    Ok(Json(state.db().project(id, actor.user_id).await?.ok_or(ApiError::NotFound)?))
}

async fn create(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
    Body(input): Body<ProjectInput>,
) -> ApiResult<Json<Project>> {
    state.require(&actor, On::Organization(org), Permission::ManageProjects).await?;
    input.validate()?;
    let id = state.db().create_project(org, actor.user_id, &input).await?;
    state.audit(&actor, Some(org), "project.created", ("project", Some(id))).await;
    find(&state, &actor, id).await
}

async fn read(State(state): State<AppState>, actor: Actor, Path(id): Path<Uuid>) -> ApiResult<Json<Project>> {
    state.require(&actor, On::Project(id), Permission::ViewInterviews).await?;
    find(&state, &actor, id).await
}

async fn update(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Body(input): Body<ProjectInput>,
) -> ApiResult<Json<Project>> {
    let access = state.require(&actor, On::Project(id), Permission::ManageProjects).await?;
    input.validate()?;
    state.db().update_project(id, &input).await?;
    state.audit(&actor, Some(access.organization_id), "project.updated", ("project", Some(id))).await;
    find(&state, &actor, id).await
}

async fn remove(State(state): State<AppState>, actor: Actor, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let access = state.require(&actor, On::Project(id), Permission::ManageProjects).await?;
    state.db().delete_project(id).await?;
    state.audit(&actor, Some(access.organization_id), "project.deleted", ("project", Some(id))).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn members(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<Vec<Member>>> {
    state.require(&actor, On::Project(id), Permission::ViewInterviews).await?;
    Ok(Json(state.db().project_members(id).await?))
}

async fn set_member(
    State(state): State<AppState>,
    actor: Actor,
    Path((id, user)): Path<(Uuid, Uuid)>,
    Body(input): Body<RoleRequest>,
) -> ApiResult<StatusCode> {
    let access = state.require(&actor, On::Project(id), Permission::ManageProjects).await?;
    if input.role == Role::Owner {
        return Err(ApiError::field("role", "Projects have administrators, not owners."));
    }
    state.db().set_project_member(id, user, Some(input.role)).await?;
    state.audit(&actor, Some(access.organization_id), "project.member_set", ("user", Some(user))).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn remove_member(
    State(state): State<AppState>,
    actor: Actor,
    Path((id, user)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    let access = state.require(&actor, On::Project(id), Permission::ManageProjects).await?;
    state.db().set_project_member(id, user, None).await?;
    state.audit(&actor, Some(access.organization_id), "project.member_removed", ("user", Some(user))).await;
    Ok(StatusCode::NO_CONTENT)
}
