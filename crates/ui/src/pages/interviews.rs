//! The list of interviews.

use dioxus::prelude::*;
use evalora_domain::api::{Interview, InterviewSummary, Page, StatusRequest};
use evalora_domain::rbac::Permission;
use evalora_domain::{Channel, InterviewStatus};
use uuid::Uuid;

use crate::api::{Outcome, with_query};
use crate::components::{
    Badge, Button, Confirm, DaysFilter, Empty, FilterBy, Glyph, Icon, LinkButton, Look, Menu, MenuItem, PAGE,
    PageHeader, Pager, Problem, SearchBox, Select, Shade, Shaded, count, date,
};
use crate::csv;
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

/// What a list shows: its filters, the order and the page.
#[derive(Clone, Copy, PartialEq)]
struct Filters {
    search: Signal<String>,
    days: Signal<Option<i32>>,
    /// Text for the query: `true` for invite only, `false` for a link, or nothing for both.
    invite_only: Signal<String>,
    status: Signal<Option<InterviewStatus>>,
    sort: Signal<String>,
}

impl Filters {
    fn query(self, app: App) -> Vec<(&'static str, String)> {
        vec![
            ("search", self.search.read().clone()),
            ("project_id", app.project_filter()),
            ("days", (*self.days.read()).map(|days| days.to_string()).unwrap_or_default()),
            ("invite_only", self.invite_only.read().clone()),
            ("status", (*self.status.read()).map(|status| status.to_string()).unwrap_or_default()),
            ("sort", self.sort.read().clone()),
        ]
    }

    fn is_active(self) -> bool {
        !self.search.read().is_empty()
            || self.days.read().is_some()
            || !self.invite_only.read().is_empty()
            || self.status.read().is_some()
    }
}

#[component]
pub fn Interviews() -> Element {
    let app = use_app();
    let mut filters = Filters {
        search: use_signal(String::new),
        days: use_signal(|| None),
        invite_only: use_signal(String::new),
        status: use_signal(|| None),
        sort: use_signal(|| "-created".to_owned()),
    };
    let mut offset = use_signal(|| 0_i64);
    let mut as_table = use_signal(|| false);
    let exporting = use_action();
    let page = use_fetch::<Page<InterviewSummary>>(move || {
        let mut query = filters.query(app);
        query.extend([("limit", PAGE.to_string()), ("offset", offset().to_string())]);
        let query: Vec<_> = query.iter().map(|(name, value)| (*name, value.as_str())).collect();
        with_query(&format!("/orgs/{}/interviews", app.org()), &query)
    });
    let export = move |_| {
        exporting.run(async move {
            let query = filters.query(app);
            let query: Vec<_> = query.iter().map(|(name, value)| (*name, value.as_str())).collect();
            let path = format!("/orgs/{}/interviews", app.org());
            let all: Vec<InterviewSummary> = csv::load_all(app, &path, &query).await?;
            let rows: Vec<_> = all.iter().map(export_row).collect();
            let head =
                ["Title", "Description", "Status", "Access", "Channels", "Questions", "Sessions", "Created"];
            csv::export(app, "interviews.csv", &head, &rows);
            Ok(())
        });
    };
    let may_manage = app.can_somewhere(Permission::ManageInterviews);
    let is_empty = page.value().is_none_or(|list| list.total == 0);
    rsx! {
        PageHeader { title: "Interviews", text: "Manage and review all interview templates",
            div { class: "flex rounded-md border border-line p-0.5", role: "group", "aria-label": "View",
                for (table , icon , name) in [(false, Icon::Dashboard, "Cards"), (true, Icon::List, "Table")] {
                    button {
                        key: "{name}",
                        r#type: "button",
                        class: "grid size-7 place-items-center rounded text-soft transition-colors hover:text-ink aria-pressed:bg-accent aria-pressed:text-on-accent",
                        "aria-pressed": as_table() == table,
                        "aria-label": "{name}",
                        title: "{name}",
                        onclick: move |_| as_table.set(table),
                        Glyph { icon }
                    }
                }
            }
            if may_manage {
                LinkButton { to: Route::NewInterview {}, icon: Icon::Plus, "New Interview" }
            }
        }
        div { class: "mb-5 flex flex-wrap gap-2",
            SearchBox { placeholder: "Search interviews...", onsearch: move |text| { filters.search.set(text); offset.set(0); } }
            DaysFilter { value: filters.days, onchange: move |()| offset.set(0) }
            div { class: "w-40",
                Select {
                    name: "Access",
                    icon: Icon::Choice,
                    value: (filters.invite_only)(),
                    options: [("", "All Access"), ("false", "Has Link"), ("true", "Invite Only")].map(|(id, text)| (id.to_owned(), text.to_owned())).to_vec(),
                    onchange: move |value| { filters.invite_only.set(value); offset.set(0); },
                }
            }
            FilterBy { all: "All Status", value: filters.status, onchange: move |()| offset.set(0) }
            Button { look: Look::Secondary, icon: Icon::Download, busy: (exporting.busy)(), disabled: is_empty, onclick: export, "Export" }
        }
        if exporting.message().is_some() {
            div { class: "mb-5", Problem { message: exporting.message() } }
        }
        {page.view(move |list| rsx! {
            if list.items.is_empty() && filters.is_active() {
                Empty { icon: Icon::Search, title: "No matches", text: "Try fewer filters or another search." }
            } else if list.items.is_empty() {
                Empty { icon: Icon::Interviews, title: "No interviews yet", text: "Create your first interview to get started.",
                    if may_manage {
                        LinkButton { to: Route::NewInterview {}, icon: Icon::Plus, "Create Interview" }
                    }
                }
            } else if as_table() {
                InterviewTable { interviews: list.items, sort: filters.sort, onchange: move |()| page.reload() }
            } else {
                ul { class: "grid gap-4 md:grid-cols-2 xl:grid-cols-3",
                    for interview in list.items {
                        li { key: "{interview.id}",
                            InterviewCard { interview, onchange: move |()| page.reload() }
                        }
                    }
                }
            }
            Pager { offset, total: list.total }
        })}
    }
}

fn has_link(interview: &InterviewSummary) -> bool {
    interview.status == InterviewStatus::Published && !interview.invite_only
}

fn export_row(interview: &InterviewSummary) -> Vec<String> {
    let channels = interview.channels.iter().map(|channel| channel.label()).collect::<Vec<_>>();
    vec![
        interview.title.clone(),
        interview.description.clone(),
        interview.status.label().to_owned(),
        if interview.invite_only { "Invite only" } else { "Has link" }.to_owned(),
        channels.join(", "),
        interview.questions.to_string(),
        interview.sessions.to_string(),
        date(interview.created_at),
    ]
}

fn may_change(app: App, interview: &InterviewSummary) -> bool {
    let projects = app.projects.read();
    let project = projects.iter().find(|project| project.id == interview.project_id);
    project.is_some_and(|project| project.role.can(Permission::ManageInterviews))
}

/// Whether people need an invitation. Only what differs from a published interview shows its status.
#[component]
fn AccessBadges(interview: InterviewSummary) -> Element {
    rsx! {
        if interview.status != InterviewStatus::Published {
            StatusBadge { status: interview.status }
        }
        if has_link(&interview) {
            Badge { icon: Icon::Link, "/i/{interview.public_slug}" }
        } else {
            Badge { icon: Icon::Lock, "Invite Only" }
        }
    }
}

#[component]
fn ChannelBadges(channels: Vec<Channel>) -> Element {
    rsx! {
        for channel in channels {
            Badge { key: "{channel}", shade: Shade::Outline, "{channel.label()}" }
        }
    }
}

#[component]
fn InterviewCard(interview: InterviewSummary, onchange: EventHandler<()>) -> Element {
    let app = use_app();
    rsx! {
        article { class: "relative flex h-full flex-col rounded-lg border border-line bg-surface p-5 transition-colors hover:border-accent/50",
            div { class: "flex items-start justify-between gap-2",
                h2 { class: "min-w-0 font-sans leading-snug tracking-normal",
                    // The whole card is the link, and the menu sits above it.
                    Link { to: Route::interview(interview.id, ""), class: "line-clamp-2 after:absolute after:inset-0", "{interview.title}" }
                }
                if may_change(app, &interview) {
                    div { class: "relative z-10 -mt-1 -mr-2",
                        InterviewMenu { interview: interview.clone(), onchange }
                    }
                }
            }
            if !interview.description.is_empty() {
                p { class: "mt-1 line-clamp-2 text-soft", "{interview.description}" }
            }
            p { class: "mt-3 text-soft",
                {count(interview.questions, "question")} " · " {count(interview.sessions, "session")} " · " {date(interview.created_at)}
            }
            div { class: "mt-auto flex flex-wrap gap-1.5 pt-3",
                AccessBadges { interview: interview.clone() }
                ChannelBadges { channels: interview.channels.clone() }
            }
        }
    }
}

/// The interviews as rows, sorted by a click on a heading and deleted several at a time.
#[component]
fn InterviewTable(
    interviews: Vec<InterviewSummary>,
    sort: Signal<String>,
    onchange: EventHandler<()>,
) -> Element {
    let app = use_app();
    let action = use_action();
    let mut chosen = use_signal(Vec::<Uuid>::new);
    let mut deleting = use_signal(|| false);
    let open: Vec<Uuid> =
        interviews.iter().filter(|interview| may_change(app, interview)).map(|one| one.id).collect();
    // Only what is still on the page, because filters and pages change under the selection.
    let selected: Vec<Uuid> = open.iter().copied().filter(|id| chosen.read().contains(id)).collect();
    let is_all = !open.is_empty() && selected.len() == open.len();
    let total = selected.len() as i64;
    let lost: i64 = interviews.iter().filter(|one| selected.contains(&one.id)).map(|one| one.sessions).sum();
    let all = open.clone();
    rsx! {
        if total > 0 {
            div { class: "mb-3 flex items-center gap-3 rounded-lg border border-accent/50 bg-surface px-4 py-2",
                span { class: "mr-auto", "{total} selected" }
                Button { look: Look::Quiet, small: true, onclick: move |_| chosen.write().clear(), "Clear" }
                Button { look: Look::Danger, small: true, icon: Icon::Trash, onclick: move |_| deleting.set(true), "Delete" }
            }
        }
        div { class: "rounded-lg border border-line",
            table { class: "w-full text-left",
                thead { class: "text-xs text-soft",
                    tr { class: "border-b border-line",
                        th { class: "w-10 py-3 pl-4",
                            input {
                                r#type: "checkbox",
                                class: "size-4 accent-(--accent)",
                                "aria-label": "Select all",
                                disabled: open.is_empty(),
                                checked: is_all,
                                onchange: move |event| chosen.set(if event.checked() { all.clone() } else { Vec::new() }),
                            }
                        }
                        SortHead { sort, name: "title", "Title" }
                        SortHead { sort, name: "access", class: "hidden sm:table-cell", "Access" }
                        SortHead { sort, name: "channels", class: "hidden lg:table-cell", "Channels" }
                        SortHead { sort, name: "questions", class: "hidden md:table-cell", "Questions" }
                        SortHead { sort, name: "sessions", class: "hidden md:table-cell", "Sessions" }
                        SortHead { sort, name: "created", class: "hidden lg:table-cell", "Created" }
                        th { class: "w-12 px-2", span { class: "sr-only", "Actions" } }
                    }
                }
                tbody {
                    for interview in interviews {
                        tr { key: "{interview.id}", class: "border-b border-line transition-colors last:border-0 hover:bg-raised/60",
                            td { class: "py-3 pl-4",
                                input {
                                    r#type: "checkbox",
                                    class: "size-4 accent-(--accent)",
                                    "aria-label": "Select {interview.title}",
                                    disabled: !open.contains(&interview.id),
                                    checked: selected.contains(&interview.id),
                                    onchange: move |event| {
                                        let mut chosen = chosen.write();
                                        chosen.retain(|id| *id != interview.id);
                                        if event.checked() {
                                            chosen.push(interview.id);
                                        }
                                    },
                                }
                            }
                            td { class: "px-3 py-3",
                                Link { to: Route::interview(interview.id, ""), class: "font-medium [overflow-wrap:anywhere] hover:underline", "{interview.title}" }
                                if !interview.description.is_empty() {
                                    p { class: "line-clamp-1 max-w-md text-xs text-soft", "{interview.description}" }
                                }
                            }
                            td { class: "hidden px-3 py-3 sm:table-cell", div { class: "flex flex-wrap gap-1.5", AccessBadges { interview: interview.clone() } } }
                            td { class: "hidden px-3 py-3 lg:table-cell", div { class: "flex flex-wrap gap-1.5", ChannelBadges { channels: interview.channels.clone() } } }
                            td { class: "hidden px-3 py-3 tabular-nums md:table-cell", "{interview.questions}" }
                            td { class: "hidden px-3 py-3 tabular-nums md:table-cell", "{interview.sessions}" }
                            td { class: "hidden px-3 py-3 whitespace-nowrap text-soft lg:table-cell", {date(interview.created_at)} }
                            td { class: "px-2 py-3",
                                if open.contains(&interview.id) {
                                    InterviewMenu { interview: interview.clone(), onchange }
                                }
                            }
                        }
                    }
                }
            }
        }
        if deleting() {
            Confirm {
                title: "Delete {count(total, \"interview\")}?",
                text: if lost > 0 { format!("They will be gone for good, together with {} and their transcripts, reports and recordings.", count(lost, "session")) } else { "They will be gone for good.".to_owned() },
                action: "Delete",
                busy: (action.busy)(),
                onclose: move |()| deleting.set(false),
                onconfirm: move |()| {
                    let selected = selected.clone();
                    action.run(async move {
                        let mut done = 0;
                        for id in selected {
                            match app.api.delete(&format!("/interviews/{id}")).await {
                                Ok(()) => done += 1,
                                Err(failure) => app.fail(&failure),
                            }
                        }
                        if done > 0 {
                            app.done(format!("{} deleted", count(done, "interview")));
                        }
                        deleting.set(false);
                        chosen.write().clear();
                        onchange.call(());
                        Ok(())
                    });
                },
            }
        }
    }
}

/// A heading that sorts by its column. A second click turns the order around.
#[component]
fn SortHead(
    sort: Signal<String>,
    name: &'static str,
    #[props(default)] class: &'static str,
    children: Element,
) -> Element {
    let mut sort = sort;
    let current = sort();
    let (is_down, column) = current.strip_prefix('-').map_or((false, current.as_str()), |name| (true, name));
    let is_active = column == name;
    rsx! {
        th {
            class: "p-0 font-medium {class}",
            "aria-sort": if !is_active { "none" } else if is_down { "descending" } else { "ascending" },
            button {
                r#type: "button",
                class: "group/head inline-flex items-center gap-1 px-3 py-3 transition-colors hover:text-ink",
                onclick: move |_| {
                    // Dates and numbers are most useful from the top.
                    let from_top = matches!(name, "created" | "questions" | "sessions");
                    let down = if is_active { !is_down } else { from_top };
                    sort.set(format!("{}{name}", if down { "-" } else { "" }));
                },
                {children}
                Glyph { icon: if is_active && !is_down { Icon::Up } else { Icon::Down }, size: 13, class: if is_active { "" } else { "opacity-0 group-hover/head:opacity-40" } }
            }
        }
    }
}

#[component]
fn InterviewMenu(interview: InterviewSummary, onchange: EventHandler<()>) -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let action = use_action();
    let mut deleting = use_signal(|| false);
    let id = interview.id;
    let is_published = interview.status == InterviewStatus::Published;
    let link = public_link(app, &interview.public_slug);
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
        Menu { label: "Actions for {interview.title}", class: "size-8 justify-center text-soft", trigger: rsx! { Glyph { icon: Icon::More } },
            MenuItem { icon: Icon::Edit, onclick: move |()| { navigator.push(Route::interview(id, "")); }, "Edit" }
            if has_link(&interview) {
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
                        Ok(_) => { app.done("Interview duplicated"); onchange.call(()); }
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
        if deleting() {
            DeleteInterview { id, title: interview.title.clone(), sessions: interview.sessions, onclose: move |()| deleting.set(false), ondelete: move |()| onchange.call(()) }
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
