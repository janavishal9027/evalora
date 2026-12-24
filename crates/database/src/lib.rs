//! PostgreSQL access. All SQL in Evalora lives in this crate.
//!
//! Most queries return rows as JSON that deserializes straight into the API
//! types of `evalora-domain`, so each shape is defined once. The integration
//! tests run every query against a real server.

mod access;
mod accounts;
mod candidates;
mod dashboard;
mod interviews;
mod outbox;
mod practice;
mod sessions;
mod workspace;

use serde::de::DeserializeOwned;
use sqlx::postgres::{PgPoolOptions, Postgres};
use sqlx::types::Json;
use sqlx::{PgExecutor, PgPool};

pub use access::{Access, Scope};
pub use accounts::{Login, NewRefreshToken, NewUser, OneTimePurpose, Rotation};
pub use candidates::{
    InvitationRow, NewInvitation, ParticipantFilter, ParticipantRow, ParticipantTotals, PublicInvitation,
};
pub use interviews::{InterviewFilter, QuestionFilter, Sort, SortBy};
pub use outbox::{DueReminder, Mail, QueuedMail};
pub use practice::PracticeRow;
pub use sessions::{NewMessage, NewSession, SessionFilter, SessionRow, StoredRecording, TurnWrite};
pub use workspace::{AuditRecord, KeyOwner, ProviderRow};

pub static MIGRATOR: sqlx::migrate::Migrator = sqlx::migrate!("../../migrations");

#[derive(Debug, thiserror::Error)]
pub enum DbError {
    #[error("not found")]
    NotFound,
    /// A rule of the data was broken. The text can be shown to the user.
    #[error("{0}")]
    Conflict(&'static str),
    #[error(transparent)]
    Sqlx(sqlx::Error),
}

impl From<sqlx::Error> for DbError {
    fn from(error: sqlx::Error) -> Self {
        if matches!(error, sqlx::Error::RowNotFound) {
            return Self::NotFound;
        }
        let constraint = error.as_database_error().and_then(|e| e.constraint());
        match constraint {
            Some("users_email_key") => Self::Conflict("An account with this email already exists."),
            Some("team_invitations_pending_key") => {
                Self::Conflict("This person already has a pending invitation.")
            }
            Some("candidates_org_email_key") => Self::Conflict("A candidate with this email already exists."),
            Some("candidate_invitations_interview_id_candidate_id_key") => {
                Self::Conflict("This candidate is already invited to this interview.")
            }
            Some("question_categories_organization_id_name_key") => {
                Self::Conflict("A category with this name already exists.")
            }
            Some("interview_sessions_invitation_id_key") => {
                Self::Conflict("This invitation has already been used.")
            }
            Some("session_recordings_session_id_kind_segment_index_key") => {
                Self::Conflict("This recording segment was already uploaded.")
            }
            _ => Self::Sqlx(error),
        }
    }
}

pub type Result<T> = std::result::Result<T, DbError>;

#[derive(Clone)]
pub struct Db {
    pool: PgPool,
}

impl Db {
    pub async fn connect(url: &str, max_connections: u32) -> Result<Self> {
        let pool = PgPoolOptions::new()
            .max_connections(max_connections)
            .acquire_timeout(std::time::Duration::from_secs(10))
            .connect(url)
            .await?;
        Ok(Self { pool })
    }

    pub fn from_pool(pool: PgPool) -> Self {
        Self { pool }
    }

    pub async fn migrate(&self) -> std::result::Result<(), sqlx::migrate::MigrateError> {
        MIGRATOR.run(&self.pool).await
    }

    pub async fn ping(&self) -> Result<()> {
        sqlx::query("SELECT 1").execute(&self.pool).await?;
        Ok(())
    }
}

type JsonQuery<'q, T> =
    sqlx::query::QueryScalar<'q, Postgres, Json<T>, <Postgres as sqlx::Database>::Arguments>;

/// Wraps a literal SELECT so that each row arrives as one JSON object.
macro_rules! json_rows {
    ($($sql:expr),+ $(,)?) => {
        sqlx::query_scalar(concat!("SELECT to_jsonb(t) FROM (", $($sql,)+ ") t"))
    };
}
pub(crate) use json_rows;

pub(crate) async fn all<'e, T>(query: JsonQuery<'_, T>, db: impl PgExecutor<'e>) -> Result<Vec<T>>
where
    T: DeserializeOwned + Send + Unpin + 'static,
{
    Ok(query.fetch_all(db).await?.into_iter().map(|row| row.0).collect())
}

pub(crate) async fn maybe<'e, T>(query: JsonQuery<'_, T>, db: impl PgExecutor<'e>) -> Result<Option<T>>
where
    T: DeserializeOwned + Send + Unpin + 'static,
{
    Ok(query.fetch_optional(db).await?.map(|row| row.0))
}

/// Turns "no row changed" into `NotFound`.
pub(crate) fn changed(result: sqlx::postgres::PgQueryResult) -> Result<()> {
    if result.rows_affected() == 0 { Err(DbError::NotFound) } else { Ok(()) }
}

/// Makes `%` and `_` in a search match themselves.
pub(crate) fn like(search: &str) -> String {
    let escaped = search.trim().replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    format!("%{escaped}%")
}

pub(crate) fn new_id() -> uuid::Uuid {
    uuid::Uuid::now_v7()
}
