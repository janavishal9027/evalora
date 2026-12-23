//! Candidate profiles, resumes and imports.

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use dioxus::prelude::*;
use evalora_domain::InvitationStatus;
use evalora_domain::api::{Candidate, CandidateInput, ImportResult, Page, ParsedResume, SessionSummary};
use evalora_domain::rbac::Permission;
use reqwest::Method;
use uuid::Uuid;

use super::interview::InvitationRow;
use super::sessions::SessionTable;
use crate::api::{Body, Failure, with_query};
use crate::components::{
    Avatar, Badge, Button, Card, Confirm, Dialog, Empty, FilePicker, FilterBy, Icon, Look, Notice, PAGE,
    PageHeader, Pager, Problem, SearchBox, Shade, Shaded, TagInput, TextArea, TextInput, count, date,
};
use crate::js;
use crate::route::Route;
use crate::state::{use_action, use_app, use_fetch};

const SHEETS: &str = ".csv,.xlsx,.xls,.ods,text/csv";

#[component]
pub fn Candidates() -> Element {
    let app = use_app();
    let mut search = use_signal(String::new);
    let mut offset = use_signal(|| 0_i64);
    let status = use_signal(|| None::<InvitationStatus>);
    let mut adding = use_signal(|| false);
    let mut imported = use_signal(|| None::<ImportResult>);
    let importing = use_action();
    let page = use_fetch::<Page<Candidate>>(move || {
        with_query(
            &format!("/orgs/{}/candidates", app.org()),
            &[
                ("search", &search.read()),
                ("status", status().map(InvitationStatus::as_str).unwrap_or_default()),
                ("limit", &PAGE.to_string()),
                ("offset", &offset().to_string()),
            ],
        )
    });
    let may_manage = app.can(Permission::ManageCandidates);
    rsx! {
        div { class: "mb-5 flex flex-wrap gap-2",
            SearchBox { placeholder: "Search by name, email or skill", onsearch: move |text| { search.set(text); offset.set(0); } }
            FilterBy { all: "Any status", value: status, onchange: move |()| offset.set(0) }
            if may_manage {
                FilePicker {
                    label: "Import CSV or XLSX",
                    accept: SHEETS,
                    busy: (importing.busy)(),
                    onfile: move |(name, bytes)| importing.run(async move {
                        let path = format!("/orgs/{}/candidates/import", app.org());
                        imported.set(Some(app.api.call(Method::POST, &path, Body::File { name, bytes }).await?));
                        page.reload();
                        Ok(())
                    }),
                }
                Button { icon: Icon::Plus, onclick: move |_| adding.set(true), "Add candidate" }
            }
        }
        if importing.message().is_some() {
            div { class: "mb-4", Problem { message: importing.message() } }
        }
        if let Some(result) = imported() {
            div { class: "mb-4",
                Notice { shade: if result.skipped.is_empty() { Shade::Good } else { Shade::Warn },
                    p { "Imported {count(result.created as i64, \"candidate\")}." }
                    if !result.skipped.is_empty() {
                        details { class: "mt-1",
                            summary { "{count(result.skipped.len() as i64, \"row\")} skipped" }
                            ul { class: "mt-1 text-soft",
                                for row in result.skipped {
                                    li { key: "{row.row}", "Row {row.row}: {row.reason}" }
                                }
                            }
                        }
                    }
                }
            }
        }
        {page.view(move |list| rsx! {
            if list.items.is_empty() {
                Empty { icon: Icon::Users, title: "No candidates here", text: "Add people one by one, or import a spreadsheet with a Name column and optional Email, Phone and Skills columns." }
            } else {
                Card {
                    ul { class: "divide-y divide-line",
                        for candidate in list.items {
                            li { key: "{candidate.id}",
                                Link { to: Route::CandidatePage { id: candidate.id }, class: "-mx-2 flex flex-wrap items-center gap-3 rounded-md px-2 py-3 transition-colors hover:bg-raised",
                                    Avatar { name: candidate.content.name.clone() }
                                    span { class: "min-w-40 flex-1",
                                        span { class: "block font-medium", "{candidate.content.name}" }
                                        span { class: "block text-xs text-soft", if candidate.content.headline.is_empty() { "{candidate.content.email}" } else { "{candidate.content.headline}" } }
                                    }
                                    if let Some(latest) = candidate.invitations.first() {
                                        span { class: "text-xs text-soft", "{latest.interview_title}" }
                                        Badge { shade: latest.status.shade(), "{latest.status.label()}" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
            Pager { offset, total: list.total }
        })}
        if adding() {
            NewCandidate { onclose: move |()| adding.set(false), onadd: move |()| page.reload() }
        }
    }
}

#[component]
fn NewCandidate(onclose: EventHandler<()>, onadd: EventHandler<()>) -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let action = use_action();
    let reading = use_action();
    let person = use_signal(CandidateInput::default);
    let mut form = person;
    // Kept so the file can be attached once the candidate exists.
    let mut resume = use_signal(|| None::<(String, Vec<u8>)>);
    let mut note = use_signal(|| None::<&'static str>);
    rsx! {
        Dialog { title: "Add candidate", wide: true, onclose,
            div { class: "grid gap-5",
                div { class: "flex flex-wrap items-center gap-3 rounded-md border border-dashed border-line p-4",
                    FilePicker {
                        label: "Fill in from a PDF resume",
                        accept: ".pdf,application/pdf",
                        busy: (reading.busy)(),
                        onfile: move |(name, bytes): (String, Vec<u8>)| reading.run(async move {
                            let body = Body::File { name: name.clone(), bytes: bytes.clone() };
                            let parsed: ParsedResume = app.api.call(Method::POST, &format!("/orgs/{}/candidates/parse-resume", app.org()), body).await?;
                            form.set(parsed.candidate);
                            resume.set(Some((name, bytes)));
                            note.set(Some(if parsed.used_ai { "Filled in by AI. Check it before saving." } else { "Only contact details were found. Connect an AI provider to read the rest." }));
                            Ok(())
                        }),
                    }
                    if let Some((name, _)) = resume() {
                        span { class: "text-soft", "{name} will be attached." }
                    }
                }
                Problem { message: reading.message() }
                if let Some(note) = note() {
                    Notice { "{note}" }
                }
                form {
                    class: "grid gap-5",
                    onsubmit: move |event| {
                        event.prevent_default();
                        let input = form.peek().clone();
                        if let Err(fields) = input.validate() {
                            return action.reject(Failure::invalid(fields));
                        }
                        action.run(async move {
                            let added: Candidate = app.api.post(&format!("/orgs/{}/candidates", app.org()), &input).await?;
                            if let Some((name, bytes)) = resume.take() {
                                let path = format!("/candidates/{}/resume", added.id);
                                if let Err(failure) = app.api.call::<Candidate>(Method::POST, &path, Body::File { name, bytes }).await {
                                    app.fail(&failure);
                                }
                            }
                            app.done("Candidate added.");
                            onadd.call(());
                            onclose.call(());
                            navigator.push(Route::CandidatePage { id: added.id });
                            Ok(())
                        });
                    },
                    CandidateForm { person, errors: action.errors() }
                    Problem { message: action.message() }
                    div { class: "flex justify-end gap-2",
                        Button { look: Look::Secondary, onclick: move |_| onclose.call(()), "Cancel" }
                        Button { submit: true, busy: (action.busy)(), "Add candidate" }
                    }
                }
            }
        }
    }
}

#[component]
fn CandidateForm(person: Signal<CandidateInput>, errors: evalora_domain::ValidationErrors) -> Element {
    let mut person = person;
    let value = person();
    let error = |name: &str| errors.get(name).cloned();
    rsx! {
        div { class: "grid gap-4 sm:grid-cols-2",
            TextInput { label: "Name", required: true, error: error("name"), value: value.name, oninput: move |text| person.write().name = text }
            TextInput { label: "Email", kind: "email", error: error("email"), value: value.email, oninput: move |text| person.write().email = text }
            TextInput { label: "Phone", kind: "tel", error: error("phone"), value: value.phone, oninput: move |text| person.write().phone = text }
            TextInput { label: "Headline", placeholder: "Such as “Backend developer”", error: error("headline"), value: value.headline, oninput: move |text| person.write().headline = text }
        }
        TagInput { label: "Skills", error: error("skills"), tags: value.skills, onchange: move |skills| person.write().skills = skills }
        TextArea { label: "Work experience", error: error("work_experience"), value: value.work_experience, oninput: move |text| person.write().work_experience = text }
        TextArea { label: "Education", rows: 2, error: error("education"), value: value.education, oninput: move |text| person.write().education = text }
        TextArea { label: "Notes for your team", rows: 2, hint: "Candidates never see these, and the AI doesn't either.", error: error("notes"), value: value.notes, oninput: move |text| person.write().notes = text }
    }
}

#[component]
pub fn CandidatePage(id: ReadSignal<Uuid>) -> Element {
    let app = use_app();
    let candidate = use_fetch::<Candidate>(move || format!("/candidates/{id}"));
    let sessions = use_fetch::<Page<SessionSummary>>(move || {
        with_query(
            &format!("/orgs/{}/sessions", app.org()),
            &[("candidate_id", &id.to_string()), ("limit", "100")],
        )
    });
    candidate.view(move |value| rsx! {
        Person { key: "{value.id}", candidate: value, onchange: move |value| candidate.set(value), onreload: move |()| candidate.reload() }
        div { class: "mt-6",
            Card { title: "Sessions",
                {sessions.view(|list| rsx! {
                    if list.items.is_empty() {
                        p { class: "text-soft", "No interviews taken yet." }
                    } else {
                        SessionTable { sessions: list.items }
                    }
                })}
            }
        }
    })
}

#[component]
fn Person(candidate: Candidate, onchange: EventHandler<Candidate>, onreload: EventHandler<()>) -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let saving = use_action();
    let filing = use_action();
    let mut deleting = use_signal(|| false);
    let person = use_signal(|| candidate.content.clone());
    let id = candidate.id;
    let may_manage = app.can(Permission::ManageCandidates);
    rsx! {
        PageHeader { title: candidate.content.name.clone(), text: "Added {date(candidate.created_at)}",
            if candidate.has_resume {
                Button {
                    look: Look::Secondary,
                    icon: Icon::Download,
                    busy: (filing.busy)(),
                    onclick: move |_| filing.run(async move {
                        let (kind, bytes) = app.api.file(Method::GET, &format!("/candidates/{id}/resume"), Body::Empty).await?;
                        js::tell("save", ("resume.pdf", kind, BASE64_STANDARD.encode(bytes)));
                        Ok(())
                    }),
                    "Resume"
                }
            }
            if may_manage {
                FilePicker {
                    label: if candidate.has_resume { "Replace resume" } else { "Upload resume" },
                    accept: ".pdf,application/pdf",
                    busy: (filing.busy)(),
                    onfile: move |(name, bytes)| filing.run(async move {
                        onchange.call(app.api.call(Method::POST, &format!("/candidates/{id}/resume"), Body::File { name, bytes }).await?);
                        app.done("Resume uploaded.");
                        Ok(())
                    }),
                }
                Button { look: Look::Secondary, icon: Icon::Trash, label: "Delete candidate", onclick: move |_| deleting.set(true) }
            }
        }
        if filing.message().is_some() {
            div { class: "mb-4", Problem { message: filing.message() } }
        }
        div { class: "grid items-start gap-6 lg:grid-cols-[3fr_2fr]",
            Card { title: "Profile",
                form {
                    onsubmit: move |event| {
                        event.prevent_default();
                        let input = person.peek().clone();
                        if let Err(fields) = input.validate() {
                            return saving.reject(Failure::invalid(fields));
                        }
                        saving.run(async move {
                            onchange.call(app.api.put(&format!("/candidates/{id}"), &input).await?);
                            app.done("Profile saved.");
                            Ok(())
                        });
                    },
                    fieldset { class: "grid gap-4", disabled: !may_manage,
                        CandidateForm { person, errors: saving.errors() }
                        Problem { message: saving.message() }
                        if may_manage {
                            div { Button { submit: true, icon: Icon::Check, busy: (saving.busy)(), "Save profile" } }
                        }
                    }
                }
            }
            Card { title: "Invitations",
                if candidate.invitations.is_empty() {
                    p { class: "text-soft", "Not invited yet. Open an interview's Candidates tab to invite them." }
                }
                ul { class: "divide-y divide-line",
                    for invitation in candidate.invitations.clone() {
                        li { key: "{invitation.id}", class: "py-3",
                            InvitationRow { invitation, may_manage, by_interview: true, onchange: move |()| onreload.call(()) }
                        }
                    }
                }
            }
        }
        if deleting() {
            Confirm {
                title: "Delete this candidate?",
                text: "Their profile, resume and open invitations are deleted. Finished sessions stay.",
                action: "Delete candidate",
                busy: (saving.busy)(),
                onclose: move |()| deleting.set(false),
                onconfirm: move |()| saving.run(async move {
                    match app.api.delete(&format!("/candidates/{id}")).await {
                        Ok(()) => { app.done("Candidate deleted."); navigator.replace(Route::candidates()); }
                        Err(failure) => app.fail(&failure),
                    }
                    Ok(())
                }),
            }
        }
    }
}
