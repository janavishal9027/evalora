use chrono::{DateTime, Utc};
use evalora_domain::api::{
    Answer, Message, Page, QuestionAnswer, Recording, Report, Score, SessionDetail, SessionEvent,
    SessionSummary,
};
use evalora_domain::flow::FlowState;
use evalora_domain::{
    Channel, Decision, IntegrityEvent, MessageSource, Phase, RecordingKind, ReportStatus, SessionStatus,
    Speaker,
};
use sqlx::PgTransaction;
use sqlx::types::Json;
use uuid::Uuid;

use crate::{Db, DbError, Result, Scope, all, changed, json_rows, like, maybe, new_id};

pub struct NewSession<'a> {
    pub organization_id: Uuid,
    pub interview_id: Uuid,
    pub candidate_id: Option<Uuid>,
    pub invitation_id: Option<Uuid>,
    pub is_preview: bool,
    pub name: &'a str,
    pub email: &'a str,
    pub channel: Channel,
    pub token_hash: Vec<u8>,
    pub consent: bool,
}

/// The state the live engine works with.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SessionRow {
    pub id: Uuid,
    pub organization_id: Uuid,
    pub organization: String,
    pub interview_id: Uuid,
    pub is_preview: bool,
    pub participant_name: String,
    #[sqlx(try_from = "String")]
    pub channel: Channel,
    #[sqlx(try_from = "String")]
    pub status: SessionStatus,
    #[sqlx(try_from = "String")]
    pub phase: Phase,
    pub question_index: i32,
    pub follow_ups_asked: i32,
    pub monitoring_consent: bool,
    pub started_at: DateTime<Utc>,
}

impl SessionRow {
    pub fn flow(&self) -> FlowState {
        FlowState {
            phase: self.phase,
            question_index: usize::try_from(self.question_index).unwrap_or(0),
            follow_ups_asked: usize::try_from(self.follow_ups_asked).unwrap_or(0),
        }
    }
}

pub struct NewMessage<'a> {
    pub speaker: Speaker,
    pub source: MessageSource,
    pub content: &'a str,
    pub question_id: Option<Uuid>,
    pub is_follow_up: bool,
}

/// The interviewer's turn. It is stored only if `after` is still the last message.
pub struct TurnWrite<'a> {
    pub session_id: Uuid,
    pub after: Option<i64>,
    pub message: NewMessage<'a>,
    pub state: FlowState,
}

#[derive(Debug, Clone, Default)]
pub struct SessionFilter {
    pub search: String,
    pub project_id: Option<Uuid>,
    pub interview_id: Option<Uuid>,
    pub candidate_id: Option<Uuid>,
    pub status: Option<SessionStatus>,
    pub channel: Option<Channel>,
    pub limit: i64,
    pub offset: i64,
}

#[derive(Debug, Clone, sqlx::FromRow)]
pub struct StoredRecording {
    pub session_id: Uuid,
    pub storage_key: String,
    pub content_type: String,
}

/// Columns of `SessionSummary`, from sessions `s`, interviews `i` and reports `r`.
macro_rules! summary_columns {
    () => {
        "s.id, s.interview_id, i.title AS interview_title, s.participant_name, s.participant_email, s.channel,
         s.status, s.active_seconds, s.started_at, r.overall_score, r.human_decision AS decision,
         (SELECT count(*) FROM session_messages m WHERE m.session_id = s.id) AS messages"
    };
}

/// Counts time between actions as active, up to two minutes, so a session left
/// open overnight does not look eight hours long.
macro_rules! touch {
    () => {
        "last_activity_at = now(),
         active_seconds = active_seconds + LEAST(EXTRACT(EPOCH FROM now() - last_activity_at), 120)::integer"
    };
}

impl Db {
    pub async fn start_session(&self, session: NewSession<'_>) -> Result<Uuid> {
        let id = new_id();
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO interview_sessions (id, organization_id, interview_id, candidate_id, invitation_id, is_preview,
                 participant_name, participant_email, channel, access_token_hash, monitoring_consent)
             VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)",
        )
        .bind(id)
        .bind(session.organization_id)
        .bind(session.interview_id)
        .bind(session.candidate_id)
        .bind(session.invitation_id)
        .bind(session.is_preview)
        .bind(session.name.trim())
        .bind(session.email.trim())
        .bind(session.channel.as_str())
        .bind(session.token_hash)
        .bind(session.consent)
        .execute(&mut *tx)
        .await?;
        if let Some(invitation) = session.invitation_id {
            sqlx::query("UPDATE candidate_invitations SET status = 'in_progress' WHERE id = $1")
                .bind(invitation)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        Ok(id)
    }

    /// Issues a new access token for an unfinished session. The old one stops working.
    pub async fn resume_session(&self, id: Uuid, token_hash: &[u8], channel: Channel) -> Result<()> {
        let sql = "UPDATE interview_sessions SET access_token_hash = $2, channel = $3, status = 'in_progress'
                   WHERE id = $1 AND status <> 'completed'";
        changed(sqlx::query(sql).bind(id).bind(token_hash).bind(channel.as_str()).execute(&self.pool).await?)
    }

    /// Tokens outlive the interview by an hour, for the last recording to arrive.
    pub async fn session_by_token(&self, token_hash: &[u8]) -> Result<Option<SessionRow>> {
        let sql = "SELECT s.id, s.organization_id, o.name AS organization, s.interview_id, s.is_preview,
                          s.participant_name, s.channel, s.status, s.phase, s.question_index, s.follow_ups_asked,
                          s.monitoring_consent, s.started_at
                   FROM interview_sessions s JOIN organizations o ON o.id = s.organization_id
                   WHERE s.access_token_hash = $1
                     AND (s.completed_at IS NULL OR s.completed_at > now() - interval '1 hour')";
        Ok(sqlx::query_as(sql).bind(token_hash).fetch_optional(&self.pool).await?)
    }

    pub async fn messages(&self, session: Uuid) -> Result<Vec<Message>> {
        let query = json_rows!(
            "SELECT id, role AS speaker, source, content, question_id, is_follow_up, created_at
             FROM session_messages WHERE session_id = $1 ORDER BY id"
        );
        all(query.bind(session), &self.pool).await
    }

    /// Stores what the candidate said before asking a model to respond, so a
    /// provider failure cannot lose it.
    pub async fn add_candidate_message(&self, session: Uuid, message: NewMessage<'_>) -> Result<Message> {
        let mut tx = self.pool.begin().await?;
        lock_open_session(&mut tx, session).await?;
        let stored = insert_message(&mut tx, session, &message).await?;
        sqlx::query(concat!(
            "UPDATE interview_sessions SET status = 'in_progress', ",
            touch!(),
            " WHERE id = $1"
        ))
        .bind(session)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(stored)
    }

    /// Stores the interviewer's message with the state it leads to. Returns
    /// `None` if another request already moved the session on.
    pub async fn commit_turn(&self, turn: TurnWrite<'_>) -> Result<Option<Message>> {
        let mut tx = self.pool.begin().await?;
        lock_open_session(&mut tx, turn.session_id).await?;
        let last: Option<i64> =
            sqlx::query_scalar("SELECT max(id) FROM session_messages WHERE session_id = $1")
                .bind(turn.session_id)
                .fetch_one(&mut *tx)
                .await?;
        if last != turn.after {
            return Ok(None);
        }
        let stored = insert_message(&mut tx, turn.session_id, &turn.message).await?;
        sqlx::query(concat!(
            "UPDATE interview_sessions SET phase = $2, question_index = $3, follow_ups_asked = $4, ",
            touch!(),
            " WHERE id = $1"
        ))
        .bind(turn.session_id)
        .bind(turn.state.phase.as_str())
        .bind(i32::try_from(turn.state.question_index).unwrap_or(i32::MAX))
        .bind(i32::try_from(turn.state.follow_ups_asked).unwrap_or(i32::MAX))
        .execute(&mut *tx)
        .await?;
        if turn.state.phase == Phase::Completed {
            complete(&mut tx, turn.session_id).await?;
        }
        tx.commit().await?;
        Ok(Some(stored))
    }

    /// Ends a session early, at the candidate's request. Returns false if it had already ended.
    pub async fn complete_session(&self, session: Uuid) -> Result<bool> {
        let mut tx = self.pool.begin().await?;
        let done = complete(&mut tx, session).await?;
        tx.commit().await?;
        Ok(done)
    }

    pub async fn answer(&self, session: Uuid, question: Uuid) -> Result<Option<Answer>> {
        let query = json_rows!(
            "SELECT selected_options, code, code_language, execution, whiteboard FROM session_answers
             WHERE session_id = $1 AND question_id = $2"
        );
        maybe(query.bind(session).bind(question), &self.pool).await
    }

    /// Saves choices, code or a drawing. `answer.execution` is ignored: results
    /// come only from `save_execution`, never from the candidate.
    pub async fn save_answer(&self, session: Uuid, question: Uuid, answer: &Answer) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        lock_open_session(&mut tx, session).await?;
        sqlx::query(
            "INSERT INTO session_answers AS a (session_id, question_id, selected_options, code, code_language, whiteboard)
             VALUES ($1, $2, $3, $4, $5, $6)
             ON CONFLICT (session_id, question_id) DO UPDATE
             SET selected_options = EXCLUDED.selected_options, whiteboard = EXCLUDED.whiteboard, updated_at = now(),
                 -- Results describe the code that produced them, so new code clears them.
                 execution = CASE WHEN a.code = EXCLUDED.code AND a.code_language = EXCLUDED.code_language
                                  THEN a.execution END,
                 code = EXCLUDED.code, code_language = EXCLUDED.code_language",
        )
        .bind(session)
        .bind(question)
        .bind(&answer.selected_options)
        .bind(&answer.code)
        .bind(&answer.code_language)
        .bind(answer.whiteboard.as_ref().map(Json))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    pub async fn save_execution(
        &self,
        session: Uuid,
        question: Uuid,
        code: &str,
        language: &str,
        result: &evalora_domain::api::ExecutionResult,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO session_answers (session_id, question_id, code, code_language, execution)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (session_id, question_id) DO UPDATE
             SET code = EXCLUDED.code, code_language = EXCLUDED.code_language, execution = EXCLUDED.execution, updated_at = now()",
        )
        .bind(session)
        .bind(question)
        .bind(code)
        .bind(language)
        .bind(Json(result))
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn add_event(&self, session: Uuid, kind: IntegrityEvent, detail: &str) -> Result<()> {
        // The cap keeps a broken or hostile client from filling the table.
        sqlx::query(
            "INSERT INTO session_events (session_id, kind, detail)
             SELECT $1, $2, left($3, 300) WHERE (SELECT count(*) FROM session_events WHERE session_id = $1) < 2000",
        )
        .bind(session)
        .bind(kind.as_str())
        .bind(detail)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    pub async fn add_recording(
        &self,
        session: Uuid,
        kind: RecordingKind,
        key: &str,
        content_type: &str,
        size: i64,
        segment: i32,
    ) -> Result<()> {
        sqlx::query(
            "INSERT INTO session_recordings (id, session_id, kind, storage_key, content_type, size_bytes, segment_index)
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(new_id())
        .bind(session)
        .bind(kind.as_str())
        .bind(key)
        .bind(content_type)
        .bind(size)
        .bind(segment)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Next free segment number, so a reloaded page continues where it stopped.
    pub async fn next_segment(&self, session: Uuid, kind: RecordingKind) -> Result<i32> {
        let sql = "SELECT COALESCE(max(segment_index) + 1, 0) FROM session_recordings WHERE session_id = $1 AND kind = $2";
        Ok(sqlx::query_scalar(sql).bind(session).bind(kind.as_str()).fetch_one(&self.pool).await?)
    }

    pub async fn recording(&self, id: Uuid) -> Result<StoredRecording> {
        let sql = "SELECT session_id, storage_key, content_type FROM session_recordings WHERE id = $1";
        Ok(sqlx::query_as(sql).bind(id).fetch_one(&self.pool).await?)
    }

    pub async fn sessions(&self, scope: Scope, filter: &SessionFilter) -> Result<Page<SessionSummary>> {
        let query = json_rows!(
            "SELECT ",
            summary_columns!(),
            " FROM interview_sessions s JOIN interviews i ON i.id = s.interview_id
             JOIN project_roles($1, $2) a ON a.project_id = i.project_id
             LEFT JOIN evaluation_reports r ON r.session_id = s.id
             WHERE s.organization_id = $1 AND a.role = ANY($3) AND NOT s.is_preview
               AND ($4 = '%%' OR s.participant_name ILIKE $4 OR s.participant_email ILIKE $4 OR i.title ILIKE $4)
               AND ($5::uuid IS NULL OR i.project_id = $5) AND ($6::uuid IS NULL OR s.interview_id = $6)
               AND ($7::uuid IS NULL OR s.candidate_id = $7) AND ($8::text IS NULL OR s.status = $8)
               AND ($9::text IS NULL OR s.channel = $9)
             ORDER BY s.started_at DESC, s.id LIMIT $10 OFFSET $11"
        );
        let items = all(
            query
                .bind(scope.organization_id)
                .bind(scope.viewer)
                .bind(scope.roles())
                .bind(like(&filter.search))
                .bind(filter.project_id)
                .bind(filter.interview_id)
                .bind(filter.candidate_id)
                .bind(filter.status.map(SessionStatus::as_str))
                .bind(filter.channel.map(Channel::as_str))
                .bind(filter.limit)
                .bind(filter.offset),
            &self.pool,
        )
        .await?;
        let total = sqlx::query_scalar(
            "SELECT count(*) FROM interview_sessions s JOIN interviews i ON i.id = s.interview_id
             JOIN project_roles($1, $2) a ON a.project_id = i.project_id
             WHERE s.organization_id = $1 AND a.role = ANY($3) AND NOT s.is_preview
               AND ($4 = '%%' OR s.participant_name ILIKE $4 OR s.participant_email ILIKE $4 OR i.title ILIKE $4)
               AND ($5::uuid IS NULL OR i.project_id = $5) AND ($6::uuid IS NULL OR s.interview_id = $6)
               AND ($7::uuid IS NULL OR s.candidate_id = $7) AND ($8::text IS NULL OR s.status = $8)
               AND ($9::text IS NULL OR s.channel = $9)",
        )
        .bind(scope.organization_id)
        .bind(scope.viewer)
        .bind(scope.roles())
        .bind(like(&filter.search))
        .bind(filter.project_id)
        .bind(filter.interview_id)
        .bind(filter.candidate_id)
        .bind(filter.status.map(SessionStatus::as_str))
        .bind(filter.channel.map(Channel::as_str))
        .fetch_one(&self.pool)
        .await?;
        Ok(Page { items, total })
    }

    pub async fn sessions_by_id(&self, ids: &[Uuid]) -> Result<Vec<SessionSummary>> {
        let query = json_rows!(
            "SELECT ",
            summary_columns!(),
            " FROM interview_sessions s JOIN interviews i ON i.id = s.interview_id
             LEFT JOIN evaluation_reports r ON r.session_id = s.id WHERE s.id = ANY($1)"
        );
        all(query.bind(ids), &self.pool).await
    }

    pub async fn session_detail(&self, id: Uuid) -> Result<SessionDetail> {
        let summary = json_rows!(
            "SELECT ",
            summary_columns!(),
            " FROM interview_sessions s JOIN interviews i ON i.id = s.interview_id
             LEFT JOIN evaluation_reports r ON r.session_id = s.id WHERE s.id = $1"
        );
        let summary = maybe(summary.bind(id), &self.pool).await?.ok_or(DbError::NotFound)?;
        let (candidate_id, is_preview, completed_at) = sqlx::query_as(
            "SELECT candidate_id, is_preview, completed_at FROM interview_sessions WHERE id = $1",
        )
        .bind(id)
        .fetch_one(&self.pool)
        .await?;
        Ok(SessionDetail {
            summary,
            candidate_id,
            is_preview,
            completed_at,
            messages: self.messages(id).await?,
            answers: self.answers(id).await?,
            events: self.events(id).await?,
            recordings: self.recordings(id).await?,
            report: self.report(id).await?,
        })
    }

    pub async fn answers(&self, session: Uuid) -> Result<Vec<QuestionAnswer>> {
        let query = json_rows!(
            "SELECT q.id AS question_id, q.kind, q.text AS question, q.options,
                    to_jsonb(a) - 'session_id' - 'question_id' - 'updated_at' AS answer
             FROM session_answers a JOIN interview_questions q ON q.id = a.question_id
             WHERE a.session_id = $1 ORDER BY q.position, q.id"
        );
        all(query.bind(session), &self.pool).await
    }

    async fn events(&self, session: Uuid) -> Result<Vec<SessionEvent>> {
        let query = json_rows!(
            "SELECT kind, detail, occurred_at FROM session_events WHERE session_id = $1 ORDER BY id"
        );
        all(query.bind(session), &self.pool).await
    }

    async fn recordings(&self, session: Uuid) -> Result<Vec<Recording>> {
        let query = json_rows!(
            "SELECT id, kind, content_type, size_bytes, segment_index FROM session_recordings
             WHERE session_id = $1 ORDER BY kind, segment_index"
        );
        all(query.bind(session), &self.pool).await
    }

    /// Returns the storage keys of its recordings.
    pub async fn delete_session(&self, id: Uuid) -> Result<Vec<String>> {
        let mut tx = self.pool.begin().await?;
        let files = sqlx::query_scalar("SELECT storage_key FROM session_recordings WHERE session_id = $1")
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
        changed(
            sqlx::query("DELETE FROM interview_sessions WHERE id = $1").bind(id).execute(&mut *tx).await?,
        )?;
        tx.commit().await?;
        Ok(files)
    }

    pub async fn report(&self, session: Uuid) -> Result<Option<Report>> {
        let query = json_rows!(
            "SELECT r.status, r.overall_score, r.summary, r.findings, r.recommendation, r.recommendation_why, r.model,
                    r.error, r.human_decision, r.human_notes, p.name AS reviewed_by, r.reviewed_at,
                    COALESCE((SELECT jsonb_agg(jsonb_build_object('scope', e.scope, 'question_id', e.question_id,
                                 'label', e.label, 'score', e.score, 'weight', e.weight, 'feedback', e.feedback,
                                 'evidence', e.evidence) ORDER BY e.scope, e.position)
                              FROM evaluation_scores e WHERE e.report_id = r.id), '[]') AS scores
             FROM evaluation_reports r LEFT JOIN user_profiles p ON p.user_id = r.reviewed_by WHERE r.session_id = $1"
        );
        maybe(query.bind(session), &self.pool).await
    }

    /// Queues an evaluation. The human decision, if any, is kept.
    pub async fn request_evaluation(&self, session: Uuid) -> Result<()> {
        sqlx::query(
            "INSERT INTO evaluation_reports (id, session_id) VALUES ($1, $2)
             ON CONFLICT (session_id) DO UPDATE SET status = 'pending', error = ''",
        )
        .bind(new_id())
        .bind(session)
        .execute(&self.pool)
        .await?;
        Ok(())
    }

    /// Takes one queued evaluation. A run that never finished is taken again after ten minutes.
    pub async fn claim_evaluation(&self) -> Result<Option<Uuid>> {
        let sql = "UPDATE evaluation_reports SET status = 'running'
                   WHERE id = (SELECT id FROM evaluation_reports
                               WHERE status = 'pending'
                                  OR (status = 'running' AND updated_at < now() - interval '10 minutes')
                               ORDER BY updated_at LIMIT 1 FOR UPDATE SKIP LOCKED)
                   RETURNING session_id";
        Ok(sqlx::query_scalar(sql).fetch_optional(&self.pool).await?)
    }

    /// Stores a finished evaluation. Human fields of `report` are ignored.
    pub async fn save_evaluation(&self, session: Uuid, report: &Report) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        let id: Uuid = sqlx::query_scalar(
            "UPDATE evaluation_reports SET status = $2, overall_score = $3, summary = $4, findings = $5,
                    recommendation = $6, recommendation_why = $7, model = $8, error = $9
             WHERE session_id = $1 RETURNING id",
        )
        .bind(session)
        .bind(report.status.as_str())
        .bind(report.overall_score)
        .bind(&report.summary)
        .bind(Json(&report.findings))
        .bind(report.recommendation.map(evalora_domain::Recommendation::as_str))
        .bind(&report.recommendation_why)
        .bind(&report.model)
        .bind(&report.error)
        .fetch_one(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM evaluation_scores WHERE report_id = $1").bind(id).execute(&mut *tx).await?;
        for (position, score) in (0i32..).zip(&report.scores) {
            insert_score(&mut tx, id, position, score).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    pub async fn fail_evaluation(&self, session: Uuid, error: &str) -> Result<()> {
        sqlx::query("UPDATE evaluation_reports SET status = $2, error = left($3, 500) WHERE session_id = $1")
            .bind(session)
            .bind(ReportStatus::Failed.as_str())
            .bind(error)
            .execute(&self.pool)
            .await?;
        Ok(())
    }

    /// Records a person's decision. It works without an AI report too.
    pub async fn review_session(
        &self,
        session: Uuid,
        reviewer: Uuid,
        decision: Decision,
        notes: &str,
    ) -> Result<()> {
        let mut tx = self.pool.begin().await?;
        sqlx::query(
            "INSERT INTO evaluation_reports AS r (id, session_id, status, error, human_decision, human_notes, reviewed_by, reviewed_at)
             VALUES ($1, $2, 'failed', 'No AI evaluation was requested.', $3, $4, $5, now())
             ON CONFLICT (session_id) DO UPDATE
             SET human_decision = EXCLUDED.human_decision, human_notes = EXCLUDED.human_notes,
                 reviewed_by = EXCLUDED.reviewed_by, reviewed_at = now()",
        )
        .bind(new_id())
        .bind(session)
        .bind(decision.as_str())
        .bind(notes)
        .bind(reviewer)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE candidate_invitations SET status = CASE WHEN $2 = 'reject' THEN 'rejected' ELSE 'reviewed' END
             WHERE id = (SELECT invitation_id FROM interview_sessions WHERE id = $1)",
        )
        .bind(session)
        .bind(decision.as_str())
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Marks sessions that have been silent for a day. A candidate can still resume them.
    pub async fn abandon_stale_sessions(&self) -> Result<u64> {
        let sql = "UPDATE interview_sessions SET status = 'abandoned'
                   WHERE status = 'in_progress' AND last_activity_at < now() - interval '1 day'";
        Ok(sqlx::query(sql).execute(&self.pool).await?.rows_affected())
    }
}

async fn lock_open_session(tx: &mut PgTransaction<'_>, session: Uuid) -> Result<()> {
    let status: Option<String> =
        sqlx::query_scalar("SELECT status FROM interview_sessions WHERE id = $1 FOR UPDATE")
            .bind(session)
            .fetch_optional(&mut **tx)
            .await?;
    match status.as_deref() {
        None => Err(DbError::NotFound),
        Some("completed") => Err(DbError::Conflict("This interview has ended.")),
        Some(_) => Ok(()),
    }
}

async fn insert_message(
    tx: &mut PgTransaction<'_>,
    session: Uuid,
    message: &NewMessage<'_>,
) -> Result<Message> {
    let (id, created_at) = sqlx::query_as(
        "INSERT INTO session_messages (session_id, question_id, role, source, content, is_follow_up)
         VALUES ($1, $2, $3, $4, $5, $6) RETURNING id, created_at",
    )
    .bind(session)
    .bind(message.question_id)
    .bind(message.speaker.as_str())
    .bind(message.source.as_str())
    .bind(message.content)
    .bind(message.is_follow_up)
    .fetch_one(&mut **tx)
    .await?;
    Ok(Message {
        id,
        speaker: message.speaker,
        source: message.source,
        content: message.content.to_owned(),
        question_id: message.question_id,
        is_follow_up: message.is_follow_up,
        created_at,
    })
}

/// Ends a session, updates its invitation and queues the evaluation. Previews are not evaluated.
async fn complete(tx: &mut PgTransaction<'_>, session: Uuid) -> Result<bool> {
    let row: Option<(Option<Uuid>, bool)> = sqlx::query_as(concat!(
        "UPDATE interview_sessions SET status = 'completed', phase = 'completed', completed_at = now(), ",
        touch!(),
        " WHERE id = $1 AND status <> 'completed' RETURNING invitation_id, is_preview"
    ))
    .bind(session)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((invitation, is_preview)) = row else { return Ok(false) };
    if let Some(invitation) = invitation {
        sqlx::query("UPDATE candidate_invitations SET status = 'completed' WHERE id = $1")
            .bind(invitation)
            .execute(&mut **tx)
            .await?;
    }
    if !is_preview {
        sqlx::query("INSERT INTO evaluation_reports (id, session_id) VALUES ($1, $2) ON CONFLICT DO NOTHING")
            .bind(new_id())
            .bind(session)
            .execute(&mut **tx)
            .await?;
    }
    Ok(true)
}

async fn insert_score(tx: &mut PgTransaction<'_>, report: Uuid, position: i32, score: &Score) -> Result<()> {
    sqlx::query(
        "INSERT INTO evaluation_scores (id, report_id, scope, question_id, label, score, weight, feedback, evidence, position)
         -- The question may have been deleted while the evaluation ran.
         VALUES ($1, $2, $3, (SELECT id FROM interview_questions WHERE id = $4), $5, $6, $7, $8, $9, $10)",
    )
    .bind(new_id())
    .bind(report)
    .bind(score.scope.as_str())
    .bind(score.question_id)
    .bind(&score.label)
    .bind(score.score)
    .bind(score.weight)
    .bind(&score.feedback)
    .bind(Json(&score.evidence))
    .bind(position)
    .execute(&mut **tx)
    .await?;
    Ok(())
}
