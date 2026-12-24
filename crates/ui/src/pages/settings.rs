//! Settings of the selected project and of the organization.

use dioxus::prelude::*;
use evalora_domain::api::{
    AiProvider, AiProviderInput, ApiKey, AuditEntry, CreateApiKey, CreatedApiKey, InviteMember, Me, Member,
    NameRequest, Page, Project, ProviderTest, RoleRequest, TeamInvitation,
};
use evalora_domain::rbac::Permission;
use evalora_domain::{ProviderKind, Role, Visibility};
use reqwest::Method;
use uuid::Uuid;

use super::projects::ProjectForm;
use crate::api::{Body, with_query};
use crate::components::{
    Avatar, Badge, Button, Card, Confirm, Dialog, Empty, Fresh, Glyph, Icon, LinkButton, Look, Notice, PAGE,
    PageHeader, Pager, Problem, Select, Shade, Switch, Tabs, TextInput, count, date, date_time, tab as tab_,
};
use crate::route::Route;
use crate::state::{Fetch, use_action, use_app, use_fetch};

#[component]
pub fn Settings(tab: String) -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let manager = app.can(Permission::ManageOrganization);
    let mut tabs =
        vec![tab_("project", "Project", Icon::Folder), tab_("organization", "Organization", Icon::Users)];
    if manager {
        tabs.push(tab_("ai", "AI providers", Icon::Sparkles));
        tabs.push(tab_("keys", "API keys", Icon::Key));
        tabs.push(tab_("audit", "Audit log", Icon::Shield));
    }
    let selected = tabs.iter().map(|tab| tab.id).find(|id| *id == tab).unwrap_or("project");
    rsx! {
        PageHeader { title: "Project settings", text: "Projects, your team, and the services Evalora connects to" }
        Tabs { tabs, selected, onselect: move |id| { navigator.push(Route::settings(id)); } }
        match selected {
            "organization" => rsx! { Fresh { on: "{app.org()}", Organization {} } },
            "ai" => rsx! { Providers {} },
            "keys" => rsx! { ApiKeys {} },
            "audit" => rsx! { AuditLog {} },
            _ => rsx! { ProjectSettings {} },
        }
    }
}

fn role_options(may_assign: impl Fn(Role) -> bool) -> Vec<(String, String)> {
    Role::ALL
        .iter()
        .filter(|role| may_assign(**role))
        .map(|role| (role.to_string(), role.label().to_owned()))
        .collect()
}

const fn role_text(role: Role) -> &'static str {
    match role {
        Role::Owner => "Everything, including deleting the organization",
        Role::Administrator => "Members, projects, providers and API keys",
        Role::Interviewer => "Creates interviews, invites candidates and reviews",
        Role::Reviewer => "Reads candidates and reports, and records decisions",
        Role::Member => "Sees interviews and practises",
    }
}

#[component]
fn ProjectSettings() -> Element {
    let app = use_app();
    let selected = *app.project.read();
    let projects = app.projects.read();
    let Some(project) = projects.iter().find(|project| Some(project.id) == selected).cloned() else {
        return rsx! {
            Empty { icon: Icon::Folder, title: "Choose a project", text: "Settings apply to one project at a time.",
                for project in projects.iter().filter(|project| !project.is_archived).take(8).cloned() {
                    Button { key: "{project.id}", look: Look::Secondary, icon: Icon::Folder, onclick: move |_| app.select_project(Some(project.id)), "{project.name}" }
                }
                LinkButton { to: Route::Projects {}, "All projects" }
            }
        };
    };
    let manage = project.role.can(Permission::ManageProjects);
    rsx! {
        Fresh { on: "{project.id}",
            div { class: "grid max-w-3xl gap-6",
                Card { title: "{project.name}", text: "{count(project.interviews, \"interview\")}, created {date(project.created_at)}",
                    if manage {
                        ProjectForm { project: project.clone(), onsave: |()| {} }
                    } else {
                        p { class: "text-soft", if project.description.is_empty() { "No description." } else { "{project.description}" } }
                        p { class: "mt-3 text-soft", "Your role here is {project.role.label()}. Administrators can change this project." }
                    }
                }
                ProjectMembers { project: project.clone(), manage }
                if manage {
                    DeleteProject { project }
                }
            }
        }
    }
}

#[component]
fn ProjectMembers(project: Project, manage: bool) -> Element {
    let app = use_app();
    let id = project.id;
    let action = use_action();
    let people = use_fetch::<Vec<Member>>(move || format!("/projects/{id}/members"));
    let team = use_fetch::<Vec<Member>>(move || format!("/orgs/{}/members", app.org()));
    let mut person = use_signal(String::new);
    let mut role = use_signal(|| Role::Interviewer);
    let added = people.value().unwrap_or_default();
    let mut options = vec![(String::new(), "Choose a person".to_owned())];
    options.extend(
        team.value()
            .unwrap_or_default()
            .into_iter()
            .filter(|member| !added.iter().any(|other| other.user_id == member.user_id))
            .map(|member| (member.user_id.to_string(), format!("{} ({})", member.name, member.role.label()))),
    );
    let set = move |user: String, role: Role| {
        action.run(async move {
            app.api.put::<()>(&format!("/projects/{id}/members/{user}"), &RoleRequest { role }).await?;
            people.reload();
            Ok(())
        });
    };
    let text = match project.visibility {
        Visibility::Restricted => "Only these people, owners and administrators can see this project.",
        Visibility::Organization => {
            "Everyone in the organization can see this project. Add someone here to give them a different role in it."
        }
    };
    rsx! {
        Card { title: "People", text,
            {people.view(move |list| rsx! {
                if list.is_empty() {
                    p { class: "text-soft", "Nobody has a role of their own in this project." }
                }
                ul { class: "divide-y divide-line",
                    for member in list {
                        PersonRow { key: "{member.user_id}", member: member.clone(),
                            if manage {
                                div { class: "w-40",
                                    Select { name: "Role of {member.name}", value: member.role.to_string(), options: role_options(|role| role != Role::Owner),
                                        onchange: move |choice: String| if let Ok(role) = choice.parse() { set(member.user_id.to_string(), role) },
                                    }
                                }
                                Button {
                                    look: Look::Quiet, small: true, icon: Icon::Close, label: "Remove {member.name}",
                                    onclick: move |_| action.run(async move {
                                        app.api.delete(&format!("/projects/{id}/members/{}", member.user_id)).await?;
                                        people.reload();
                                        Ok(())
                                    }),
                                }
                            } else {
                                Badge { "{member.role.label()}" }
                            }
                        }
                    }
                }
            })}
            if manage {
                form {
                    class: "mt-4 flex flex-wrap items-end gap-2 border-t border-line pt-4",
                    onsubmit: move |event| {
                        event.prevent_default();
                        let user = person.take();
                        if !user.is_empty() {
                            set(user, role());
                        }
                    },
                    div { class: "min-w-52 flex-1", Select { label: "Add a person", value: person(), options, onchange: move |id| person.set(id) } }
                    div { class: "w-40",
                        Select { label: "Role", value: role().to_string(), options: role_options(|role| role != Role::Owner),
                            onchange: move |choice: String| if let Ok(choice) = choice.parse() { role.set(choice) },
                        }
                    }
                    Button { submit: true, look: Look::Secondary, icon: Icon::Plus, busy: (action.busy)(), disabled: person.read().is_empty(), "Add" }
                }
            }
            div { class: "mt-3 empty:hidden", Problem { message: action.message() } }
        }
    }
}

#[component]
fn PersonRow(member: Member, children: Element) -> Element {
    rsx! {
        li { class: "flex flex-wrap items-center gap-3 py-3",
            Avatar { name: member.name.clone() }
            div { class: "min-w-40 flex-1",
                p { class: "font-medium", "{member.name}" }
                p { class: "truncate text-xs text-soft", "{member.email}" }
            }
            {children}
        }
    }
}

#[component]
fn DeleteProject(project: Project) -> Element {
    let app = use_app();
    let action = use_action();
    let mut asking = use_signal(|| false);
    let id = project.id;
    rsx! {
        Card { title: "Delete project", text: "Only an empty project can be deleted. Move or delete its interviews first, or archive the project instead.",
            div { class: "grid gap-3",
                Problem { message: action.message() }
                div { Button { look: Look::Danger, icon: Icon::Trash, disabled: project.interviews > 0, onclick: move |_| asking.set(true), "Delete project" } }
            }
            if asking() {
                Confirm {
                    title: "Delete {project.name}?",
                    text: "This can't be undone.",
                    action: "Delete project",
                    busy: (action.busy)(),
                    onclose: move |()| asking.set(false),
                    onconfirm: move |()| action.run(async move {
                        asking.set(false);
                        app.api.delete(&format!("/projects/{id}")).await?;
                        app.select_project(None);
                        app.load_projects().await
                    }),
                }
            }
        }
    }
}

#[component]
fn Organization() -> Element {
    let mut app = use_app();
    let action = use_action();
    let membership = app.membership();
    let mut name = use_signal(|| membership.as_ref().map(|m| m.name.clone()).unwrap_or_default());
    let mut creating = use_signal(|| false);
    let Some(membership) = membership else { return rsx! {} };
    let org = membership.id;
    rsx! {
        div { class: "grid max-w-3xl gap-6",
            Card { title: "Organization", text: "Your role: {membership.role.label()}. {role_text(membership.role)}.", actions: rsx! { Button { look: Look::Secondary, small: true, icon: Icon::Plus, onclick: move |_| creating.set(true), "New organization" } },
                if app.can(Permission::ManageOrganization) {
                    form {
                        class: "grid gap-3",
                        onsubmit: move |event| {
                            event.prevent_default();
                            action.run(async move {
                                app.api.put::<()>(&format!("/orgs/{org}"), &NameRequest { name: name.peek().clone() }).await?;
                                app.done("Name saved.");
                                app.load_me().await
                            });
                        },
                        div { class: "flex flex-wrap items-end gap-2",
                            div { class: "min-w-52 flex-1", TextInput { label: "Name", hint: "Candidates see this name.", error: action.field("name"), value: name(), oninput: move |text| name.set(text) } }
                        }
                        Problem { message: action.message() }
                        div { Button { submit: true, look: Look::Secondary, icon: Icon::Check, busy: (action.busy)(), "Save name" } }
                    }
                }
            }
            Members {}
            if app.can(Permission::ManageMembers) {
                Invitations {}
            }
            LeaveOrganization {}
        }
        if creating() {
            NewOrganization { onclose: move |()| creating.set(false), oncreate: move |me: Me| {
                // The newest organization is the one that was not there before.
                let known: Vec<Uuid> = app.me().map(|me| me.organizations.iter().map(|o| o.id).collect()).unwrap_or_default();
                let new = me.organizations.iter().map(|o| o.id).find(|id| !known.contains(id));
                app.auth.set(crate::state::Auth::SignedIn(me));
                if let Some(id) = new { app.select_org(id); }
                creating.set(false);
            } }
        }
    }
}

#[component]
fn NewOrganization(onclose: EventHandler<()>, oncreate: EventHandler<Me>) -> Element {
    let app = use_app();
    let action = use_action();
    let mut name = use_signal(String::new);
    rsx! {
        Dialog { title: "New organization", onclose,
            form {
                class: "grid gap-4",
                onsubmit: move |event| {
                    event.prevent_default();
                    action.run(async move {
                        oncreate.call(app.api.post("/orgs", &NameRequest { name: name.peek().clone() }).await?);
                        Ok(())
                    });
                },
                TextInput { label: "Name", hint: "It has its own members, interviews, candidates and AI providers.", required: true, error: action.field("name"), value: name(), oninput: move |text| name.set(text) }
                Problem { message: action.message() }
                div { class: "flex justify-end", Button { submit: true, icon: Icon::Check, busy: (action.busy)(), "Create" } }
            }
        }
    }
}

#[component]
fn Members() -> Element {
    let app = use_app();
    let action = use_action();
    let members = use_fetch::<Vec<Member>>(move || format!("/orgs/{}/members", app.org()));
    let mut removing = use_signal(|| None::<Member>);
    let own = app.role();
    let me = app.me().map(|me| me.id);
    let manage = app.can(Permission::ManageMembers);
    rsx! {
        Card { title: "Members",
            {members.view(move |list| rsx! {
                ul { class: "divide-y divide-line",
                    for member in list {
                        PersonRow { key: "{member.user_id}", member: member.clone(),
                            if manage && own.may_assign(member.role) && Some(member.user_id) != me {
                                div { class: "w-40",
                                    Select { name: "Role of {member.name}", value: member.role.to_string(), options: role_options(|role| own.may_assign(role)),
                                        onchange: move |choice: String| {
                                            let Ok(role) = choice.parse() else { return };
                                            action.run(async move {
                                                let changed = app.api.put::<()>(&format!("/orgs/{}/members/{}", app.org(), member.user_id), &RoleRequest { role }).await;
                                                members.reload();
                                                changed
                                            });
                                        },
                                    }
                                }
                                Button { look: Look::Quiet, small: true, icon: Icon::Close, label: "Remove {member.name}", onclick: { let member = member.clone(); move |_| removing.set(Some(member.clone())) } }
                            } else {
                                Badge { "{member.role.label()}" }
                            }
                        }
                    }
                }
            })}
            div { class: "mt-3 empty:hidden", Problem { message: action.message() } }
            details { class: "mt-3 border-t border-line pt-3 text-soft",
                summary { "What each role can do" }
                ul { class: "mt-2 grid gap-1",
                    for role in Role::ALL {
                        li { key: "{role}", strong { class: "text-ink", "{role.label()}: " } "{role_text(*role)}" }
                    }
                }
            }
            if let Some(member) = removing() {
                Confirm {
                    title: "Remove {member.name}?",
                    text: "They lose access right away. Interviews they created stay.",
                    action: "Remove",
                    busy: (action.busy)(),
                    onclose: move |()| removing.set(None),
                    onconfirm: move |()| action.run(async move {
                        removing.set(None);
                        app.api.delete(&format!("/orgs/{}/members/{}", app.org(), member.user_id)).await?;
                        members.reload();
                        Ok(())
                    }),
                }
            }
        }
    }
}

#[component]
fn Invitations() -> Element {
    let app = use_app();
    let action = use_action();
    let pending = use_fetch::<Vec<TeamInvitation>>(move || format!("/orgs/{}/invitations", app.org()));
    let mut email = use_signal(String::new);
    let mut role = use_signal(|| Role::Interviewer);
    let mut made = use_signal(|| None::<TeamInvitation>);
    let own = app.role();
    rsx! {
        Card { title: "Invite people",
            form {
                class: "flex flex-wrap items-start gap-2",
                onsubmit: move |event| {
                    event.prevent_default();
                    action.run(async move {
                        let input = InviteMember { email: email.peek().clone(), role: *role.peek() };
                        made.set(Some(app.api.post(&format!("/orgs/{}/invitations", app.org()), &input).await?));
                        email.set(String::new());
                        pending.reload();
                        Ok(())
                    });
                },
                div { class: "min-w-52 flex-1", TextInput { name: "Email address", kind: "email", placeholder: "name@company.com", required: true, error: action.field("email"), value: email(), oninput: move |text| email.set(text) } }
                div { class: "w-40",
                    Select { name: "Role", value: role().to_string(), error: action.field("role"), options: role_options(|role| role != Role::Owner && own.may_assign(role)),
                        onchange: move |choice: String| if let Ok(choice) = choice.parse() { role.set(choice) },
                    }
                }
                Button { submit: true, icon: Icon::Mail, busy: (action.busy)(), "Invite" }
            }
            div { class: "mt-3 empty:hidden", Problem { message: action.message() } }
            if let Some(invitation) = made() {
                div { class: "mt-4",
                    Notice { shade: Shade::Good,
                        p { "Invitation for {invitation.email} is on its way. You can also send the link yourself. It is shown only now, and works until {date(invitation.expires_at)}." }
                        if let Some(link) = invitation.link {
                            Secret { value: link, what: "Link" }
                        }
                    }
                }
            }
            {pending.view(move |list| rsx! {
                ul { class: "mt-4 divide-y divide-line empty:hidden",
                    for invitation in list {
                        li { key: "{invitation.id}", class: "flex flex-wrap items-center gap-3 py-2.5",
                            Glyph { icon: Icon::Mail, class: "text-soft" }
                            span { class: "min-w-40 flex-1", "{invitation.email}" }
                            Badge { "{invitation.role.label()}" }
                            span { class: "text-xs text-soft", "Until {date(invitation.expires_at)}" }
                            Button {
                                look: Look::Quiet, small: true,
                                onclick: move |_| action.run(async move {
                                    app.api.delete(&format!("/orgs/{}/invitations/{}", app.org(), invitation.id)).await?;
                                    pending.reload();
                                    Ok(())
                                }),
                                "Withdraw"
                            }
                        }
                    }
                }
            })}
        }
    }
}

/// A value that is shown once, with a button to copy it.
#[component]
fn Secret(value: String, what: &'static str) -> Element {
    let app = use_app();
    rsx! {
        div { class: "mt-2 flex items-center gap-2",
            code { class: "min-w-0 flex-1 rounded-md border border-line bg-canvas px-3 py-2 font-mono text-xs break-all select-all", "{value}" }
            Button { look: Look::Secondary, small: true, icon: Icon::Copy, onclick: move |_| app.copy(value.clone(), what), "Copy" }
        }
    }
}

#[component]
fn LeaveOrganization() -> Element {
    let app = use_app();
    let action = use_action();
    let mut asking = use_signal(|| None::<bool>);
    let mut typed = use_signal(String::new);
    let Some(membership) = app.membership() else { return rsx! {} };
    let owner = app.can(Permission::OwnOrganization);
    let org = membership.id;
    let leave = move |delete: bool| {
        action.run(async move {
            asking.set(None);
            if delete {
                app.api.delete(&format!("/orgs/{org}")).await?;
            } else {
                let me = app.me().map(|me| me.id).unwrap_or_default();
                app.api.delete(&format!("/orgs/{org}/members/{me}")).await?;
            }
            app.load_me().await
        });
    };
    let wanted = membership.name.clone();
    rsx! {
        Card { title: "Leave or delete", text: "The last owner can't leave. Make someone else an owner first, or delete the organization.",
            div { class: "grid gap-3",
                Problem { message: action.message() }
                div { class: "flex flex-wrap gap-2",
                    Button { look: Look::Secondary, icon: Icon::LogOut, busy: (action.busy)(), onclick: move |_| asking.set(Some(false)), "Leave organization" }
                    if owner {
                        Button { look: Look::Danger, icon: Icon::Trash, onclick: move |_| { typed.set(String::new()); asking.set(Some(true)); }, "Delete organization" }
                    }
                }
            }
            if asking() == Some(false) {
                Confirm { title: "Leave {membership.name}?", text: "You lose access to its interviews and candidates.", action: "Leave", onclose: move |()| asking.set(None), onconfirm: move |()| leave(false) }
            }
            if asking() == Some(true) {
                Dialog { title: "Delete {membership.name}?", onclose: move |()| asking.set(None),
                    p { class: "mb-4 text-soft", "This deletes every project, interview, candidate, recording and report in it, for everyone. It can't be undone." }
                    form { class: "grid gap-4", onsubmit: move |event| { event.prevent_default(); if *typed.peek() == wanted { leave(true); } },
                        TextInput { label: "Type {membership.name} to confirm", value: typed(), oninput: move |text| typed.set(text) }
                        div { class: "flex justify-end", Button { submit: true, look: Look::Danger, disabled: typed() != membership.name, "Delete everything" } }
                    }
                }
            }
        }
    }
}

#[component]
fn Providers() -> Element {
    let app = use_app();
    let providers = use_fetch::<Vec<AiProvider>>(move || format!("/orgs/{}/ai-providers", app.org()));
    let mut editing = use_signal(|| None::<Option<AiProvider>>);
    rsx! {
        div { class: "grid max-w-3xl gap-6",
            Card {
                title: "AI providers",
                text: "Evalora uses the first enabled provider, and moves to the next one if it fails. You pay your provider directly.",
                actions: rsx! { Button { icon: Icon::Plus, onclick: move |_| editing.set(Some(None)), "Add provider" } },
                {providers.view(move |list| rsx! {
                    if list.is_empty() {
                        Empty { icon: Icon::Sparkles, title: "No provider yet", text: "Until you add one, interviews follow your script word for word, and there are no generated questions, reports or coaching." }
                    }
                    if !list.is_empty() && !list.iter().any(|provider| provider.is_enabled && !provider.chat_model.is_empty()) {
                        Notice { shade: Shade::Warn, "None of these has a chat model, so Evalora can't write questions, reports or coaching. Add a provider with a chat model, or add the model to one of these." }
                    }
                    ul { class: "divide-y divide-line",
                        for (index , provider) in list.into_iter().enumerate() {
                            ProviderRow { key: "{provider.id}", provider, position: index + 1, providers, onedit: move |provider| editing.set(Some(Some(provider))) }
                        }
                    }
                })}
            }
            Notice { icon: Icon::Lock, "Keys are encrypted before they are stored, used only by the server, and never shown again. Candidates' answers are sent to the providers you add, so check that their terms suit you." }
        }
        if let Some(provider) = editing() {
            ProviderForm {
                next: providers.value().map_or(1, |list| list.iter().map(|p| p.priority).max().unwrap_or(0) + 1),
                provider,
                onclose: move |()| editing.set(None),
                onsave: move |list| { providers.set(list); editing.set(None); },
            }
        }
    }
}

#[component]
fn ProviderRow(
    provider: AiProvider,
    position: usize,
    providers: Fetch<Vec<AiProvider>>,
    onedit: EventHandler<AiProvider>,
) -> Element {
    let app = use_app();
    let testing = use_action();
    let mut result = use_signal(|| None::<ProviderTest>);
    let mut removing = use_signal(|| false);
    let id = provider.id;
    let models = [
        ("Chat", &provider.chat_model),
        ("Speech to text", &provider.stt_model),
        ("Voice", &provider.tts_model),
    ];
    rsx! {
        li { class: "py-4",
            div { class: "flex flex-wrap items-center gap-3",
                span { class: "grid size-8 place-items-center rounded-full bg-raised text-xs font-semibold", title: "Order", "{position}" }
                div { class: "min-w-40 flex-1",
                    p { class: "font-medium", "{provider.name}" }
                    p { class: "text-xs text-soft", "{provider.kind.label()}" if !provider.base_url.is_empty() { " · {provider.base_url}" } }
                }
                if !provider.is_enabled {
                    Badge { shade: Shade::Warn, "Off" }
                }
                if provider.has_api_key {
                    Badge { icon: Icon::Key, "Key saved" }
                }
                Button {
                    look: Look::Secondary, small: true, busy: (testing.busy)(),
                    onclick: move |_| testing.run(async move {
                        result.set(None);
                        result.set(Some(app.api.call(Method::POST, &format!("/orgs/{}/ai-providers/{id}/test", app.org()), Body::Empty).await?));
                        Ok(())
                    }),
                    "Test"
                }
                Button { look: Look::Quiet, small: true, icon: Icon::Edit, label: "Edit {provider.name}", onclick: { let provider = provider.clone(); move |_| onedit.call(provider.clone()) } }
                Button { look: Look::Quiet, small: true, icon: Icon::Trash, label: "Remove {provider.name}", onclick: move |_| removing.set(true) }
            }
            div { class: "mt-2 ml-11 flex flex-wrap gap-2",
                for (name , model) in models {
                    if !model.is_empty() {
                        span { key: "{name}", class: "text-xs text-soft", "{name}: " code { class: "font-mono text-ink", "{model}" } }
                    }
                }
            }
            div { class: "mt-3 ml-11 empty:hidden",
                Problem { message: testing.message() }
                if let Some(result) = result() {
                    Notice { shade: if result.ok { Shade::Good } else { Shade::Bad }, "{result.message}" }
                }
            }
            if removing() {
                Confirm {
                    title: "Remove {provider.name}?", text: "Its key is deleted, and you need it again to add the provider back. Evalora uses the next provider with the same kind of model, if there is one.", action: "Remove",
                    onclose: move |()| removing.set(false),
                    onconfirm: move |()| testing.run(async move {
                        removing.set(false);
                        app.api.delete(&format!("/orgs/{}/ai-providers/{id}", app.org())).await?;
                        providers.reload();
                        Ok(())
                    }),
                }
            }
        }
    }
}

#[component]
fn ProviderForm(
    provider: Option<AiProvider>,
    next: i32,
    onclose: EventHandler<()>,
    onsave: EventHandler<Vec<AiProvider>>,
) -> Element {
    let app = use_app();
    let action = use_action();
    let id = provider.as_ref().map(|provider| provider.id);
    let has_key = provider.as_ref().is_some_and(|provider| provider.has_api_key);
    let mut form = use_signal(|| match provider {
        Some(p) => AiProviderInput {
            name: p.name,
            kind: p.kind,
            base_url: p.base_url,
            api_key: None,
            chat_model: p.chat_model,
            stt_model: p.stt_model,
            tts_model: p.tts_model,
            tts_voice: p.tts_voice,
            priority: p.priority,
            is_enabled: p.is_enabled,
        },
        None => AiProviderInput {
            name: ProviderKind::OpenAi.label().into(),
            kind: ProviderKind::OpenAi,
            base_url: String::new(),
            api_key: None,
            chat_model: String::new(),
            stt_model: String::new(),
            tts_model: String::new(),
            tts_voice: String::new(),
            priority: next,
            is_enabled: true,
        },
    });
    let value = form();
    let kinds =
        ProviderKind::ALL.iter().map(|kind| (kind.to_string(), kind.label().to_owned())).collect::<Vec<_>>();
    let has_address = matches!(value.kind, ProviderKind::Ollama | ProviderKind::OpenAiCompatible);
    let has_speech = !matches!(value.kind, ProviderKind::Claude | ProviderKind::Gemini);
    let example = match value.kind {
        ProviderKind::Claude => "claude-opus-5-6",
        ProviderKind::OpenRouter => "openrouter/free",
        ProviderKind::HuggingFace => "vendor/model",
        ProviderKind::Ollama => "The name shown by: ollama list",
        _ => "The model name from your provider",
    };
    let (hears, speaks, voice) = match value.kind {
        ProviderKind::OpenRouter => ("vendor/model", "vendor/model", "A voice of that model"),
        ProviderKind::HuggingFace => ("openai/whisper-large-v3", "hexgrad/Kokoro-82M", "af_heart"),
        _ => ("whisper-1", "tts-1", "alloy"),
    };
    let about = match value.kind {
        ProviderKind::OpenRouter => {
            "For free chat, enter openrouter/free: OpenRouter then picks a free model that is available. You can also copy a model ID from openrouter.ai/models. Free models have a number of requests a day that OpenRouter sets. Speech needs credit on your account, even for free models."
        }
        ProviderKind::HuggingFace => {
            "Use a token that may call Inference Providers, and model IDs from huggingface.co/models. Hugging Face needs credit on your account."
        }
        _ => "",
    };
    rsx! {
        Dialog { title: if id.is_some() { "Edit provider" } else { "Add provider" }, wide: true, onclose,
            form {
                class: "grid gap-4",
                onsubmit: move |event| {
                    event.prevent_default();
                    action.run(async move {
                        let input = form.peek().clone();
                        let path = format!("/orgs/{}/ai-providers", app.org());
                        let list = match id {
                            Some(id) => app.api.put(&format!("{path}/{id}"), &input).await?,
                            None => app.api.post(&path, &input).await?,
                        };
                        app.done("Provider saved. Test it to be sure it answers.");
                        onsave.call(list);
                        Ok(())
                    });
                },
                div { class: "grid gap-4 md:grid-cols-2",
                    Select {
                        label: "Provider", value: value.kind.to_string(), options: kinds, disabled: id.is_some(),
                        onchange: move |choice: String| if let Ok(kind) = choice.parse::<ProviderKind>() {
                            let mut form = form.write();
                            if form.name.is_empty() || form.name == form.kind.label() { form.name = kind.label().into(); }
                            form.kind = kind;
                        },
                    }
                    TextInput { label: "Name", required: true, error: action.field("name"), value: value.name, oninput: move |text| form.write().name = text }
                }
                if !about.is_empty() {
                    p { class: "text-sm text-soft", "{about}" }
                }
                if has_address {
                    TextInput {
                        label: "Address", placeholder: if value.kind == ProviderKind::Ollama { "http://localhost:11434" } else { "https://api.example.com/v1" },
                        hint: if value.kind == ProviderKind::Ollama { "Seen from the Evalora server. Private addresses must be allowed in its settings." } else { "" },
                        error: action.field("base_url"), value: value.base_url, oninput: move |text| form.write().base_url = text,
                    }
                }
                TextInput {
                    label: "API key", kind: "password", autocomplete: "off",
                    placeholder: if has_key { "Saved. Leave empty to keep it" } else { "" },
                    hint: if value.kind == ProviderKind::Ollama { "Not needed for a plain Ollama server." } else { "" },
                    error: action.field("api_key"),
                    value: value.api_key.clone().unwrap_or_default(),
                    oninput: move |text: String| form.write().api_key = (!text.is_empty()).then_some(text),
                }
                TextInput { label: "Chat model", placeholder: "{example}", hint: "Leads interviews, writes questions and reports.", error: action.field("chat_model"), value: value.chat_model, oninput: move |text| form.write().chat_model = text }
                if has_speech {
                    fieldset { class: "grid gap-4 rounded-md border border-line p-4 md:grid-cols-3",
                        legend { class: "px-1 font-medium", "Speech (optional)" }
                        TextInput { label: "Speech to text", placeholder: "{hears}", error: action.field("stt_model"), value: value.stt_model, oninput: move |text| form.write().stt_model = text }
                        TextInput { label: "Text to speech", placeholder: "{speaks}", error: action.field("tts_model"), value: value.tts_model, oninput: move |text| form.write().tts_model = text }
                        TextInput { label: "Voice", placeholder: "{voice}", error: action.field("tts_voice"), value: value.tts_voice, oninput: move |text| form.write().tts_voice = text }
                    }
                }
                div { class: "grid items-end gap-4 md:grid-cols-2",
                    TextInput { label: "Order", kind: "number", hint: "The lowest number is used first.", value: value.priority.to_string(), oninput: move |text: String| if let Ok(number) = text.parse() { form.write().priority = number } }
                    Switch { label: "Enabled", on: value.is_enabled, onchange: move |on| form.write().is_enabled = on }
                }
                Problem { message: action.message() }
                div { class: "flex justify-end", Button { submit: true, icon: Icon::Check, busy: (action.busy)(), "Save provider" } }
            }
        }
    }
}

#[component]
fn ApiKeys() -> Element {
    let app = use_app();
    let action = use_action();
    let keys = use_fetch::<Vec<ApiKey>>(move || format!("/orgs/{}/api-keys", app.org()));
    let mut name = use_signal(String::new);
    let mut days = use_signal(|| "90".to_owned());
    let mut made = use_signal(|| None::<CreatedApiKey>);
    let mut revoking = use_signal(|| None::<ApiKey>);
    let lifetimes = [("30", "30 days"), ("90", "90 days"), ("365", "1 year"), ("", "No end date")];
    rsx! {
        div { class: "grid max-w-3xl gap-6",
            Card { title: "New API key", text: "A key acts as you, inside this organization only. The API is described at /api/v1/openapi.json.",
                form {
                    class: "flex flex-wrap items-end gap-2",
                    onsubmit: move |event| {
                        event.prevent_default();
                        action.run(async move {
                            let input = CreateApiKey { name: name.peek().clone(), expires_in_days: days.peek().parse().ok() };
                            made.set(Some(app.api.post(&format!("/orgs/{}/api-keys", app.org()), &input).await?));
                            name.set(String::new());
                            keys.reload();
                            Ok(())
                        });
                    },
                    div { class: "min-w-52 flex-1", TextInput { label: "Name", placeholder: "Applicant tracking system", required: true, error: action.field("name"), value: name(), oninput: move |text| name.set(text) } }
                    div { class: "w-36", Select { label: "Works for", value: days(), options: lifetimes.map(|(id, text)| (id.to_owned(), text.to_owned())).to_vec(), onchange: move |choice| days.set(choice) } }
                    Button { submit: true, icon: Icon::Key, busy: (action.busy)(), "Create key" }
                }
                div { class: "mt-3 empty:hidden", Problem { message: action.message() } }
                if let Some(created) = made() {
                    div { class: "mt-4",
                        Notice { shade: Shade::Good,
                            p { "Copy the key for {created.api_key.name} now. It is not shown again." }
                            Secret { value: created.secret, what: "Key" }
                        }
                    }
                }
            }
            Card { title: "Your keys",
                {keys.view(move |list| rsx! {
                    if list.is_empty() { p { class: "text-soft", "No keys yet." } }
                    ul { class: "divide-y divide-line",
                        for key in list {
                            li { key: "{key.id}", class: "flex flex-wrap items-center gap-3 py-3",
                                Glyph { icon: Icon::Key, class: "text-soft" }
                                div { class: "min-w-40 flex-1",
                                    p { class: "font-medium", "{key.name} " code { class: "font-mono text-xs text-soft", "{key.prefix}…" } }
                                    p { class: "text-xs text-soft",
                                        if let Some(used) = key.last_used_at { "Last used {date_time(used)}" } else { "Never used" }
                                        if let Some(end) = key.expires_at { " · ends {date(end)}" }
                                    }
                                }
                                Button { look: Look::Secondary, small: true, onclick: { let key = key.clone(); move |_| revoking.set(Some(key.clone())) }, "Revoke" }
                            }
                        }
                    }
                })}
            }
        }
        if let Some(key) = revoking() {
            Confirm {
                title: "Revoke {key.name}?", text: "Programs that use it stop working right away.", action: "Revoke",
                onclose: move |()| revoking.set(None),
                onconfirm: move |()| action.run(async move {
                    revoking.set(None);
                    app.api.delete(&format!("/orgs/{}/api-keys/{}", app.org(), key.id)).await?;
                    keys.reload();
                    Ok(())
                }),
            }
        }
    }
}

/// `project.member_set` reads better as "Project member set".
fn action_text(action: &str) -> String {
    let text = action.replace(['.', '_'], " ").replacen("ai ", "AI ", 1).replacen("api ", "API ", 1);
    let mut letters = text.chars();
    letters.next().map_or_else(String::new, |first| first.to_uppercase().chain(letters).collect())
}

#[component]
fn AuditLog() -> Element {
    let app = use_app();
    let offset = use_signal(|| 0_i64);
    let page = use_fetch::<Page<AuditEntry>>(move || {
        with_query(
            &format!("/orgs/{}/audit-log", app.org()),
            &[("limit", &PAGE.to_string()), ("offset", &offset().to_string())],
        )
    });
    rsx! {
        Card { title: "Audit log", text: "Sensitive actions in this organization, newest first.",
            {page.view(move |list| rsx! {
                div { class: "overflow-x-auto",
                    table { class: "w-full min-w-[36rem] text-left",
                        thead { class: "border-b border-line text-xs text-soft",
                            tr {
                                for name in ["When", "Who", "What", "Address"] { th { key: "{name}", class: "py-2 pr-4 font-medium", "{name}" } }
                            }
                        }
                        tbody { class: "divide-y divide-line",
                            for entry in list.items {
                                tr { key: "{entry.id}",
                                    td { class: "py-2.5 pr-4 whitespace-nowrap text-soft", {date_time(entry.created_at)} }
                                    td { class: "py-2.5 pr-4", "{entry.actor}" }
                                    td { class: "py-2.5 pr-4", {action_text(&entry.action)} }
                                    td { class: "py-2.5 font-mono text-xs text-soft", "{entry.ip_address}" }
                                }
                            }
                        }
                    }
                }
                Pager { offset, total: list.total }
            })}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn actions_read_as_words() {
        assert_eq!(action_text("project.member_set"), "Project member set");
        assert_eq!(action_text("ai_provider.created"), "AI provider created");
        assert_eq!(action_text("api_key.revoked"), "API key revoked");
    }

    #[test]
    fn only_assignable_roles_are_offered() {
        let options = role_options(|role| Role::Administrator.may_assign(role));
        assert!(!options.iter().any(|(id, _)| id == "owner"));
        assert_eq!(options.len(), 4);
    }
}
