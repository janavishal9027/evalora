//! One saved interview: its questions, settings, sessions and invitations.

use dioxus::prelude::*;
use evalora_domain::api::{
    Candidate, CandidateInput, CandidateInvitation, Interview, InterviewInput, InviteCandidates, Page,
    SessionAccess, SessionSummary, StartSession,
};
use evalora_domain::rbac::Permission;
use evalora_domain::{Channel, InterviewStatus, InvitationStatus};
use uuid::Uuid;

use super::builder::{InterviewForm, QuestionList, tidy};
use super::interviews::{DeleteInterview, StatusBadge, channel_icon, public_link, set_status};
use super::new_interview::describe_field;
use super::sessions::SessionTable;
use crate::api::{Failure, with_query};
use crate::components::{
    Badge, Button, Card, Checkbox, Confirm, Dialog, Empty, Fresh, Glyph, Icon, Look, Menu, MenuItem, Notice,
    PAGE, PageHeader, Pager, Problem, SearchBox, Shade, Shaded, Switch, Tabs, TextInput, date, tab as tab_,
};
use crate::js;
use crate::route::Route;
use crate::state::{Fetch, use_action, use_app, use_fetch};

#[component]
pub fn InterviewPage(id: ReadSignal<Uuid>, tab: ReadSignal<String>) -> Element {
    let interview = use_fetch::<Interview>(move || format!("/interviews/{id}"));
    interview.view(move |value| {
        rsx! { Fresh { on: "{value.id}", Editor { interview: value, fetch: interview, tab } } }
    })
}

#[component]
fn Editor(interview: Interview, fetch: Fetch<Interview>, tab: ReadSignal<String>) -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let saving = use_action();
    let working = use_action();
    let mut draft = use_signal(|| interview.content.clone());
    let mut deleting = use_signal(|| false);
    let id = interview.id;
    let saved = use_hook(|| CopyValue::new(interview.content.clone()));
    let mut saved = saved;
    let is_changed = *draft.read() != *saved.peek();
    let role = app.projects.read().iter().find(|p| p.id == interview.content.project_id).map(|p| p.role);
    let may_manage = role.is_some_and(|role| role.can(Permission::ManageInterviews));
    let sees_candidates = role.is_some_and(|role| role.can(Permission::ViewCandidates));
    let published = interview.status == InterviewStatus::Published;
    let link = public_link(app, &interview.public_slug);
    let selected = if tab.read().is_empty() { "content".to_owned() } else { tab() };
    let mut accept = move |value: Interview| {
        saved.set(value.content.clone());
        draft.set(value.content.clone());
        fetch.set(value);
    };
    let save = move |publish: bool| {
        let input: InterviewInput = tidy(draft.peek().clone());
        if let Err(fields) = input.validate() {
            return saving.reject(Failure::invalid(fields));
        }
        saving.run(async move {
            let mut value: Interview = app.api.put(&format!("/interviews/{id}"), &input).await?;
            if publish {
                value = set_status(app, id, InterviewStatus::Published).await?;
            } else {
                app.done("Changes saved.");
            }
            accept(value);
            Ok(())
        });
    };
    let save_draft = save;
    let publish = save;
    let change_status = move |status| {
        working.run(async move {
            match set_status(app, id, status).await {
                Ok(value) => fetch.set(value),
                Err(failure) => app.fail(&failure),
            }
            Ok(())
        })
    };
    let errors = saving.errors();
    let mut tabs =
        vec![tab_("content", "Questions", Icon::List), tab_("settings", "Settings", Icon::Settings)];
    if sees_candidates {
        tabs.push(tab_("sessions", "Sessions", Icon::Sessions));
        tabs.push(tab_("candidates", "Candidates", Icon::Users));
    }
    rsx! {
        PageHeader { title: interview.content.title.clone(),
            StatusBadge { status: interview.status }
            if may_manage {
                PreviewButton { id, channels: interview.content.settings.channels() }
                if published && !interview.content.settings.invite_only {
                    Button { look: Look::Secondary, icon: Icon::Link, onclick: move |_| app.copy(link.clone(), "Link"), "Copy link" }
                }
                if !published {
                    Button { icon: Icon::Upload, busy: (saving.busy)(), onclick: move |_| publish(true), "Publish" }
                }
                Menu { label: "More actions", class: "size-9 justify-center border border-line text-soft", trigger: rsx! { Glyph { icon: Icon::More } },
                    if published {
                        MenuItem { icon: Icon::Lock, onclick: move |()| change_status(InterviewStatus::Draft), "Unpublish" }
                    }
                    MenuItem {
                        icon: Icon::Copy,
                        onclick: move |()| working.run(async move {
                            match app.api.post::<Interview>(&format!("/interviews/{id}/duplicate"), &()).await {
                                Ok(copy) => { navigator.push(Route::interview(copy.id, "")); app.done("Copied as a new draft."); }
                                Err(failure) => app.fail(&failure),
                            }
                            Ok(())
                        }),
                        "Duplicate"
                    }
                    if interview.status != InterviewStatus::Archived {
                        MenuItem { icon: Icon::Archive, onclick: move |()| change_status(InterviewStatus::Archived), "Archive" }
                    }
                    MenuItem { icon: Icon::Trash, danger: true, onclick: move |()| deleting.set(true), "Delete" }
                }
            }
        }
        Tabs { tabs, selected: selected.clone(), onselect: move |choice: &'static str| { navigator.replace(Route::interview(id, choice)); } }
        if let Some(message) = saving.message() {
            div { class: "mb-5",
                Problem { message: format!("{message} {}", errors.iter().next().map(|(field, text)| format!("{}: {text}", describe_field(field))).unwrap_or_default()) }
            }
        }
        match selected.as_str() {
            "settings" => rsx! { InterviewForm { draft, errors, readonly: !may_manage } },
            "sessions" if sees_candidates => rsx! { InterviewSessions { id } },
            "candidates" if sees_candidates => rsx! { Invitations { id, published, may_manage: role.is_some_and(|role| role.can(Permission::ManageCandidates)) } },
            _ => rsx! { QuestionList { draft, errors, readonly: !may_manage } },
        }
        if is_changed && may_manage {
            div { class: "sticky bottom-4 z-20 mt-6 flex items-center justify-between gap-3 rounded-lg border border-accent/50 bg-surface px-4 py-3 shadow-float animate-in",
                span { "You have unsaved changes." }
                div { class: "flex gap-2",
                    Button { look: Look::Quiet, onclick: move |_| { draft.set(saved.peek().clone()); saving.clear(); }, "Discard" }
                    Button { icon: Icon::Check, busy: (saving.busy)(), onclick: move |_| save_draft(false), "Save changes" }
                }
            }
        }
        if deleting() {
            DeleteInterview { id, title: interview.content.title.clone(), sessions: interview.sessions, onclose: move |()| deleting.set(false), ondelete: move |()| { navigator.replace(Route::Interviews {}); } }
        }
    }
}

/// Runs the interview as a candidate would see it. Previews never reach lists or totals.
#[component]
fn PreviewButton(id: Uuid, channels: Vec<Channel>) -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let action = use_action();
    rsx! {
        Menu {
            label: "Preview",
            class: "h-9 border border-line bg-surface px-4 font-medium",
            trigger: rsx! {
                Glyph { icon: Icon::Eye }
                "Preview"
            },
            for channel in channels {
                MenuItem {
                    key: "{channel}",
                    icon: channel_icon(channel),
                    onclick: move |()| action.run(async move {
                        let start = StartSession { name: String::new(), email: String::new(), channel, consent: true };
                        match app.api.post::<SessionAccess>(&format!("/interviews/{id}/preview"), &start).await {
                            Ok(access) => {
                                js::ask::<()>("set", ("live", access.token)).await;
                                js::ask::<()>("set", ("live.back", Route::interview(id, "").to_string())).await;
                                navigator.push(Route::LiveRoom {});
                            }
                            Err(failure) => app.fail(&failure),
                        }
                        Ok(())
                    }),
                    "{channel.label()}"
                }
            }
        }
    }
}

#[component]
fn InterviewSessions(id: Uuid) -> Element {
    let app = use_app();
    let offset = use_signal(|| 0_i64);
    let page = use_fetch::<Page<SessionSummary>>(move || {
        with_query(
            &format!("/orgs/{}/sessions", app.org()),
            &[
                ("interview_id", &id.to_string()),
                ("limit", &PAGE.to_string()),
                ("offset", &offset().to_string()),
            ],
        )
    });
    page.view(move |list| {
        rsx! {
            if list.items.is_empty() {
                Empty { icon: Icon::Sessions, title: "No sessions yet", text: "Share the link or invite candidates. Their interviews show up here." }
            } else {
                Card { SessionTable { sessions: list.items } }
            }
            Pager { offset, total: list.total }
        }
    })
}

#[component]
fn Invitations(id: Uuid, published: bool, may_manage: bool) -> Element {
    let mut inviting = use_signal(|| false);
    let list = use_fetch::<Vec<CandidateInvitation>>(move || format!("/interviews/{id}/invitations"));
    rsx! {
        div { class: "mb-4 flex flex-wrap items-center justify-between gap-3",
            p { class: "text-soft", "Each invited candidate gets a personal link that works once and expires." }
            if may_manage {
                Button { icon: Icon::Mail, disabled: !published, onclick: move |_| inviting.set(true), "Invite candidates" }
            }
        }
        if !published {
            div { class: "mb-4", Notice { "Publish the interview to invite candidates." } }
        }
        {list.view(move |invitations| rsx! {
            if invitations.is_empty() {
                Empty { icon: Icon::Users, title: "No one invited yet" }
            } else {
                Card {
                    ul { class: "divide-y divide-line",
                        for invitation in invitations {
                            li { key: "{invitation.id}", class: "py-3 first:pt-0 last:pb-0",
                                InvitationRow { invitation, may_manage, by_interview: false, onchange: move |()| list.reload() }
                            }
                        }
                    }
                }
            }
        })}
        if inviting() {
            InviteDialog { interview: id, onclose: move |()| inviting.set(false), oninvite: move |()| list.reload() }
        }
    }
}

/// One invitation, shown under an interview or under a candidate.
#[component]
pub fn InvitationRow(
    invitation: CandidateInvitation,
    may_manage: bool,
    by_interview: bool,
    onchange: EventHandler<()>,
) -> Element {
    let app = use_app();
    let action = use_action();
    let mut withdrawing = use_signal(|| false);
    let id = invitation.id;
    let link = invitation.link.clone();
    let unused = matches!(invitation.status, InvitationStatus::Invited | InvitationStatus::NotStarted);
    let expired = unused && invitation.expires_at < chrono::Utc::now();
    rsx! {
        div { class: "flex flex-wrap items-center gap-3",
            div { class: "min-w-40 flex-1",
                if by_interview {
                    Link { to: Route::interview(invitation.interview_id, ""), class: "font-medium hover:underline", "{invitation.interview_title}" }
                } else {
                    Link { to: Route::CandidatePage { id: invitation.candidate_id }, class: "font-medium hover:underline", "{invitation.candidate_name}" }
                    p { class: "text-xs text-soft", "{invitation.candidate_email}" }
                }
                p { class: "text-xs text-soft",
                    if unused {
                        if expired { "Expired " } else { "Expires " }
                        {date(invitation.expires_at)}
                    }
                    if let Some(at) = invitation.emailed_at {
                        " · Emailed " {date(at)}
                    }
                }
            }
            Badge { shade: if expired { Shade::Warn } else { invitation.status.shade() }, if expired { "Expired" } else { "{invitation.status.label()}" } }
            if let Some(session) = invitation.session_id {
                Link { to: Route::SessionPage { id: session }, class: "text-accent underline-offset-4 hover:underline", "Open session" }
            }
            if may_manage && unused {
                div { class: "flex",
                    if !expired && !invitation.link.is_empty() {
                        Button { look: Look::Quiet, icon: Icon::Link, label: "Copy personal link", onclick: move |_| app.copy(link.clone(), "Personal link") }
                    }
                    Button {
                        look: Look::Quiet,
                        icon: Icon::Refresh,
                        busy: (action.busy)(),
                        label: "Extend by 7 days and send again",
                        onclick: move |_| action.run(async move {
                            match app.api.post::<CandidateInvitation>(&format!("/invitations/{id}/resend"), &()).await {
                                Ok(_) => { app.done("Invitation extended by 7 days."); onchange.call(()); }
                                Err(failure) => app.fail(&failure),
                            }
                            Ok(())
                        }),
                    }
                    Button { look: Look::Quiet, icon: Icon::Trash, label: "Withdraw invitation", onclick: move |_| withdrawing.set(true) }
                }
            }
        }
        if withdrawing() {
            Confirm {
                title: "Withdraw this invitation?",
                text: "The personal link stops working at once.",
                action: "Withdraw",
                busy: (action.busy)(),
                onclose: move |()| withdrawing.set(false),
                onconfirm: move |()| action.run(async move {
                    match app.api.delete(&format!("/invitations/{id}")).await {
                        Ok(()) => { withdrawing.set(false); onchange.call(()); }
                        Err(failure) => app.fail(&failure),
                    }
                    Ok(())
                }),
            }
        }
    }
}

#[component]
fn InviteDialog(interview: Uuid, onclose: EventHandler<()>, oninvite: EventHandler<()>) -> Element {
    let app = use_app();
    let action = use_action();
    let adding = use_action();
    let mut search = use_signal(String::new);
    let mut chosen = use_signal(Vec::<Uuid>::new);
    let mut days = use_signal(|| "14".to_owned());
    let mut send = use_signal(|| true);
    let mut person = use_signal(CandidateInput::default);
    let people = use_fetch::<Page<Candidate>>(move || {
        with_query(&format!("/orgs/{}/candidates", app.org()), &[("search", &search.read()), ("limit", "50")])
    });
    rsx! {
        Dialog { title: "Invite candidates", wide: true, onclose,
            div { class: "grid gap-5",
                form {
                    class: "flex flex-wrap items-end gap-2",
                    onsubmit: move |event| {
                        event.prevent_default();
                        let input = person.peek().clone();
                        if let Err(fields) = input.validate() {
                            return adding.reject(Failure::invalid(fields));
                        }
                        adding.run(async move {
                            let added: Candidate = app.api.post(&format!("/orgs/{}/candidates", app.org()), &input).await?;
                            chosen.write().push(added.id);
                            person.set(CandidateInput::default());
                            people.reload();
                            Ok(())
                        });
                    },
                    div { class: "min-w-40 flex-1", TextInput { label: "New candidate", placeholder: "Name", error: adding.field("name"), value: person.read().name.clone(), oninput: move |text| person.write().name = text } }
                    div { class: "min-w-40 flex-1", TextInput { name: "Email", kind: "email", placeholder: "Email", error: adding.field("email"), value: person.read().email.clone(), oninput: move |text| person.write().email = text } }
                    Button { submit: true, look: Look::Secondary, icon: Icon::Plus, busy: (adding.busy)(), "Add" }
                }
                if adding.message().is_some() && adding.errors().is_empty() {
                    Problem { message: adding.message() }
                }
                SearchBox { placeholder: "Search candidates", onsearch: move |text| search.set(text) }
                div { class: "h-44 overflow-y-auto rounded-md border border-line p-3",
                    {people.view(move |list| rsx! {
                        if list.items.is_empty() {
                            p { class: "py-6 text-center text-soft", "No candidates found." }
                        }
                        ul { class: "grid gap-3",
                            for candidate in list.items {
                                li { key: "{candidate.id}",
                                    Checkbox {
                                        on: chosen.read().contains(&candidate.id),
                                        onchange: move |on| {
                                            let mut chosen = chosen.write();
                                            chosen.retain(|id| *id != candidate.id);
                                            if on {
                                                chosen.push(candidate.id);
                                            }
                                        },
                                        span { class: "font-medium", "{candidate.content.name}" }
                                        span { class: "ml-2 text-soft", if candidate.content.email.is_empty() { "no email" } else { "{candidate.content.email}" } }
                                    }
                                }
                            }
                        }
                    })}
                }
                div { class: "grid items-start gap-4 sm:grid-cols-2",
                    TextInput { label: "Link works for (days)", kind: "number", error: action.field("expires_in_days"), value: days(), oninput: move |text| days.set(text) }
                    Switch { label: "Send emails", text: "Candidates without an address are skipped. Copy their link instead.", on: send(), onchange: move |on| send.set(on) }
                }
                Problem { message: action.message() }
                div { class: "flex justify-end gap-2",
                    Button { look: Look::Secondary, onclick: move |_| onclose.call(()), "Cancel" }
                    Button {
                        icon: Icon::Mail,
                        busy: (action.busy)(),
                        disabled: chosen.read().is_empty(),
                        onclick: move |_| {
                            let request = InviteCandidates { candidate_ids: chosen.peek().clone(), people: Vec::new(), expires_in_days: days.peek().trim().parse().unwrap_or(0), send_email: send() };
                            if let Err(fields) = request.validate() {
                                return action.reject(Failure::invalid(fields));
                            }
                            action.run(async move {
                                let made: Vec<CandidateInvitation> = app.api.post(&format!("/interviews/{interview}/invitations"), &request).await?;
                                app.done(format!("Invited {}.", crate::components::count(made.len() as i64, "candidate")));
                                oninvite.call(());
                                onclose.call(());
                                Ok(())
                            });
                        },
                        "Invite {chosen.read().len()}"
                    }
                }
            }
        }
    }
}
