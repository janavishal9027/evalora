//! Practice history, and starting a new practice session.

use dioxus::prelude::*;
use evalora_domain::api::{
    InterviewSummary, Page, ParsedResume, PracticeDetail, PracticeSummary, StartPractice,
};
use evalora_domain::{Channel, Variants};
use reqwest::Method;
use uuid::Uuid;

use super::interviews::channel_icon;
use crate::api::{Body, Failure, with_query};
use crate::components::{
    Badge, Button, Card, Confirm, Dialog, Empty, FilePicker, Glyph, Icon, Look, PAGE, PageHeader, Pager,
    Problem, SearchBox, Shade, TextArea, TextInput, date_time, score_text,
};
use crate::route::Route;
use crate::state::{use_action, use_app, use_fetch};

#[component]
pub fn Practices() -> Element {
    let app = use_app();
    let mut starting = use_signal(|| false);
    let mut deleting = use_signal(|| None::<Uuid>);
    let action = use_action();
    let offset = use_signal(|| 0_i64);
    let page = use_fetch::<Page<PracticeSummary>>(move || {
        with_query("/practice-sessions", &[("limit", &PAGE.to_string()), ("offset", &offset().to_string())])
    });
    rsx! {
        PageHeader { title: "Practices", text: "Rehearse any interview with an AI coach. Only you see your practice.",
            Button { icon: Icon::Play, onclick: move |_| starting.set(true), "Start practice" }
        }
        {page.view(move |list| rsx! {
            if list.items.is_empty() {
                Empty { icon: Icon::Practice, title: "No practice yet", text: "Pick an interview, answer by voice or text, and get feedback after every answer.",
                    Button { icon: Icon::Play, onclick: move |_| starting.set(true), "Start practice" }
                }
            } else {
                Card {
                    ul { class: "divide-y divide-line",
                        for practice in list.items {
                            li { key: "{practice.id}", class: "flex items-center gap-2",
                                Link { to: Route::PracticeRoom { id: practice.id }, class: "-ml-2 flex min-w-0 flex-1 flex-wrap items-center gap-3 rounded-md px-2 py-3 transition-colors hover:bg-raised",
                                    Glyph { icon: channel_icon(practice.channel), class: "text-accent" }
                                    span { class: "min-w-40 flex-1",
                                        span { class: "block truncate font-medium", "{practice.interview_title}" }
                                        span { class: "text-xs text-soft", {date_time(practice.started_at)} " · {practice.answered} of {practice.questions} answered" }
                                    }
                                    Badge { shade: if practice.is_complete { Shade::Good } else { Shade::Accent }, if practice.is_complete { "Finished" } else { "In progress" } }
                                    span { class: "w-10 text-right font-display text-base font-semibold tabular-nums", title: "Average of your best scores", {score_text(practice.average_score)} }
                                }
                                Button { look: Look::Quiet, small: true, icon: Icon::Trash, label: "Delete practice", onclick: move |_| deleting.set(Some(practice.id)) }
                            }
                        }
                    }
                }
            }
            Pager { offset, total: list.total }
        })}
        if starting() {
            StartDialog { onclose: move |()| starting.set(false) }
        }
        if let Some(id) = deleting() {
            Confirm {
                title: "Delete this practice?",
                text: "Your answers and the feedback on them are deleted. Answers you saved to the answer bank stay.",
                action: "Delete practice",
                busy: (action.busy)(),
                onclose: move |()| deleting.set(None),
                onconfirm: move |()| action.run(async move {
                    match app.api.delete(&format!("/practice-sessions/{id}")).await {
                        Ok(()) => { deleting.set(None); page.reload(); }
                        Err(failure) => app.fail(&failure),
                    }
                    Ok(())
                }),
            }
        }
    }
}

#[component]
fn StartDialog(onclose: EventHandler<()>) -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let action = use_action();
    let reading = use_action();
    let mut search = use_signal(String::new);
    let mut form = use_signal(|| StartPractice {
        interview_id: Uuid::nil(),
        channel: Channel::Chat,
        company: String::new(),
        job_description: String::new(),
        resume_text: String::new(),
    });
    let interviews = use_fetch::<Page<InterviewSummary>>(move || {
        with_query(&format!("/orgs/{}/interviews", app.org()), &[("search", &search.read()), ("limit", "50")])
    });
    let value = form();
    rsx! {
        Dialog { title: "Start practice", wide: true, onclose,
            div { class: "grid gap-5",
                div {
                    p { class: "mb-2 font-medium", "Interview" }
                    SearchBox { placeholder: "Search interviews", onsearch: move |text| search.set(text) }
                    div { class: "mt-2 h-48 overflow-y-auto rounded-md border border-line p-1", role: "radiogroup", "aria-label": "Interview",
                        {interviews.view(move |list| rsx! {
                            if list.items.is_empty() {
                                p { class: "py-8 text-center text-soft", "Create an interview first, from a template for example." }
                            }
                            for interview in list.items {
                                button {
                                    key: "{interview.id}",
                                    r#type: "button",
                                    role: "radio",
                                    "aria-checked": form.read().interview_id == interview.id,
                                    disabled: interview.questions == 0,
                                    class: "flex w-full items-center justify-between gap-3 rounded-md px-3 py-2 text-left transition-colors hover:bg-raised disabled:opacity-50 aria-checked:bg-tint aria-checked:text-accent",
                                    onclick: move |_| form.write().interview_id = interview.id,
                                    span { class: "truncate", "{interview.title}" }
                                    span { class: "text-xs text-soft", "{interview.questions} questions" }
                                }
                            }
                        })}
                    }
                }
                div {
                    p { class: "mb-2 font-medium", "Answer by" }
                    div { class: "flex gap-2",
                        for channel in Channel::VARIANTS.iter().copied().filter(|channel| *channel != Channel::Video) {
                            Button {
                                key: "{channel}",
                                look: if value.channel == channel { Look::Primary } else { Look::Secondary },
                                icon: channel_icon(channel),
                                onclick: move |_| form.write().channel = channel,
                                if channel == Channel::Chat { "Text" } else { "Voice" }
                            }
                        }
                    }
                }
                details { class: "rounded-md border border-line p-4",
                    summary { class: "font-medium", "Add your background for better coaching" }
                    div { class: "mt-4 grid gap-4",
                        TextInput { label: "Company", error: action.field("company"), value: value.company, oninput: move |text| form.write().company = text }
                        TextArea { label: "Job description", rows: 4, error: action.field("job_description"), value: value.job_description, oninput: move |text| form.write().job_description = text }
                        TextArea { label: "Your resume", rows: 6, hint: "Suggested answers use only facts from here.", error: action.field("resume_text"), value: value.resume_text, oninput: move |text| form.write().resume_text = text }
                        FilePicker {
                            label: "Read from a PDF",
                            accept: ".pdf,application/pdf",
                            busy: (reading.busy)(),
                            onfile: move |(name, bytes)| reading.run(async move {
                                let path = format!("/orgs/{}/candidates/parse-resume", app.org());
                                let parsed: ParsedResume = app.api.call(Method::POST, &path, Body::File { name, bytes }).await?;
                                form.write().resume_text = parsed.text;
                                Ok(())
                            }),
                        }
                        Problem { message: reading.message() }
                    }
                }
                Problem { message: action.message() }
                div { class: "flex justify-end gap-2",
                    Button { look: Look::Secondary, onclick: move |_| onclose.call(()), "Cancel" }
                    Button {
                        icon: Icon::Play,
                        busy: (action.busy)(),
                        disabled: value.interview_id.is_nil(),
                        onclick: move |_| {
                            let input = form.peek().clone();
                            if let Err(fields) = input.validate() {
                                return action.reject(Failure::invalid(fields));
                            }
                            action.run(async move {
                                let practice: PracticeDetail = app.api.post("/practice-sessions", &input).await?;
                                navigator.push(Route::PracticeRoom { id: practice.summary.id });
                                Ok(())
                            });
                        },
                        "Start"
                    }
                }
            }
        }
    }
}
