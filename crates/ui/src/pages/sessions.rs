//! Interview sessions, and the candidates who take them.

use dioxus::prelude::*;
use evalora_domain::api::{Page, SessionSummary};
use evalora_domain::rbac::Permission;
use evalora_domain::{Channel, SessionStatus};

use super::candidates::Candidates;
use super::interviews::channel_icon;
use crate::api::with_query;
use crate::components::{
    Avatar, Badge, Card, Empty, FilterBy, Glyph, Icon, PAGE, PageHeader, Pager, SearchBox, Shaded, Tabs,
    date_time, duration, score_text, tab as tab_,
};
use crate::route::Route;
use crate::state::{use_app, use_fetch};

#[component]
pub fn Sessions(tab: ReadSignal<String>) -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let selected = if *tab.read() == "candidates" { "candidates" } else { "sessions" };
    if !app.can_somewhere(Permission::ViewCandidates) {
        return rsx! {
            PageHeader { title: "Sessions" }
            Empty { icon: Icon::Lock, title: "Sessions are limited to reviewers", text: "Ask an administrator for the Reviewer role to see candidates and their interviews." }
        };
    }
    rsx! {
        PageHeader { title: "Sessions", text: "Every interview taken, and the people who took them" }
        Tabs {
            tabs: vec![tab_("sessions", "Sessions", Icon::Sessions), tab_("candidates", "Candidates", Icon::Users)],
            selected,
            onselect: move |id| { navigator.replace(if id == "candidates" { Route::candidates() } else { Route::sessions() }); },
        }
        if selected == "candidates" {
            Candidates {}
        } else {
            SessionList {}
        }
    }
}

#[component]
fn SessionList() -> Element {
    let app = use_app();
    let mut search = use_signal(String::new);
    let mut offset = use_signal(|| 0_i64);
    let status = use_signal(|| None::<SessionStatus>);
    let channel = use_signal(|| None::<Channel>);
    let page = use_fetch::<Page<SessionSummary>>(move || {
        let project = app.project_filter();
        with_query(
            &format!("/orgs/{}/sessions", app.org()),
            &[
                ("search", &search.read()),
                ("project_id", &project),
                ("status", status().map(SessionStatus::as_str).unwrap_or_default()),
                ("channel", channel().map(Channel::as_str).unwrap_or_default()),
                ("limit", &PAGE.to_string()),
                ("offset", &offset().to_string()),
            ],
        )
    });
    rsx! {
        div { class: "mb-5 flex flex-wrap gap-2",
            SearchBox { placeholder: "Search by candidate or interview", onsearch: move |text| { search.set(text); offset.set(0); } }
            FilterBy { all: "All statuses", value: status, onchange: move |()| offset.set(0) }
            FilterBy { all: "All channels", value: channel, onchange: move |()| offset.set(0) }
        }
        {page.view(move |list| rsx! {
            if list.items.is_empty() {
                Empty { icon: Icon::Sessions, title: "No sessions here", text: "Sessions appear when candidates open an interview's link." }
            } else {
                Card { SessionTable { sessions: list.items } }
            }
            Pager { offset, total: list.total }
        })}
    }
}

/// Rows of sessions. Compact rows fit beside other cards.
#[component]
pub fn SessionTable(sessions: Vec<SessionSummary>, #[props(default)] compact: bool) -> Element {
    rsx! {
        ul { class: "divide-y divide-line",
            for session in sessions {
                li { key: "{session.id}",
                    Link { to: Route::SessionPage { id: session.id }, class: "-mx-2 flex flex-wrap items-center gap-3 rounded-md px-2 py-3 transition-colors hover:bg-raised sm:flex-nowrap",
                        if !compact {
                            Avatar { name: session.participant_name.clone() }
                        }
                        span { class: "min-w-32 flex-1",
                            span { class: "block truncate font-medium", "{session.participant_name}" }
                            span { class: "block truncate text-xs text-soft", "{session.interview_title}" }
                        }
                        if !compact {
                            span { class: "hidden w-44 text-xs text-soft md:block",
                                span { class: "flex items-center gap-1.5", Glyph { icon: channel_icon(session.channel), size: 12 } "{session.channel.label()} · {duration(session.active_seconds.into())}" }
                                span { {date_time(session.started_at)} }
                            }
                        }
                        if let Some(decision) = session.decision {
                            Badge { shade: decision.shade(), "{decision.label()}" }
                        } else {
                            Badge { shade: session.status.shade(), "{session.status.label()}" }
                        }
                        span { class: "w-10 text-right font-display text-base font-semibold tabular-nums", title: "Score out of 10", {score_text(session.overall_score)} }
                    }
                }
            }
        }
    }
}
