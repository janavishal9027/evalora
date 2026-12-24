//! Three ways to start an interview: a description for the AI, a template or a blank page.

use dioxus::prelude::*;
use evalora_domain::InterviewKind;
use evalora_domain::api::{GenerateRequest, Interview, InterviewInput};
use evalora_domain::rbac::Permission;
use evalora_domain::templates::TEMPLATES;
use uuid::Uuid;

use super::builder::{InterviewForm, LanguageSelect, MinutesInput, QuestionList, tidy};
use crate::api::Failure;
use crate::components::{
    Badge, Button, Card, Empty, Icon, Look, Notice, PageHeader, Problem, Select, Tabs, TextArea, count, tab,
};
use crate::route::Route;
use crate::state::{App, use_action, use_app};

/// Openings that show how much detail helps.
const BRIEFS: &[(&str, &str)] = &[
    (
        "Backend developer",
        "Create a technical interview for a Java backend developer with three years of experience. Include Spring Boot, PostgreSQL, microservices, Kafka, REST APIs and system design.",
    ),
    (
        "Frontend developer",
        "Interview a frontend developer with 2 to 4 years of experience. Cover state management, accessibility and performance, with one short coding question.",
    ),
    (
        "Behavioral",
        "A behavioral interview for a team lead. Focus on conflict, delegation, feedback and a project that went wrong.",
    ),
    (
        "HR screening",
        "A friendly first screening for a customer support role: motivation, availability, communication and one difficult-customer scenario.",
    ),
    (
        "User research",
        "A research interview with people who recently switched budgeting apps. Explore why they left, what they tried and what surprised them.",
    ),
];

/// The project a new interview goes into: the selected one, or the first that allows it.
fn home_project(app: App) -> Option<Uuid> {
    let projects = app.projects.read();
    let mut open = projects.iter().filter(|p| !p.is_archived && p.role.can(Permission::ManageInterviews));
    let selected = *app.project.read();
    let first = open.next()?.id;
    Some(
        selected
            .filter(|id| projects.iter().any(|p| p.id == *id && p.role.can(Permission::ManageInterviews)))
            .unwrap_or(first),
    )
}

#[component]
pub fn NewInterview() -> Element {
    let app = use_app();
    let mut way = use_signal(|| "ai");
    // Set once there is something to review.
    let mut draft = use_signal(|| None::<InterviewInput>);
    let Some(project) = home_project(app) else {
        return rsx! {
            PageHeader { title: "New Interview" }
            Empty { icon: Icon::Folder, title: "No project to add it to", text: "Interviews live in projects. Create one, or ask for a role that can add interviews to an existing project." }
        };
    };
    if let Some(value) = draft() {
        return rsx! {
            Review { value, onback: move |()| draft.set(None) }
        };
    }
    rsx! {
        PageHeader { title: "New Interview", text: "Describe what you need, pick a template, or build it yourself." }
        Tabs {
            tabs: vec![tab("ai", "AI generator", Icon::Sparkles), tab("templates", "Templates", Icon::Document), tab("blank", "Blank", Icon::Edit)],
            selected: way(),
            onselect: move |id| {
                if id == "blank" {
                    draft.set(Some(InterviewInput::blank(project)));
                } else {
                    way.set(id);
                }
            },
        }
        if way() == "ai" {
            Generator { project, ondraft: move |value| draft.set(Some(value)) }
        } else {
            ul { class: "grid gap-4 sm:grid-cols-2 lg:grid-cols-3",
                for template in TEMPLATES {
                    li { key: "{template.id}",
                        button {
                            r#type: "button",
                            class: "flex h-full w-full flex-col items-start rounded-lg border border-line bg-surface p-5 text-left transition-colors hover:border-accent",
                            onclick: move |_| draft.set(Some(template.to_interview(project))),
                            span { class: "font-display text-base font-semibold", "{template.title}" }
                            span { class: "mt-1 mb-4 text-soft", "{template.description}" }
                            span { class: "mt-auto", Badge { "{template.kind.label()}" } }
                        }
                    }
                }
            }
        }
    }
}

#[component]
fn Generator(project: Uuid, ondraft: EventHandler<InterviewInput>) -> Element {
    let app = use_app();
    let action = use_action();
    let mut form = use_signal(|| GenerateRequest {
        project_id: project,
        brief: String::new(),
        kind: None,
        job_description: String::new(),
        resume_text: String::new(),
        settings: None,
        target_minutes: Some(30),
        language: "en".into(),
        revise: None,
    });
    let mut kinds = vec![(String::new(), "Let AI decide".to_owned())];
    kinds.extend(InterviewKind::ALL.iter().map(|kind| (kind.to_string(), kind.label().to_owned())));
    let value = form();
    rsx! {
        form {
            class: "mx-auto max-w-2xl",
            onsubmit: move |event| {
                event.prevent_default();
                let request = GenerateRequest { project_id: project, ..form.peek().clone() };
                if let Err(fields) = request.validate() {
                    return action.reject(Failure::invalid(fields));
                }
                action.run(async move {
                    let org = app.org();
                    ondraft.call(app.api.post(&format!("/orgs/{org}/interviews/generate"), &request).await?);
                    Ok(())
                });
            },
            Card { title: "Describe the interview", text: "The AI drafts questions, criteria and rubrics. You review everything before it is saved.",
                div { class: "grid gap-4",
                    TextArea { name: "Description", rows: 5, placeholder: "Who are you interviewing, and what do you want to find out?", error: action.field("brief"), value: value.brief, oninput: move |text| form.write().brief = text }
                    div { class: "flex flex-wrap gap-1.5",
                        for (name , brief) in BRIEFS.iter().copied() {
                            button {
                                key: "{name}",
                                r#type: "button",
                                class: "rounded-full border border-line px-3 py-1 text-xs transition-colors hover:border-accent hover:text-accent",
                                onclick: move |_| form.write().brief = brief.to_owned(),
                                "{name}"
                            }
                        }
                    }
                    div { class: "grid gap-4 sm:grid-cols-3",
                        Select { label: "Interview type", value: value.kind.map(|kind| kind.to_string()).unwrap_or_default(), options: kinds, onchange: move |text: String| form.write().kind = text.parse().ok() }
                        LanguageSelect { value: value.language, onchange: move |language| form.write().language = language }
                        MinutesInput { value: value.target_minutes, error: action.field("target_minutes"), onchange: move |minutes| form.write().target_minutes = minutes }
                    }
                    TextArea { label: "Job description (optional)", rows: 4, error: action.field("job_description"), value: value.job_description, oninput: move |text| form.write().job_description = text }
                    Problem { message: action.message() }
                    if app.can(Permission::ManageOrganization) && action.message().is_some_and(|message| message.contains("provider")) {
                        Link { to: Route::settings("ai"), class: "text-accent underline underline-offset-4", "Open AI provider settings" }
                    }
                    Button { submit: true, icon: Icon::Sparkles, busy: (action.busy)(), if (action.busy)() { "Writing the interview…" } else { "Generate interview" } }
                }
            }
        }
    }
}

/// A draft that exists only here until it is created.
#[component]
fn Review(value: InterviewInput, onback: EventHandler<()>) -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let mut draft = use_signal(|| value);
    let saving = use_action();
    let revising = use_action();
    let mut wish = use_signal(String::new);
    let mut part = use_signal(|| "content");
    let errors = saving.errors();
    let title = draft.read().title.clone();
    let questions = draft.read().questions.len() as i64;
    rsx! {
        PageHeader { title: if title.is_empty() { "New Interview".to_owned() } else { title }, text: "Not saved yet. Review it, change anything, then create it.",
            Button { look: Look::Secondary, icon: Icon::Back, onclick: move |_| onback.call(()), "Start over" }
            Button {
                icon: Icon::Check,
                busy: (saving.busy)(),
                onclick: move |_| {
                    let input = tidy(draft.peek().clone());
                    if let Err(fields) = input.validate() {
                        return saving.reject(Failure::invalid(fields));
                    }
                    saving.run(async move {
                        let interview: Interview = app.api.post(&format!("/orgs/{}/interviews", app.org()), &input).await?;
                        app.done("Interview created as a draft. Publish it when it's ready.");
                        navigator.replace(Route::interview(interview.id, ""));
                        Ok(())
                    });
                },
                "Create interview"
            }
        }
        if let Some(message) = saving.message() {
            div { class: "mb-5",
                Problem { message: format!("{message} {}", errors.iter().next().map(|(field, text)| format!("{}: {text}", describe_field(field))).unwrap_or_default()) }
            }
        }
        form {
            class: "mb-6 flex flex-wrap items-end gap-2 rounded-lg border border-line bg-surface p-4",
            onsubmit: move |event| {
                event.prevent_default();
                if wish.peek().trim().is_empty() {
                    return;
                }
                revising.run(async move {
                    let current = draft.peek().clone();
                    let request = GenerateRequest {
                        project_id: current.project_id,
                        brief: wish.peek().clone(),
                        kind: Some(current.kind),
                        job_description: current.job_description.clone(),
                        resume_text: String::new(),
                        settings: Some(current.settings.clone()),
                        target_minutes: current.settings.target_minutes,
                        language: current.language.clone(),
                        revise: Some(Box::new(current)),
                    };
                    let revised = app.api.post(&format!("/orgs/{}/interviews/generate", app.org()), &request).await?;
                    draft.set(revised);
                    wish.set(String::new());
                    app.done("Draft revised.");
                    Ok(())
                });
            },
            div { class: "min-w-60 flex-1",
                TextArea { label: "Ask AI for changes", rows: 1, placeholder: "Such as “add a coding question about SQL joins”", value: wish(), oninput: move |text| wish.set(text) }
            }
            Button { submit: true, look: Look::Secondary, icon: Icon::Sparkles, busy: (revising.busy)(), "Revise" }
            if revising.message().is_some() {
                div { class: "w-full", Problem { message: revising.message() } }
            }
        }
        Tabs {
            tabs: vec![tab("content", "Questions", Icon::List), tab("settings", "Settings", Icon::Settings)],
            selected: part(),
            onselect: move |id| part.set(id),
        }
        if part() == "content" {
            if questions > 0 {
                p { class: "mb-3 text-soft", {count(questions, "question")} ". Open one to edit it." }
            }
            QuestionList { draft, errors }
        } else {
            InterviewForm { draft, errors }
        }
        if questions == 0 {
            div { class: "mt-4", Notice { "An interview needs at least one question before you can publish it." } }
        }
    }
}

/// Turns `questions[2].text` into words.
pub fn describe_field(field: &str) -> String {
    let words = field.replace(['_', '.'], " ");
    let numbered = words.split_once('[').and_then(|(list, rest)| {
        let (index, name) = rest.split_once(']')?;
        let position = index.parse::<usize>().ok()? + 1;
        Some(format!("{} {position}{name}", list.trim_end_matches('s')))
    });
    let text = numbered.unwrap_or(words);
    let mut letters = text.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::describe_field;

    #[test]
    fn fields_read_like_words() {
        assert_eq!(describe_field("questions[2].text"), "Question 3 text");
        assert_eq!(describe_field("target_minutes"), "Target minutes");
    }
}
