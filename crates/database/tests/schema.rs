//! The Rust rules and the SQL that mirrors them must agree.
#![allow(clippy::unwrap_used)]

mod common;

use std::collections::BTreeSet;

use common::World;
use evalora_domain::rbac::project_role;
use evalora_domain::*;
use sqlx::PgPool;

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn enums_match_check_constraints(pool: PgPool) {
    macro_rules! values {
        ($enum:ty) => {
            <$enum>::ALL.iter().map(|v| v.as_str().to_owned()).collect::<BTreeSet<_>>()
        };
    }
    let checks = [
        ("organization_members", "role", values!(Role)),
        ("projects", "visibility", values!(Visibility)),
        ("user_profiles", "theme", values!(Theme)),
        ("interviews", "kind", values!(InterviewKind)),
        ("interviews", "status", values!(InterviewStatus)),
        ("interview_settings", "ai_tone", values!(Tone)),
        ("interview_settings", "follow_up_depth", values!(FollowUpDepth)),
        ("interview_questions", "kind", values!(QuestionKind)),
        ("interview_questions", "difficulty", values!(Difficulty)),
        ("candidate_invitations", "status", values!(InvitationStatus)),
        ("interview_sessions", "channel", values!(Channel)),
        ("interview_sessions", "status", values!(SessionStatus)),
        ("interview_sessions", "phase", values!(Phase)),
        ("session_messages", "role", values!(Speaker)),
        ("session_messages", "source", values!(MessageSource)),
        ("session_recordings", "kind", values!(RecordingKind)),
        ("evaluation_reports", "status", values!(ReportStatus)),
        ("evaluation_reports", "recommendation", values!(Recommendation)),
        ("evaluation_reports", "human_decision", values!(Decision)),
        ("evaluation_scores", "scope", values!(ScoreScope)),
        ("ai_provider_configs", "kind", values!(ProviderKind)),
    ];
    for (table, column, expected) in checks {
        let definition: String =
            sqlx::query_scalar("SELECT pg_get_constraintdef(oid) FROM pg_constraint WHERE conname = $1")
                .bind(format!("{table}_{column}_check"))
                .fetch_one(&pool)
                .await
                .unwrap();
        let allowed: BTreeSet<_> = definition.split('\'').skip(1).step_by(2).map(str::to_owned).collect();
        assert_eq!(allowed, expected, "{table}.{column}");
    }
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn project_roles_match_the_domain_rule(pool: PgPool) {
    let world = World::new(pool).await;
    for org_role in Role::ALL {
        let user = world.member(&format!("{org_role}@example.com"), org_role.as_str()).await;
        for visibility in Visibility::ALL {
            sqlx::query("UPDATE projects SET visibility = $1")
                .bind(visibility.as_str())
                .execute(&world.pool)
                .await
                .unwrap();
            for member_role in std::iter::once(None).chain(Role::ALL.iter().skip(1).copied().map(Some)) {
                world.db.set_project_member(world.project, user, member_role).await.ok();
                let access = world.db.project_access(world.project, user).await.unwrap();
                let expected = project_role(*org_role, *visibility, member_role);
                assert_eq!(access.map(|a| a.role), expected, "{org_role} {visibility} {member_role:?}");
            }
            world.db.set_project_member(world.project, user, None).await.unwrap();
        }
    }
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn there_are_no_commercial_tables_or_columns(pool: PgPool) {
    let names: Vec<String> = sqlx::query_scalar(
        "SELECT table_name || '.' || column_name FROM information_schema.columns WHERE table_schema = 'public'",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    for word in ["billing", "subscription", "credit", "quota", "payment", "invoice", "plan", "usage"] {
        assert!(!names.iter().any(|name| name.contains(word)), "{word}");
    }
}
