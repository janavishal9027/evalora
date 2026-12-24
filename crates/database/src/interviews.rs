use evalora_domain::api::{
    Interview, InterviewInput, InterviewSummary, Page, Question, QuestionCategory, QuestionInput,
};
use evalora_domain::{Difficulty, InterviewKind, InterviewStatus, QuestionKind};
use sqlx::PgTransaction;
use sqlx::types::Json;
use uuid::Uuid;

use crate::{Db, DbError, Result, Scope, all, changed, json_rows, like, maybe, new_id};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortBy {
    Created,
    Title,
    Status,
    Access,
    Channels,
    Questions,
    Sessions,
}

impl SortBy {
    const fn as_str(self) -> &'static str {
        match self {
            Self::Created => "created",
            Self::Title => "title",
            Self::Status => "status",
            Self::Access => "access",
            Self::Channels => "channels",
            Self::Questions => "questions",
            Self::Sessions => "sessions",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
    pub by: SortBy,
    pub descending: bool,
}

impl Sort {
    pub const NEWEST: Self = Self { by: SortBy::Created, descending: true };
}

impl Default for Sort {
    fn default() -> Self {
        Self::NEWEST
    }
}

#[derive(Debug, Clone, Default)]
pub struct InterviewFilter {
    pub search: String,
    pub project_id: Option<Uuid>,
    pub status: Option<InterviewStatus>,
    pub kind: Option<InterviewKind>,
    /// Only interviews created in the last so many days.
    pub days: Option<i32>,
    pub invite_only: Option<bool>,
    pub sort: Sort,
    pub limit: i64,
    pub offset: i64,
}

#[derive(Debug, Clone, Default)]
pub struct QuestionFilter {
    pub search: String,
    pub kind: Option<QuestionKind>,
    pub difficulty: Option<Difficulty>,
    pub category_id: Option<Uuid>,
    pub interview_id: Option<Uuid>,
    /// Only reusable questions that belong to no interview.
    pub library_only: bool,
    pub limit: i64,
    pub offset: i64,
}

/// Columns of `InterviewSummary`, from interviews `i`, settings `s` and project `p`.
/// Someone who was invited counts as a session before they start, as on the interview's page.
macro_rules! summary_columns {
    () => {
        "i.id, i.project_id, p.name AS project_name, i.title, i.description, i.kind, i.status, i.public_slug,
         s.invite_only, i.created_at,
         array_remove(ARRAY[CASE WHEN s.chat_enabled THEN 'chat' END, CASE WHEN s.voice_enabled THEN 'voice' END,
                            CASE WHEN s.video_enabled THEN 'video' END], NULL) AS channels,
         (SELECT count(*) FROM interview_questions q WHERE q.interview_id = i.id AND q.removed_at IS NULL) AS questions,
         (SELECT count(*) FROM interview_sessions x WHERE x.interview_id = i.id AND NOT x.is_preview)
         + (SELECT count(*) FROM candidate_invitations v WHERE v.interview_id = i.id AND v.revoked_at IS NULL
            AND NOT EXISTS (SELECT 1 FROM interview_sessions x WHERE x.invitation_id = v.id)) AS sessions,
         (SELECT avg(r.overall_score) FROM evaluation_reports r JOIN interview_sessions x ON x.id = r.session_id
          WHERE x.interview_id = i.id AND NOT x.is_preview) AS average_score"
    };
}

/// The whole interview as the builder edits it.
macro_rules! interview_select {
    ($where:literal) => {
        json_rows!(
            "SELECT i.id, i.organization_id, i.status, i.public_slug, i.created_at, i.updated_at, i.project_id,
                    i.title, i.description, i.objective, i.instructions, i.kind, i.job_title, i.job_description,
                    i.experience_level, i.skills, i.language,
                    (SELECT count(*) FROM interview_sessions x WHERE x.interview_id = i.id AND NOT x.is_preview) AS sessions,
                    to_jsonb(s) - 'interview_id' AS settings,
                    COALESCE((SELECT jsonb_agg(jsonb_build_object('name', c.name, 'description', c.description,
                                                                  'weight', c.weight) ORDER BY c.position)
                              FROM evaluation_criteria c WHERE c.interview_id = i.id), '[]') AS criteria,
                    COALESCE((SELECT jsonb_agg(to_jsonb(q) ORDER BY q.position) FROM interview_questions q
                              WHERE q.interview_id = i.id AND q.removed_at IS NULL), '[]') AS questions
             FROM interviews i JOIN interview_settings s ON s.interview_id = i.id WHERE ",
            $where
        )
    };
}

impl Db {
    pub async fn interviews(&self, scope: Scope, filter: &InterviewFilter) -> Result<Page<InterviewSummary>> {
        let query = json_rows!(
            "SELECT * FROM (SELECT ",
            summary_columns!(),
            " FROM interviews i
             JOIN interview_settings s ON s.interview_id = i.id
             JOIN projects p ON p.id = i.project_id
             JOIN project_roles($1, $2) a ON a.project_id = i.project_id
             WHERE i.organization_id = $1 AND a.role = ANY($3)
               AND ($4 = '%%' OR i.title ILIKE $4 OR i.job_title ILIKE $4 OR i.description ILIKE $4)
               AND ($5::uuid IS NULL OR i.project_id = $5)
               AND ($6::text IS NULL OR i.status = $6)
               AND ($7::text IS NULL OR i.kind = $7)
               AND ($8::integer IS NULL OR i.created_at >= now() - make_interval(days => $8))
               AND ($9::boolean IS NULL OR s.invite_only = $9)) x
             ORDER BY CASE WHEN NOT $11 THEN CASE $10 WHEN 'title' THEN lower(title) WHEN 'status' THEN status
                                                      WHEN 'channels' THEN array_to_string(channels, ' ') END END,
                      CASE WHEN $11 THEN CASE $10 WHEN 'title' THEN lower(title) WHEN 'status' THEN status
                                                  WHEN 'channels' THEN array_to_string(channels, ' ') END END DESC,
                      CASE $10 WHEN 'created' THEN EXTRACT(EPOCH FROM created_at) WHEN 'questions' THEN questions
                               WHEN 'sessions' THEN sessions WHEN 'access' THEN invite_only::integer END
                          * CASE WHEN $11 THEN -1 ELSE 1 END,
                      created_at DESC, id
             LIMIT $12 OFFSET $13"
        );
        let items = all(
            query
                .bind(scope.organization_id)
                .bind(scope.viewer)
                .bind(scope.roles())
                .bind(like(&filter.search))
                .bind(filter.project_id)
                .bind(filter.status.map(InterviewStatus::as_str))
                .bind(filter.kind.map(InterviewKind::as_str))
                .bind(filter.days)
                .bind(filter.invite_only)
                .bind(filter.sort.by.as_str())
                .bind(filter.sort.descending)
                .bind(filter.limit)
                .bind(filter.offset),
            &self.pool,
        )
        .await?;
        let total = sqlx::query_scalar(
            "SELECT count(*) FROM interviews i JOIN project_roles($1, $2) a ON a.project_id = i.project_id
             JOIN interview_settings s ON s.interview_id = i.id
             WHERE i.organization_id = $1 AND a.role = ANY($3)
               AND ($4 = '%%' OR i.title ILIKE $4 OR i.job_title ILIKE $4 OR i.description ILIKE $4)
               AND ($5::uuid IS NULL OR i.project_id = $5)
               AND ($6::text IS NULL OR i.status = $6)
               AND ($7::text IS NULL OR i.kind = $7)
               AND ($8::integer IS NULL OR i.created_at >= now() - make_interval(days => $8))
               AND ($9::boolean IS NULL OR s.invite_only = $9)",
        )
        .bind(scope.organization_id)
        .bind(scope.viewer)
        .bind(scope.roles())
        .bind(like(&filter.search))
        .bind(filter.project_id)
        .bind(filter.status.map(InterviewStatus::as_str))
        .bind(filter.kind.map(InterviewKind::as_str))
        .bind(filter.days)
        .bind(filter.invite_only)
        .fetch_one(&self.pool)
        .await?;
        Ok(Page { items, total })
    }

    pub async fn interview(&self, id: Uuid) -> Result<Interview> {
        maybe(interview_select!("i.id = $1").bind(id), &self.pool).await?.ok_or(DbError::NotFound)
    }

    pub async fn interview_by_slug(&self, slug: &str) -> Result<Interview> {
        maybe(interview_select!("i.public_slug = $1").bind(slug), &self.pool).await?.ok_or(DbError::NotFound)
    }

    pub async fn create_interview(
        &self,
        organization: Uuid,
        user: Uuid,
        input: &InterviewInput,
        slug: &str,
    ) -> Result<Uuid> {
        let id = new_id();
        let mut tx = self.pool.begin().await?;
        check_project(&mut tx, input.project_id, organization).await?;
        sqlx::query(
            "INSERT INTO interviews (id, organization_id, project_id, created_by, title, language, public_slug)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(id)
        .bind(organization)
        .bind(input.project_id)
        .bind(user)
        .bind(input.title.trim())
        .bind(&input.language)
        .bind(slug)
        .execute(&mut *tx)
        .await?;
        sqlx::query("INSERT INTO interview_settings (interview_id) VALUES ($1)")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        write_interview(&mut tx, id, organization, input).await?;
        tx.commit().await?;
        Ok(id)
    }

    pub async fn update_interview(&self, id: Uuid, organization: Uuid, input: &InterviewInput) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        check_project(&mut tx, input.project_id, organization).await?;
        write_interview(&mut tx, id, organization, input).await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn set_interview_status(&self, id: Uuid, status: InterviewStatus) -> Result<()> {
        let sql = "UPDATE interviews SET status = $2 WHERE id = $1";
        changed(sqlx::query(sql).bind(id).bind(status.as_str()).execute(&self.pool).await?)
    }

    /// Returns the storage keys of recordings that went with it.
    pub async fn delete_interview(&self, id: Uuid) -> Result<Vec<String>> {
        let mut tx = self.pool.begin().await?;
        let files = sqlx::query_scalar(
            "SELECT r.storage_key FROM session_recordings r JOIN interview_sessions s ON s.id = r.session_id
             WHERE s.interview_id = $1",
        )
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
        changed(sqlx::query("DELETE FROM interviews WHERE id = $1").bind(id).execute(&mut *tx).await?)?;
        tx.commit().await?;
        Ok(files)
    }

    pub async fn questions(
        &self,
        scope: Scope,
        org_role_allows: bool,
        filter: &QuestionFilter,
    ) -> Result<Page<Question>> {
        let query = json_rows!(
            "SELECT q.*, i.title AS interview_title, c.name AS category FROM interview_questions q
             LEFT JOIN interviews i ON i.id = q.interview_id
             LEFT JOIN question_categories c ON c.id = q.category_id
             LEFT JOIN project_roles($1, $2) a ON a.project_id = i.project_id
             WHERE q.organization_id = $1 AND q.removed_at IS NULL
               AND CASE WHEN q.interview_id IS NULL THEN $4 ELSE a.role = ANY($3) END
               AND ($5 = '%%' OR q.text ILIKE $5 OR q.section ILIKE $5)
               AND ($6::text IS NULL OR q.kind = $6)
               AND ($7::text IS NULL OR q.difficulty = $7)
               AND ($8::uuid IS NULL OR q.category_id = $8)
               AND ($9::uuid IS NULL OR q.interview_id = $9)
               AND (NOT $10 OR q.interview_id IS NULL)
             ORDER BY q.created_at DESC, q.position, q.id LIMIT $11 OFFSET $12"
        );
        let items = all(
            query
                .bind(scope.organization_id)
                .bind(scope.viewer)
                .bind(scope.roles())
                .bind(org_role_allows)
                .bind(like(&filter.search))
                .bind(filter.kind.map(QuestionKind::as_str))
                .bind(filter.difficulty.map(Difficulty::as_str))
                .bind(filter.category_id)
                .bind(filter.interview_id)
                .bind(filter.library_only)
                .bind(filter.limit)
                .bind(filter.offset),
            &self.pool,
        )
        .await?;
        let total = sqlx::query_scalar(
            "SELECT count(*) FROM interview_questions q
             LEFT JOIN interviews i ON i.id = q.interview_id
             LEFT JOIN project_roles($1, $2) a ON a.project_id = i.project_id
             WHERE q.organization_id = $1 AND q.removed_at IS NULL
               AND CASE WHEN q.interview_id IS NULL THEN $4 ELSE a.role = ANY($3) END
               AND ($5 = '%%' OR q.text ILIKE $5 OR q.section ILIKE $5)
               AND ($6::text IS NULL OR q.kind = $6)
               AND ($7::text IS NULL OR q.difficulty = $7)
               AND ($8::uuid IS NULL OR q.category_id = $8)
               AND ($9::uuid IS NULL OR q.interview_id = $9)
               AND (NOT $10 OR q.interview_id IS NULL)",
        )
        .bind(scope.organization_id)
        .bind(scope.viewer)
        .bind(scope.roles())
        .bind(org_role_allows)
        .bind(like(&filter.search))
        .bind(filter.kind.map(QuestionKind::as_str))
        .bind(filter.difficulty.map(Difficulty::as_str))
        .bind(filter.category_id)
        .bind(filter.interview_id)
        .bind(filter.library_only)
        .fetch_one(&self.pool)
        .await?;
        Ok(Page { items, total })
    }

    pub async fn question(&self, id: Uuid) -> Result<Question> {
        let query = json_rows!(
            "SELECT q.*, i.title AS interview_title, c.name AS category FROM interview_questions q
             LEFT JOIN interviews i ON i.id = q.interview_id
             LEFT JOIN question_categories c ON c.id = q.category_id WHERE q.id = $1 AND q.removed_at IS NULL"
        );
        maybe(query.bind(id), &self.pool).await?.ok_or(DbError::NotFound)
    }

    /// Adds a question to the library, or to the end of an interview.
    pub async fn create_question(
        &self,
        organization: Uuid,
        interview: Option<Uuid>,
        input: &QuestionInput,
    ) -> Result<Uuid> {
        let mut tx = self.pool.begin().await?;
        let position: i32 = sqlx::query_scalar(
            "SELECT COALESCE(max(position) + 1, 0) FROM interview_questions WHERE interview_id = $1",
        )
        .bind(interview)
        .fetch_one(&mut *tx)
        .await?;
        let input = QuestionInput { id: None, ..input.clone() };
        let id = write_question(&mut tx, organization, interview, position, &input).await?;
        tx.commit().await?;
        Ok(id)
    }

    pub async fn update_question(&self, id: Uuid, organization: Uuid, input: &QuestionInput) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let row: Option<(Option<Uuid>, i32)> = sqlx::query_as(
            "SELECT interview_id, position FROM interview_questions
             WHERE id = $1 AND organization_id = $2 AND removed_at IS NULL FOR UPDATE",
        )
        .bind(id)
        .bind(organization)
        .fetch_optional(&mut *tx)
        .await?;
        let (interview, position) = row.ok_or(DbError::NotFound)?;
        let input = QuestionInput { id: Some(id), ..input.clone() };
        write_question(&mut tx, organization, interview, position, &input).await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn delete_question(&self, id: Uuid) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        remove_questions(&mut tx, &[id]).await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn question_categories(&self, organization: Uuid) -> Result<Vec<QuestionCategory>> {
        let query = json_rows!(
            "SELECT c.id, c.name, (SELECT count(*) FROM interview_questions q
                                   WHERE q.category_id = c.id AND q.removed_at IS NULL) AS questions
             FROM question_categories c WHERE c.organization_id = $1 ORDER BY lower(c.name)"
        );
        all(query.bind(organization), &self.pool).await
    }

    pub async fn create_category(&self, organization: Uuid, name: &str) -> Result<QuestionCategory> {
        let id = new_id();
        sqlx::query("INSERT INTO question_categories (id, organization_id, name) VALUES ($1, $2, $3)")
            .bind(id)
            .bind(organization)
            .bind(name)
            .execute(&self.pool)
            .await?;
        Ok(QuestionCategory { id, name: name.into(), questions: 0 })
    }

    pub async fn delete_category(&self, organization: Uuid, id: Uuid) -> Result<()> {
        let sql = "DELETE FROM question_categories WHERE id = $1 AND organization_id = $2";
        changed(sqlx::query(sql).bind(id).bind(organization).execute(&self.pool).await?)
    }
}

async fn check_project(tx: &mut PgTransaction<'_>, project: Uuid, organization: Uuid) -> Result<()> {
    let sql = "SELECT archived_at IS NOT NULL FROM projects WHERE id = $1 AND organization_id = $2";
    let archived: Option<bool> =
        sqlx::query_scalar(sql).bind(project).bind(organization).fetch_optional(&mut **tx).await?;
    match archived {
        None => Err(DbError::NotFound),
        Some(true) => Err(DbError::Conflict("This project is archived.")),
        Some(false) => Ok(()),
    }
}

async fn write_interview(
    tx: &mut PgTransaction<'_>,
    id: Uuid,
    organization: Uuid,
    input: &InterviewInput,
) -> Result<()> {
    let result = sqlx::query(
        "UPDATE interviews SET project_id = $3, title = $4, description = $5, objective = $6, instructions = $7,
                kind = $8, job_title = $9, job_description = $10, experience_level = $11, skills = $12, language = $13
         WHERE id = $1 AND organization_id = $2",
    )
    .bind(id)
    .bind(organization)
    .bind(input.project_id)
    .bind(input.title.trim())
    .bind(input.description.trim())
    .bind(input.objective.trim())
    .bind(input.instructions.trim())
    .bind(input.kind.as_str())
    .bind(input.job_title.trim())
    .bind(input.job_description.trim())
    .bind(input.experience_level.trim())
    .bind(&input.skills)
    .bind(&input.language)
    .execute(&mut **tx)
    .await?;
    changed(result)?;

    let settings = &input.settings;
    sqlx::query(
        "UPDATE interview_settings SET ai_name = $2, ai_persona = $3, ai_tone = $4, follow_up_depth = $5,
                target_minutes = $6, chat_enabled = $7, voice_enabled = $8, video_enabled = $9, invite_only = $10,
                recording_enabled = $11, integrity_enabled = $12, require_fullscreen = $13,
                anti_cheating_enabled = $14
         WHERE interview_id = $1",
    )
    .bind(id)
    .bind(settings.ai_name.trim())
    .bind(settings.ai_persona.trim())
    .bind(settings.ai_tone.as_str())
    .bind(settings.follow_up_depth.as_str())
    .bind(settings.target_minutes)
    .bind(settings.chat_enabled)
    .bind(settings.voice_enabled)
    .bind(settings.video_enabled)
    .bind(settings.invite_only)
    .bind(settings.recording_enabled)
    .bind(settings.integrity_enabled)
    .bind(settings.require_fullscreen)
    .bind(settings.anti_cheating_enabled)
    .execute(&mut **tx)
    .await?;

    sqlx::query("DELETE FROM evaluation_criteria WHERE interview_id = $1")
        .bind(id)
        .execute(&mut **tx)
        .await?;
    for (position, criterion) in (0i32..).zip(&input.criteria) {
        sqlx::query(
            "INSERT INTO evaluation_criteria (id, interview_id, name, description, weight, position)
             VALUES ($1, $2, $3, $4, $5, $6)",
        )
        .bind(new_id())
        .bind(id)
        .bind(criterion.name.trim())
        .bind(criterion.description.trim())
        .bind(criterion.weight)
        .bind(position)
        .execute(&mut **tx)
        .await?;
    }

    let mut kept = Vec::with_capacity(input.questions.len());
    for (position, question) in (0i32..).zip(&input.questions) {
        kept.push(write_question(tx, organization, Some(id), position, question).await?);
    }
    let dropped: Vec<Uuid> = sqlx::query_scalar(
        "SELECT id FROM interview_questions WHERE interview_id = $1 AND removed_at IS NULL AND id <> ALL($2)",
    )
    .bind(id)
    .bind(&kept)
    .fetch_all(&mut **tx)
    .await?;
    remove_questions(tx, &dropped).await
}

/// Updates the question when its ID belongs to this interview, and inserts it
/// otherwise. An ID copied from elsewhere therefore creates a new question.
async fn write_question(
    tx: &mut PgTransaction<'_>,
    organization: Uuid,
    interview: Option<Uuid>,
    position: i32,
    question: &QuestionInput,
) -> Result<Uuid> {
    const UPDATE: &str = "UPDATE interview_questions SET position = $4, section = $5, kind = $6, difficulty = $7,
            text = $8, description = $9, options = $10, expected_answer = $11, rubric = $12, follow_up_prompts = $13,
            starter_language = $14, starter_code = $15, test_cases = $16, is_required = $18,
            category_id = (SELECT id FROM question_categories WHERE id = $17 AND organization_id = $2)
        WHERE id = $1 AND organization_id = $2 AND interview_id IS NOT DISTINCT FROM $3 AND removed_at IS NULL";
    const INSERT: &str = "INSERT INTO interview_questions (id, organization_id, interview_id, position, section, kind,
            difficulty, text, description, options, expected_answer, rubric, follow_up_prompts, starter_language,
            starter_code, test_cases, category_id, is_required)
        VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15, $16,
                (SELECT id FROM question_categories WHERE id = $17 AND organization_id = $2), $18)";
    let fresh = new_id();
    let attempts = question.id.map(|id| (UPDATE, id)).into_iter().chain([(INSERT, fresh)]);
    for (sql, id) in attempts {
        let result = sqlx::query(sql)
            .bind(id)
            .bind(organization)
            .bind(interview)
            .bind(position)
            .bind(question.section.trim())
            .bind(question.kind.as_str())
            .bind(question.difficulty.as_str())
            .bind(question.text.trim())
            .bind(question.description.trim())
            .bind(Json(&question.options))
            .bind(question.expected_answer.trim())
            .bind(question.rubric.trim())
            .bind(Json(&question.follow_up_prompts))
            .bind(&question.starter_language)
            .bind(&question.starter_code)
            .bind(Json(&question.test_cases))
            .bind(question.category_id)
            .bind(question.is_required)
            .execute(&mut **tx)
            .await?;
        if result.rows_affected() > 0 {
            return Ok(id);
        }
    }
    Err(DbError::NotFound)
}

/// Deletes questions, but only hides those with answers.
async fn remove_questions(tx: &mut PgTransaction<'_>, ids: &[Uuid]) -> Result<()> {
    sqlx::query(
        "DELETE FROM interview_questions q WHERE id = ANY($1)
           AND NOT EXISTS (SELECT 1 FROM session_answers WHERE question_id = q.id)
           AND NOT EXISTS (SELECT 1 FROM session_messages WHERE question_id = q.id)
           AND NOT EXISTS (SELECT 1 FROM practice_attempts WHERE question_id = q.id)",
    )
    .bind(ids)
    .execute(&mut **tx)
    .await?;
    sqlx::query("UPDATE interview_questions SET removed_at = now() WHERE id = ANY($1)")
        .bind(ids)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
