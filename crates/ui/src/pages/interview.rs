//! One saved interview: its content, settings, sessions and practice.

use dioxus::prelude::*;
use evalora_domain::api::{CandidateInvitation, Interview, InterviewInput, SessionAccess, StartSession};
use evalora_domain::rbac::Permission;
use evalora_domain::{Channel, InterviewStatus, InvitationStatus};
use uuid::Uuid;

use super::builder::{InterviewForm, explain, tidy};
use super::interviews::{DeleteInterview, StatusBadge, channel_icon, public_link, set_status};
use super::participants::ParticipantsTab;
use super::practices::{PracticeList, StartDialog};
use super::question_cards::{CriteriaCards, QuestionCards};
use crate::api::Failure;
use crate::components::{
    Badge, Button, Card, Confirm, Dialog, Fresh, Glyph, Icon, Look, Menu, MenuItem, Notice, PageHeader,
    Problem, SectionTitle, Shade, Shaded, Spinner, Tabs, date, tab as tab_,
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

/// What the Settings tab edits. Questions and criteria save themselves.
fn settings_of(input: &InterviewInput) -> InterviewInput {
    InterviewInput { questions: Vec::new(), criteria: Vec::new(), ..input.clone() }
}

#[component]
fn Editor(interview: Interview, fetch: Fetch<Interview>, tab: ReadSignal<String>) -> Element {
    let app = use_app();
    let navigator = use_navigator();
    // Saves that people asked for, and those that follow each change of the content.
    let saving = use_action();
    let storing = use_action();
    let working = use_action();
    let mut draft = use_signal(|| interview.content.clone());
    let mut saved = use_signal(|| interview.content.clone());
    let mut sharing = use_signal(|| false);
    let mut practising = use_signal(|| false);
    let mut deleting = use_signal(|| false);
    let id = interview.id;
    let role = app.projects.read().iter().find(|p| p.id == interview.content.project_id).map(|p| p.role);
    let may_manage = role.is_some_and(|role| role.can(Permission::ManageInterviews));
    let sees_candidates = role.is_some_and(|role| role.can(Permission::ViewCandidates));
    let is_published = interview.status == InterviewStatus::Published;
    let has_link = is_published && !interview.content.settings.invite_only;
    let link = public_link(app, &interview.public_slug);
    let selected = if tab.read().is_empty() { "content".to_owned() } else { tab() };
    let is_changed = settings_of(&draft.read()) != settings_of(&saved.read());

    let store = use_callback(move |()| {
        storing.run(async move {
            loop {
                let sent = draft.peek().clone();
                let input = tidy(InterviewInput {
                    questions: sent.questions.clone(),
                    criteria: sent.criteria.clone(),
                    ..saved.peek().clone()
                });
                input.validate().map_err(Failure::invalid)?;
                let value: Interview = app.api.put(&format!("/interviews/{id}"), &input).await?;
                saved.set(value.content.clone());
                let mut now = draft.write();
                // More may have changed in the meantime. Then that is saved next.
                let is_done = now.questions == sent.questions && now.criteria == sent.criteria;
                if is_done {
                    now.questions = value.content.questions.clone();
                    now.criteria = value.content.criteria.clone();
                }
                drop(now);
                fetch.set(value);
                if is_done {
                    return Ok(());
                }
            }
        });
    });
    let save_settings = move |_| {
        let input = tidy(draft.peek().clone());
        if let Err(fields) = input.validate() {
            return saving.reject(Failure::invalid(fields));
        }
        saving.run(async move {
            let value: Interview = app.api.put(&format!("/interviews/{id}"), &input).await?;
            saved.set(value.content.clone());
            draft.set(value.content.clone());
            fetch.set(value);
            app.done("Settings saved");
            Ok(())
        });
    };
    // Opens the interview to everyone with its link, or only to people who are added to it.
    let set_access = use_callback(move |is_open: bool| {
        working.run(async move {
            let mut input = saved.peek().clone();
            input.settings.invite_only = !is_open;
            let result = async {
                let mut value: Interview = app.api.put(&format!("/interviews/{id}"), &input).await?;
                if is_open && value.status != InterviewStatus::Published {
                    value = set_status(app, id, InterviewStatus::Published).await?;
                }
                Ok(value)
            };
            match result.await {
                Ok(value) => {
                    saved.set(value.content.clone());
                    draft.write().settings.invite_only = !is_open;
                    if is_open {
                        app.copy(public_link(app, &value.public_slug), "Shareable link created and");
                    } else {
                        app.done("Shareable link revoked");
                    }
                    fetch.set(value);
                }
                Err(failure) => app.fail(&failure),
            }
            Ok(())
        });
    });
    let change_status = move |status| {
        working.run(async move {
            match set_status(app, id, status).await {
                Ok(value) => fetch.set(value),
                Err(failure) => app.fail(&failure),
            }
            Ok(())
        });
    };
    let is_busy = (storing.busy)() || (saving.busy)() || (working.busy)();
    let mut tabs =
        vec![tab_("content", "Content", Icon::Ordered), tab_("settings", "Settings", Icon::Settings)];
    if sees_candidates {
        tabs.push(tab_("sessions", "Sessions", Icon::Users));
    }
    tabs.push(tab_("practices", "Practices", Icon::Brain));
    let share_link = link.clone();
    rsx! {
        PageHeader {
            title: interview.content.title.clone(),
            badges: rsx! {
                if interview.status != InterviewStatus::Published {
                    StatusBadge { status: interview.status }
                }
                if has_link {
                    button { r#type: "button", title: "Copy the link", onclick: { let link = link.clone(); move |_| app.copy(link.clone(), "Link") },
                        Badge { icon: Icon::Copy, "/i/{interview.public_slug}" }
                    }
                } else {
                    Badge { icon: Icon::Lock, "Invite only" }
                }
                for channel in interview.content.settings.channels() {
                    Badge { key: "{channel}", shade: Shade::Outline, "{channel.label()}" }
                }
            },
            if may_manage {
                Button { look: Look::Secondary, icon: Icon::Share, onclick: move |_| sharing.set(true), "Share" }
            }
            Button { look: Look::Outline, icon: Icon::Brain, disabled: interview.content.questions.is_empty(), onclick: move |_| practising.set(true), "Practice" }
            if may_manage {
                TestButton { id, channels: interview.content.settings.channels() }
                if !is_published {
                    Button { icon: Icon::Upload, busy: (working.busy)(), disabled: is_busy, onclick: move |_| change_status(InterviewStatus::Published), "Publish" }
                }
                Menu { label: "More actions", class: "size-9 justify-center border border-line text-soft", trigger: rsx! { Glyph { icon: Icon::More } },
                    if is_published {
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
        match selected.as_str() {
            "settings" => rsx! {
                div { class: "grid max-w-4xl gap-6",
                    if may_manage {
                        LinkCard { link, has_link, busy: is_busy, onaccess: set_access }
                    }
                    InterviewForm { draft, errors: saving.errors(), readonly: !may_manage }
                }
            },
            "sessions" if sees_candidates => rsx! {
                ParticipantsTab { interview: id, is_published, may_add: role.is_some_and(|role| role.can(Permission::ManageCandidates)) }
            },
            "practices" => rsx! { PracticeList { interview: Some(id), onstart: move |()| practising.set(true) } },
            _ => rsx! {
                div { class: "grid gap-6",
                    if !is_published && may_manage {
                        Notice { "This interview is a draft. Publish it when its questions are ready, so that people can take it." }
                    }
                    if let Some(message) = explain(storing) {
                        Notice { shade: Shade::Bad,
                            p { "Your last change is not saved. {message}" }
                            div { class: "mt-2", Button { look: Look::Secondary, small: true, icon: Icon::Refresh, onclick: move |_| store(()), "Try again" } }
                        }
                    }
                    Card {
                        SectionTitle { icon: Icon::Ordered,
                            "Questions ({draft.read().questions.len()})"
                            if (storing.busy)() { span { class: "ml-1 inline-flex text-soft", Spinner {} } }
                        }
                        QuestionCards { draft, errors: storing.errors(), readonly: !may_manage, onchange: move |()| store(()) }
                    }
                    Card {
                        SectionTitle { icon: Icon::Target, "Assessment Criteria ({draft.read().criteria.len()})" }
                        CriteriaCards { draft, errors: storing.errors(), readonly: !may_manage, onchange: move |()| store(()) }
                    }
                }
            },
        }
        if may_manage && (is_changed || selected == "settings") {
            div { class: "mt-6 grid max-w-4xl gap-3", class: if is_changed { "sticky bottom-4 z-20" },
                Problem { message: explain(saving) }
                div { class: "flex flex-wrap items-center gap-3", class: if is_changed { "rounded-lg border border-accent/50 bg-surface px-4 py-3 shadow-float" },
                    if is_changed {
                        span { class: "mr-auto", "You have unsaved changes." }
                        Button { look: Look::Quiet, onclick: move |_| { let value = saved.peek().clone(); let mut draft = draft.write(); *draft = InterviewInput { questions: draft.questions.clone(), criteria: draft.criteria.clone(), ..value }; saving.clear(); }, "Discard" }
                    }
                    Button { icon: Icon::Check, busy: (saving.busy)(), disabled: !is_changed || (storing.busy)(), onclick: save_settings, "Save Settings" }
                }
            }
        }
        if sharing() {
            ShareDialog { link: share_link, has_link, busy: is_busy, onclose: move |()| sharing.set(false), onopen: move |()| set_access(true) }
        }
        if practising() {
            StartDialog { interview: Some((id, interview.content.title.clone())), onclose: move |()| practising.set(false) }
        }
        if deleting() {
            DeleteInterview { id, title: interview.content.title.clone(), sessions: interview.sessions, onclose: move |()| deleting.set(false), ondelete: move |()| { navigator.replace(Route::Interviews {}); } }
        }
    }
}

/// The public link, or a way to make one.
#[component]
fn ShareDialog(
    link: String,
    has_link: bool,
    busy: bool,
    onclose: EventHandler<()>,
    onopen: EventHandler<()>,
) -> Element {
    let app = use_app();
    let shown = link.clone();
    rsx! {
        Dialog { title: "Share interview", onclose,
            if has_link {
                div { class: "flex items-center gap-2",
                    input { class: "control text-soft", readonly: true, "aria-label": "Shareable link", value: "{shown}" }
                    Button { look: Look::Secondary, icon: Icon::Copy, onclick: move |_| app.copy(link.clone(), "Link"), "Copy link" }
                }
                p { class: "mt-3 text-xs text-soft", "Anyone with this link can start the interview." }
            } else {
                div { class: "flex flex-col items-center gap-3 rounded-lg border border-dashed border-line px-4 py-6 text-center",
                    span { class: "grid size-10 place-items-center rounded-full bg-raised text-soft", Glyph { icon: Icon::Lock } }
                    div {
                        p { class: "font-medium", "This interview is invite-only" }
                        p { class: "mt-1 text-xs text-soft", "Create a shareable link so anyone with the link can start the interview." }
                    }
                    Button { icon: Icon::Link, busy, onclick: move |_| onopen.call(()), "Create shareable link" }
                }
            }
        }
    }
}

/// Who can start the interview. It takes effect at once, unlike the settings below it.
#[component]
fn LinkCard(link: String, has_link: bool, busy: bool, onaccess: EventHandler<bool>) -> Element {
    let app = use_app();
    let shown = link.clone();
    rsx! {
        Card { title: "Shareable Link",
            div { class: "flex flex-wrap items-center gap-3",
                span { class: "grid size-9 shrink-0 place-items-center rounded-full bg-raised text-soft", Glyph { icon: if has_link { Icon::Link } else { Icon::Lock } } }
                div { class: "min-w-52 flex-1",
                    p { class: "font-medium", if has_link { "Open access enabled" } else { "Invite only" } }
                    p { class: "text-xs text-soft", if has_link { "Anyone with this link can start the interview" } else { "Only sessions added from the Sessions tab can access this" } }
                }
                if has_link {
                    Button { look: Look::Secondary, small: true, icon: Icon::Lock, busy, onclick: move |_| onaccess.call(false), "Revoke shareable link" }
                } else {
                    Button { look: Look::Secondary, small: true, icon: Icon::Link, busy, onclick: move |_| onaccess.call(true), "Create shareable link" }
                }
            }
            if has_link {
                div { class: "mt-4 flex items-center gap-2",
                    input { class: "control text-soft", readonly: true, "aria-label": "Shareable link", value: "{shown}" }
                    Button { look: Look::Secondary, icon: Icon::Copy, onclick: move |_| app.copy(link.clone(), "Link"), "Copy link" }
                }
            }
        }
    }
}

/// Runs the interview as a candidate would see it. Previews never reach lists or totals.
#[component]
fn TestButton(id: Uuid, channels: Vec<Channel>) -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let action = use_action();
    rsx! {
        Menu {
            label: "Test as candidate",
            class: "h-9 bg-accent px-4 font-medium whitespace-nowrap text-on-accent hover:bg-accent-strong!",
            trigger: rsx! {
                Glyph { icon: Icon::External }
                "Test as candidate"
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

/// One of a candidate's invitations.
#[component]
pub fn InvitationRow(
    invitation: CandidateInvitation,
    may_manage: bool,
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
                Link { to: Route::interview(invitation.interview_id, ""), class: "font-medium hover:underline", "{invitation.interview_title}" }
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
