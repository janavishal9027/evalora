//! The people of one interview: who was invited, who came by the link, and how far they are.

use std::collections::HashMap;

use dioxus::prelude::*;
use evalora_domain::api::{
    Candidate, CandidateInput, CandidateInvitation, ImportResult, InviteCandidates, Page, ParsedResume,
    Participant, Participants,
};
use evalora_domain::{InvitationStatus, Progress};
use reqwest::Method;
use uuid::Uuid;

use super::builder::errors_under;
use super::candidates::{CandidateForm, SHEETS};
use crate::api::{Body, Failure, Outcome, with_query};
use crate::components::{
    Badge, Button, Checkbox, Confirm, DaysFilter, Dialog, FilePicker, FilterBy, Glyph, Icon, Look, Menu,
    MenuItem, Notice, PAGE, Pager, Problem, SearchBox, Shade, StatCard, Switch, TextInput, count, date_time,
    duration, score_text,
};
use crate::csv;
use crate::route::Route;
use crate::state::{Action, App, use_action, use_app, use_fetch};

const PDF: &str = "application/pdf,.pdf";

/// The ways to add people.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    One,
    Sheet,
    Resumes,
    Known,
}

const fn progress_shade(progress: Progress) -> Shade {
    match progress {
        Progress::NotStarted => Shade::Plain,
        Progress::InProgress => Shade::Accent,
        Progress::Completed => Shade::Good,
        Progress::Abandoned => Shade::Warn,
    }
}

const fn source(participant: &Participant) -> &'static str {
    if participant.invitation.is_some() { "Invited" } else { "Walk-in" }
}

#[component]
pub fn ParticipantsTab(interview: Uuid, is_published: bool, may_add: bool) -> Element {
    let app = use_app();
    let mut search = use_signal(String::new);
    let mut offset = use_signal(|| 0_i64);
    let days = use_signal(|| None::<i32>);
    let status = use_signal(|| None::<Progress>);
    let mut adding = use_signal(|| None::<Way>);
    let exporting = use_action();
    let filters = move || {
        [
            ("search", search.read().clone()),
            ("days", days().map(|days| days.to_string()).unwrap_or_default()),
            ("status", status().map(|status| status.to_string()).unwrap_or_default()),
        ]
    };
    let path = format!("/interviews/{interview}/participants");
    let list = use_fetch::<Participants>({
        let path = path.clone();
        move || {
            let filters = filters();
            let page = [("limit", PAGE.to_string()), ("offset", offset().to_string())];
            let query: Vec<_> =
                filters.iter().chain(&page).map(|(name, value)| (*name, value.as_str())).collect();
            with_query(&path, &query)
        }
    });
    let export = move |_| {
        let path = path.clone();
        exporting.run(async move {
            let filters = filters();
            let query: Vec<_> = filters.iter().map(|(name, value)| (*name, value.as_str())).collect();
            let people: Vec<Participant> = csv::load_all(app, &path, &query).await?;
            let rows: Vec<_> = people.iter().map(export_row).collect();
            let head = ["Name", "Email", "Score", "Duration", "Started", "Source", "Status"];
            csv::export(app, "sessions.csv", &head, &rows);
            Ok(())
        });
    };
    let is_filtered = move || filters().iter().any(|(_, value)| !value.is_empty());
    let is_empty = list.value().is_none_or(|people| people.total == 0);
    rsx! {
        if let Some(people) = list.value() {
            div { class: "mb-5 grid gap-3 sm:grid-cols-3",
                StatCard { icon: Icon::Users, label: "Total Sessions", value: "{people.sessions}" }
                StatCard { icon: Icon::UserCheck, label: "Completed", value: "{people.completed}" }
                StatCard { icon: Icon::Clock, label: "Avg Duration", value: people.average_seconds.map_or_else(|| "N/A".into(), |seconds| duration(seconds as i64)) }
            }
        }
        div { class: "mb-5 flex flex-wrap gap-2",
            SearchBox { placeholder: "Search by name or email...", onsearch: move |text| { search.set(text); offset.set(0); } }
            DaysFilter { value: days, onchange: move |()| offset.set(0) }
            FilterBy { all: "All Status", value: status, onchange: move |()| offset.set(0) }
            Button { look: Look::Secondary, icon: Icon::Download, busy: (exporting.busy)(), disabled: is_empty, onclick: export, "Export" }
            if may_add && is_published {
                Menu {
                    label: "Add",
                    class: "h-9 bg-accent px-4 font-medium text-on-accent hover:bg-accent-strong!",
                    trigger: rsx! {
                        Glyph { icon: Icon::Plus }
                        "Add"
                    },
                    MenuItem { icon: Icon::User, onclick: move |()| adding.set(Some(Way::One)), "Create individually" }
                    MenuItem { icon: Icon::Table, onclick: move |()| adding.set(Some(Way::Sheet)), "Import by Excel" }
                    MenuItem { icon: Icon::Document, onclick: move |()| adding.set(Some(Way::Resumes)), "Import by resumes" }
                    MenuItem { icon: Icon::Users, onclick: move |()| adding.set(Some(Way::Known)), "Choose from candidates" }
                }
            }
        }
        if may_add && !is_published {
            div { class: "mb-5", Notice { "Publish this interview to add people to it." } }
        }
        if exporting.message().is_some() {
            div { class: "mb-5", Problem { message: exporting.message() } }
        }
        {list.view(move |people| rsx! {
            div { class: "rounded-lg border border-line",
                if people.items.is_empty() {
                    p { class: "px-6 py-7 text-center text-soft",
                        if is_filtered() { "No sessions match your filters." } else { "No sessions yet. Add sessions individually or import them in bulk." }
                    }
                } else {
                    table { class: "w-full text-left",
                        thead { class: "text-xs text-soft",
                            tr { class: "border-b border-line",
                                th { class: "px-4 py-3 font-medium", "Name" }
                                th { class: "hidden px-4 py-3 font-medium lg:table-cell", "Email" }
                                th { class: "px-4 py-3 font-medium", "Score" }
                                th { class: "hidden px-4 py-3 font-medium md:table-cell", "Duration" }
                                th { class: "hidden px-4 py-3 font-medium lg:table-cell", "Started" }
                                th { class: "hidden px-4 py-3 font-medium md:table-cell", "Source" }
                                th { class: "px-4 py-3 font-medium", "Status" }
                                th { class: "w-20 px-2 py-3", span { class: "sr-only", "Actions" } }
                            }
                        }
                        tbody {
                            for person in people.items {
                                PersonRow {
                                    key: "{person_key(&person)}",
                                    person,
                                    may_change: may_add,
                                    onchange: move |()| list.reload(),
                                }
                            }
                        }
                    }
                }
            }
            Pager { offset, total: people.total }
        })}
        if let Some(way) = adding() {
            AddPeople {
                interview,
                way,
                onclose: move |()| adding.set(None),
                onadd: move |()| {
                    adding.set(None);
                    offset.set(0);
                    list.reload();
                },
            }
        }
    }
}

fn person_key(person: &Participant) -> Uuid {
    let invitation = person.invitation.as_ref().map(|invitation| invitation.id);
    invitation.or(person.session.as_ref().map(|session| session.id)).unwrap_or_default()
}

fn export_row(person: &Participant) -> Vec<String> {
    let session = person.session.as_ref();
    vec![
        person.name.clone(),
        person.email.clone(),
        session
            .and_then(|session| session.overall_score)
            .map(|score| format!("{score:.1}"))
            .unwrap_or_default(),
        session.map(|session| duration(session.active_seconds.into())).unwrap_or_default(),
        session.map(|session| date_time(session.started_at)).unwrap_or_default(),
        source(person).to_owned(),
        person.status.label().to_owned(),
    ]
}

#[component]
fn PersonRow(person: Participant, may_change: bool, onchange: EventHandler<()>) -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let action = use_action();
    let mut withdrawing = use_signal(|| false);
    let session = person.session.clone();
    let invitation = person.invitation.clone();
    let waiting = invitation
        .clone()
        .filter(|one| matches!(one.status, InvitationStatus::Invited | InvitationStatus::NotStarted));
    let is_expired = waiting.as_ref().is_some_and(|one| one.expires_at < chrono::Utc::now());
    let link = waiting.as_ref().filter(|one| !is_expired && !one.link.is_empty()).map(|one| one.link.clone());
    let quick_link = link.clone();
    let target = match (&session, &invitation) {
        (Some(session), _) => Some(Route::SessionPage { id: session.id }),
        (None, Some(invitation)) => Some(Route::CandidatePage { id: invitation.candidate_id }),
        (None, None) => None,
    };
    let session_id = session.as_ref().map(|session| session.id);
    let waiting_id = waiting.as_ref().map(|one| one.id);
    rsx! {
        tr { class: "border-b border-line transition-colors last:border-0 hover:bg-raised/60",
            td { class: "px-4 py-3",
                if let Some(target) = target {
                    Link { to: target, class: "font-medium [overflow-wrap:anywhere] hover:underline", "{person.name}" }
                } else {
                    span { class: "font-medium", "{person.name}" }
                }
                p { class: "text-xs text-soft [overflow-wrap:anywhere] lg:hidden", "{person.email}" }
            }
            td { class: "hidden px-4 py-3 text-soft [overflow-wrap:anywhere] lg:table-cell", if person.email.is_empty() { "–" } else { "{person.email}" } }
            td { class: "px-4 py-3 font-medium tabular-nums", {score_text(session.as_ref().and_then(|session| session.overall_score))} }
            td { class: "hidden px-4 py-3 text-soft md:table-cell", {session.as_ref().map_or_else(|| "–".into(), |session| duration(session.active_seconds.into()))} }
            td { class: "hidden px-4 py-3 text-soft lg:table-cell", {session.as_ref().map_or_else(|| "–".into(), |session| date_time(session.started_at))} }
            td { class: "hidden px-4 py-3 md:table-cell", Badge { shade: Shade::Outline, {source(&person)} } }
            td { class: "px-4 py-3",
                if is_expired {
                    Badge { shade: Shade::Warn, "Link expired" }
                } else {
                    Badge { shade: progress_shade(person.status), "{person.status.label()}" }
                }
            }
            td { class: "px-2 py-3",
                div { class: "flex items-center justify-end",
                    if let Some(link) = quick_link {
                        Button { look: Look::Quiet, small: true, icon: Icon::Link, label: "Copy invite link", onclick: move |_| app.copy(link.clone(), "Invite link") }
                    }
                    Menu { label: "Actions for {person.name}", class: "size-8 justify-center text-soft", trigger: rsx! { Glyph { icon: Icon::More } },
                        if let Some(id) = session_id {
                            MenuItem { icon: Icon::Document, onclick: move |()| { navigator.push(Route::SessionPage { id }); }, "View session" }
                        }
                        if let Some(link) = link {
                            MenuItem { icon: Icon::Link, onclick: move |()| app.copy(link.clone(), "Invite link"), "Copy invite link" }
                        }
                        if let Some(invitation) = invitation {
                            MenuItem { icon: Icon::User, onclick: move |()| { navigator.push(Route::CandidatePage { id: invitation.candidate_id }); }, "Open candidate" }
                        }
                        if let Some(id) = waiting_id.filter(|_| may_change) {
                            MenuItem {
                                icon: Icon::Refresh,
                                onclick: move |()| action.run(async move {
                                    match app.api.post::<CandidateInvitation>(&format!("/invitations/{id}/resend"), &()).await {
                                        Ok(_) => { app.done("Invite link extended by 7 days."); onchange.call(()); }
                                        Err(failure) => app.fail(&failure),
                                    }
                                    Ok(())
                                }),
                                "Extend by 7 days and resend"
                            }
                            MenuItem { icon: Icon::Trash, danger: true, onclick: move |()| withdrawing.set(true), "Remove" }
                        }
                    }
                }
                if let Some(id) = waiting_id.filter(|_| withdrawing()) {
                    Confirm {
                        title: "Remove from this interview?",
                        text: "The invite link of {person.name} stops working at once. Their candidate profile stays.",
                        action: "Remove",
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
    }
}

/// How long the personal links work, and whether they are emailed.
#[derive(Clone, Copy, PartialEq)]
struct Terms {
    days: Signal<String>,
    send: Signal<bool>,
}

fn use_terms() -> Terms {
    Terms { days: use_signal(|| "14".to_owned()), send: use_signal(|| true) }
}

impl Terms {
    /// Invites everyone, as many at a time as the server takes. Returns the invitations by email
    /// address, or by name for people without one.
    async fn invite(
        self,
        app: App,
        interview: Uuid,
        known: Vec<Uuid>,
        people: Vec<CandidateInput>,
    ) -> Outcome<HashMap<String, Uuid>> {
        let request = |candidate_ids: &[Uuid], people: &[CandidateInput]| InviteCandidates {
            candidate_ids: candidate_ids.to_vec(),
            people: people.to_vec(),
            expires_in_days: self.days.peek().trim().parse().unwrap_or(0),
            send_email: *self.send.peek(),
        };
        let known = known.chunks(InviteCandidates::MAX).map(|ids| request(ids, &[]));
        let requests: Vec<_> =
            known.chain(people.chunks(InviteCandidates::MAX).map(|people| request(&[], people))).collect();
        let mut added = HashMap::new();
        for request in requests {
            request.validate().map_err(Failure::invalid)?;
            let path = format!("/interviews/{interview}/invitations");
            let all: Vec<CandidateInvitation> = app.api.post(&path, &request).await?;
            for one in all {
                let name =
                    if one.candidate_email.is_empty() { one.candidate_name } else { one.candidate_email };
                added.insert(name.to_lowercase(), one.candidate_id);
            }
        }
        Ok(added)
    }
}

#[component]
fn TermFields(terms: Terms, action: Action) -> Element {
    let Terms { mut days, mut send } = terms;
    rsx! {
        div { class: "grid items-start gap-4 border-t border-line pt-4 sm:grid-cols-2",
            TextInput { label: "Invite link works for (days)", kind: "number", error: action.field("expires_in_days"), value: days(), oninput: move |text| days.set(text) }
            Switch { label: "Send emails", text: "People without an address are skipped. Copy their link instead.", on: send(), onchange: move |on| send.set(on) }
        }
    }
}

#[component]
fn AddPeople(interview: Uuid, way: Way, onclose: EventHandler<()>, onadd: EventHandler<()>) -> Element {
    match way {
        Way::One => rsx! { AddOne { interview, onclose, onadd } },
        Way::Sheet => rsx! { AddSheet { interview, onclose, onadd } },
        Way::Resumes => rsx! { AddResumes { interview, onclose, onadd } },
        Way::Known => rsx! { AddKnown { interview, onclose, onadd } },
    }
}

async fn read_resume(app: App, name: &str, bytes: &[u8]) -> Outcome<ParsedResume> {
    let path = format!("/orgs/{}/candidates/parse-resume", app.org());
    app.api.call(Method::POST, &path, Body::File { name: name.to_owned(), bytes: bytes.to_vec() }).await
}

/// Keeps a resume with its candidate. The person is invited by then, so a failure is only reported.
async fn attach(
    app: App,
    added: &HashMap<String, Uuid>,
    person: &CandidateInput,
    (name, bytes): (String, Vec<u8>),
) {
    let key = if person.email.trim().is_empty() { &person.name } else { &person.email };
    let Some(id) = added.get(&key.trim().to_lowercase()) else { return };
    let path = format!("/candidates/{id}/resume");
    if let Err(failure) = app.api.call::<Candidate>(Method::POST, &path, Body::File { name, bytes }).await {
        app.fail(&failure);
    }
}

#[component]
fn AddOne(interview: Uuid, onclose: EventHandler<()>, onadd: EventHandler<()>) -> Element {
    let app = use_app();
    let action = use_action();
    let reading = use_action();
    let terms = use_terms();
    let mut person = use_signal(CandidateInput::default);
    let mut resume = use_signal(|| None::<(String, Vec<u8>)>);
    rsx! {
        Dialog { title: "Add session", wide: true, onclose,
            p { class: "mb-5 text-soft", "Add session details manually or extract from a resume." }
            form {
                class: "grid gap-5",
                onsubmit: move |event| {
                    event.prevent_default();
                    action.run(async move {
                        let person = person.peek().clone();
                        let added = terms.invite(app, interview, Vec::new(), vec![person.clone()]).await?;
                        if let Some(file) = resume.take() {
                            attach(app, &added, &person, file).await;
                        }
                        app.done("Session added");
                        onadd.call(());
                        Ok(())
                    });
                },
                div { class: "flex flex-wrap items-center justify-between gap-3 rounded-lg border border-dashed border-line p-4",
                    div {
                        p { class: "font-medium", "Extract from Resume" }
                        p { class: "text-xs text-soft",
                            if let Some((name, _)) = resume() { "{name} will be attached. Check what was filled in." } else { "Upload a PDF and let AI fill in the details." }
                        }
                    }
                    FilePicker {
                        label: "Upload PDF",
                        accept: PDF,
                        busy: (reading.busy)(),
                        onfile: move |(name, bytes): (String, Vec<u8>)| reading.run(async move {
                            let parsed = read_resume(app, &name, &bytes).await?;
                            person.set(parsed.candidate);
                            resume.set(Some((name, bytes)));
                            Ok(())
                        }),
                    }
                }
                Problem { message: reading.message() }
                CandidateForm { person, errors: errors_under(&action.errors(), "people[0].") }
                TermFields { terms, action }
                Problem { message: action.message() }
                div { class: "flex justify-end gap-2",
                    Button { look: Look::Secondary, onclick: move |_| onclose.call(()), "Cancel" }
                    Button { submit: true, icon: Icon::Check, busy: (action.busy)(), disabled: (reading.busy)(), "Save and add" }
                }
            }
        }
    }
}

#[component]
fn AddSheet(interview: Uuid, onclose: EventHandler<()>, onadd: EventHandler<()>) -> Element {
    let app = use_app();
    let action = use_action();
    let reading = use_action();
    let terms = use_terms();
    let mut found = use_signal(|| None::<ImportResult>);
    let people = found.read().as_ref().map_or(0, |found| found.candidate_ids.len());
    rsx! {
        Dialog { title: "Import Sessions", wide: true, onclose,
            div { class: "grid gap-5",
                p { class: "text-soft", "Choose an Excel or CSV file. The first row names the columns: Name is needed. Email, Phone and Skills are optional." }
                div {
                    FilePicker {
                        label: "Choose a file",
                        accept: SHEETS,
                        busy: (reading.busy)(),
                        onfile: move |(name, bytes)| reading.run(async move {
                            let path = format!("/orgs/{}/candidates/import", app.org());
                            found.set(Some(app.api.call(Method::POST, &path, Body::File { name, bytes }).await?));
                            Ok(())
                        }),
                    }
                }
                Problem { message: reading.message() }
                if let Some(result) = found() {
                    Notice { shade: if result.skipped.is_empty() { Shade::Good } else { Shade::Warn },
                        p { "Found " {count(people as i64, "candidate")} "." }
                        if !result.skipped.is_empty() {
                            ul { class: "mt-1 max-h-32 overflow-y-auto text-soft",
                                for row in result.skipped {
                                    li { key: "{row.row}", "Row {row.row} skipped: {row.reason}" }
                                }
                            }
                        }
                    }
                }
                TermFields { terms, action }
                Problem { message: action.message() }
                div { class: "flex justify-end gap-2",
                    Button { look: Look::Secondary, onclick: move |_| onclose.call(()), "Cancel" }
                    Button {
                        icon: Icon::Check,
                        busy: (action.busy)(),
                        disabled: people == 0,
                        onclick: move |_| action.run(async move {
                            let ids = found.peek().as_ref().map(|found| found.candidate_ids.clone()).unwrap_or_default();
                            terms.invite(app, interview, ids, Vec::new()).await?;
                            app.done(format!("{} added", count(people as i64, "session")));
                            onadd.call(());
                            Ok(())
                        }),
                        if people == 0 { "Import" } else { "Import ({people})" }
                    }
                }
            }
        }
    }
}

/// A resume that was read, and the file itself.
#[derive(Clone, PartialEq)]
struct Applicant {
    id: u32,
    person: CandidateInput,
    file: (String, Vec<u8>),
}

#[component]
fn AddResumes(interview: Uuid, onclose: EventHandler<()>, onadd: EventHandler<()>) -> Element {
    let app = use_app();
    let action = use_action();
    let terms = use_terms();
    let mut applicants = use_signal(Vec::<Applicant>::new);
    let mut failed = use_signal(Vec::<String>::new);
    let mut waiting = use_signal(|| 0_u32);
    let mut next = use_signal(|| 0_u32);
    let total = applicants.read().len();
    rsx! {
        Dialog { title: "Import by Resumes", wide: true, onclose,
            div { class: "grid gap-5",
                p { class: "text-soft", "Choose several PDFs at once. Check the names and addresses that were found before you add them." }
                div { class: "flex flex-wrap items-center gap-3",
                    FilePicker {
                        label: "Upload PDFs",
                        accept: PDF,
                        multiple: true,
                        onfile: move |(name, bytes): (String, Vec<u8>)| {
                            waiting += 1;
                            next += 1;
                            let id = *next.peek();
                            spawn(async move {
                                match read_resume(app, &name, &bytes).await {
                                    Ok(parsed) => applicants.write().push(Applicant { id, person: parsed.candidate, file: (name, bytes) }),
                                    Err(failure) => failed.write().push(format!("{name}: {}", failure.message)),
                                }
                                waiting -= 1;
                            });
                        },
                    }
                    if waiting() > 0 {
                        span { class: "text-soft", role: "status", "Reading " {count(waiting().into(), "file")} "…" }
                    }
                }
                if !failed.read().is_empty() {
                    Notice { shade: Shade::Warn,
                        for (index , text) in failed().into_iter().enumerate() {
                            p { key: "{index}", "{text}" }
                        }
                    }
                }
                if total > 0 {
                    ol { class: "grid gap-2",
                        for (index , applicant) in applicants().into_iter().enumerate() {
                            li { key: "{applicant.id}", class: "grid grid-cols-[1.5rem_1fr_auto] items-start gap-2 rounded-md border border-line p-2",
                                span { class: "pt-2 text-center text-xs text-soft", "{index + 1}" }
                                div { class: "grid gap-2 sm:grid-cols-3",
                                    TextInput { name: "Name", placeholder: "Name", error: action.field(&format!("people[{index}].name")), value: applicant.person.name, oninput: move |text| applicants.write()[index].person.name = text }
                                    TextInput { name: "Email", kind: "email", placeholder: "Email", error: action.field(&format!("people[{index}].email")), value: applicant.person.email, oninput: move |text| applicants.write()[index].person.email = text }
                                    TextInput { name: "Phone", kind: "tel", placeholder: "Phone", error: action.field(&format!("people[{index}].phone")), value: applicant.person.phone, oninput: move |text| applicants.write()[index].person.phone = text }
                                }
                                Button { look: Look::Quiet, icon: Icon::Trash, label: "Remove {applicant.file.0}", onclick: move |_| { applicants.write().remove(index); } }
                            }
                        }
                    }
                }
                TermFields { terms, action }
                Problem { message: action.message() }
                div { class: "flex justify-end gap-2",
                    Button { look: Look::Secondary, onclick: move |_| onclose.call(()), "Cancel" }
                    Button {
                        icon: Icon::Check,
                        busy: (action.busy)(),
                        disabled: total == 0 || waiting() > 0,
                        onclick: move |_| action.run(async move {
                            let chosen = applicants.peek().clone();
                            let people = chosen.iter().map(|one| one.person.clone()).collect();
                            let added = terms.invite(app, interview, Vec::new(), people).await?;
                            for one in chosen {
                                attach(app, &added, &one.person, one.file).await;
                            }
                            app.done(format!("{} added", count(total as i64, "session")));
                            onadd.call(());
                            Ok(())
                        }),
                        if total == 0 { "Import" } else { "Import ({total})" }
                    }
                }
            }
        }
    }
}

#[component]
fn AddKnown(interview: Uuid, onclose: EventHandler<()>, onadd: EventHandler<()>) -> Element {
    let app = use_app();
    let action = use_action();
    let terms = use_terms();
    let mut search = use_signal(String::new);
    let mut chosen = use_signal(Vec::<Uuid>::new);
    let people = use_fetch::<Page<Candidate>>(move || {
        with_query(&format!("/orgs/{}/candidates", app.org()), &[("search", &search.read()), ("limit", "50")])
    });
    let total = chosen.read().len();
    rsx! {
        Dialog { title: "Choose from candidates", wide: true, onclose,
            div { class: "grid gap-5",
                SearchBox { placeholder: "Search candidates", onsearch: move |text| search.set(text) }
                div { class: "h-56 overflow-y-auto rounded-md border border-line p-3",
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
                                        if candidate.invitations.iter().any(|one| one.interview_id == interview) {
                                            span { class: "ml-2 text-xs text-soft", "· already added" }
                                        }
                                    }
                                }
                            }
                        }
                    })}
                }
                TermFields { terms, action }
                Problem { message: action.message() }
                div { class: "flex justify-end gap-2",
                    Button { look: Look::Secondary, onclick: move |_| onclose.call(()), "Cancel" }
                    Button {
                        icon: Icon::Check,
                        busy: (action.busy)(),
                        disabled: total == 0,
                        onclick: move |_| action.run(async move {
                            terms.invite(app, interview, chosen.peek().clone(), Vec::new()).await?;
                            app.done(format!("{} added", count(total as i64, "session")));
                            onadd.call(());
                            Ok(())
                        }),
                        if total == 0 { "Add" } else { "Add ({total})" }
                    }
                }
            }
        }
    }
}
