use evalora_domain::Channel;
use evalora_domain::api::{
    AnswerBankInput, Feedback, Page, PracticeAttempt, PracticeSummary, SavedAnswer, StartPractice,
};
use sqlx::types::Json;
use uuid::Uuid;

use crate::{Db, DbError, Result, all, changed, json_rows, like, maybe, new_id};

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PracticeRow {
    pub id: Uuid,
    pub interview_id: Uuid,
    pub organization_id: Uuid,
    #[sqlx(try_from = "String")]
    pub channel: Channel,
    pub company: String,
    pub job_description: String,
    pub resume_text: String,
}

macro_rules! practice_select {
    ($rest:literal) => {
        json_rows!(
            "SELECT p.id, p.interview_id, i.title AS interview_title, p.channel, p.started_at,
                    p.completed_at IS NOT NULL AS is_complete,
                    (SELECT count(*) FROM interview_questions q WHERE q.interview_id = p.interview_id
                     AND q.removed_at IS NULL) AS questions,
                    (SELECT count(DISTINCT question_id) FROM practice_attempts a WHERE a.practice_session_id = p.id) AS answered,
                    (SELECT avg(best) FROM (SELECT max(score) AS best FROM practice_attempts a
                                            WHERE a.practice_session_id = p.id GROUP BY question_id) b) AS average_score
             FROM practice_sessions p JOIN interviews i ON i.id = p.interview_id WHERE ",
            $rest
        )
    };
}

impl Db {
    pub async fn practice_sessions(
        &self,
        user: Uuid,
        interview: Option<Uuid>,
        limit: i64,
        offset: i64,
    ) -> Result<Page<PracticeSummary>> {
        let query = practice_select!(
            "p.user_id = $1 AND ($2::uuid IS NULL OR p.interview_id = $2)
             ORDER BY p.started_at DESC, p.id LIMIT $3 OFFSET $4"
        );
        let items = all(query.bind(user).bind(interview).bind(limit).bind(offset), &self.pool).await?;
        let sql = "SELECT count(*) FROM practice_sessions WHERE user_id = $1 AND ($2::uuid IS NULL OR interview_id = $2)";
        let total = sqlx::query_scalar(sql).bind(user).bind(interview).fetch_one(&self.pool).await?;
        Ok(Page { items, total })
    }

    pub async fn practice_summary(&self, user: Uuid, id: Uuid) -> Result<PracticeSummary> {
        let query = practice_select!("p.user_id = $1 AND p.id = $2");
        maybe(query.bind(user).bind(id), &self.pool).await?.ok_or(DbError::NotFound)
    }

    pub async fn practice_row(&self, user: Uuid, id: Uuid) -> Result<PracticeRow> {
        let sql = "SELECT p.id, p.interview_id, i.organization_id, p.channel, p.company, p.job_description, p.resume_text
                   FROM practice_sessions p JOIN interviews i ON i.id = p.interview_id
                   WHERE p.user_id = $1 AND p.id = $2";
        Ok(sqlx::query_as(sql).bind(user).bind(id).fetch_one(&self.pool).await?)
    }

    pub async fn start_practice(&self, user: Uuid, input: &StartPractice) -> Result<Uuid> {
        let id = new_id();
        sqlx::query(
            "INSERT INTO practice_sessions (id, user_id, interview_id, channel, company, job_description, resume_text)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(id)
        .bind(user)
        .bind(input.interview_id)
        .bind(input.channel.as_str())
        .bind(input.company.trim())
        .bind(input.job_description.trim())
        .bind(input.resume_text.trim())
        .execute(&self.pool)
        .await?;
        Ok(id)
    }

    pub async fn practice_attempts(&self, session: Uuid) -> Result<Vec<PracticeAttempt>> {
        let query = json_rows!(
            "SELECT id, question_id, attempt_number, answer_text, score, feedback, created_at
             FROM practice_attempts WHERE practice_session_id = $1 ORDER BY created_at, id"
        );
        all(query.bind(session), &self.pool).await
    }

    pub async fn add_attempt(
        &self,
        session: Uuid,
        question: Uuid,
        answer: &str,
        feedback: Option<&Feedback>,
    ) -> Result<PracticeAttempt> {
        let id = new_id();
        let mut tx = self.pool.begin().await?;
        // Locks the practice session, so attempt numbers cannot collide.
        let result = sqlx::query("UPDATE practice_sessions SET last_activity_at = now() WHERE id = $1")
            .bind(session)
            .execute(&mut *tx)
            .await?;
        changed(result)?;
        let (attempt_number, created_at) = sqlx::query_as(
            "INSERT INTO practice_attempts (id, practice_session_id, question_id, attempt_number, answer_text, score, feedback)
             VALUES ($1, $2, $3, (SELECT COALESCE(max(attempt_number), 0) + 1 FROM practice_attempts
                                  WHERE practice_session_id = $2 AND question_id = $3), $4, $5, $6)
             RETURNING attempt_number, created_at",
        )
        .bind(id)
        .bind(session)
        .bind(question)
        .bind(answer)
        .bind(feedback.map(|f| f.score))
        .bind(feedback.map(Json))
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(PracticeAttempt {
            id,
            question_id: question,
            attempt_number,
            answer_text: answer.to_owned(),
            score: feedback.map(|f| f.score),
            feedback: feedback.cloned(),
            created_at,
        })
    }

    pub async fn complete_practice(&self, user: Uuid, id: Uuid) -> Result<()> {
        let sql = "UPDATE practice_sessions SET completed_at = COALESCE(completed_at, now()) WHERE user_id = $1 AND id = $2";
        changed(sqlx::query(sql).bind(user).bind(id).execute(&self.pool).await?)
    }

    pub async fn delete_practice(&self, user: Uuid, id: Uuid) -> Result<()> {
        let sql = "DELETE FROM practice_sessions WHERE user_id = $1 AND id = $2";
        changed(sqlx::query(sql).bind(user).bind(id).execute(&self.pool).await?)
    }

    pub async fn saved_answers(
        &self,
        user: Uuid,
        search: &str,
        category: Option<&str>,
        limit: i64,
        offset: i64,
    ) -> Result<Page<SavedAnswer>> {
        let query = json_rows!(
            "SELECT id, question_text, answer_text, category, skills, updated_at FROM answer_bank
             WHERE user_id = $1 AND ($2 = '%%' OR question_text ILIKE $2 OR answer_text ILIKE $2 OR category ILIKE $2
                                     OR array_to_string(skills, ' ') ILIKE $2)
               AND ($3::text IS NULL OR category = $3)
             ORDER BY updated_at DESC, id LIMIT $4 OFFSET $5"
        );
        let items = all(
            query.bind(user).bind(like(search)).bind(category.map(str::to_owned)).bind(limit).bind(offset),
            &self.pool,
        )
        .await?;
        let total = sqlx::query_scalar(
            "SELECT count(*) FROM answer_bank
             WHERE user_id = $1 AND ($2 = '%%' OR question_text ILIKE $2 OR answer_text ILIKE $2 OR category ILIKE $2
                                     OR array_to_string(skills, ' ') ILIKE $2)
               AND ($3::text IS NULL OR category = $3)",
        )
        .bind(user)
        .bind(like(search))
        .bind(category)
        .fetch_one(&self.pool)
        .await?;
        Ok(Page { items, total })
    }

    /// Creates a saved answer, or updates it when `id` is set.
    pub async fn save_answer_bank(
        &self,
        user: Uuid,
        id: Option<Uuid>,
        input: &AnswerBankInput,
    ) -> Result<SavedAnswer> {
        let sql = if id.is_some() {
            "UPDATE answer_bank SET question_text = $3, answer_text = $4, category = $5, skills = $6
             WHERE id = $1 AND user_id = $2 AND ($7::uuid IS NULL OR true) RETURNING id, updated_at"
        } else {
            // The attempt must be the user's own.
            "INSERT INTO answer_bank (id, user_id, question_text, answer_text, category, skills, source_attempt_id)
             VALUES ($1, $2, $3, $4, $5, $6,
                     (SELECT a.id FROM practice_attempts a JOIN practice_sessions p ON p.id = a.practice_session_id
                      WHERE a.id = $7 AND p.user_id = $2)) RETURNING id, updated_at"
        };
        let (id, updated_at) = sqlx::query_as(sql)
            .bind(id.unwrap_or_else(new_id))
            .bind(user)
            .bind(input.question_text.trim())
            .bind(input.answer_text.trim())
            .bind(input.category.trim())
            .bind(&input.skills)
            .bind(input.source_attempt_id)
            .fetch_one(&self.pool)
            .await?;
        Ok(SavedAnswer {
            id,
            question_text: input.question_text.trim().into(),
            answer_text: input.answer_text.trim().into(),
            category: input.category.trim().into(),
            skills: input.skills.clone(),
            updated_at,
        })
    }

    pub async fn delete_saved_answer(&self, user: Uuid, id: Uuid) -> Result<()> {
        let sql = "DELETE FROM answer_bank WHERE user_id = $1 AND id = $2";
        changed(sqlx::query(sql).bind(user).bind(id).execute(&self.pool).await?)
    }
}
