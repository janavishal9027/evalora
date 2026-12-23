use chrono::{DateTime, Utc};
use evalora_domain::api::{
    AiProvider, AiProviderInput, ApiKey, AuditEntry, Member, Page, Project, ProjectInput, TeamInvitation,
};
use evalora_domain::{ProviderKind, Role};
use uuid::Uuid;

use crate::outbox::{Mail, queue};
use crate::{Db, DbError, Result, Scope, all, changed, json_rows, maybe, new_id};

/// A provider with its sealed key, for building clients. Never sent to a browser.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ProviderRow {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub name: String,
    #[sqlx(try_from = "String")]
    pub kind: ProviderKind,
    pub base_url: String,
    pub api_key_cipher: Option<Vec<u8>>,
    pub chat_model: String,
    pub stt_model: String,
    pub tts_model: String,
    pub tts_voice: String,
}

#[derive(Debug, Clone, Copy, sqlx::FromRow)]
pub struct KeyOwner {
    pub key_id: Uuid,
    pub user_id: Uuid,
    pub organization_id: Uuid,
}

#[derive(Debug, Clone, Default)]
pub struct AuditRecord<'a> {
    pub organization_id: Option<Uuid>,
    pub user_id: Option<Uuid>,
    pub action: &'a str,
    pub resource_type: &'a str,
    pub resource_id: Option<Uuid>,
    pub ip_address: &'a str,
}

const LAST_OWNER: DbError = DbError::Conflict("An organization needs at least one owner.");

/// Storage keys of every resume and recording an organization holds.
pub(crate) async fn organization_files(
    db: impl sqlx::PgExecutor<'_>,
    organization: Uuid,
) -> Result<Vec<String>> {
    let sql = "SELECT resume_key FROM candidates WHERE organization_id = $1 AND resume_key IS NOT NULL
               UNION ALL SELECT r.storage_key FROM session_recordings r
               JOIN interview_sessions s ON s.id = r.session_id WHERE s.organization_id = $1";
    Ok(sqlx::query_scalar(sql).bind(organization).fetch_all(db).await?)
}

impl Db {
    pub async fn create_organization(&self, name: &str, owner: Uuid) -> Result<Uuid> {
        let id = new_id();
        let mut tx = self.pool.begin().await?;
        crate::accounts::create_organization(&mut tx, id, name, owner).await?;
        tx.commit().await?;
        Ok(id)
    }

    pub async fn organization_name(&self, id: Uuid) -> Result<String> {
        let sql = "SELECT name FROM organizations WHERE id = $1";
        Ok(sqlx::query_scalar(sql).bind(id).fetch_one(&self.pool).await?)
    }

    pub async fn rename_organization(&self, id: Uuid, name: &str) -> Result<()> {
        let sql = "UPDATE organizations SET name = $2 WHERE id = $1";
        changed(sqlx::query(sql).bind(id).bind(name).execute(&self.pool).await?)
    }

    /// Returns the storage keys of files that belonged to it.
    pub async fn delete_organization(&self, id: Uuid) -> Result<Vec<String>> {
        let mut tx = self.pool.begin().await?;
        let files = organization_files(&mut *tx, id).await?;
        changed(sqlx::query("DELETE FROM organizations WHERE id = $1").bind(id).execute(&mut *tx).await?)?;
        tx.commit().await?;
        Ok(files)
    }

    pub async fn members(&self, organization: Uuid) -> Result<Vec<Member>> {
        let query = json_rows!(
            "SELECT m.user_id, p.name, u.email, m.role, m.joined_at FROM organization_members m
             JOIN users u ON u.id = m.user_id JOIN user_profiles p ON p.user_id = u.id
             WHERE m.organization_id = $1 ORDER BY m.joined_at, m.user_id"
        );
        all(query.bind(organization), &self.pool).await
    }

    /// Changes a member's role, or removes them when `role` is `None`.
    pub async fn set_member(&self, organization: Uuid, user: Uuid, role: Option<Role>) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        // Locks every owner row, so two administrators cannot each remove "the other" last owner.
        let owners: Vec<Uuid> = sqlx::query_scalar(
            "SELECT user_id FROM organization_members WHERE organization_id = $1 AND role = 'owner' FOR UPDATE",
        )
        .bind(organization)
        .fetch_all(&mut *tx)
        .await?;
        if owners == [user] && role != Some(Role::Owner) {
            return Err(LAST_OWNER);
        }
        let result = match role {
            Some(role) => {
                sqlx::query(
                    "UPDATE organization_members SET role = $3 WHERE organization_id = $1 AND user_id = $2",
                )
                .bind(organization)
                .bind(user)
                .bind(role.as_str())
                .execute(&mut *tx)
                .await?
            }
            None => {
                sqlx::query(
                    "DELETE FROM project_members WHERE user_id = $2
                     AND project_id IN (SELECT id FROM projects WHERE organization_id = $1)",
                )
                .bind(organization)
                .bind(user)
                .execute(&mut *tx)
                .await?;
                sqlx::query("UPDATE api_keys SET revoked_at = now() WHERE organization_id = $1 AND created_by = $2 AND revoked_at IS NULL")
                    .bind(organization)
                    .bind(user)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query("DELETE FROM organization_members WHERE organization_id = $1 AND user_id = $2")
                    .bind(organization)
                    .bind(user)
                    .execute(&mut *tx)
                    .await?
            }
        };
        changed(result)?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn team_invitations(&self, organization: Uuid) -> Result<Vec<TeamInvitation>> {
        let query = json_rows!(
            "SELECT id, email, role, expires_at FROM team_invitations
             WHERE organization_id = $1 AND accepted_at IS NULL ORDER BY created_at DESC"
        );
        all(query.bind(organization), &self.pool).await
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn create_team_invitation(
        &self,
        organization: Uuid,
        email: &str,
        role: Role,
        hash: &[u8],
        invited_by: Uuid,
        expires_at: DateTime<Utc>,
        mail: &Mail,
    ) -> Result<Uuid> {
        let id = new_id();
        let mut tx = self.pool.begin().await?;
        let is_member: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM organization_members m JOIN users u ON u.id = m.user_id
                            WHERE m.organization_id = $1 AND u.email = $2)",
        )
        .bind(organization)
        .bind(email)
        .fetch_one(&mut *tx)
        .await?;
        if is_member {
            return Err(DbError::Conflict("This person is already a member."));
        }
        // An expired invitation must not block a new one.
        sqlx::query(
            "DELETE FROM team_invitations WHERE organization_id = $1 AND email = $2 AND accepted_at IS NULL AND expires_at <= now()",
        )
        .bind(organization)
        .bind(email)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "INSERT INTO team_invitations (id, organization_id, email, role, token_hash, invited_by, expires_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(id)
        .bind(organization)
        .bind(email)
        .bind(role.as_str())
        .bind(hash)
        .bind(invited_by)
        .bind(expires_at)
        .execute(&mut *tx)
        .await?;
        queue(&mut *tx, mail).await?;
        tx.commit().await?;
        Ok(id)
    }

    pub async fn delete_team_invitation(&self, organization: Uuid, id: Uuid) -> Result<()> {
        let sql =
            "DELETE FROM team_invitations WHERE id = $1 AND organization_id = $2 AND accepted_at IS NULL";
        changed(sqlx::query(sql).bind(id).bind(organization).execute(&self.pool).await?)
    }

    /// Joins the organization that sent the invitation. The account's email must
    /// match, so a forwarded link does not admit someone else.
    pub async fn accept_team_invitation(&self, hash: &[u8], user: Uuid) -> Result<Uuid> {
        let mut tx = self.pool.begin().await?;
        let row: Option<(Uuid, String, bool)> = sqlx::query_as(
            "UPDATE team_invitations t SET accepted_at = now() FROM users u
             WHERE t.token_hash = $1 AND t.accepted_at IS NULL AND t.expires_at > now() AND u.id = $2
             RETURNING t.organization_id, t.role, t.email = u.email",
        )
        .bind(hash)
        .bind(user)
        .fetch_optional(&mut *tx)
        .await?;
        let (organization, role, email_matches) = row.ok_or(DbError::NotFound)?;
        if !email_matches {
            return Err(DbError::Conflict("This invitation was sent to a different email address."));
        }
        sqlx::query(
            "INSERT INTO organization_members (organization_id, user_id, role) VALUES ($1, $2, $3)
             ON CONFLICT DO NOTHING",
        )
        .bind(organization)
        .bind(user)
        .bind(role)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(organization)
    }

    pub async fn projects(&self, scope: Scope) -> Result<Vec<Project>> {
        let query = json_rows!(
            "SELECT p.id, p.organization_id, p.name, p.description, p.visibility, a.role, p.created_at,
                    p.archived_at IS NOT NULL AS is_archived,
                    (SELECT count(*) FROM interviews i WHERE i.project_id = p.id) AS interviews
             FROM projects p JOIN project_roles($1, $2) a ON a.project_id = p.id
             WHERE a.role = ANY($3) ORDER BY p.archived_at IS NOT NULL, p.created_at, p.id"
        );
        all(query.bind(scope.organization_id).bind(scope.viewer).bind(scope.roles()), &self.pool).await
    }

    pub async fn project(&self, id: Uuid, viewer: Uuid) -> Result<Option<Project>> {
        let query = json_rows!(
            "SELECT p.id, p.organization_id, p.name, p.description, p.visibility, a.role, p.created_at,
                    p.archived_at IS NOT NULL AS is_archived,
                    (SELECT count(*) FROM interviews i WHERE i.project_id = p.id) AS interviews
             FROM projects p JOIN project_roles(p.organization_id, $2) a ON a.project_id = p.id WHERE p.id = $1"
        );
        maybe(query.bind(id).bind(viewer), &self.pool).await
    }

    pub async fn create_project(
        &self,
        organization: Uuid,
        user: Uuid,
        project: &ProjectInput,
    ) -> Result<Uuid> {
        let id = new_id();
        sqlx::query(
            "INSERT INTO projects (id, organization_id, name, description, visibility, created_by)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(id)
        .bind(organization)
        .bind(project.name.trim())
        .bind(project.description.trim())
        .bind(project.visibility.as_str())
        .bind(user)
        .execute(&self.pool)
        .await?;
        Ok(id)
    }

    pub async fn update_project(&self, id: Uuid, project: &ProjectInput) -> Result<()> {
        let result = sqlx::query(
            "UPDATE projects SET name = $2, description = $3, visibility = $4,
                    archived_at = CASE WHEN $5 THEN COALESCE(archived_at, now()) END WHERE id = $1",
        )
        .bind(id)
        .bind(project.name.trim())
        .bind(project.description.trim())
        .bind(project.visibility.as_str())
        .bind(project.is_archived)
        .execute(&self.pool)
        .await?;
        changed(result)
    }

    /// Only empty projects can be deleted. Others are archived.
    pub async fn delete_project(&self, id: Uuid) -> Result<()> {
        let sql = "DELETE FROM projects p WHERE id = $1 AND NOT EXISTS (SELECT 1 FROM interviews WHERE project_id = p.id)";
        if sqlx::query(sql).bind(id).execute(&self.pool).await?.rows_affected() == 0 {
            return Err(DbError::Conflict("Move or delete this project's interviews first, or archive it."));
        }
        Ok(())
    }

    pub async fn project_members(&self, project: Uuid) -> Result<Vec<Member>> {
        let query = json_rows!(
            "SELECT m.user_id, p.name, u.email, m.role, m.added_at AS joined_at FROM project_members m
             JOIN users u ON u.id = m.user_id JOIN user_profiles p ON p.user_id = u.id
             WHERE m.project_id = $1 ORDER BY m.added_at, m.user_id"
        );
        all(query.bind(project), &self.pool).await
    }

    /// Adds someone from the organization, changes their role, or removes them.
    pub async fn set_project_member(&self, project: Uuid, user: Uuid, role: Option<Role>) -> Result<()> {
        let result = match role {
            Some(role) => {
                sqlx::query(
                    "INSERT INTO project_members (project_id, user_id, role)
                     SELECT p.id, m.user_id, $3 FROM projects p
                     JOIN organization_members m ON m.organization_id = p.organization_id AND m.user_id = $2
                     WHERE p.id = $1 ON CONFLICT (project_id, user_id) DO UPDATE SET role = EXCLUDED.role",
                )
                .bind(project)
                .bind(user)
                .bind(role.as_str())
                .execute(&self.pool)
                .await?
            }
            None => {
                sqlx::query("DELETE FROM project_members WHERE project_id = $1 AND user_id = $2")
                    .bind(project)
                    .bind(user)
                    .execute(&self.pool)
                    .await?
            }
        };
        changed(result)
    }

    pub async fn ai_providers(&self, organization: Uuid) -> Result<Vec<AiProvider>> {
        let query = json_rows!(
            "SELECT id, name, kind, base_url, api_key_cipher IS NOT NULL AS has_api_key, chat_model, stt_model,
                    tts_model, tts_voice, priority, is_enabled
             FROM ai_provider_configs WHERE organization_id = $1 ORDER BY priority, created_at"
        );
        all(query.bind(organization), &self.pool).await
    }

    /// Enabled providers in the order they are tried.
    pub async fn active_providers(&self, organization: Uuid) -> Result<Vec<ProviderRow>> {
        let sql = "SELECT id, organization_id, name, kind, base_url, api_key_cipher, chat_model, stt_model, tts_model, tts_voice
                   FROM ai_provider_configs WHERE organization_id = $1 AND is_enabled ORDER BY priority, created_at";
        Ok(sqlx::query_as(sql).bind(organization).fetch_all(&self.pool).await?)
    }

    pub async fn provider(&self, organization: Uuid, id: Uuid) -> Result<ProviderRow> {
        let sql = "SELECT id, organization_id, name, kind, base_url, api_key_cipher, chat_model, stt_model, tts_model, tts_voice
                   FROM ai_provider_configs WHERE organization_id = $1 AND id = $2";
        Ok(sqlx::query_as(sql).bind(organization).bind(id).fetch_one(&self.pool).await?)
    }

    /// Creates a provider, or updates it when `id` is set. `key` is the sealed
    /// API key; `None` keeps the stored one.
    pub async fn save_provider(
        &self,
        organization: Uuid,
        id: Option<Uuid>,
        input: &AiProviderInput,
        key: Option<Vec<u8>>,
    ) -> Result<Uuid> {
        let sql = if id.is_some() {
            // Changing where requests go without re-entering the key would let
            // an administrator read the key by pointing it at their own server.
            "UPDATE ai_provider_configs SET name = $3, kind = $4, base_url = $5,
                    api_key_cipher = COALESCE($6, CASE WHEN kind = $4 AND base_url = $5 THEN api_key_cipher END),
                    chat_model = $7, stt_model = $8, tts_model = $9, tts_voice = $10, priority = $11, is_enabled = $12
             WHERE id = $1 AND organization_id = $2 RETURNING id"
        } else {
            "INSERT INTO ai_provider_configs (id, organization_id, name, kind, base_url, api_key_cipher, chat_model,
                                              stt_model, tts_model, tts_voice, priority, is_enabled)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) RETURNING id"
        };
        let id = sqlx::query_scalar(sql)
            .bind(id.unwrap_or_else(new_id))
            .bind(organization)
            .bind(input.name.trim())
            .bind(input.kind.as_str())
            .bind(input.base_url.trim())
            .bind(key)
            .bind(input.chat_model.trim())
            .bind(input.stt_model.trim())
            .bind(input.tts_model.trim())
            .bind(input.tts_voice.trim())
            .bind(input.priority)
            .bind(input.is_enabled)
            .fetch_one(&self.pool)
            .await?;
        Ok(id)
    }

    pub async fn delete_provider(&self, organization: Uuid, id: Uuid) -> Result<()> {
        let sql = "DELETE FROM ai_provider_configs WHERE id = $1 AND organization_id = $2";
        changed(sqlx::query(sql).bind(id).bind(organization).execute(&self.pool).await?)
    }

    pub async fn api_keys(&self, organization: Uuid) -> Result<Vec<ApiKey>> {
        let query = json_rows!(
            "SELECT id, name, prefix, last_used_at, expires_at, created_at FROM api_keys
             WHERE organization_id = $1 AND revoked_at IS NULL ORDER BY created_at DESC"
        );
        all(query.bind(organization), &self.pool).await
    }

    pub async fn create_api_key(
        &self,
        organization: Uuid,
        user: Uuid,
        name: &str,
        prefix: &str,
        hash: &[u8],
        expires_at: Option<DateTime<Utc>>,
    ) -> Result<ApiKey> {
        let id = new_id();
        let created_at: DateTime<Utc> = sqlx::query_scalar(
            "INSERT INTO api_keys (id, organization_id, created_by, name, prefix, key_hash, expires_at)
             VALUES ($1, $2, $3, $4, $5, $6, $7) RETURNING created_at",
        )
        .bind(id)
        .bind(organization)
        .bind(user)
        .bind(name)
        .bind(prefix)
        .bind(hash)
        .bind(expires_at)
        .fetch_one(&self.pool)
        .await?;
        Ok(ApiKey {
            id,
            name: name.into(),
            prefix: prefix.into(),
            last_used_at: None,
            expires_at,
            created_at,
        })
    }

    pub async fn revoke_api_key(&self, organization: Uuid, id: Uuid) -> Result<()> {
        let sql = "UPDATE api_keys SET revoked_at = now() WHERE id = $1 AND organization_id = $2 AND revoked_at IS NULL";
        changed(sqlx::query(sql).bind(id).bind(organization).execute(&self.pool).await?)
    }

    /// Finds a live key. It acts as its creator, and only inside its organization.
    pub async fn api_key_owner(&self, hash: &[u8]) -> Result<Option<KeyOwner>> {
        let sql = "UPDATE api_keys SET last_used_at = now()
                   WHERE key_hash = $1 AND revoked_at IS NULL AND (expires_at IS NULL OR expires_at > now())
                   RETURNING id AS key_id, created_by AS user_id, organization_id";
        Ok(sqlx::query_as(sql).bind(hash).fetch_optional(&self.pool).await?)
    }

    pub async fn audit(&self, record: AuditRecord<'_>) -> Result<()> {
        sqlx::query(
            "INSERT INTO audit_logs (id, organization_id, user_id, action, resource_type, resource_id, ip_address)
             VALUES ($1, $2, $3, $4, $5, $6, left($7, 64))",
        )
        .bind(new_id())
        .bind(record.organization_id)
        .bind(record.user_id)
        .bind(record.action)
        .bind(record.resource_type)
        .bind(record.resource_id)
        .bind(record.ip_address)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn audit_log(&self, organization: Uuid, limit: i64, offset: i64) -> Result<Page<AuditEntry>> {
        let query = json_rows!(
            "SELECT l.id, COALESCE(p.name, 'Deleted user') AS actor, l.action, l.resource_type, l.resource_id,
                    l.ip_address, l.created_at
             FROM audit_logs l LEFT JOIN user_profiles p ON p.user_id = l.user_id
             WHERE l.organization_id = $1 ORDER BY l.created_at DESC, l.id DESC LIMIT $2 OFFSET $3"
        );
        let items = all(query.bind(organization).bind(limit).bind(offset), &self.pool).await?;
        let sql = "SELECT count(*) FROM audit_logs WHERE organization_id = $1";
        let total = sqlx::query_scalar(sql).bind(organization).fetch_one(&self.pool).await?;
        Ok(Page { items, total })
    }
}
