//! Projects group interviews and decide who can see them.

use dioxus::prelude::*;
use evalora_domain::Visibility;
use evalora_domain::api::{Project, ProjectInput};
use evalora_domain::rbac::Permission;

use crate::components::{
    Badge, Button, Dialog, Empty, Glyph, Icon, Look, Menu, MenuItem, PageHeader, Pick, Problem, Shade,
    Switch, TextArea, TextInput, count, date,
};
use crate::route::Route;
use crate::state::{use_action, use_app};

#[component]
pub fn Projects() -> Element {
    let app = use_app();
    let mut creating = use_signal(|| false);
    let mut archived = use_signal(|| false);
    let may_create = app.can(Permission::ManageProjects);
    let all = app.projects.read();
    let hidden = all.iter().filter(|project| project.is_archived).count();
    let shown: Vec<_> = all.iter().filter(|project| archived() || !project.is_archived).cloned().collect();
    rsx! {
        PageHeader { title: "Projects", text: "Group interviews by team, role or client, and choose who can see them",
            if may_create {
                Button { icon: Icon::Plus, onclick: move |_| creating.set(true), "New project" }
            }
        }
        if hidden > 0 {
            div { class: "mb-4 max-w-xs", Switch { label: "Show archived", on: archived(), onchange: move |on| archived.set(on) } }
        }
        if shown.is_empty() {
            Empty { icon: Icon::Folder, title: "No projects yet", text: "Interviews work without a project. Create one to keep related interviews together." }
        }
        ul { class: "grid gap-4 md:grid-cols-2 xl:grid-cols-3",
            for project in shown {
                li { key: "{project.id}", ProjectCard { project } }
            }
        }
        if creating() {
            Dialog { title: "New project", onclose: move |()| creating.set(false),
                ProjectForm { onsave: move |()| creating.set(false) }
            }
        }
    }
}

#[component]
fn ProjectCard(project: Project) -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let id = project.id;
    let open = move |route: Route| {
        app.select_project(Some(id));
        navigator.push(route);
    };
    let archive = {
        let project = project.clone();
        move |()| {
            let input = ProjectInput {
                name: project.name.clone(),
                description: project.description.clone(),
                visibility: project.visibility,
                is_archived: !project.is_archived,
            };
            spawn(async move {
                let result = async {
                    app.api.put::<Project>(&format!("/projects/{id}"), &input).await?;
                    app.load_projects().await
                };
                match result.await {
                    Ok(()) => {
                        app.done(if input.is_archived { "Project archived." } else { "Project restored." })
                    }
                    Err(failure) => app.fail(&failure),
                }
            });
        }
    };
    rsx! {
        article { class: "flex h-full flex-col rounded-lg border border-line bg-surface p-5",
            div { class: "flex items-start gap-3",
                span { class: "grid size-10 shrink-0 place-items-center rounded-lg bg-tint text-accent", Glyph { icon: Icon::Folder, size: 20 } }
                div { class: "min-w-0 flex-1",
                    h2 { class: "text-base [overflow-wrap:anywhere]", "{project.name}" }
                    p { class: "text-xs text-soft", "Created {date(project.created_at)}" }
                }
                if project.role.can(Permission::ManageProjects) {
                    Menu { label: "Actions for {project.name}", class: "p-1.5", trigger: rsx! { Glyph { icon: Icon::More } },
                        MenuItem { icon: Icon::Settings, onclick: move |()| open(Route::settings("project")), "Settings" }
                        MenuItem { icon: Icon::Archive, onclick: archive, if project.is_archived { "Restore" } else { "Archive" } }
                    }
                }
            }
            if !project.description.is_empty() {
                p { class: "mt-3 line-clamp-3 text-soft", "{project.description}" }
            }
            div { class: "mt-4 mb-4 flex flex-wrap gap-2",
                Badge { icon: Icon::Interviews, {count(project.interviews, "interview")} }
                if project.visibility == Visibility::Restricted {
                    Badge { icon: Icon::Lock, "Restricted" }
                }
                if project.is_archived {
                    Badge { shade: Shade::Warn, "Archived" }
                }
                Badge { "You: {project.role.label()}" }
            }
            Button { look: Look::Secondary, class: "mt-auto w-full", onclick: move |_| open(Route::Interviews {}), "Open interviews" }
        }
    }
}

/// Creates a project, or edits one when it is given.
#[component]
pub fn ProjectForm(#[props(default)] project: Option<Project>, onsave: EventHandler<()>) -> Element {
    let app = use_app();
    let action = use_action();
    let id = project.as_ref().map(|project| project.id);
    let mut form = use_signal(|| match &project {
        Some(project) => ProjectInput {
            name: project.name.clone(),
            description: project.description.clone(),
            visibility: project.visibility,
            is_archived: project.is_archived,
        },
        None => ProjectInput {
            name: String::new(),
            description: String::new(),
            visibility: Visibility::Organization,
            is_archived: false,
        },
    });
    let value = form();
    rsx! {
        form {
            class: "grid gap-4",
            onsubmit: move |event| {
                event.prevent_default();
                action.run(async move {
                    let input = form.peek().clone();
                    let saved: Project = match id {
                        Some(id) => app.api.put(&format!("/projects/{id}"), &input).await?,
                        None => app.api.post(&format!("/orgs/{}/projects", app.org()), &input).await?,
                    };
                    app.load_projects().await?;
                    app.done(format!("{} saved.", saved.name));
                    onsave.call(());
                    Ok(())
                });
            },
            TextInput { label: "Name", required: true, placeholder: "Backend hiring", error: action.field("name"), value: value.name, oninput: move |text| form.write().name = text }
            TextArea { label: "Description", rows: 3, error: action.field("description"), value: value.description, oninput: move |text| form.write().description = text }
            Pick { label: "Who can see it", hint: "Owners and administrators always can.", value: value.visibility, onchange: move |choice| form.write().visibility = choice }
            Problem { message: action.message() }
            div { class: "flex justify-end", Button { submit: true, icon: Icon::Check, busy: (action.busy)(), if id.is_some() { "Save changes" } else { "Create project" } } }
        }
    }
}
