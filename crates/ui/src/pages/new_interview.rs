//! Two ways to start an interview: a description for the AI, or the basics by hand.

use dioxus::prelude::*;
use evalora_domain::api::{Interview, InterviewInput, InterviewSettings};
use evalora_domain::rbac::Permission;
use evalora_domain::templates::TEMPLATES;
use evalora_domain::{FollowUpDepth, Tone};
use uuid::Uuid;

use super::builder::{
    AntiCheatingSwitch, ChannelSwitches, LanguageSelect, MinutesInput, explain, new_settings,
};
use super::generator::Generator;
use crate::api::{Failure, Outcome};
use crate::components::{
    Badge, Button, Card, Empty, Icon, PageHeader, Pick, Problem, Tabs, TextArea, TextInput, tab,
};
use crate::route::Route;
use crate::state::{App, use_action, use_app};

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

/// Saves a new draft and opens its questions.
async fn create(app: App, input: &InterviewInput) -> Outcome<()> {
    let interview: Interview = app.api.post(&format!("/orgs/{}/interviews", app.org()), input).await?;
    app.done("Interview created");
    navigator().push(Route::interview(interview.id, "content"));
    Ok(())
}

#[component]
pub fn NewInterview() -> Element {
    let app = use_app();
    let mut way = use_signal(|| "ai");
    let Some(project) = home_project(app) else {
        return rsx! {
            PageHeader { title: "Create Interview" }
            Empty { icon: Icon::Folder, title: "No project to add it to", text: "Interviews live in projects. Create one, or ask for a role that can add interviews to an existing project." }
        };
    };
    rsx! {
        div { class: "mx-auto max-w-3xl",
            PageHeader { title: "Create Interview", text: "Build manually or let AI generate an interview for you." }
            Tabs {
                wide: true,
                tabs: vec![tab("ai", "AI Generator", Icon::Sparkles), tab("manual", "Manual", Icon::Edit)],
                selected: way(),
                onselect: move |id| way.set(id),
            }
            // Both stay, so that a look at the other one loses nothing.
            div { hidden: way() != "ai", Generator { project } }
            div { hidden: way() != "manual",
                Manual { project }
                Templates { project }
            }
        }
    }
}

#[component]
fn Manual(project: Uuid) -> Element {
    let app = use_app();
    let action = use_action();
    let mut draft = use_signal(|| InterviewInput {
        settings: InterviewSettings { target_minutes: None, ..new_settings() },
        ..InterviewInput::blank(project)
    });
    let value = draft();
    let settings = value.settings.clone();
    rsx! {
        form {
            onsubmit: move |event| {
                event.prevent_default();
                let input = InterviewInput { project_id: project, ..draft.peek().clone() };
                if let Err(fields) = input.validate() {
                    return action.reject(Failure::invalid(fields));
                }
                action.run(async move { create(app, &input).await });
            },
            Card {
                h2 { class: "text-lg", "Create Manually" }
                p { class: "mt-1 text-soft", "Set up the basics, then add questions in the editor." }
                div { class: "mt-5 grid gap-5",
                    TextInput { label: "Title", required: true, placeholder: "e.g. Senior React Developer Interview", error: action.field("title"), value: value.title.clone(), oninput: move |text| draft.write().title = text }
                    TextArea { label: "Description", rows: 3, placeholder: "Brief description of this interview...", error: action.field("description"), value: value.description, oninput: move |text| draft.write().description = text }
                    TextArea { label: "Objective", rows: 3, placeholder: "What do you want to learn from this interview?", error: action.field("objective"), value: value.objective, oninput: move |text| draft.write().objective = text }
                    MinutesInput { label: "Duration (minutes)", placeholder: "e.g. 30", hint: "Optional. Recommended time limit for the interview.", value: settings.target_minutes, error: action.field("target_minutes"), onchange: move |minutes| draft.write().settings.target_minutes = minutes }
                    div { class: "grid gap-2",
                        div {
                            p { class: "font-medium", "Communication Channels" }
                            p { class: "mt-1 text-xs text-soft", "Choose how participants interact during the interview. At least one channel must be enabled." }
                        }
                        ChannelSwitches { settings: settings.clone(), onchange: move |settings| draft.write().settings = settings }
                    }
                    div { class: "grid gap-2",
                        p { class: "font-medium", "Anti-Cheating Mode" }
                        AntiCheatingSwitch { on: settings.anti_cheating_enabled, onchange: move |on| draft.write().settings.anti_cheating_enabled = on }
                    }
                    div { class: "grid gap-2",
                        p { class: "font-medium", "AI Configuration" }
                        div { class: "grid gap-4 rounded-lg border border-line p-3 sm:grid-cols-3",
                            Pick { label: "Tone", value: settings.ai_tone, onchange: move |tone: Tone| draft.write().settings.ai_tone = tone }
                            Pick { label: "Follow-up Depth", value: settings.follow_up_depth, onchange: move |depth: FollowUpDepth| draft.write().settings.follow_up_depth = depth }
                            LanguageSelect { value: value.language, onchange: move |language| draft.write().language = language }
                        }
                    }
                    Problem { message: explain(action) }
                    div {
                        Button { submit: true, busy: (action.busy)(), disabled: value.title.trim().is_empty(), "Create Interview" }
                    }
                }
            }
        }
    }
}

/// Complete interviews to start from.
#[component]
pub fn Templates(project: Uuid) -> Element {
    let app = use_app();
    let action = use_action();
    rsx! {
        section { class: "mt-8",
            h2 { class: "text-base", "Start from a template" }
            p { class: "mt-1 mb-4 text-soft", "Complete interviews with questions and criteria. Change them as you like." }
            Problem { message: action.message() }
            ul { class: "grid gap-3 sm:grid-cols-2",
                for template in TEMPLATES {
                    li { key: "{template.id}",
                        button {
                            r#type: "button",
                            class: "flex h-full w-full flex-col items-start rounded-lg border border-line bg-surface p-4 text-left transition-colors hover:border-accent/50 disabled:opacity-60",
                            disabled: (action.busy)(),
                            onclick: move |_| {
                                let interview = template.to_interview(project);
                                let settings = InterviewSettings {
                                    ai_tone: interview.settings.ai_tone,
                                    follow_up_depth: interview.settings.follow_up_depth,
                                    target_minutes: interview.settings.target_minutes,
                                    ..new_settings()
                                };
                                let input = InterviewInput { settings, ..interview };
                                action.run(async move { create(app, &input).await });
                            },
                            span { class: "font-medium", "{template.title}" }
                            span { class: "mt-1 mb-3 text-soft", "{template.description}" }
                            span { class: "mt-auto", Badge { "{template.kind.label()}" } }
                        }
                    }
                }
            }
        }
    }
}
