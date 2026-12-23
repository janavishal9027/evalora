use evalora_domain::api::{Count, DailyActivity, Dashboard};
use evalora_domain::rbac::Permission;
use uuid::Uuid;

use crate::interviews::InterviewFilter;
use crate::sessions::SessionFilter;
use crate::{Db, Result, Scope, all, json_rows, maybe};

/// Interviews `i` the viewer can see, and sessions `s` whose candidates they may see.
macro_rules! visible {
    ($($rest:expr),+) => {
        json_rows!(
            "WITH access AS (SELECT project_id, role FROM project_roles($1, $2) WHERE $5::uuid IS NULL OR project_id = $5),
             i AS (SELECT i.* FROM interviews i JOIN access a USING (project_id) WHERE a.role = ANY($3)),
             s AS (SELECT s.* FROM interview_sessions s JOIN interviews x ON x.id = s.interview_id
                   JOIN access a ON a.project_id = x.project_id WHERE a.role = ANY($4) AND NOT s.is_preview) ",
            $($rest),+
        )
    };
}

impl Db {
    /// Every number comes from stored records. Days without activity are zeros.
    pub async fn dashboard(
        &self,
        organization: Uuid,
        viewer: Uuid,
        project: Option<Uuid>,
        days: i32,
    ) -> Result<Dashboard> {
        let scope = |permission| Scope { organization_id: organization, viewer, permission };
        let interviews = scope(Permission::ViewInterviews);
        let sessions = scope(Permission::ViewCandidates);
        macro_rules! bound {
            ($($sql:expr),+) => {
                visible!($($sql),+)
                    .bind(organization)
                    .bind(viewer)
                    .bind(interviews.roles())
                    .bind(sessions.roles())
                    .bind(project)
            };
        }
        let totals = bound!(
            "SELECT (SELECT count(*) FROM i) AS interviews,
                    (SELECT count(*) FROM s) AS sessions,
                    (SELECT count(*) FROM interview_questions q JOIN i ON i.id = q.interview_id
                     WHERE q.removed_at IS NULL) AS questions,
                    (SELECT COALESCE(sum(active_seconds), 0) FROM s) AS active_seconds,
                    (SELECT avg((status = 'completed')::integer) FROM s
                     WHERE status <> 'in_progress') AS completion_rate,
                    (SELECT avg(r.overall_score) FROM evaluation_reports r JOIN s ON s.id = r.session_id) AS average_score,
                    (SELECT count(DISTINCT COALESCE(candidate_id::text, NULLIF(lower(participant_email), ''), id::text))
                     FROM s WHERE started_at > now() - interval '30 days') AS active_candidates,
                    '[]'::jsonb AS daily, '[]'::jsonb AS sessions_by_status, '[]'::jsonb AS interviews_by_status,
                    '[]'::jsonb AS questions_by_kind, '[]'::jsonb AS recent_interviews, '[]'::jsonb AS recent_sessions"
        );
        let mut dashboard: Dashboard = maybe(totals, &self.pool).await?.unwrap_or_default();
        let daily = bound!(
            "SELECT d::date AS date,
                    (SELECT count(*) FROM s WHERE s.started_at >= d AND s.started_at < d + interval '1 day') AS sessions,
                    (SELECT COALESCE(round(sum(active_seconds) / 60.0), 0) FROM s
                     WHERE s.started_at >= d AND s.started_at < d + interval '1 day')::bigint AS minutes,
                    (SELECT count(*) FROM session_messages m JOIN s ON s.id = m.session_id
                     WHERE m.created_at >= d AND m.created_at < d + interval '1 day') AS messages,
                    (SELECT count(*) FROM i WHERE i.created_at >= d AND i.created_at < d + interval '1 day') AS interviews,
                    (SELECT count(*) FROM interview_questions q JOIN i ON i.id = q.interview_id WHERE q.removed_at IS NULL
                     AND q.created_at >= d AND q.created_at < d + interval '1 day') AS questions
             FROM generate_series(date_trunc('day', now(), 'UTC') - make_interval(days => $6 - 1),
                                  date_trunc('day', now(), 'UTC'), interval '1 day') d ORDER BY d"
        );
        dashboard.daily = all::<DailyActivity>(daily.bind(days), &self.pool).await?;
        dashboard.sessions_by_status = all::<Count>(
            bound!("SELECT status AS label, count(*) AS count FROM s GROUP BY status ORDER BY status"),
            &self.pool,
        )
        .await?;
        dashboard.interviews_by_status = all::<Count>(
            bound!("SELECT status AS label, count(*) AS count FROM i GROUP BY status ORDER BY status"),
            &self.pool,
        )
        .await?;
        dashboard.questions_by_kind = all::<Count>(
            bound!(
                "SELECT q.kind AS label, count(*) AS count FROM interview_questions q JOIN i ON i.id = q.interview_id
                 WHERE q.removed_at IS NULL GROUP BY q.kind ORDER BY count(*) DESC, q.kind"
            ),
            &self.pool,
        )
        .await?;
        let filter = InterviewFilter { project_id: project, limit: 5, ..Default::default() };
        dashboard.recent_interviews = self.interviews(interviews, &filter).await?.items;
        let filter = SessionFilter { project_id: project, limit: 5, ..Default::default() };
        dashboard.recent_sessions = self.sessions(sessions, &filter).await?.items;
        Ok(dashboard)
    }
}
