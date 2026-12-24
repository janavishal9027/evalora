use chrono::{DateTime, Duration, Utc};
use evalora_domain::api::{Device, Me, Notification, Page, SupportRequest, UpdateProfile};
use uuid::Uuid;

use crate::outbox::{Mail, queue};
use crate::{Db, DbError, Result, all, changed, json_rows, maybe, new_id};

pub struct NewUser<'a> {
    pub email: &'a str,
    pub name: &'a str,
    pub password_hash: Option<&'a str>,
    /// True when an identity provider already verified the address.
    pub email_verified: bool,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct Login {
    pub id: Uuid,
    pub name: String,
    pub password_hash: Option<String>,
    pub email_verified: bool,
}

pub struct NewRefreshToken<'a> {
    pub hash: Vec<u8>,
    pub user_agent: &'a str,
    pub ip_address: &'a str,
    pub expires_at: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rotation {
    Rotated {
        user: Uuid,
        family: Uuid,
    },
    /// A used token came back, so the whole family was revoked.
    Replayed {
        user: Uuid,
    },
    Invalid,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OneTimePurpose {
    VerifyEmail,
    ResetPassword,
    /// Brings a Google or GitHub sign-in from the system browser into the app.
    AppSignIn,
}

impl OneTimePurpose {
    const fn as_str(self) -> &'static str {
        match self {
            Self::VerifyEmail => "verify_email",
            Self::ResetPassword => "reset_password",
            Self::AppSignIn => "app_sign_in",
        }
    }
}

/// Two windows may refresh with the same token at almost the same moment. Within
/// this window that is treated as a race, not as theft.
const REPLAY_GRACE: Duration = Duration::seconds(10);

impl Db {
    /// Creates a user with a personal organization and a first project, so a new
    /// account can create an interview straight away.
    pub async fn create_user(&self, user: NewUser<'_>) -> Result<Uuid> {
        let (id, organization) = (new_id(), new_id());
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO users (id, email, password_hash, email_verified_at)
             VALUES ($1, $2, $3, CASE WHEN $4 THEN now() END)",
        )
        .bind(id)
        .bind(user.email)
        .bind(user.password_hash)
        .bind(user.email_verified)
        .execute(&mut *tx)
        .await?;
        sqlx::query("INSERT INTO user_profiles (user_id, name) VALUES ($1, $2)")
            .bind(id)
            .bind(user.name)
            .execute(&mut *tx)
            .await?;
        create_organization(&mut tx, organization, &format!("{}'s workspace", user.name), id).await?;
        tx.commit().await?;
        Ok(id)
    }

    pub async fn find_login(&self, email: &str) -> Result<Option<Login>> {
        let sql = "SELECT u.id, p.name, u.password_hash, u.email_verified_at IS NOT NULL AS email_verified
                   FROM users u JOIN user_profiles p ON p.user_id = u.id WHERE u.email = $1";
        Ok(sqlx::query_as(sql).bind(email).fetch_optional(&self.pool).await?)
    }

    pub async fn password_hash(&self, user: Uuid) -> Result<Option<String>> {
        let sql = "SELECT password_hash FROM users WHERE id = $1";
        Ok(sqlx::query_scalar(sql).bind(user).fetch_one(&self.pool).await?)
    }

    pub async fn me(&self, user: Uuid) -> Result<Option<Me>> {
        let query = json_rows!(
            "SELECT u.id, u.email, u.email_verified_at IS NOT NULL AS email_verified,
                    u.password_hash IS NOT NULL AS has_password, p.name, p.headline, p.theme,
                    COALESCE((SELECT jsonb_agg(jsonb_build_object('id', o.id, 'name', o.name, 'role', m.role)
                                               ORDER BY m.joined_at, o.id)
                              FROM organization_members m JOIN organizations o ON o.id = m.organization_id
                              WHERE m.user_id = u.id), '[]') AS organizations
             FROM users u JOIN user_profiles p ON p.user_id = u.id WHERE u.id = $1"
        );
        maybe(query.bind(user), &self.pool).await
    }

    pub async fn update_profile(&self, user: Uuid, profile: &UpdateProfile) -> Result<()> {
        let result =
            sqlx::query("UPDATE user_profiles SET name = $2, headline = $3, theme = $4 WHERE user_id = $1")
                .bind(user)
                .bind(profile.name.trim())
                .bind(profile.headline.trim())
                .bind(profile.theme.as_str())
                .execute(&self.pool)
                .await?;
        changed(result)
    }

    /// Sets a password and signs out every device except `keep`.
    pub async fn set_password(&self, user: Uuid, hash: &str, keep: Option<Uuid>) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("UPDATE users SET password_hash = $2 WHERE id = $1")
            .bind(user)
            .bind(hash)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "UPDATE refresh_tokens SET revoked_at = now()
             WHERE user_id = $1 AND revoked_at IS NULL AND family_id IS DISTINCT FROM $2",
        )
        .bind(user)
        .bind(keep)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn mark_verified(&self, user: Uuid) -> Result<()> {
        sqlx::query("UPDATE users SET email_verified_at = COALESCE(email_verified_at, now()) WHERE id = $1")
            .bind(user)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Hands an unverified account to the person who has just proved they own its
    /// address. Whoever registered it earlier may be someone else, so their
    /// password and sign-ins are removed.
    pub async fn claim_unverified(&self, user: Uuid) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let result = sqlx::query(
            "UPDATE users SET password_hash = NULL, email_verified_at = now() WHERE id = $1 AND email_verified_at IS NULL",
        )
        .bind(user)
        .execute(&mut *tx)
        .await?;
        if result.rows_affected() > 0 {
            sqlx::query("DELETE FROM refresh_tokens WHERE user_id = $1").bind(user).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Deletes the account and organizations nobody else belongs to. Returns the
    /// storage keys of files that went with them.
    pub async fn delete_user(&self, user: Uuid) -> Result<Vec<String>> {
        let mut tx = self.pool.begin().await?;
        let stranded: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                SELECT 1 FROM organization_members m WHERE m.user_id = $1 AND m.role = 'owner'
                  AND NOT EXISTS (SELECT 1 FROM organization_members o WHERE o.organization_id = m.organization_id
                                  AND o.user_id <> $1 AND o.role = 'owner')
                  AND EXISTS (SELECT 1 FROM organization_members o WHERE o.organization_id = m.organization_id
                              AND o.user_id <> $1))",
        )
        .bind(user)
        .fetch_one(&mut *tx)
        .await?;
        if stranded {
            return Err(DbError::Conflict("Make someone else an owner of your shared organizations first."));
        }
        let alone: Vec<Uuid> = sqlx::query_scalar(
            "SELECT organization_id FROM organization_members m WHERE user_id = $1
             AND NOT EXISTS (SELECT 1 FROM organization_members o WHERE o.organization_id = m.organization_id
                             AND o.user_id <> $1)",
        )
        .bind(user)
        .fetch_all(&mut *tx)
        .await?;
        let mut files = Vec::new();
        for organization in alone {
            files.extend(crate::workspace::organization_files(&mut *tx, organization).await?);
            sqlx::query("DELETE FROM organizations WHERE id = $1")
                .bind(organization)
                .execute(&mut *tx)
                .await?;
        }
        changed(sqlx::query("DELETE FROM users WHERE id = $1").bind(user).execute(&mut *tx).await?)?;
        tx.commit().await?;
        Ok(files)
    }

    pub async fn find_oauth_user(&self, provider: &str, provider_user: &str) -> Result<Option<Uuid>> {
        let sql = "SELECT user_id FROM oauth_accounts WHERE provider = $1 AND provider_user_id = $2";
        Ok(sqlx::query_scalar(sql).bind(provider).bind(provider_user).fetch_optional(&self.pool).await?)
    }

    pub async fn link_oauth(&self, user: Uuid, provider: &str, provider_user: &str) -> Result<()> {
        sqlx::query(
            "INSERT INTO oauth_accounts (provider, provider_user_id, user_id) VALUES ($1, $2, $3)
             ON CONFLICT DO NOTHING",
        )
        .bind(provider)
        .bind(provider_user)
        .bind(user)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Signs in a device and returns its token family.
    pub async fn start_refresh_family(&self, user: Uuid, token: NewRefreshToken<'_>) -> Result<Uuid> {
        let family = new_id();
        insert_refresh(&self.pool, user, family, &token).await?;
        Ok(family)
    }

    pub async fn rotate_refresh(&self, old: &[u8], next: NewRefreshToken<'_>) -> Result<Rotation> {
        #[derive(sqlx::FromRow)]
        struct Row {
            id: Uuid,
            family_id: Uuid,
            user_id: Uuid,
            expires_at: DateTime<Utc>,
            used_at: Option<DateTime<Utc>>,
            revoked_at: Option<DateTime<Utc>>,
        }
        let mut tx = self.pool.begin().await?;
        let row: Option<Row> = sqlx::query_as(
            "SELECT id, family_id, user_id, expires_at, used_at, revoked_at FROM refresh_tokens
             WHERE token_hash = $1 FOR UPDATE",
        )
        .bind(old)
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row else { return Ok(Rotation::Invalid) };
        let now = Utc::now();
        if row.revoked_at.is_some() || row.expires_at <= now {
            return Ok(Rotation::Invalid);
        }
        if row.used_at.is_some_and(|used| now - used > REPLAY_GRACE) {
            sqlx::query(
                "UPDATE refresh_tokens SET revoked_at = now() WHERE family_id = $1 AND revoked_at IS NULL",
            )
            .bind(row.family_id)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            return Ok(Rotation::Replayed { user: row.user_id });
        }
        sqlx::query("UPDATE refresh_tokens SET used_at = COALESCE(used_at, now()) WHERE id = $1")
            .bind(row.id)
            .execute(&mut *tx)
            .await?;
        insert_refresh(&mut *tx, row.user_id, row.family_id, &next).await?;
        tx.commit().await?;
        Ok(Rotation::Rotated { user: row.user_id, family: row.family_id })
    }

    /// Whether a device is still signed in. Checked on each request, so signing
    /// out takes effect at once instead of when the access token expires.
    pub async fn is_family_active(&self, user: Uuid, family: Uuid) -> Result<bool> {
        let sql = "SELECT EXISTS (SELECT 1 FROM refresh_tokens
                   WHERE family_id = $1 AND user_id = $2 AND revoked_at IS NULL AND expires_at > now())";
        Ok(sqlx::query_scalar(sql).bind(family).bind(user).fetch_one(&self.pool).await?)
    }

    pub async fn revoke_family_by_token(&self, hash: &[u8]) -> Result<()> {
        sqlx::query(
            "UPDATE refresh_tokens SET revoked_at = now() WHERE revoked_at IS NULL
             AND family_id = (SELECT family_id FROM refresh_tokens WHERE token_hash = $1)",
        )
        .bind(hash)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn revoke_family(&self, user: Uuid, family: Uuid) -> Result<()> {
        let result = sqlx::query(
            "UPDATE refresh_tokens SET revoked_at = now()
             WHERE user_id = $1 AND family_id = $2 AND revoked_at IS NULL",
        )
        .bind(user)
        .bind(family)
        .execute(&self.pool)
        .await?;
        changed(result)
    }

    pub async fn devices(&self, user: Uuid) -> Result<Vec<Device>> {
        let query = json_rows!(
            "SELECT DISTINCT ON (family_id) family_id AS id, user_agent, ip_address,
                    min(created_at) OVER (PARTITION BY family_id) AS signed_in_at, created_at AS last_used_at
             FROM refresh_tokens WHERE user_id = $1 AND revoked_at IS NULL AND expires_at > now()
             ORDER BY family_id DESC, created_at DESC"
        );
        all(query.bind(user), &self.pool).await
    }

    /// Replaces earlier tokens for the same purpose, and queues the mail that carries it, if any.
    pub async fn create_one_time_token(
        &self,
        user: Uuid,
        purpose: OneTimePurpose,
        hash: &[u8],
        lifetime: Duration,
        mail: Option<&Mail>,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query("DELETE FROM one_time_tokens WHERE user_id = $1 AND purpose = $2")
            .bind(user)
            .bind(purpose.as_str())
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO one_time_tokens (id, user_id, purpose, token_hash, expires_at) VALUES ($1, $2, $3, $4, $5)",
        )
        .bind(new_id())
        .bind(user)
        .bind(purpose.as_str())
        .bind(hash)
        .bind(Utc::now() + lifetime)
        .execute(&mut *tx)
        .await?;
        if let Some(mail) = mail {
            queue(&mut *tx, mail).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Uses up a token. A second call with the same token returns `None`.
    pub async fn consume_one_time_token(&self, purpose: OneTimePurpose, hash: &[u8]) -> Result<Option<Uuid>> {
        let sql = "UPDATE one_time_tokens SET used_at = now()
                   WHERE token_hash = $1 AND purpose = $2 AND used_at IS NULL AND expires_at > now()
                   RETURNING user_id";
        Ok(sqlx::query_scalar(sql).bind(hash).bind(purpose.as_str()).fetch_optional(&self.pool).await?)
    }

    pub async fn notifications(&self, user: Uuid, limit: i64) -> Result<Page<Notification>> {
        let query = json_rows!(
            "SELECT id, kind, title, body, link, read_at IS NOT NULL AS is_read, created_at
             FROM notifications WHERE user_id = $1 ORDER BY created_at DESC, id DESC LIMIT $2"
        );
        let items = all(query.bind(user).bind(limit), &self.pool).await?;
        // The total counts unread notifications, which is what the bell shows.
        let sql = "SELECT count(*) FROM notifications WHERE user_id = $1 AND read_at IS NULL";
        let total = sqlx::query_scalar(sql).bind(user).fetch_one(&self.pool).await?;
        Ok(Page { items, total })
    }

    /// Marks one notification as read, or all of them.
    pub async fn read_notifications(&self, user: Uuid, id: Option<Uuid>) -> Result<()> {
        sqlx::query(
            "UPDATE notifications SET read_at = now()
             WHERE user_id = $1 AND read_at IS NULL AND ($2::uuid IS NULL OR id = $2)",
        )
        .bind(user)
        .bind(id)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn create_support_ticket(&self, user: Uuid, ticket: &SupportRequest) -> Result<()> {
        sqlx::query("INSERT INTO support_tickets (id, user_id, topic, message) VALUES ($1, $2, $3, $4)")
            .bind(new_id())
            .bind(user)
            .bind(ticket.topic.trim())
            .bind(ticket.message.trim())
            .execute(&self.pool)
            .await?;
        Ok(())
    }
}

/// An organization always starts with its owner and one project.
pub(crate) async fn create_organization(
    tx: &mut sqlx::PgTransaction<'_>,
    id: Uuid,
    name: &str,
    owner: Uuid,
) -> Result<()> {
    sqlx::query("INSERT INTO organizations (id, name) VALUES ($1, $2)")
        .bind(id)
        .bind(name)
        .execute(&mut **tx)
        .await?;
    sqlx::query("INSERT INTO organization_members (organization_id, user_id, role) VALUES ($1, $2, 'owner')")
        .bind(id)
        .bind(owner)
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        "INSERT INTO projects (id, organization_id, name, created_by) VALUES ($1, $2, 'General', $3)",
    )
    .bind(new_id())
    .bind(id)
    .bind(owner)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn insert_refresh(
    db: impl sqlx::PgExecutor<'_>,
    user: Uuid,
    family: Uuid,
    token: &NewRefreshToken<'_>,
) -> Result<()> {
    sqlx::query(
        "INSERT INTO refresh_tokens (id, family_id, user_id, token_hash, user_agent, ip_address, expires_at)
         VALUES ($1, $2, $3, $4, left($5, 300), left($6, 64), $7)",
    )
    .bind(new_id())
    .bind(family)
    .bind(user)
    .bind(&token.hash)
    .bind(token.user_agent)
    .bind(token.ip_address)
    .bind(token.expires_at)
    .execute(db)
    .await?;
    Ok(())
}
