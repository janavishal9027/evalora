#![allow(dead_code, clippy::unwrap_used)]

use evalora_database::{Db, Mail, NewSession, NewUser, Scope};
use evalora_domain::Channel;
use evalora_domain::api::{InterviewInput, QuestionInput};
use evalora_domain::rbac::Permission;
use sqlx::PgPool;
use uuid::Uuid;

pub struct World {
    pub db: Db,
    pub pool: PgPool,
    pub user: Uuid,
    pub org: Uuid,
    pub project: Uuid,
}

impl World {
    pub async fn new(pool: PgPool) -> Self {
        let db = Db::from_pool(pool.clone());
        let user = add_user(&db, "ana@example.com").await;
        let org = db.me(user).await.unwrap().unwrap().organizations[0].id;
        let scope = Scope { organization_id: org, viewer: user, permission: Permission::ViewInterviews };
        let project = db.projects(scope).await.unwrap()[0].id;
        Self { db, pool, user, org, project }
    }

    pub fn scope(&self, permission: Permission) -> Scope {
        Scope { organization_id: self.org, viewer: self.user, permission }
    }

    /// Adds a member with a role to the organization.
    pub async fn member(&self, email: &str, role: &str) -> Uuid {
        let user = add_user(&self.db, email).await;
        sqlx::query("INSERT INTO organization_members (organization_id, user_id, role) VALUES ($1, $2, $3)")
            .bind(self.org)
            .bind(user)
            .bind(role)
            .execute(&self.pool)
            .await
            .unwrap();
        user
    }

    pub async fn interview(&self, questions: &[&str]) -> Uuid {
        let input = self.interview_input(questions);
        self.db.create_interview(self.org, self.user, &input, &Uuid::now_v7().to_string()).await.unwrap()
    }

    pub fn interview_input(&self, questions: &[&str]) -> InterviewInput {
        InterviewInput {
            title: "Backend engineer".into(),
            questions: questions
                .iter()
                .map(|q| QuestionInput { text: (*q).into(), ..Default::default() })
                .collect(),
            ..InterviewInput::blank(self.project)
        }
    }

    pub async fn session(&self, interview: Uuid, token: &[u8]) -> Uuid {
        self.db
            .start_session(NewSession {
                organization_id: self.org,
                interview_id: interview,
                candidate_id: None,
                invitation_id: None,
                is_preview: false,
                name: "Cam",
                email: "cam@example.com",
                channel: Channel::Chat,
                token_hash: token.to_vec(),
                consent: false,
            })
            .await
            .unwrap()
    }
}

pub async fn add_user(db: &Db, email: &str) -> Uuid {
    db.create_user(NewUser { email, name: "Ana", password_hash: Some("hash"), email_verified: false })
        .await
        .unwrap()
}

pub fn mail() -> Mail {
    Mail { recipient: "x@example.com".into(), subject: "s".into(), text: "t".into(), html: "h".into() }
}
