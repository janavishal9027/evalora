//! Every authorization decision goes through these functions.

use evalora_database::{Access, Scope};
use evalora_domain::Role;
use evalora_domain::rbac::Permission;
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::extract::Actor;
use crate::state::AppState;

/// Which record a permission is checked on.
#[derive(Debug, Clone, Copy)]
pub enum On {
    Organization(Uuid),
    Project(Uuid),
    Interview(Uuid),
    Question(Uuid),
    Candidate(Uuid),
    Invitation(Uuid),
    Session(Uuid),
}

impl AppState {
    /// Checks that the caller holds a permission on a record.
    ///
    /// Records the caller cannot see at all are reported as missing, so IDs
    /// cannot be probed. Records they can see but not change are forbidden.
    pub(crate) async fn require(&self, actor: &Actor, on: On, permission: Permission) -> ApiResult<Access> {
        let (db, user) = (self.db(), actor.user_id);
        let access = match on {
            On::Organization(id) => {
                let role = db.organization_role(id, user).await?;
                role.map(|role| Access { organization_id: id, role })
            }
            On::Project(id) => db.project_access(id, user).await?,
            On::Interview(id) => db.interview_access(id, user).await?,
            On::Question(id) => db.question_access(id, user).await?,
            On::Candidate(id) => db.candidate_access(id, user).await?,
            On::Invitation(id) => db.invitation_access(id, user).await?,
            On::Session(id) => db.session_access(id, user).await?,
        };
        let access = access.filter(|a| actor.may_enter(a.organization_id)).ok_or(ApiError::NotFound)?;
        if access.role.can(permission) { Ok(access) } else { Err(ApiError::Forbidden) }
    }

    /// Any member of the organization, whatever their role. Lists use this with a
    /// [`Scope`], because a project role can grant what the organization role does not.
    pub(crate) async fn member(&self, actor: &Actor, organization: Uuid) -> ApiResult<Role> {
        let access = self.require(actor, On::Organization(organization), Permission::ViewInterviews).await?;
        Ok(access.role)
    }
}

pub fn scope(actor: &Actor, organization: Uuid, permission: Permission) -> Scope {
    Scope { organization_id: organization, viewer: actor.user_id, permission }
}
