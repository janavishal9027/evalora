//! Role-based access control. One table decides every permission.

use crate::{Role, Visibility};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Permission {
    /// Read interviews and practise with them.
    ViewInterviews,
    /// Create, edit, publish and delete interviews and questions.
    ManageInterviews,
    /// Read candidate details, sessions, recordings and reports.
    ViewCandidates,
    /// Add, edit, invite and delete candidates.
    ManageCandidates,
    /// Record a human decision on a report.
    ReviewSessions,
    /// Create, edit and archive projects and their members.
    ManageProjects,
    /// Invite, remove and change the role of organization members.
    ManageMembers,
    /// AI providers, API keys, organization name and audit log.
    ManageOrganization,
    /// Delete the organization or change who owns it.
    OwnOrganization,
}

impl Role {
    pub const fn can(self, permission: Permission) -> bool {
        use Permission::*;
        match self {
            Role::Owner => true,
            Role::Administrator => !matches!(permission, OwnOrganization),
            Role::Interviewer => matches!(
                permission,
                ViewInterviews | ManageInterviews | ViewCandidates | ManageCandidates | ReviewSessions
            ),
            Role::Reviewer => matches!(permission, ViewInterviews | ViewCandidates | ReviewSessions),
            Role::Member => matches!(permission, ViewInterviews),
        }
    }

    const fn is_admin(self) -> bool {
        matches!(self, Role::Owner | Role::Administrator)
    }

    /// Whether someone with this role may give `target` to another person.
    /// Nobody can hand out more power than they hold, and only an owner makes owners.
    pub const fn may_assign(self, target: Role) -> bool {
        match self {
            Role::Owner => true,
            Role::Administrator => !matches!(target, Role::Owner),
            _ => false,
        }
    }
}

/// The role a person holds inside one project, or `None` if it is invisible to them.
pub fn project_role(org_role: Role, visibility: Visibility, project_role: Option<Role>) -> Option<Role> {
    if org_role.is_admin() {
        // Administrators cannot be locked out of a project they are responsible for.
        return Some(org_role);
    }
    match (visibility, project_role) {
        (_, Some(role)) => Some(role),
        (Visibility::Organization, None) => Some(org_role),
        (Visibility::Restricted, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roles_grant_only_what_they_should() {
        assert!(Role::Owner.can(Permission::OwnOrganization));
        assert!(!Role::Administrator.can(Permission::OwnOrganization));
        assert!(Role::Interviewer.can(Permission::ManageCandidates));
        assert!(!Role::Interviewer.can(Permission::ManageMembers));
        assert!(Role::Reviewer.can(Permission::ReviewSessions));
        assert!(!Role::Reviewer.can(Permission::ManageInterviews));
        assert!(!Role::Member.can(Permission::ViewCandidates));
    }

    #[test]
    fn restricted_projects_are_hidden_from_non_members() {
        assert_eq!(project_role(Role::Interviewer, Visibility::Restricted, None), None);
        assert_eq!(
            project_role(Role::Administrator, Visibility::Restricted, None),
            Some(Role::Administrator)
        );
    }

    #[test]
    fn a_project_role_overrides_the_organization_role() {
        let role = project_role(Role::Interviewer, Visibility::Organization, Some(Role::Reviewer));
        assert_eq!(role, Some(Role::Reviewer));
        // ...but cannot demote an administrator.
        let role = project_role(Role::Owner, Visibility::Restricted, Some(Role::Member));
        assert_eq!(role, Some(Role::Owner));
    }

    #[test]
    fn administrators_cannot_create_owners() {
        assert!(!Role::Administrator.may_assign(Role::Owner));
        assert!(Role::Owner.may_assign(Role::Owner));
        assert!(!Role::Interviewer.may_assign(Role::Member));
    }
}
