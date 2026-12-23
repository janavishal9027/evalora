use dioxus::prelude::*;
use evalora_domain::api::{Count, DailyActivity, Dashboard as Totals, InterviewSummary, SessionSummary};
use evalora_domain::rbac::Permission;
use evalora_domain::{InterviewStatus, QuestionKind, SessionStatus, Variants};

use super::interviews::StatusBadge;
use super::sessions::SessionTable;
use crate::api::with_query;
use crate::components::{
    BarChart, Breakdown, Card, Empty, Icon, LinkButton, PageHeader, Select, Series, StatCard, count,
    duration, score_text,
};
use crate::route::Route;
use crate::state::{use_app, use_fetch};

#[component]
pub fn Dashboard() -> Element {
    let app = use_app();
    let mut days = use_signal(|| "14".to_owned());
    let totals = use_fetch::<Totals>(move || {
        let project = app.project_filter();
        with_query(
            &format!("/orgs/{}/dashboard", app.org()),
            &[("project_id", &project), ("days", &days.read())],
        )
    });
    rsx! {
        PageHeader { title: "Dashboard", text: "Overview of your interview activity",
            div { class: "w-36",
                Select {
                    name: "Period",
                    value: days(),
                    options: [("14", "Last 14 days"), ("30", "Last 30 days"), ("90", "Last 90 days")].map(|(days, text)| (days.to_owned(), text.to_owned())).to_vec(),
                    onchange: move |value| days.set(value),
                }
            }
            if app.can_somewhere(Permission::ManageInterviews) {
                LinkButton { to: Route::NewInterview {}, icon: Icon::Plus, "New Interview" }
            }
        }
        {totals.view(|totals| rsx! { Overview { totals } })}
    }
}

/// Counts arrive under their stored names and are shown under their labels.
fn labelled<T: Variants>(counts: Vec<Count>) -> Vec<Count> {
    let label = |text: &str| T::VARIANTS.iter().find(|v| v.text() == text).map(|v| v.name().to_owned());
    counts.into_iter().map(|item| Count { label: label(&item.label).unwrap_or(item.label), ..item }).collect()
}

#[component]
fn Overview(totals: Totals) -> Element {
    let app = use_app();
    let days: Vec<String> = totals.daily.iter().map(|day| day.date.format("%b %-d").to_string()).collect();
    let line = |name, color, value: fn(&DailyActivity) -> i64| Series {
        name,
        color,
        values: totals.daily.iter().map(value).collect(),
    };
    let sees_candidates = app.can_somewhere(Permission::ViewCandidates);
    let rate = totals.completion_rate.map_or_else(|| "–".into(), |rate| format!("{:.0}%", rate * 100.0));
    rsx! {
        div { class: "grid gap-6",
            div { class: "grid gap-4 sm:grid-cols-2 lg:grid-cols-4",
                StatCard { icon: Icon::Interviews, label: "Total Interviews", value: totals.interviews.to_string() }
                StatCard { icon: Icon::Sessions, label: "Total Sessions", value: totals.sessions.to_string(), note: "{rate} completed" }
                StatCard { icon: Icon::Clock, label: "Total Duration", value: duration(totals.active_seconds) }
                StatCard { icon: Icon::Question, label: "Total Questions", value: totals.questions.to_string() }
            }
            div { class: "grid gap-6 lg:grid-cols-2",
                BarChart { title: "Daily Sessions", days: days.clone(), series: vec![line("Sessions", 1, |day| day.sessions)] }
                BarChart { title: "Daily Session Time (min)", days: days.clone(), series: vec![line("Minutes", 2, |day| day.minutes)] }
                BarChart { title: "Daily Messages", days: days.clone(), series: vec![line("Messages", 3, |day| day.messages)] }
                BarChart { title: "Daily Interviews & Questions", days, series: vec![line("Interviews", 4, |day| day.interviews), line("Questions", 5, |day| day.questions)] }
            }
            div { class: "grid gap-4 sm:grid-cols-2",
                StatCard { icon: Icon::Practice, label: "Average Score", value: score_text(totals.average_score), note: "Out of 10, over evaluated sessions" }
                StatCard { icon: Icon::Users, label: "Active Candidates", value: totals.active_candidates.to_string(), note: "Took part in this period" }
            }
            div { class: "grid gap-6 lg:grid-cols-3",
                Breakdown { title: "Sessions by Status", items: labelled::<SessionStatus>(totals.sessions_by_status.clone()), color: 1 }
                Breakdown { title: "Interviews by Status", items: labelled::<InterviewStatus>(totals.interviews_by_status.clone()), color: 4 }
                Breakdown { title: "Questions by Type", items: labelled::<QuestionKind>(totals.questions_by_kind.clone()), color: 5 }
            }
            div { class: "grid items-start gap-6 lg:grid-cols-2",
                RecentInterviews { interviews: totals.recent_interviews.clone() }
                if sees_candidates {
                    RecentSessions { sessions: totals.recent_sessions.clone() }
                }
            }
        }
    }
}

#[component]
fn RecentInterviews(interviews: Vec<InterviewSummary>) -> Element {
    rsx! {
        Card { title: "Recent Interviews",
            if interviews.is_empty() {
                Empty { icon: Icon::Interviews, title: "No interviews yet", text: "Describe a role and let AI draft one, or start from a template." }
            }
            ul { class: "divide-y divide-line",
                for interview in interviews {
                    li { key: "{interview.id}",
                        Link { to: Route::interview(interview.id, ""), class: "-mx-2 flex items-center justify-between gap-3 rounded-md px-2 py-2.5 hover:bg-raised",
                            span { class: "min-w-0",
                                span { class: "block truncate font-medium", "{interview.title}" }
                                span { class: "text-xs text-soft", {count(interview.questions, "question")} " · " {count(interview.sessions, "session")} }
                            }
                            StatusBadge { status: interview.status }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn RecentSessions(sessions: Vec<SessionSummary>) -> Element {
    rsx! {
        Card { title: "Recent Sessions",
            if sessions.is_empty() {
                Empty { icon: Icon::Sessions, title: "No sessions yet", text: "Publish an interview and share its link to get the first one." }
            } else {
                SessionTable { sessions, compact: true }
            }
        }
    }
}
