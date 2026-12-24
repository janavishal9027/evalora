//! One session: the report, the answers, the transcript and the team's decision.

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use dioxus::prelude::*;
use evalora_domain::api::{
    ExecutionResult, Message, QuestionAnswer, Recording, Report, ReviewRequest, Score, SessionDetail,
    SessionEvent,
};
use evalora_domain::rbac::Permission;
use evalora_domain::{
    Channel, Decision, QuestionKind, RecordingKind, ReportStatus, ScoreScope, SessionStatus, Speaker,
};
use reqwest::Method;
use serde_json::json;
use uuid::Uuid;

use super::interviews::channel_icon;
use crate::api::Body;
use crate::components::{
    Avatar, Badge, BoardImage, Button, Card, CodeBlock, Confirm, Empty, Fresh, Glyph, Icon, Look, Notice,
    PageHeader, Pick, Problem, ScoreRing, Shade, Shaded, TextArea, count, date_time, duration, use_id,
};
use crate::js;
use crate::route::Route;
use crate::state::{Fetch, use_action, use_app, use_fetch};

#[component]
pub fn SessionPage(id: ReadSignal<Uuid>) -> Element {
    let app = use_app();
    let session = use_fetch::<SessionDetail>(move || format!("/sessions/{id}"));
    // Follow an interview or an evaluation that is still running.
    use_future(move || async move {
        loop {
            js::sleep(4_000).await;
            let moving = session.value().is_some_and(|detail| {
                let report = detail.report.as_ref().map(|report| report.status);
                detail.summary.status == SessionStatus::InProgress
                    || matches!(report, Some(ReportStatus::Pending | ReportStatus::Running))
            });
            if moving && let Ok(value) = app.api.get(&format!("/sessions/{}", id.peek())).await {
                session.set(value);
            }
        }
    });
    session.view(move |detail| rsx! { Fresh { on: "{detail.summary.id}", Detail { detail, session } } })
}

#[component]
fn Detail(detail: SessionDetail, session: Fetch<SessionDetail>) -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let action = use_action();
    let mut deleting = use_signal(|| false);
    let summary = detail.summary.clone();
    let id = summary.id;
    let may_review = app.can_somewhere(Permission::ReviewSessions);
    let may_manage = app.can_somewhere(Permission::ManageCandidates);
    let live = summary.status == SessionStatus::InProgress && summary.channel == Channel::Video;
    let score = detail.report.as_ref().and_then(|report| report.overall_score);
    rsx! {
        PageHeader { title: summary.participant_name.clone(), text: summary.interview_title.clone(),
            // Web views on phones can't print.
            if cfg!(windows) {
                Button { look: Look::Secondary, icon: Icon::Print, onclick: move |_| js::tell("print", ()), "Print or save as PDF" }
            }
            if may_manage {
                Button { look: Look::Secondary, icon: Icon::Trash, label: "Delete session", onclick: move |_| deleting.set(true) }
            }
        }
        div { class: "grid gap-6",
            div { class: "flex flex-wrap items-center gap-5 rounded-lg border border-line bg-surface p-5",
                Avatar { name: summary.participant_name.clone(), large: true }
                div { class: "min-w-52 flex-1",
                    p { class: "flex flex-wrap items-center gap-2",
                        if let Some(candidate) = detail.candidate_id {
                            Link { to: Route::CandidatePage { id: candidate }, class: "font-medium hover:underline", "{summary.participant_name}" }
                        } else {
                            span { class: "font-medium", "{summary.participant_name}" }
                        }
                        Badge { shade: summary.status.shade(), "{summary.status.label()}" }
                        if detail.is_preview {
                            Badge { "Preview" }
                        }
                    }
                    if !summary.participant_email.is_empty() {
                        p { class: "text-soft", "{summary.participant_email}" }
                    }
                    p { class: "mt-2 flex flex-wrap gap-x-4 gap-y-1 text-soft",
                        span { class: "flex items-center gap-1.5", Glyph { icon: Icon::Calendar, size: 14 } {date_time(summary.started_at)} }
                        span { class: "flex items-center gap-1.5", Glyph { icon: Icon::Clock, size: 14 } {duration(summary.active_seconds.into())} }
                        span { class: "flex items-center gap-1.5", Glyph { icon: channel_icon(summary.channel), size: 14 } "{summary.channel.label()}" }
                        span { class: "flex items-center gap-1.5", Glyph { icon: Icon::Interviews, size: 14 } {count(summary.messages, "message")} }
                    }
                }
                ScoreRing { score, label: "out of 10" }
            }
            if live {
                Observer { id }
            }
            ReportView { report: detail.report.clone(), status: summary.status, id, session, may_review }
            if may_review && summary.status == SessionStatus::Completed {
                if let Some(report) = detail.report.clone() {
                    Review { id, report, session }
                }
            }
            if !detail.answers.is_empty() {
                Card { title: "Written answers",
                    div { class: "grid gap-6",
                        for answer in detail.answers.clone() {
                            AnswerView { key: "{answer.question_id}", answer }
                        }
                    }
                }
            }
            if !detail.recordings.is_empty() {
                Recordings { id, recordings: detail.recordings.clone() }
            }
            Card { title: "Transcript",
                if detail.messages.is_empty() {
                    p { class: "text-soft", "Nothing has been said yet." }
                }
                Transcript { messages: detail.messages.clone(), candidate: summary.participant_name.clone() }
            }
            if !detail.events.is_empty() {
                Events { events: detail.events.clone() }
            }
        }
        if deleting() {
            Confirm {
                title: "Delete this session?",
                text: "The transcript, answers, report and recordings are deleted for good.",
                action: "Delete session",
                busy: (action.busy)(),
                onclose: move |()| deleting.set(false),
                onconfirm: move |()| action.run(async move {
                    match app.api.delete(&format!("/sessions/{id}")).await {
                        Ok(()) => { app.done("Session deleted."); navigator.replace(Route::sessions()); }
                        Err(failure) => app.fail(&failure),
                    }
                    Ok(())
                }),
            }
        }
    }
}

#[component]
fn ReportView(
    report: Option<Report>,
    status: SessionStatus,
    id: Uuid,
    session: Fetch<SessionDetail>,
    may_review: bool,
) -> Element {
    let app = use_app();
    let action = use_action();
    let evaluate = move |_| {
        action.run(async move {
            app.api.post::<()>(&format!("/sessions/{id}/evaluate"), &()).await?;
            session.reload();
            Ok(())
        });
    };
    let Some(report) = report else {
        return rsx! {
            Empty {
                icon: Icon::Document,
                title: "No report yet",
                text: if status == SessionStatus::Completed { "This interview has not been evaluated." } else { "The report is written when the interview ends. You can also evaluate what is there so far." },
                if may_review {
                    Button { look: Look::Secondary, icon: Icon::Sparkles, busy: (action.busy)(), onclick: evaluate, "Evaluate now" }
                }
            }
            Problem { message: action.message() }
        };
    };
    match report.status {
        ReportStatus::Pending | ReportStatus::Running => {
            return rsx! {
                Card {
                    p { class: "flex items-center gap-3", role: "status", crate::components::Spinner {} "The AI is reading the interview. This page updates by itself." }
                }
            };
        }
        ReportStatus::Failed => {
            return rsx! {
                Notice { shade: Shade::Warn,
                    div { class: "flex flex-wrap items-center justify-between gap-3",
                        span { "The evaluation could not be completed. {report.error}" }
                        if may_review {
                            Button { look: Look::Secondary, small: true, icon: Icon::Refresh, busy: (action.busy)(), onclick: evaluate, "Try again" }
                        }
                    }
                }
                Problem { message: action.message() }
            };
        }
        ReportStatus::Ready => {}
    }
    let findings = report.findings.clone();
    let (questions, criteria): (Vec<Score>, Vec<Score>) =
        report.scores.iter().cloned().partition(|score| score.scope == ScoreScope::Question);
    rsx! {
        Notice { icon: Icon::Bot,
            "An AI wrote this report from the transcript, using {report.model}. It can be wrong. Check the evidence, and let a person decide."
        }
        Card {
            title: "Summary",
            actions: rsx! {
                if may_review {
                    Button { look: Look::Quiet, small: true, class: "no-print", icon: Icon::Refresh, busy: (action.busy)(), onclick: evaluate, "Evaluate again" }
                }
            },
            p { class: "prose-text", "{report.summary}" }
            if let Some(recommendation) = report.recommendation {
                div { class: "mt-4 rounded-md border border-line p-3",
                    p { class: "flex items-center gap-2 font-medium", "AI suggestion" Badge { shade: recommendation.shade(), "{recommendation.label()}" } }
                    p { class: "mt-1 text-soft", "{report.recommendation_why}" }
                }
            }
            Problem { message: action.message() }
        }
        div { class: "grid items-start gap-4 md:grid-cols-2",
            FindingList { title: "Strengths", icon: Icon::Check, shade: Shade::Good, items: findings.strengths }
            FindingList { title: "Weaknesses", icon: Icon::Alert, shade: Shade::Warn, items: findings.weaknesses }
            FindingList { title: "Key highlights", icon: Icon::Sparkles, shade: Shade::Accent, items: findings.highlights }
            FindingList { title: "Missing concepts", icon: Icon::Question, shade: Shade::Plain, items: findings.missing_concepts }
            FindingList { title: "Areas to improve", icon: Icon::Trend, shade: Shade::Plain, items: findings.improvements }
        }
        if !criteria.is_empty() {
            ScoreList { title: "Criteria", text: "These decide the overall score, by weight.", scores: criteria, weighted: true }
        }
        if !questions.is_empty() {
            ScoreList { title: "Question by question", text: "", scores: questions, weighted: false }
        }
    }
}

#[component]
fn FindingList(title: String, icon: Icon, shade: Shade, items: Vec<String>) -> Element {
    if items.is_empty() {
        return rsx! {};
    }
    let color = match shade {
        Shade::Good => "text-good",
        Shade::Warn => "text-warn",
        Shade::Accent => "text-accent",
        _ => "text-soft",
    };
    rsx! {
        section { class: "rounded-lg border border-line bg-surface p-5",
            h2 { class: "mb-3 flex items-center gap-2 text-base", Glyph { icon, class: color } "{title}" }
            ul { class: "grid list-disc gap-1.5 pl-5 marker:text-soft",
                for item in items {
                    li { key: "{item}", "{item}" }
                }
            }
        }
    }
}

#[component]
fn ScoreList(title: String, text: String, scores: Vec<Score>, weighted: bool) -> Element {
    rsx! {
        Card { title, text,
            ul { class: "divide-y divide-line",
                for (index , score) in scores.into_iter().enumerate() {
                    li { key: "{index}", class: "flex items-start gap-4 py-4 first:pt-0 last:pb-0",
                        ScoreRing { score: score.score, size: 56 }
                        div { class: "min-w-0 flex-1",
                            p { class: "font-medium [overflow-wrap:anywhere]",
                                "{score.label}"
                                if weighted && score.weight != 1 {
                                    span { class: "ml-2 text-xs font-normal text-soft", "weight {score.weight}" }
                                }
                            }
                            if score.score.is_none() {
                                p { class: "text-xs text-soft", "Not enough evidence to score." }
                            }
                            p { class: "mt-1 text-soft", "{score.feedback}" }
                            for quote in score.evidence {
                                blockquote { key: "{quote}", class: "mt-2 border-l-2 border-accent/60 pl-3 text-soft italic", "“{quote}”" }
                            }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Review(id: Uuid, report: Report, session: Fetch<SessionDetail>) -> Element {
    let app = use_app();
    let action = use_action();
    let mut decision = use_signal(|| report.human_decision.unwrap_or(Decision::Hold));
    let mut notes = use_signal(|| report.human_notes.clone());
    rsx! {
        Card { title: "Your team's decision", text: "This is what counts. The AI never decides.",
            if let (Some(by), Some(at), Some(made)) = (&report.reviewed_by, report.reviewed_at, report.human_decision) {
                p { class: "mb-4 flex items-center gap-2", Badge { shade: made.shade(), "{made.label()}" } span { class: "text-soft", "by {by}, {date_time(at)}" } }
            }
            form {
                class: "no-print grid gap-4",
                onsubmit: move |event| {
                    event.prevent_default();
                    action.run(async move {
                        let review = ReviewRequest { decision: decision(), notes: notes() };
                        session.set(app.api.put(&format!("/sessions/{id}/review"), &review).await?);
                        app.done("Decision recorded.");
                        Ok(())
                    });
                },
                div { class: "max-w-52", Pick { label: "Decision", value: decision(), onchange: move |value| decision.set(value) } }
                TextArea { label: "Notes for your team", rows: 3, error: action.field("notes"), value: notes(), oninput: move |text| notes.set(text) }
                Problem { message: action.message() }
                div { Button { submit: true, icon: Icon::Check, busy: (action.busy)(), "Record decision" } }
            }
        }
    }
}

#[component]
pub fn AnswerView(answer: QuestionAnswer) -> Element {
    let content = answer.answer;
    rsx! {
        div { class: "grid gap-3",
            p { class: "font-medium", "{answer.question}" }
            if answer.kind.is_choice() {
                ul { class: "grid gap-1.5",
                    for (index , option) in answer.options.iter().enumerate() {
                        li { key: "{index}", class: "flex items-center gap-2",
                            if content.selected_options.contains(&(index as i32)) {
                                Glyph { icon: Icon::Check, class: "text-accent" }
                                span { class: "font-medium", "{option.label}" }
                                Badge { shade: if option.is_correct { Shade::Good } else { Shade::Plain }, if option.is_correct { "Chosen, correct" } else { "Chosen" } }
                            } else {
                                span { class: "size-4" }
                                span { class: "text-soft", "{option.label}" }
                                if option.is_correct {
                                    Badge { "Correct" }
                                }
                            }
                        }
                    }
                }
            }
            if !content.code.is_empty() {
                CodeBlock { code: content.code.clone(), language: content.code_language.clone() }
            }
            if let Some(execution) = content.execution.clone() {
                ExecutionView { result: execution }
            }
            if let Some(board) = content.whiteboard.clone().filter(|board| !board.is_empty() && answer.kind != QuestionKind::Coding) {
                BoardImage { board }
            }
        }
    }
}

#[component]
pub fn ExecutionView(result: ExecutionResult) -> Element {
    rsx! {
        div { class: "grid gap-2", role: "status",
            if !result.cases.is_empty() {
                p { class: "font-medium", "{result.passed()} of {result.cases.len()} test cases passed" }
                ul { class: "grid gap-1",
                    for case in result.cases.iter() {
                        li { key: "{case.name}", class: "flex flex-wrap items-center gap-2",
                            Badge { shade: if case.passed { Shade::Good } else { Shade::Bad }, icon: if case.passed { Icon::Check } else { Icon::Close }, if case.passed { "Passed" } else { "Failed" } }
                            "{case.name}"
                            if !case.passed && !case.actual_output.is_empty() {
                                code { class: "font-mono text-xs text-soft", "printed {case.actual_output:?}" }
                            }
                        }
                    }
                }
            }
            if !result.stdout.is_empty() {
                CodeBlock { language: "Output", code: result.stdout.clone() }
            }
            if !result.stderr.is_empty() {
                CodeBlock { language: "Errors", code: result.stderr.clone() }
            }
        }
    }
}

#[component]
pub fn Transcript(messages: Vec<Message>, candidate: String) -> Element {
    rsx! {
        ol { class: "grid gap-4",
            for message in messages {
                li { key: "{message.id}", class: "flex gap-3",
                    span { class: if message.speaker == Speaker::Candidate { "mt-0.5 text-soft" } else { "mt-0.5 text-accent" },
                        Glyph { icon: if message.speaker == Speaker::Candidate { Icon::User } else { Icon::Bot } }
                    }
                    div { class: "min-w-0 flex-1",
                        p { class: "text-xs text-soft",
                            if message.speaker == Speaker::Candidate { "{candidate}" } else { "Interviewer" }
                            if message.is_follow_up { " · follow-up" }
                            " · " {message.created_at.with_timezone(&chrono::Local).format("%H:%M").to_string()}
                        }
                        p { class: "prose-text", "{message.content}" }
                    }
                }
            }
        }
    }
}

#[component]
fn Events(events: Vec<SessionEvent>) -> Element {
    rsx! {
        Card { title: "Integrity events", text: "What the candidate's app reported. A person can leave the app for harmless reasons, and it can't see everything, so treat these as questions to ask.",
            ul { class: "divide-y divide-line",
                for (index , event) in events.into_iter().enumerate() {
                    li { key: "{index}", class: "flex flex-wrap justify-between gap-2 py-2",
                        span { "{event.kind.label()}" if !event.detail.is_empty() { span { class: "text-soft", " ({event.detail})" } } }
                        span { class: "text-soft tabular-nums", {event.occurred_at.with_timezone(&chrono::Local).format("%H:%M:%S").to_string()} }
                    }
                }
            }
        }
    }
}

/// Recordings need the access token, so they are fetched and then handed to the player.
#[component]
fn Recordings(id: Uuid, recordings: Vec<Recording>) -> Element {
    let app = use_app();
    let player = use_id();
    let action = use_action();
    let mut playing = use_signal(|| None::<Uuid>);
    let is_video = recordings.iter().any(|recording| recording.kind != RecordingKind::Audio);
    let kinds: Vec<_> = [RecordingKind::Video, RecordingKind::Screen, RecordingKind::Audio]
        .into_iter()
        .map(|kind| (kind, recordings.iter().filter(|part| part.kind == kind).cloned().collect::<Vec<_>>()))
        .filter(|(_, parts)| !parts.is_empty())
        .collect();
    rsx! {
        Card { title: "Recording", text: "Stored in parts of about a minute. Only people who can see this session can play them.", class: "no-print",
            div { class: if playing().is_none() { "hidden" } else { "mb-4" },
                if is_video {
                    video { id: "{player}", class: "aspect-video w-full rounded-lg bg-black", controls: true }
                } else {
                    audio { id: "{player}", class: "w-full", controls: true }
                }
            }
            div { class: "grid gap-3",
                for (kind , parts) in kinds {
                    div { key: "{kind}", class: "flex flex-wrap items-center gap-2", role: "group", "aria-label": "{kind.label()}",
                        span { class: "w-16 text-xs text-soft", "{kind.label()}" }
                        for recording in parts {
                            Button {
                                key: "{recording.id}",
                                look: if playing() == Some(recording.id) { Look::Primary } else { Look::Secondary },
                                small: true,
                                icon: Icon::Play,
                                busy: (action.busy)() && playing() == Some(recording.id),
                                onclick: {
                                    let player = player.clone();
                                    move |_| {
                                        let player = player.clone();
                                        playing.set(Some(recording.id));
                                        action.run(async move {
                                            let path = format!("/sessions/{id}/recordings/{}", recording.id);
                                            let (kind, bytes) = app.api.file(Method::GET, &path, Body::Empty).await?;
                                            js::tell("play", (player, kind, BASE64_STANDARD.encode(bytes)));
                                            Ok(())
                                        });
                                    }
                                },
                                "Part {recording.segment_index + 1}"
                            }
                        }
                    }
                }
            }
            Problem { message: action.message() }
        }
    }
}

/// Watches a video interview while it happens. The candidate is told.
#[component]
fn Observer(id: Uuid) -> Element {
    let app = use_app();
    let view = use_id();
    let screen = format!("{view}-screen");
    let mut watching = use_signal(|| false);
    let mut shared = use_signal(|| false);
    let mut status = use_signal(String::new);
    use_drop(|| js::stop("observe"));
    let start = {
        let (view, screen) = (view.clone(), screen.clone());
        move |_| {
            watching.set(true);
            shared.set(false);
            let mut eval = js::open(
                "observe",
                [
                    json!({ "url": app.api.socket_url(&format!("/sessions/{id}/observe")), "token": app.api.token(), "view": view, "screen": screen }),
                ],
            );
            spawn(async move {
                while let Ok(state) = eval.recv::<String>().await {
                    match state.as_str() {
                        "screen_on" => shared.set(true),
                        "screen_off" => shared.set(false),
                        _ => status.set(state),
                    }
                }
            });
        }
    };
    let text = match status.read().as_str() {
        "candidate_online" | "connecting" => "Connecting to the candidate…",
        "connected" => "Live",
        "candidate_offline" => "The candidate is not connected right now.",
        "offline" | "failed" => "The connection failed. Networks with strict firewalls need a TURN server.",
        _ => "Waiting for the candidate…",
    };
    rsx! {
        Card { title: "Interview in progress", text: "You can watch and listen. The candidate sees that someone is observing.", class: "no-print",
            if watching() {
                div { class: if shared() { "grid items-start gap-3 md:grid-cols-[2fr_1fr]" },
                    video { id: "{screen}", class: if shared() { "aspect-video w-full rounded-lg bg-black" } else { "hidden" }, autoplay: true, controls: true, muted: true, "aria-label": "The candidate's screen" }
                    video { id: "{view}", class: "aspect-video w-full rounded-lg bg-black", autoplay: true, controls: true, "aria-label": "The candidate's camera" }
                }
                div { class: "mt-3 flex items-center justify-between",
                    p { class: "text-soft", role: "status", "{text}" }
                    Button { look: Look::Secondary, icon: Icon::Stop, onclick: move |_| { js::stop("observe"); watching.set(false); status.set(String::new()); }, "Stop watching" }
                }
            } else {
                Button { icon: Icon::Eye, onclick: start, "Watch live" }
            }
        }
    }
}
