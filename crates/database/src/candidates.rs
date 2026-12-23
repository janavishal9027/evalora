use chrono::{DateTime, Utc};
use evalora_domain::InvitationStatus;
use evalora_domain::api::{Candidate, CandidateInput, CandidateInvitation, Page, SkippedRow};
use sqlx::PgTransaction;
use uuid::Uuid;

use crate::outbox::{Mail, queue};
use crate::{Db, DbError, Result, Scope, all, changed, json_rows, like, maybe, new_id};

/// An invitation with its sealed token. The caller opens it to build the link.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct InvitationRow {
    pub token_cipher: Vec<u8>,
    #[sqlx(json)]
    pub data: CandidateInvitation,
}

pub struct NewInvitation {
    pub candidate_id: Uuid,
    pub token_hash: Vec<u8>,
    pub token_cipher: Vec<u8>,
    pub expires_at: DateTime<Utc>,
    pub mail: Option<Mail>,
}

/// What an invitation link resolves to.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PublicInvitation {
    pub id: Uuid,
    pub interview_id: Uuid,
    pub candidate_id: Uuid,
    pub candidate_name: String,
    pub candidate_email: String,
    #[sqlx(try_from = "String")]
    pub status: InvitationStatus,
    pub expires_at: DateTime<Utc>,
    pub session_id: Option<Uuid>,
}

/// Fields of `CandidateInvitation`, from invitations `v`, candidates `c` and interviews `i`.
macro_rules! invitation_json {
    () => {
        "jsonb_build_object('id', v.id, 'interview_id', v.interview_id, 'interview_title', i.title,
            'candidate_id', v.candidate_id, 'candidate_name', c.name, 'candidate_email', c.email,
            'status', v.status, 'link', '', 'expires_at', v.expires_at, 'emailed_at', v.emailed_at,
            'session_id', (SELECT id FROM interview_sessions WHERE invitation_id = v.id))"
    };
}

impl Db {
    pub async fn candidates(
        &self,
        scope: Scope,
        search: &str,
        status: Option<InvitationStatus>,
        limit: i64,
        offset: i64,
    ) -> Result<Page<Candidate>> {
        let query = json_rows!(
            "SELECT c.*, c.resume_key IS NOT NULL AS has_resume,
                    COALESCE((SELECT jsonb_agg(",
            invitation_json!(),
            "         ORDER BY v.created_at DESC)
                      FROM candidate_invitations v JOIN interviews i ON i.id = v.interview_id
                      JOIN project_roles($1, $2) a ON a.project_id = i.project_id
                      WHERE v.candidate_id = c.id AND v.revoked_at IS NULL AND a.role = ANY($3)), '[]') AS invitations
             FROM (SELECT id, name, email, phone, headline, education, work_experience, skills, notes, resume_key, created_at
                   FROM candidates
                   WHERE organization_id = $1 AND ($4 = '%%' OR name ILIKE $4 OR email ILIKE $4 OR headline ILIKE $4
                                                   OR array_to_string(skills, ' ') ILIKE $4)
                     AND ($5::text IS NULL OR EXISTS (SELECT 1 FROM candidate_invitations v
                          WHERE v.candidate_id = candidates.id AND v.status = $5 AND v.revoked_at IS NULL))
                   ORDER BY created_at DESC, id LIMIT $6 OFFSET $7) c ORDER BY c.created_at DESC, c.id"
        );
        let items = all(
            query
                .bind(scope.organization_id)
                .bind(scope.viewer)
                .bind(scope.roles())
                .bind(like(search))
                .bind(status.map(InvitationStatus::as_str))
                .bind(limit)
                .bind(offset),
            &self.pool,
        )
        .await?;
        let total = sqlx::query_scalar(
            "SELECT count(*) FROM candidates
             WHERE organization_id = $1 AND ($2 = '%%' OR name ILIKE $2 OR email ILIKE $2 OR headline ILIKE $2
                                             OR array_to_string(skills, ' ') ILIKE $2)
               AND ($3::text IS NULL OR EXISTS (SELECT 1 FROM candidate_invitations v
                    WHERE v.candidate_id = candidates.id AND v.status = $3 AND v.revoked_at IS NULL))",
        )
        .bind(scope.organization_id)
        .bind(like(search))
        .bind(status.map(InvitationStatus::as_str))
        .fetch_one(&self.pool)
        .await?;
        Ok(Page { items, total })
    }

    /// A candidate without invitations. Read those with `candidate_invitations`.
    pub async fn candidate(&self, id: Uuid) -> Result<Candidate> {
        let query = json_rows!(
            "SELECT id, name, email, phone, headline, education, work_experience, skills, notes,
                    resume_key IS NOT NULL AS has_resume, created_at FROM candidates WHERE id = $1"
        );
        maybe(query.bind(id), &self.pool).await?.ok_or(DbError::NotFound)
    }

    pub async fn create_candidate(&self, organization: Uuid, input: &CandidateInput) -> Result<Uuid> {
        let mut tx = self.pool.begin().await?;
        let id = insert_candidate(&mut tx, organization, input).await?;
        tx.commit().await?;
        Ok(id)
    }

    /// Imports rows, skipping people the organization already has.
    pub async fn import_candidates(
        &self,
        organization: Uuid,
        rows: &[(usize, CandidateInput)],
    ) -> Result<(usize, Vec<SkippedRow>)> {
        let mut tx = self.pool.begin().await?;
        let mut skipped = Vec::new();
        for (row, input) in rows {
            let known: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM candidates WHERE organization_id = $1 AND $2 <> '' AND lower(email) = lower($2))",
            )
            .bind(organization)
            .bind(input.email.trim())
            .fetch_one(&mut *tx)
            .await?;
            if known {
                skipped.push(SkippedRow {
                    row: *row,
                    reason: "A candidate with this email already exists.".into(),
                });
            } else {
                insert_candidate(&mut tx, organization, input).await?;
            }
        }
        tx.commit().await?;
        Ok((rows.len() - skipped.len(), skipped))
    }

    pub async fn update_candidate(&self, id: Uuid, input: &CandidateInput) -> Result<()> {
        let result = sqlx::query(
            "UPDATE candidates SET name = $2, email = $3, phone = $4, headline = $5, education = $6,
                    work_experience = $7, skills = $8, notes = $9 WHERE id = $1",
        )
        .bind(id)
        .bind(input.name.trim())
        .bind(input.email.trim())
        .bind(input.phone.trim())
        .bind(input.headline.trim())
        .bind(input.education.trim())
        .bind(input.work_experience.trim())
        .bind(&input.skills)
        .bind(input.notes.trim())
        .execute(&self.pool)
        .await?;
        changed(result)
    }

    /// Returns the storage key of the resume, if there was one.
    pub async fn delete_candidate(&self, id: Uuid) -> Result<Option<String>> {
        let sql = "DELETE FROM candidates WHERE id = $1 RETURNING resume_key";
        Ok(sqlx::query_scalar(sql).bind(id).fetch_one(&self.pool).await?)
    }

    /// Stores a new resume and returns the key of the one it replaces.
    pub async fn set_resume(&self, id: Uuid, key: &str, text: &str) -> Result<Option<String>> {
        let sql = "UPDATE candidates c SET resume_key = $2, resume_text = $3
                   FROM (SELECT id, resume_key FROM candidates WHERE id = $1 FOR UPDATE) old
                   WHERE c.id = old.id RETURNING old.resume_key";
        Ok(sqlx::query_scalar(sql).bind(id).bind(key).bind(text).fetch_one(&self.pool).await?)
    }

    pub async fn resume_key(&self, id: Uuid) -> Result<String> {
        let sql = "SELECT resume_key FROM candidates WHERE id = $1 AND resume_key IS NOT NULL";
        Ok(sqlx::query_scalar(sql).bind(id).fetch_one(&self.pool).await?)
    }

    pub async fn interview_invitations(&self, interview: Uuid) -> Result<Vec<InvitationRow>> {
        let sql = concat!(
            "SELECT v.token_cipher, ",
            invitation_json!(),
            " AS data FROM candidate_invitations v JOIN candidates c ON c.id = v.candidate_id
             JOIN interviews i ON i.id = v.interview_id
             WHERE v.interview_id = $1 AND v.revoked_at IS NULL ORDER BY v.created_at DESC, v.id DESC"
        );
        Ok(sqlx::query_as(sql).bind(interview).fetch_all(&self.pool).await?)
    }

    pub async fn candidate_invitations(&self, candidate: Uuid, scope: Scope) -> Result<Vec<InvitationRow>> {
        let sql = concat!(
            "SELECT v.token_cipher, ",
            invitation_json!(),
            " AS data FROM candidate_invitations v JOIN candidates c ON c.id = v.candidate_id
             JOIN interviews i ON i.id = v.interview_id
             JOIN project_roles($2, $3) a ON a.project_id = i.project_id
             WHERE v.candidate_id = $1 AND a.role = ANY($4) AND v.revoked_at IS NULL
             ORDER BY v.created_at DESC, v.id DESC"
        );
        let query = sqlx::query_as(sql).bind(candidate).bind(scope.organization_id).bind(scope.viewer);
        Ok(query.bind(scope.roles()).fetch_all(&self.pool).await?)
    }

    pub async fn invitation(&self, id: Uuid) -> Result<InvitationRow> {
        let sql = concat!(
            "SELECT v.token_cipher, ",
            invitation_json!(),
            " AS data FROM candidate_invitations v JOIN candidates c ON c.id = v.candidate_id
             JOIN interviews i ON i.id = v.interview_id WHERE v.id = $1 AND v.revoked_at IS NULL"
        );
        Ok(sqlx::query_as(sql).bind(id).fetch_one(&self.pool).await?)
    }

    /// Names and addresses of the chosen candidates that belong to the organization.
    pub async fn candidate_contacts(
        &self,
        organization: Uuid,
        ids: &[Uuid],
    ) -> Result<Vec<(Uuid, String, String)>> {
        let sql = "SELECT id, name, email FROM candidates WHERE organization_id = $1 AND id = ANY($2)";
        Ok(sqlx::query_as(sql).bind(organization).bind(ids).fetch_all(&self.pool).await?)
    }

    /// Invites candidates to an interview. People already invited are left alone,
    /// unless their invitation was revoked or expired before they started.
    pub async fn invite_candidates(
        &self,
        interview: Uuid,
        invited_by: Uuid,
        invitations: &[NewInvitation],
    ) -> Result<usize> {
        let mut tx = self.pool.begin().await?;
        let mut created = 0;
        for invitation in invitations {
            let result = sqlx::query(
                "INSERT INTO candidate_invitations AS v (id, interview_id, candidate_id, token_hash, token_cipher,
                                                         expires_at, emailed_at, created_by)
                 VALUES ($1, $2, $3, $4, $5, $6, CASE WHEN $7 THEN now() END, $8)
                 ON CONFLICT (interview_id, candidate_id) DO UPDATE
                 SET token_hash = EXCLUDED.token_hash, token_cipher = EXCLUDED.token_cipher,
                     expires_at = EXCLUDED.expires_at, emailed_at = EXCLUDED.emailed_at,
                     status = 'invited', revoked_at = NULL, reminded_at = NULL
                 WHERE v.status IN ('invited', 'not_started') AND (v.revoked_at IS NOT NULL OR v.expires_at <= now())",
            )
            .bind(new_id())
            .bind(interview)
            .bind(invitation.candidate_id)
            .bind(&invitation.token_hash)
            .bind(&invitation.token_cipher)
            .bind(invitation.expires_at)
            .bind(invitation.mail.is_some())
            .bind(invited_by)
            .execute(&mut *tx)
            .await?;
            if result.rows_affected() == 1 {
                created += 1;
                if let Some(mail) = &invitation.mail {
                    queue(&mut *tx, mail).await?;
                }
            }
        }
        tx.commit().await?;
        Ok(created)
    }

    /// Extends an unused invitation and emails it again.
    pub async fn resend_invitation(
        &self,
        id: Uuid,
        expires_at: DateTime<Utc>,
        mail: Option<&Mail>,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let result = sqlx::query(
            "UPDATE candidate_invitations SET expires_at = $2, reminded_at = NULL,
                    emailed_at = CASE WHEN $3 THEN now() ELSE emailed_at END
             WHERE id = $1 AND revoked_at IS NULL AND status IN ('invited', 'not_started', 'in_progress')",
        )
        .bind(id)
        .bind(expires_at)
        .bind(mail.is_some())
        .execute(&mut *tx)
        .await?;
        changed(result)?;
        if let Some(mail) = mail {
            queue(&mut *tx, mail).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn revoke_invitation(&self, id: Uuid) -> Result<()> {
        let sql = "UPDATE candidate_invitations SET revoked_at = now() WHERE id = $1 AND revoked_at IS NULL";
        changed(sqlx::query(sql).bind(id).execute(&self.pool).await?)
    }

    /// Resolves an invitation link and records that it was opened.
    pub async fn open_invitation(&self, token_hash: &[u8]) -> Result<Option<PublicInvitation>> {
        let sql = "UPDATE candidate_invitations v
                   SET status = CASE WHEN v.status = 'invited' THEN 'not_started' ELSE v.status END
                   FROM candidates c WHERE v.token_hash = $1 AND v.revoked_at IS NULL AND c.id = v.candidate_id
                   RETURNING v.id, v.interview_id, v.candidate_id, c.name AS candidate_name, c.email AS candidate_email,
                             v.status, v.expires_at,
                             (SELECT s.id FROM interview_sessions s WHERE s.invitation_id = v.id) AS session_id";
        Ok(sqlx::query_as(sql).bind(token_hash).fetch_optional(&self.pool).await?)
    }
}

async fn insert_candidate(
    tx: &mut PgTransaction<'_>,
    organization: Uuid,
    input: &CandidateInput,
) -> Result<Uuid> {
    let id = new_id();
    sqlx::query(
        "INSERT INTO candidates (id, organization_id, name, email, phone, headline, education, work_experience, skills, notes)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10)",
    )
    .bind(id)
    .bind(organization)
    .bind(input.name.trim())
    .bind(input.email.trim())
    .bind(input.phone.trim())
    .bind(input.headline.trim())
    .bind(input.education.trim())
    .bind(input.work_experience.trim())
    .bind(&input.skills)
    .bind(input.notes.trim())
    .execute(&mut **tx)
    .await?;
    Ok(id)
}
