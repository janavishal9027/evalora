use chrono::{DateTime, Utc};
use uuid::Uuid;

use crate::{Db, Result, new_id};

/// A rendered email waiting to be sent.
#[derive(Debug, Clone)]
pub struct Mail {
    pub recipient: String,
    pub subject: String,
    pub text: String,
    pub html: String,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct QueuedMail {
    pub id: Uuid,
    pub recipient: String,
    pub subject: String,
    pub text_body: String,
    pub html_body: String,
    pub attempts: i32,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct DueReminder {
    pub id: Uuid,
    pub candidate_name: String,
    pub candidate_email: String,
    pub interview_title: String,
    pub organization: String,
    pub token_cipher: Vec<u8>,
    pub expires_at: DateTime<Utc>,
}

/// After this many attempts a message is left for an operator to look at.
const MAX_ATTEMPTS: i32 = 8;

pub(crate) async fn queue(db: impl sqlx::PgExecutor<'_>, mail: &Mail) -> Result<()> {
    sqlx::query(
        "INSERT INTO email_outbox (id, recipient, subject, text_body, html_body) VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(new_id())
    .bind(&mail.recipient)
    .bind(&mail.subject)
    .bind(&mail.text)
    .bind(&mail.html)
    .execute(db)
    .await?;
    Ok(())
}

impl Db {
    pub async fn queue_mail(&self, mail: &Mail) -> Result<()> {
        queue(&self.pool, mail).await
    }

    /// Takes mail that is due. Each claim pushes the next attempt back, so a
    /// crash while sending causes a retry rather than a lost message.
    pub async fn claim_mail(&self, limit: i64) -> Result<Vec<QueuedMail>> {
        let sql = "UPDATE email_outbox SET attempts = attempts + 1,
                          next_attempt_at = now() + interval '1 minute' * power(2, attempts)
                   WHERE id IN (SELECT id FROM email_outbox
                                WHERE sent_at IS NULL AND next_attempt_at <= now() AND attempts < $2
                                ORDER BY next_attempt_at LIMIT $1 FOR UPDATE SKIP LOCKED)
                   RETURNING id, recipient, subject, text_body, html_body, attempts";
        Ok(sqlx::query_as(sql).bind(limit).bind(MAX_ATTEMPTS).fetch_all(&self.pool).await?)
    }

    /// Bodies hold sign-in links, so they are erased once sent.
    pub async fn mail_sent(&self, id: Uuid) -> Result<()> {
        sqlx::query("UPDATE email_outbox SET sent_at = now(), text_body = '', html_body = '' WHERE id = $1")
            .bind(id)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    pub async fn mail_failed(&self, id: Uuid, error: &str) -> Result<()> {
        sqlx::query("UPDATE email_outbox SET last_error = left($2, 500) WHERE id = $1")
            .bind(id)
            .bind(error)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Invitations sent by email that are unused and expire within a day.
    pub async fn due_reminders(&self, limit: i64) -> Result<Vec<DueReminder>> {
        let sql = "UPDATE candidate_invitations v SET reminded_at = now()
                   FROM candidates c, interviews i, organizations o
                   WHERE v.id IN (SELECT id FROM candidate_invitations
                                  WHERE reminded_at IS NULL AND revoked_at IS NULL AND emailed_at < now() - interval '1 day'
                                    AND status IN ('invited', 'not_started')
                                    AND expires_at BETWEEN now() AND now() + interval '1 day'
                                  LIMIT $1 FOR UPDATE SKIP LOCKED)
                     AND c.id = v.candidate_id AND i.id = v.interview_id AND o.id = i.organization_id
                     AND i.status = 'published'
                   RETURNING v.id, c.name AS candidate_name, c.email AS candidate_email,
                             i.title AS interview_title, o.name AS organization, v.token_cipher, v.expires_at";
        Ok(sqlx::query_as(sql).bind(limit).fetch_all(&self.pool).await?)
    }

    /// Notifies everyone who can review sessions of an interview.
    pub async fn notify_reviewers(
        &self,
        session: Uuid,
        kind: &str,
        title: &str,
        body: &str,
        link: &str,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO notifications (id, user_id, kind, title, body, link)
             SELECT gen_random_uuid(), m.user_id, $2, $3, $4, $5
             FROM interview_sessions s
             JOIN interviews i ON i.id = s.interview_id
             JOIN organization_members m ON m.organization_id = i.organization_id
             JOIN project_roles(i.organization_id, m.user_id) a ON a.project_id = i.project_id
             WHERE s.id = $1 AND a.role <> 'member'",
        )
        .bind(session)
        .bind(kind)
        .bind(title)
        .bind(body)
        .bind(link)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// The address of whoever created the interview, and its title.
    pub async fn completion_contact(&self, session: Uuid) -> Result<Option<(String, String)>> {
        let sql =
            "SELECT u.email, i.title FROM interview_sessions s JOIN interviews i ON i.id = s.interview_id
                   JOIN users u ON u.id = i.created_by WHERE s.id = $1";
        Ok(sqlx::query_as(sql).bind(session).fetch_optional(&self.pool).await?)
    }
}
