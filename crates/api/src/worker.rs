//! Background work: email, reminders, evaluations and stale sessions.
//!
//! Every job is claimed in the database, so several servers can run a worker,
//! and work interrupted by a restart is picked up again.

use std::time::Duration;

use evalora_ai::AiError;
use evalora_database::Mail;
use evalora_domain::ReportStatus;
use evalora_domain::api::{Answer, Report};
use evalora_interview_engine::{EvaluationInput, evaluate};
use evalora_notify::Email;
use futures::future::join_all;
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::live::transcript;
use crate::state::AppState;

const TICK: Duration = Duration::from_secs(3);
const EVALUATIONS_AT_ONCE: usize = 3;

pub(crate) fn mail(recipient: &str, email: Email) -> Mail {
    Mail { recipient: recipient.to_owned(), subject: email.subject, text: email.text, html: email.html }
}

/// Runs until the process stops.
pub async fn run_worker(state: AppState) {
    let mut tick = tokio::time::interval(TICK);
    tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        tick.tick().await;
        work_once(&state).await;
    }
}

/// Does everything that is due. Failures are logged and retried on a later tick.
pub async fn work_once(state: &AppState) {
    let evaluations = join_all((0..EVALUATIONS_AT_ONCE).map(|_| evaluate_next(state)));
    let (mail, reminders, stale, evaluations) = tokio::join!(
        send_mail(state),
        send_reminders(state),
        async { state.db().abandon_stale_sessions().await.map(|_| ()).map_err(ApiError::from) },
        evaluations
    );
    for (job, result) in [("mail", mail), ("reminders", reminders), ("stale sessions", stale)]
        .into_iter()
        .chain(evaluations.into_iter().map(|result| ("evaluation", result)))
    {
        if let Err(error) = result {
            tracing::error!(?error, job, "background job failed");
        }
    }
}

async fn send_mail(state: &AppState) -> ApiResult<()> {
    let queued = state.db().claim_mail(20).await?;
    let sends = queued.into_iter().map(|item| async move {
        let email = Email { subject: item.subject, text: item.text_body, html: item.html_body };
        match state.services().mailer.send(&item.recipient, &email).await {
            Ok(()) => state.db().mail_sent(item.id).await,
            Err(error) => {
                tracing::warn!(%error, attempt = item.attempts, "could not send an email");
                state.db().mail_failed(item.id, &error.to_string()).await
            }
        }
    });
    join_all(sends).await.into_iter().collect::<Result<Vec<_>, _>>()?;
    Ok(())
}

async fn send_reminders(state: &AppState) -> ApiResult<()> {
    for due in state.db().due_reminders(50).await? {
        let Some(link) = state.invitation_link(&due.token_cipher) else { continue };
        let expires = due.expires_at.format("%e %B %Y").to_string();
        let email = evalora_notify::templates::interview_reminder(
            &due.candidate_name,
            &due.organization,
            &due.interview_title,
            expires.trim(),
            &link,
        );
        state.db().queue_mail(&mail(&due.candidate_email, email)).await?;
    }
    Ok(())
}

async fn evaluate_next(state: &AppState) -> ApiResult<()> {
    let Some(session) = state.db().claim_evaluation().await? else { return Ok(()) };
    match evaluate_session(state, session).await {
        Ok(report) => {
            state.db().save_evaluation(session, &report).await?;
            let path = format!("/sessions/{session}");
            state.db().notify_reviewers(session, "report_ready", "An evaluation is ready", "", &path).await?;
        }
        Err(error) => {
            tracing::warn!(?error, %session, "evaluation failed");
            state.db().fail_evaluation(session, &error.to_string()).await?;
        }
    }
    Ok(())
}

async fn evaluate_session(state: &AppState, session: Uuid) -> ApiResult<Report> {
    let detail = state.db().session_detail(session).await?;
    let interview = state.db().interview(detail.summary.interview_id).await?;
    let models = state.models(interview.organization_id).await?;
    let Ok(model) = models.chat() else {
        return Err(ApiError::Unavailable(
            "No AI provider is configured, so there is no evaluation. Add one in Project settings and run it again, or review the transcript yourself.",
        ));
    };
    let questions = &interview.content.questions;
    let answers: Vec<(usize, Answer)> = detail
        .answers
        .iter()
        .filter_map(|a| Some((questions.iter().position(|q| q.id == Some(a.question_id))?, a.answer.clone())))
        .collect();
    let input = EvaluationInput {
        interview: &interview.content,
        transcript: &transcript(&detail.messages, questions),
        answers: &answers,
    };
    let limit = Duration::from_secs(480);
    let result =
        tokio::time::timeout(limit, evaluate(model, &input)).await.map_err(|_| AiError::Timeout)??;
    Ok(Report {
        status: ReportStatus::Ready,
        overall_score: result.overall_score,
        summary: result.summary,
        findings: result.findings,
        recommendation: result.recommendation,
        recommendation_why: result.recommendation_why,
        scores: result.scores,
        model: result.model,
        error: String::new(),
        human_decision: None,
        human_notes: String::new(),
        reviewed_by: None,
        reviewed_at: None,
    })
}
