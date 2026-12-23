use evalora_domain::Role;
use evalora_domain::rbac::Permission;
use uuid::Uuid;

use crate::{Db, Result};

/// Limits a list to projects where the viewer holds a permission.
#[derive(Debug, Clone, Copy)]
pub struct Scope {
    pub organization_id: Uuid,
    pub viewer: Uuid,
    pub permission: Permission,
}

impl Scope {
    /// Roles that carry the permission, for `role = ANY(...)`.
    pub(crate) fn roles(&self) -> Vec<&'static str> {
        Role::ALL.iter().filter(|role| role.can(self.permission)).map(|role| role.as_str()).collect()
    }
}

/// Where a record belongs and what the caller may do there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Access {
    pub organization_id: Uuid,
    pub role: Role,
}

impl Db {
    pub async fn organization_role(&self, organization: Uuid, user: Uuid) -> Result<Option<Role>> {
        let role: Option<String> = sqlx::query_scalar(
            "SELECT role FROM organization_members WHERE organization_id = $1 AND user_id = $2",
        )
        .bind(organization)
        .bind(user)
        .fetch_optional(&self.pool)
        .await?;
        Ok(role.and_then(|role| role.parse().ok()))
    }

    async fn access(&self, sql: &'static str, id: Uuid, user: Uuid) -> Result<Option<Access>> {
        let row: Option<(Uuid, String)> =
            sqlx::query_as(sql).bind(id).bind(user).fetch_optional(&self.pool).await?;
        Ok(row.and_then(|(organization_id, role)| Some(Access { organization_id, role: role.parse().ok()? })))
    }

    pub async fn project_access(&self, id: Uuid, user: Uuid) -> Result<Option<Access>> {
        let sql = "SELECT p.organization_id, a.role FROM projects p
                   JOIN project_roles(p.organization_id, $2) a ON a.project_id = p.id WHERE p.id = $1";
        self.access(sql, id, user).await
    }

    pub async fn interview_access(&self, id: Uuid, user: Uuid) -> Result<Option<Access>> {
        let sql = "SELECT i.organization_id, a.role FROM interviews i
                   JOIN project_roles(i.organization_id, $2) a ON a.project_id = i.project_id WHERE i.id = $1";
        self.access(sql, id, user).await
    }

    pub async fn session_access(&self, id: Uuid, user: Uuid) -> Result<Option<Access>> {
        let sql = "SELECT i.organization_id, a.role FROM interview_sessions s
                   JOIN interviews i ON i.id = s.interview_id
                   JOIN project_roles(i.organization_id, $2) a ON a.project_id = i.project_id WHERE s.id = $1";
        self.access(sql, id, user).await
    }

    pub async fn invitation_access(&self, id: Uuid, user: Uuid) -> Result<Option<Access>> {
        let sql = "SELECT i.organization_id, a.role FROM candidate_invitations v
                   JOIN interviews i ON i.id = v.interview_id
                   JOIN project_roles(i.organization_id, $2) a ON a.project_id = i.project_id WHERE v.id = $1";
        self.access(sql, id, user).await
    }

    /// Library questions follow the organization role, others the project role.
    pub async fn question_access(&self, id: Uuid, user: Uuid) -> Result<Option<Access>> {
        let sql = "SELECT q.organization_id, CASE WHEN q.interview_id IS NULL THEN m.role ELSE a.role END
                   FROM interview_questions q
                   JOIN organization_members m ON m.organization_id = q.organization_id AND m.user_id = $2
                   LEFT JOIN interviews i ON i.id = q.interview_id
                   LEFT JOIN project_roles(q.organization_id, $2) a ON a.project_id = i.project_id
                   WHERE q.id = $1 AND (q.interview_id IS NULL OR a.role IS NOT NULL)";
        self.access(sql, id, user).await
    }

    pub async fn candidate_access(&self, id: Uuid, user: Uuid) -> Result<Option<Access>> {
        let sql = "SELECT c.organization_id, m.role FROM candidates c
                   JOIN organization_members m ON m.organization_id = c.organization_id AND m.user_id = $2
                   WHERE c.id = $1";
        self.access(sql, id, user).await
    }
}
