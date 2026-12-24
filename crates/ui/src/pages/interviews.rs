//! The list of interviews.

use dioxus::prelude::*;
use evalora_domain::api::{Interview, InterviewSummary, Page, StatusRequest};
use evalora_domain::rbac::Permission;
use evalora_domain::{Channel, InterviewKind, InterviewStatus};
use uuid::Uuid;

use crate::api::{Outcome, with_query};
use crate::components::{
    Badge, Button, Confirm, Empty, FilterBy, Glyph, Icon, LinkButton, Look, Menu, MenuItem, PAGE, PageHeader,
    Pager, SearchBox, Select, Shade, Shaded, count, date, score_text,
};
use crate::route::Route;
use crate::state::{App, use_action, use_app, use_fetch};

#[component]
pub fn StatusBadge(status: InterviewStatus) -> Element {
    rsx! { Badge { shade: status.shade(), "{status.label()}" } }
}

pub const fn channel_icon(channel: Channel) -> Icon {
    match channel {
        Channel::Chat => Icon::Interviews,
        Channel::Voice => Icon::Mic,
        Channel::Video => Icon::Camera,
    }
}

/// The address candidates open for an interview without personal invitations.
pub fn public_link(app: App, slug: &str) -> String {
    format!("{}/i/{slug}", app.api.base.read())
}

pub async fn set_status(app: App, id: Uuid, status: InterviewStatus) -> Outcome<Interview> {
    let interview = app.api.put(&format!("/interviews/{id}/status"), &StatusRequest { status }).await?;
    app.done(match status {
        InterviewStatus::Published => "Published. Candidates can take it now.",
        InterviewStatus::Draft => "Unpublished. New candidates can't start it.",
        InterviewStatus::Archived => "Archived.",
    });
    Ok(interview)
}

#[component]
pub fn Interviews() -> Element {
    let app = use_app();
    let mut search = use_signal(String::new);
    let mut offset = use_signal(|| 0_i64);
    let status = use_signal(|| None::<InterviewStatus>);
    let kind = use_signal(|| None::<InterviewKind>);
    let mut sort = use_signal(|| "newest".to_owned());
    let mut as_list = use_signal(|| false);
    let page = use_fetch::<Page<InterviewSummary>>(move || {
        let project = app.project_filter();
        let query = [
            ("search", search.read().clone()),
            ("project_id", project),
            ("status", status().map(|s| s.to_string()).unwrap_or_default()),
            ("kind", kind().map(|k| k.to_string()).unwrap_or_default()),
            ("sort", sort.read().clone()),
            ("limit", PAGE.to_string()),
            ("offset", offset().to_string()),
        ];
        let query: Vec<_> = query.iter().map(|(name, value)| (*name, value.as_str())).collect();
        with_query(&format!("/orgs/{}/interviews", app.org()), &query)
    });
    let may_manage = app.can_somewhere(Permission::ManageInterviews);
    let filtered = move || !search.read().is_empty() || status().is_some() || kind().is_some();
    rsx! {
        PageHeader { title: "Interviews", text: "Create, publish and share your interviews",
            Button { look: Look::Secondary, icon: if as_list() { Icon::Dashboard } else { Icon::List }, label: if as_list() { "Show as cards" } else { "Show as a list" }, onclick: move |_| as_list.toggle() }
            if may_manage {
                LinkButton { to: Route::NewInterview {}, icon: Icon::Plus, "New Interview" }
            }
        }
        div { class: "mb-5 flex flex-wrap gap-2",
            SearchBox { placeholder: "Search by title or description", onsearch: move |text| { search.set(text); offset.set(0); } }
            FilterBy { all: "All statuses", value: status, onchange: move |()| offset.set(0) }
            FilterBy { all: "All types", value: kind, onchange: move |()| offset.set(0) }
            div { class: "w-36",
                Select {
                    name: "Sort by",
                    value: sort(),
                    options: [("newest", "Newest first"), ("created", "Oldest first"), ("title", "By title")].map(|(id, text)| (id.to_owned(), text.to_owned())).to_vec(),
                    onchange: move |value| sort.set(value),
                }
            }
        }
        {page.view(move |list| rsx! {
            if list.items.is_empty() && filtered() {
                Empty { icon: Icon::Search, title: "No matches", text: "Try fewer filters or another search." }
            } else if list.items.is_empty() {
                Empty { icon: Icon::Interviews, title: "No interviews yet", text: "Describe a role and let AI draft one, or start from a template.",
                    if may_manage {
                        LinkButton { to: Route::NewInterview {}, icon: Icon::Plus, "New Interview" }
                    }
                }
            }
            ul { class: if as_list() { "grid gap-2" } else { "grid gap-4 sm:grid-cols-2 xl:grid-cols-3" },
                for interview in list.items {
                    li { key: "{interview.id}",
                        InterviewCard { interview, onchange: move |()| page.reload() }
                    }
                }
            }
            Pager { offset, total: list.total }
        })}
    }
}

#[component]
fn InterviewCard(interview: InterviewSummary, onchange: EventHandler<()>) -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let action = use_action();
    let mut deleting = use_signal(|| false);
    let id = interview.id;
    let is_published = interview.status == InterviewStatus::Published;
    let link = public_link(app, &interview.public_slug);
    let role = app.projects.read().iter().find(|project| project.id == interview.project_id).map(|p| p.role);
    let may_manage = role.is_some_and(|role| role.can(Permission::ManageInterviews));
    let change = move |status| {
        action.run(async move {
            match set_status(app, id, status).await {
                Ok(_) => onchange.call(()),
                Err(failure) => app.fail(&failure),
            }
            Ok(())
        });
    };
    rsx! {
        article { class: "relative flex h-full flex-col rounded-lg border border-line bg-surface p-5 transition-colors hover:border-line-strong",
            div { class: "flex items-start justify-between gap-2",
                h2 { class: "min-w-0 text-base leading-snug",
                    // The whole card is the link, and the menu sits above it.
                    Link { to: Route::interview(id, ""), class: "line-clamp-2 after:absolute after:inset-0", "{interview.title}" }
                }
                if may_manage {
                    div { class: "relative z-10 -mt-1 -mr-2",
                        Menu { label: "Actions for {interview.title}", class: "size-8 justify-center text-soft", trigger: rsx! { Glyph { icon: Icon::More } },
                            MenuItem { icon: Icon::Edit, onclick: move |()| { navigator.push(Route::interview(id, "")); }, "Edit" }
                            if is_published && !interview.invite_only {
                                MenuItem { icon: Icon::Link, onclick: move |()| app.copy(link.clone(), "Link"), "Copy link" }
                            }
                            if is_published {
                                MenuItem { icon: Icon::Lock, onclick: move |()| change(InterviewStatus::Draft), "Unpublish" }
                            } else {
                                MenuItem { icon: Icon::Upload, onclick: move |()| change(InterviewStatus::Published), "Publish" }
                            }
                            MenuItem {
                                icon: Icon::Copy,
                                onclick: move |()| action.run(async move {
                                    match app.api.post::<Interview>(&format!("/interviews/{id}/duplicate"), &()).await {
                                        Ok(copy) => { navigator.push(Route::interview(copy.id, "")); }
                                        Err(failure) => app.fail(&failure),
                                    }
                                    Ok(())
                                }),
                                "Duplicate"
                            }
                            if interview.status != InterviewStatus::Archived {
                                MenuItem { icon: Icon::Archive, onclick: move |()| change(InterviewStatus::Archived), "Archive" }
                            }
                            MenuItem { icon: Icon::Trash, danger: true, onclick: move |()| deleting.set(true), "Delete" }
                        }
                    }
                }
            }
            if !interview.description.is_empty() {
                p { class: "mt-1 line-clamp-2 text-soft", "{interview.description}" }
            }
            p { class: "mt-3 text-xs text-soft",
                {count(interview.questions, "question")} " · " {count(interview.sessions, "session")} " · " {date(interview.created_at)}
                if interview.average_score.is_some() {
                    " · average " {score_text(interview.average_score)}
                }
            }
            div { class: "mt-auto flex flex-wrap gap-1.5 pt-3",
                StatusBadge { status: interview.status }
                if interview.invite_only {
                    Badge { icon: Icon::Lock, "Invite only" }
                }
                for channel in interview.channels.iter().copied() {
                    Badge { key: "{channel}", icon: channel_icon(channel), "{channel.label()}" }
                }
                Badge { shade: Shade::Plain, icon: Icon::Folder, "{interview.project_name}" }
            }
            if deleting() {
                DeleteInterview { id, title: interview.title.clone(), sessions: interview.sessions, onclose: move |()| deleting.set(false), ondelete: move |()| onchange.call(()) }
            }
        }
    }
}

#[component]
pub fn DeleteInterview(
    id: Uuid,
    title: String,
    sessions: i64,
    onclose: EventHandler<()>,
    ondelete: EventHandler<()>,
) -> Element {
    let app = use_app();
    let action = use_action();
    let detail = if sessions > 0 {
        format!(" Its {}, transcripts, reports and recordings are deleted too.", count(sessions, "session"))
    } else {
        String::new()
    };
    rsx! {
        Confirm {
            title: "Delete this interview?",
            text: "“{title}” will be gone for good.{detail} Archive it instead to keep everything.",
            action: "Delete interview",
            busy: (action.busy)(),
            onclose,
            onconfirm: move |()| action.run(async move {
                match app.api.delete(&format!("/interviews/{id}")).await {
                    Ok(()) => {
                        app.done("Interview deleted.");
                        onclose.call(());
                        ondelete.call(());
                    }
                    Err(failure) => app.fail(&failure),
                }
                Ok(())
            }),
        }
    }
}
