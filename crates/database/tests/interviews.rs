#![allow(clippy::unwrap_used)]

mod common;

use chrono::{Duration, Utc};
use common::{World, add_user, mail};
use evalora_database::{
    DbError, InterviewFilter, NewInvitation, NewMessage, NewSession, ParticipantFilter, QuestionFilter,
    Scope, SessionFilter, Sort, SortBy, TurnWrite,
};
use evalora_domain::api::*;
use evalora_domain::flow::{FlowState, Move};
use evalora_domain::rbac::Permission;
use evalora_domain::*;
use sqlx::PgPool;
use uuid::Uuid;

const LIST: InterviewFilter = InterviewFilter {
    search: String::new(),
    project_id: None,
    status: None,
    kind: None,
    days: None,
    invite_only: None,
    sort: Sort::NEWEST,
    limit: 20,
    offset: 0,
};

fn says(speaker: Speaker, content: &str, question: Option<Uuid>) -> NewMessage<'_> {
    NewMessage { speaker, source: MessageSource::Text, content, question_id: question, is_follow_up: false }
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn an_interview_round_trips_and_keeps_its_questions(pool: PgPool) {
    let world = World::new(pool).await;
    let db = &world.db;
    let mut input = world.interview_input(&["One", "Two", "Three"]);
    input.skills = vec!["Rust".into()];
    input.criteria = vec![Criterion { name: "Depth".into(), description: "d".into(), weight: 3 }];
    input.settings.follow_up_depth = FollowUpDepth::Deep;
    input.settings.anti_cheating_enabled = true;
    input.questions[2].is_required = false;
    input.questions[1] = QuestionInput {
        kind: QuestionKind::Coding,
        text: "Two".into(),
        test_cases: vec![TestCase { input: "1".into(), expected_output: "2".into(), is_hidden: true }],
        follow_up_prompts: vec!["Why?".into()],
        ..Default::default()
    };
    let id = db.create_interview(world.org, world.user, &input, "slug").await.unwrap();
    let mut saved = db.interview(id).await.unwrap();
    let ids: Vec<_> = saved.content.questions.iter().map(|q| q.id.unwrap()).collect();
    let mut without_ids = saved.content.clone();
    without_ids.questions.iter_mut().for_each(|q| q.id = None);
    assert_eq!(without_ids, input);

    // Reorder, drop one and add one.
    saved.content.questions.swap(0, 2);
    saved.content.questions.remove(1);
    saved.content.questions.push(QuestionInput { text: "Four".into(), ..Default::default() });
    db.update_interview(id, world.org, &saved.content).await.unwrap();
    let after = db.interview_by_slug("slug").await.unwrap();
    let texts: Vec<_> = after.content.questions.iter().map(|q| q.text.as_str()).collect();
    assert_eq!(texts, ["Three", "One", "Four"]);
    assert_eq!(after.content.questions[0].id, Some(ids[2]));

    let page = db.interviews(world.scope(Permission::ViewInterviews), &LIST).await.unwrap();
    assert_eq!((page.total, page.items[0].questions), (1, 3));
    assert_eq!(page.items[0].channels, [Channel::Chat, Channel::Voice]);
    let filter = InterviewFilter { search: "100%".into(), ..LIST };
    assert_eq!(db.interviews(world.scope(Permission::ViewInterviews), &filter).await.unwrap().total, 0);
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn interviews_are_sorted_and_narrowed_down(pool: PgPool) {
    let world = World::new(pool).await;
    let db = &world.db;
    for (title, questions, invite_only) in [("beta", 1, true), ("Alpha", 3, false), ("gamma", 2, true)] {
        let mut input = world.interview_input(&["Q"; 3][..questions]);
        input.title = title.into();
        input.settings.invite_only = invite_only;
        db.create_interview(world.org, world.user, &input, title).await.unwrap();
    }
    let scope = world.scope(Permission::ViewInterviews);
    let titles = |filter: InterviewFilter| async move {
        let page = db.interviews(scope, &filter).await.unwrap();
        assert_eq!(page.total as usize, page.items.len());
        page.items.into_iter().map(|interview| interview.title).collect::<Vec<_>>().join(" ")
    };
    let sorted = |by, descending| titles(InterviewFilter { sort: Sort { by, descending }, ..LIST });
    assert_eq!(titles(LIST).await, "gamma Alpha beta");
    assert_eq!(sorted(SortBy::Created, false).await, "beta Alpha gamma");
    assert_eq!(sorted(SortBy::Title, false).await, "Alpha beta gamma");
    assert_eq!(sorted(SortBy::Title, true).await, "gamma beta Alpha");
    assert_eq!(sorted(SortBy::Questions, true).await, "Alpha gamma beta");
    assert_eq!(sorted(SortBy::Access, false).await, "Alpha gamma beta");
    for by in [SortBy::Status, SortBy::Channels, SortBy::Sessions] {
        assert_eq!(sorted(by, true).await, "gamma Alpha beta", "all the same, so the newest comes first");
    }
    assert_eq!(titles(InterviewFilter { invite_only: Some(false), ..LIST }).await, "Alpha");
    let sql = "UPDATE interviews SET created_at = now() - interval '10 days' WHERE title = 'gamma'";
    sqlx::query(sql).execute(&world.pool).await.unwrap();
    assert_eq!(titles(InterviewFilter { days: Some(7), ..LIST }).await, "Alpha beta");
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn removing_an_answered_question_keeps_the_answer(pool: PgPool) {
    let world = World::new(pool).await;
    let db = &world.db;
    let id = world.interview(&["Keep", "Answered"]).await;
    let mut interview = db.interview(id).await.unwrap();
    let answered = interview.content.questions.pop().unwrap().id.unwrap();
    let session = world.session(id, b"t").await;
    let answer = Answer { code: "print(1)".into(), code_language: "python".into(), ..Default::default() };
    db.save_answer(session, answered, &answer).await.unwrap();
    db.update_interview(id, world.org, &interview.content).await.unwrap();
    assert_eq!(db.interview(id).await.unwrap().content.questions.len(), 1);
    assert_eq!(db.answers(session).await.unwrap()[0].answer.code, "print(1)");
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn organizations_cannot_reach_each_other(pool: PgPool) {
    let world = World::new(pool).await;
    let db = &world.db;
    let id = world.interview(&["Private"]).await;
    let theirs = db.interview(id).await.unwrap();
    let eve = add_user(db, "eve@example.com").await;
    let eve_org = db.me(eve).await.unwrap().unwrap().organizations[0].id;
    assert_eq!(db.interview_access(id, eve).await.unwrap(), None);
    assert_eq!(db.question_access(theirs.content.questions[0].id.unwrap(), eve).await.unwrap(), None);
    let result = db.create_interview(eve_org, eve, &theirs.content, "x").await;
    assert!(matches!(result, Err(DbError::NotFound)), "another organization's project");

    // Copying a question ID creates a new question and leaves the original alone.
    let scope = Scope { organization_id: eve_org, viewer: eve, permission: Permission::ViewInterviews };
    let mut copy = theirs.content.clone();
    copy.project_id = db.projects(scope).await.unwrap()[0].id;
    copy.questions[0].text = "Changed".into();
    let copied = db.create_interview(eve_org, eve, &copy, "x").await.unwrap();
    assert_ne!(db.interview(copied).await.unwrap().content.questions[0].id, theirs.content.questions[0].id);
    assert_eq!(db.interview(id).await.unwrap().content.questions[0].text, "Private");
    // Asking for another organization's list shows nothing.
    let scope = Scope { organization_id: world.org, viewer: eve, permission: Permission::ViewInterviews };
    assert_eq!(db.interviews(scope, &LIST).await.unwrap().total, 0);
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn library_questions_and_categories(pool: PgPool) {
    let world = World::new(pool).await;
    let db = &world.db;
    let category = db.create_category(world.org, "Databases").await.unwrap();
    let input =
        QuestionInput { text: "What is MVCC?".into(), category_id: Some(category.id), ..Default::default() };
    let id = db.create_question(world.org, None, &input).await.unwrap();
    world.interview(&["In an interview"]).await;
    let scope = world.scope(Permission::ViewInterviews);
    let filter = QuestionFilter { limit: 20, ..Default::default() };
    assert_eq!(db.questions(scope, true, &filter).await.unwrap().total, 2);
    let filter = QuestionFilter { library_only: true, ..filter };
    let page = db.questions(scope, true, &filter).await.unwrap();
    assert_eq!(page.items[0].category.as_deref(), Some("Databases"));
    db.update_question(id, world.org, &QuestionInput { text: "Explain MVCC".into(), ..input }).await.unwrap();
    assert_eq!(db.question(id).await.unwrap().content.text, "Explain MVCC");
    assert_eq!(db.question_categories(world.org).await.unwrap()[0].questions, 1);
    assert!(matches!(db.create_category(world.org, "Databases").await, Err(DbError::Conflict(_))));
    db.delete_category(world.org, category.id).await.unwrap();
    db.delete_question(id).await.unwrap();
    assert!(matches!(db.question(id).await, Err(DbError::NotFound)));
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn candidates_are_imported_invited_and_tracked(pool: PgPool) {
    let world = World::new(pool).await;
    let db = &world.db;
    let person = |name: &str, email: &str| CandidateInput {
        name: name.into(),
        email: email.into(),
        ..Default::default()
    };
    let rows = [
        (2, person("Cam", "cam@example.com")),
        (3, person("Cam again", "CAM@example.com")),
        (4, person("No mail", "")),
    ];
    let import = db.import_candidates(world.org, &rows).await.unwrap();
    assert_eq!((import.created, import.skipped[0].row, import.candidate_ids.len()), (2, 3, 2));
    let again = db.import_candidates(world.org, &rows[..1]).await.unwrap();
    assert_eq!(
        (again.created, again.candidate_ids),
        (0, import.candidate_ids[..1].to_vec()),
        "known already"
    );
    let scope = world.scope(Permission::ViewCandidates);
    let cam = db.candidates(scope, "cam", None, 10, 0).await.unwrap().items[0].clone();

    let interview = world.interview(&["Q"]).await;
    let invitation = |hash: &[u8]| NewInvitation {
        candidate_id: cam.id,
        token_hash: hash.to_vec(),
        token_cipher: b"sealed".to_vec(),
        expires_at: Utc::now() + Duration::days(7),
        mail: Some(mail()),
    };
    assert_eq!(db.invite_candidates(interview, world.user, &[invitation(b"a")]).await.unwrap(), 1);
    assert_eq!(
        db.invite_candidates(interview, world.user, &[invitation(b"b")]).await.unwrap(),
        0,
        "already invited"
    );
    let status = |s: InvitationStatus| {
        let db = db.clone();
        async move { db.candidates(scope, "", Some(s), 10, 0).await.unwrap().total }
    };
    assert_eq!(status(InvitationStatus::Invited).await, 1);
    let opened = db.open_invitation(b"a").await.unwrap().unwrap();
    assert_eq!(opened.status, InvitationStatus::NotStarted);
    let session = db
        .start_session(NewSession {
            organization_id: world.org,
            interview_id: interview,
            candidate_id: Some(cam.id),
            invitation_id: Some(opened.id),
            is_preview: false,
            name: "Cam",
            email: "cam@example.com",
            channel: Channel::Chat,
            token_hash: b"s".to_vec(),
            consent: true,
        })
        .await
        .unwrap();
    assert_eq!(status(InvitationStatus::InProgress).await, 1);
    assert_eq!(db.open_invitation(b"a").await.unwrap().unwrap().session_id, Some(session));
    db.complete_session(session).await.unwrap();
    assert_eq!(status(InvitationStatus::Completed).await, 1);
    db.review_session(session, world.user, Decision::Reject, "Not yet").await.unwrap();
    assert_eq!(status(InvitationStatus::Rejected).await, 1);

    let rows = db.candidate_invitations(cam.id, scope).await.unwrap();
    assert_eq!((rows[0].token_cipher.as_slice(), rows[0].data.session_id), (&b"sealed"[..], Some(session)));
    db.revoke_invitation(opened.id).await.unwrap();
    assert!(db.open_invitation(b"a").await.unwrap().is_none());
    assert_eq!(db.set_resume(cam.id, "k1", "text").await.unwrap(), None);
    assert_eq!(db.set_resume(cam.id, "k2", "text").await.unwrap(), Some("k1".into()));
    assert_eq!(db.delete_candidate(cam.id).await.unwrap(), Some("k2".into()));
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn an_interview_lists_everyone_who_takes_part(pool: PgPool) {
    let world = World::new(pool).await;
    let db = &world.db;
    let interview = world.interview(&["Q"]).await;
    let mut invitations = Vec::new();
    for name in ["Ann", "Ben", "Cam"] {
        let person =
            CandidateInput { name: name.into(), email: format!("{name}@example.com"), ..Default::default() };
        let invitation = NewInvitation {
            candidate_id: db.create_candidate(world.org, &person).await.unwrap(),
            token_hash: name.into(),
            token_cipher: b"sealed".to_vec(),
            expires_at: Utc::now() + Duration::days(7),
            mail: None,
        };
        db.invite_candidates(interview, world.user, &[invitation]).await.unwrap();
        invitations.push(db.open_invitation(name.as_bytes()).await.unwrap().unwrap());
    }
    // Ann finishes, Ben is withdrawn before starting, Cam waits, and Walter uses the public link.
    let start = |invitation: Option<&evalora_database::PublicInvitation>, name: &'static str, is_preview| {
        let session = NewSession {
            organization_id: world.org,
            interview_id: interview,
            candidate_id: invitation.map(|i| i.candidate_id),
            invitation_id: invitation.map(|i| i.id),
            is_preview,
            name,
            email: "",
            channel: Channel::Chat,
            token_hash: format!("{name}{is_preview}").into_bytes(),
            consent: true,
        };
        async move { db.start_session(session).await.unwrap() }
    };
    let ann = start(Some(&invitations[0]), "Ann", false).await;
    db.complete_session(ann).await.unwrap();
    db.revoke_invitation(invitations[0].id).await.unwrap();
    db.revoke_invitation(invitations[1].id).await.unwrap();
    let walter = start(None, "Walter", false).await;
    start(None, "Walter", true).await;

    let list = |search: &str, status, days| {
        let filter = ParticipantFilter { search: search.into(), status, days, limit: 10, offset: 0 };
        async move {
            let page = db.participants(interview, &filter).await.unwrap();
            assert_eq!(page.total as usize, page.items.len());
            page.items
        }
    };
    let everyone = list("", None, None).await;
    let names: Vec<_> = everyone.iter().map(|p| (p.name.as_str(), p.status)).collect();
    let expected =
        [("Walter", Progress::InProgress), ("Ann", Progress::Completed), ("Cam", Progress::NotStarted)];
    assert_eq!(names, expected);
    assert_eq!((everyone[0].invitation_id, everyone[0].session_id), (None, Some(walter)));
    assert_eq!((everyone[1].invitation_id, everyone[1].session_id), (Some(invitations[0].id), Some(ann)));
    assert_eq!(list("CAM@", None, None).await[0].name, "Cam");
    assert_eq!(list("", Some(Progress::Completed), None).await[0].name, "Ann");
    sqlx::query("UPDATE candidate_invitations SET created_at = now() - interval '10 days'")
        .execute(&world.pool)
        .await
        .unwrap();
    assert_eq!(list("", None, Some(7)).await.len(), 2, "Ann was invited long ago but started today");

    let totals = db.participant_totals(interview).await.unwrap();
    assert_eq!((totals.sessions, totals.completed, totals.average_seconds), (3, 1, Some(0.0)));
    let page = db.interviews(world.scope(Permission::ViewInterviews), &LIST).await.unwrap();
    assert_eq!(page.items[0].sessions, 3);
    let rows = db.invitations_by_id(&[invitations[0].id, invitations[2].id]).await.unwrap();
    let tokens: Vec<_> =
        rows.iter().map(|r| (r.data.candidate_name.as_str(), r.token_cipher.is_empty())).collect();
    assert!(tokens.contains(&("Ann", true)) && tokens.contains(&("Cam", false)), "{tokens:?}");
    assert_eq!(db.sessions_by_id(&[ann]).await.unwrap()[0].status, SessionStatus::Completed);
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn reminders_go_out_once(pool: PgPool) {
    let world = World::new(pool).await;
    let db = &world.db;
    let interview = world.interview(&["Q"]).await;
    db.set_interview_status(interview, InterviewStatus::Published).await.unwrap();
    let person = CandidateInput { name: "Cam".into(), email: "cam@example.com".into(), ..Default::default() };
    let candidate = db.create_candidate(world.org, &person).await.unwrap();
    let invitation = NewInvitation {
        candidate_id: candidate,
        token_hash: b"a".to_vec(),
        token_cipher: b"sealed".to_vec(),
        expires_at: Utc::now() + Duration::hours(5),
        mail: Some(mail()),
    };
    db.invite_candidates(interview, world.user, &[invitation]).await.unwrap();
    assert!(db.due_reminders(10).await.unwrap().is_empty(), "just invited");
    sqlx::query("UPDATE candidate_invitations SET emailed_at = now() - interval '3 days'")
        .execute(&world.pool)
        .await
        .unwrap();
    assert_eq!(db.due_reminders(10).await.unwrap()[0].candidate_name, "Cam");
    assert!(db.due_reminders(10).await.unwrap().is_empty());
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn a_session_runs_to_a_reviewed_report(pool: PgPool) {
    let world = World::new(pool).await;
    let db = &world.db;
    let interview = world.interview(&["Q1"]).await;
    let question = db.interview(interview).await.unwrap().content.questions[0].id;
    let session = world.session(interview, b"token").await;
    let state = db.session_by_token(b"token").await.unwrap().unwrap().flow().after(Move::Greet);
    let turn = |after, message, state| TurnWrite { session_id: session, after, message, state };
    let greeting =
        db.commit_turn(turn(None, says(Speaker::Interviewer, "Hi", question), state)).await.unwrap().unwrap();
    // A second request that started from the same point is discarded.
    assert!(
        db.commit_turn(turn(None, says(Speaker::Interviewer, "Hi", question), state))
            .await
            .unwrap()
            .is_none()
    );
    let reply =
        db.add_candidate_message(session, says(Speaker::Candidate, "I did it", question)).await.unwrap();
    assert!(reply.id > greeting.id);

    let result = ExecutionResult { stdout: "2".into(), ..Default::default() };
    db.save_execution(session, question.unwrap(), "a", "python", &result).await.unwrap();
    let same = Answer { code: "a".into(), code_language: "python".into(), ..Default::default() };
    db.save_answer(session, question.unwrap(), &same).await.unwrap();
    assert!(db.answer(session, question.unwrap()).await.unwrap().unwrap().execution.is_some());
    let forged = Answer { code: "b".into(), execution: Some(result), ..same };
    db.save_answer(session, question.unwrap(), &forged).await.unwrap();
    assert!(
        db.answer(session, question.unwrap()).await.unwrap().unwrap().execution.is_none(),
        "stale or forged"
    );

    db.add_event(session, IntegrityEvent::Paste, "12 characters").await.unwrap();
    db.add_recording(session, RecordingKind::Audio, "key", "audio/webm", 10, 0).await.unwrap();
    assert_eq!(db.next_segment(session, RecordingKind::Audio).await.unwrap(), 1);
    let done = FlowState { phase: Phase::Completed, ..state };
    db.commit_turn(turn(Some(reply.id), says(Speaker::Interviewer, "Bye", None), done))
        .await
        .unwrap()
        .unwrap();
    let late = db.add_candidate_message(session, says(Speaker::Candidate, "Wait", None)).await;
    assert!(matches!(late, Err(DbError::Conflict(_))));

    assert_eq!(db.claim_evaluation().await.unwrap(), Some(session));
    assert_eq!(db.claim_evaluation().await.unwrap(), None);
    let score = Score {
        scope: ScoreScope::Question,
        question_id: question,
        label: "Q1".into(),
        score: Some(8.0),
        weight: 1,
        feedback: "Good".into(),
        evidence: vec!["I did it".into()],
    };
    let report = Report {
        status: ReportStatus::Ready,
        overall_score: Some(8.0),
        summary: "S".into(),
        findings: Findings { strengths: vec!["Clear".into()], ..Default::default() },
        recommendation: Some(Recommendation::Yes),
        recommendation_why: "W".into(),
        scores: vec![score.clone()],
        model: "fake".into(),
        error: String::new(),
        human_decision: None,
        human_notes: String::new(),
        reviewed_by: None,
        reviewed_at: None,
    };
    db.save_evaluation(session, &report).await.unwrap();
    db.review_session(session, world.user, Decision::Advance, "Hire").await.unwrap();
    db.request_evaluation(session).await.unwrap();
    db.claim_evaluation().await.unwrap();
    db.save_evaluation(session, &report).await.unwrap();
    let detail = db.session_detail(session).await.unwrap();
    let stored = detail.report.unwrap();
    assert_eq!((stored.scores, stored.reviewed_by.as_deref()), (vec![score], Some("Ana")));
    assert_eq!(stored.human_decision, Some(Decision::Advance), "a new AI run keeps the human decision");
    assert_eq!((detail.messages.len(), detail.events.len(), detail.recordings.len()), (3, 1, 1));

    let scope = world.scope(Permission::ViewCandidates);
    let page = db.sessions(scope, &SessionFilter { limit: 10, ..Default::default() }).await.unwrap();
    assert_eq!(page.items[0].overall_score, Some(8.0));
    db.notify_reviewers(session, "completed", "Done", "", "/x").await.unwrap();
    assert_eq!(db.notifications(world.user, 10).await.unwrap().total, 1);
    db.read_notifications(world.user, None).await.unwrap();
    assert_eq!(db.notifications(world.user, 10).await.unwrap().total, 0);

    let dashboard = db.dashboard(world.org, world.user, None, 7).await.unwrap();
    assert_eq!((dashboard.interviews, dashboard.sessions, dashboard.questions), (1, 1, 1));
    assert_eq!((dashboard.average_score, dashboard.completion_rate), (Some(8.0), Some(1.0)));
    assert_eq!(dashboard.daily.len(), 7);
    assert_eq!(dashboard.daily[6].messages, 3);
    assert_eq!(db.delete_session(session).await.unwrap(), ["key"]);
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn restricted_projects_stay_out_of_lists_and_totals(pool: PgPool) {
    let world = World::new(pool).await;
    let db = &world.db;
    let interview = world.interview(&["Q"]).await;
    world.session(interview, b"t").await;
    let reviewer = world.member("rev@example.com", "reviewer").await;
    let member = world.member("mem@example.com", "member").await;
    let seen = |user| {
        let db = db.clone();
        async move {
            let d = db.dashboard(world.org, user, None, 7).await.unwrap();
            (d.interviews, d.sessions, d.recent_sessions.len())
        }
    };
    assert_eq!(seen(reviewer).await, (1, 1, 1));
    assert_eq!(seen(member).await, (1, 0, 0), "members do not see candidate sessions");
    sqlx::query("UPDATE projects SET visibility = 'restricted'").execute(&world.pool).await.unwrap();
    assert_eq!(seen(reviewer).await, (0, 0, 0));
    db.set_project_member(world.project, member, Some(Role::Interviewer)).await.unwrap();
    assert_eq!(seen(member).await, (1, 1, 1), "a project role can raise access");
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn quiet_sessions_are_marked_and_can_resume(pool: PgPool) {
    let world = World::new(pool).await;
    let db = &world.db;
    let interview = world.interview(&["Q"]).await;
    let session = world.session(interview, b"t").await;
    sqlx::query("UPDATE interview_sessions SET last_activity_at = now() - interval '2 days'")
        .execute(&world.pool)
        .await
        .unwrap();
    assert_eq!(db.abandon_stale_sessions().await.unwrap(), 1);
    db.resume_session(session, b"new", Channel::Voice).await.unwrap();
    assert!(db.session_by_token(b"t").await.unwrap().is_none());
    assert_eq!(db.session_by_token(b"new").await.unwrap().unwrap().channel, Channel::Voice);
    db.add_candidate_message(session, says(Speaker::Candidate, "Back", None)).await.unwrap();
    let detail = db.session_detail(session).await.unwrap();
    assert_eq!(
        (detail.summary.status, detail.summary.active_seconds),
        (SessionStatus::InProgress, 120),
        "idle time is capped"
    );
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn practice_is_private_and_separate(pool: PgPool) {
    let world = World::new(pool).await;
    let db = &world.db;
    let interview = world.interview(&["Q1", "Q2"]).await;
    let question = db.interview(interview).await.unwrap().content.questions[0].id.unwrap();
    let start = StartPractice {
        interview_id: interview,
        channel: Channel::Chat,
        company: "Acme".into(),
        job_description: String::new(),
        resume_text: String::new(),
    };
    let id = db.start_practice(world.user, &start).await.unwrap();
    let feedback = |score| Feedback { score, verdict: "Ok".into(), ..Default::default() };
    db.add_attempt(id, question, "First", Some(&feedback(4.0))).await.unwrap();
    let second = db.add_attempt(id, question, "Second", Some(&feedback(7.0))).await.unwrap();
    assert_eq!(second.attempt_number, 2);
    let summary = db.practice_summary(world.user, id).await.unwrap();
    assert_eq!((summary.questions, summary.answered, summary.average_score), (2, 1, Some(7.0)));
    let eve = world.member("eve@example.com", "administrator").await;
    assert!(matches!(db.practice_summary(eve, id).await, Err(DbError::NotFound)));
    assert_eq!(db.dashboard(world.org, world.user, None, 7).await.unwrap().sessions, 0);

    let input = AnswerBankInput {
        question_text: "Q1".into(),
        answer_text: "Second".into(),
        category: "Core".into(),
        skills: vec!["Rust".into()],
        source_attempt_id: Some(second.id),
    };
    let saved = db.save_answer_bank(world.user, None, &input).await.unwrap();
    let edited = AnswerBankInput { answer_text: "Better".into(), ..input.clone() };
    assert!(matches!(db.save_answer_bank(eve, Some(saved.id), &edited).await, Err(DbError::NotFound)));
    db.save_answer_bank(world.user, Some(saved.id), &edited).await.unwrap();
    let page = db.saved_answers(world.user, "rust", Some("Core"), 10, 0).await.unwrap();
    assert_eq!(page.items[0].answer_text, "Better");
    db.complete_practice(world.user, id).await.unwrap();
    db.delete_practice(world.user, id).await.unwrap();
    db.delete_saved_answer(world.user, saved.id).await.unwrap();
}
