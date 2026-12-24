//! Navigation around every screen that needs an account.

use dioxus::prelude::*;
use evalora_domain::api::{Notification, Page};
use evalora_domain::rbac::Permission;

use crate::components::{Avatar, Button, Glyph, Icon, Look, Menu, MenuItem, Notice, Shade, date_time};
use crate::js;
use crate::route::Route;
use crate::state::{Auth, Tone, use_app, use_fetch};

#[component]
pub fn Logo(#[props(default)] large: bool) -> Element {
    let (mark, text) = if large { (30, "text-xl") } else { (22, "text-base") };
    rsx! {
        span { class: "inline-flex items-center gap-2.5",
            svg { width: "{mark}", height: "{mark}", view_box: "0 0 24 24", fill: "none", "aria-hidden": "true", class: "text-accent",
                rect { width: "24", height: "24", rx: "6", fill: "currentColor" }
                g { stroke: "var(--on-accent)", stroke_width: "2.2", stroke_linecap: "round",
                    path { d: "M7 8.5v7" }
                    path { d: "M7 8.5h7M7 12h10M7 15.500h5" }
                }
            }
            span { class: "font-display font-semibold tracking-wide {text}", "Evalora" }
        }
    }
}

#[component]
pub fn Splash() -> Element {
    rsx! {
        div { class: "grid min-h-dvh place-items-center", role: "status", "aria-label": "Loading",
            div { class: "animate-shimmer", Logo { large: true } }
        }
    }
}

#[component]
pub fn Shell() -> Element {
    let app = use_app();
    let route = use_route::<Route>();
    let navigator = use_navigator();
    let mut wide = use_signal(|| true);
    let mut drawer = use_signal(|| false);
    let mut next = app.next;

    let path = route.to_string();
    let here = use_memo(use_reactive!(|(path,)| path));
    use_effect(move || {
        if *app.auth.read() == Auth::SignedOut {
            // Signing out on purpose has already chosen where to begin again.
            if next.peek().is_none() {
                next.set(Some(here.peek().clone()));
            }
            navigator.replace(Route::login());
        }
    });
    use_effect(move || {
        here.read();
        drawer.set(false);
    });

    let Some(me) = app.me() else { return rsx! { Splash {} } };
    if route.is_room() {
        return rsx! { Outlet::<Route> {} };
    }
    rsx! {
        a { href: "#content", onclick: move |event| { event.prevent_default(); js::tell("focus", ["content"]); }, class: "sr-only focus:not-sr-only focus:fixed focus:top-2 focus:left-2 focus:z-50 focus:rounded-md focus:bg-accent focus:px-3 focus:py-2 focus:text-on-accent", "Skip to content" }
        div { class: "flex h-dvh",
            if drawer() {
                div { class: "fixed inset-0 z-30 bg-black/50 md:hidden", onclick: move |_| drawer.set(false) }
            }
            aside {
                class: "no-print fixed inset-y-0 left-0 z-40 flex w-56 flex-col border-r border-line bg-canvas transition-transform md:static md:translate-x-0",
                class: if !drawer() { "-translate-x-full" },
                class: if !wide() { "md:hidden" },
                Sidebar { name: me.name.clone(), email: me.email.clone() }
            }
            div { class: "flex min-w-0 flex-1 flex-col",
                header { class: "no-print flex h-14 shrink-0 items-center gap-1 border-b border-line px-3 md:px-4",
                    span { class: "md:hidden", Button { look: Look::Quiet, icon: Icon::Sidebar, label: "Open navigation", onclick: move |_| drawer.set(true) } }
                    span { class: "hidden md:inline", Button { look: Look::Quiet, icon: Icon::Sidebar, label: "Toggle navigation", onclick: move |_| wide.toggle() } }
                    // The apps have no address bar, so also no Back button of their own.
                    if navigator.can_go_back() {
                        Button { look: Look::Quiet, icon: Icon::Back, label: "Back", onclick: move |_| navigator.go_back() }
                    }
                    Breadcrumbs { section: route.section() }
                    span { class: "flex-1" }
                    Bell {}
                }
                main { id: "content", tabindex: -1, class: "min-h-0 flex-1 overflow-y-auto",
                    div { class: "mx-auto max-w-6xl px-4 py-6 md:px-8 md:py-8",
                        if !me.email_verified {
                            VerifyReminder { email: me.email.clone() }
                        }
                        Outlet::<Route> {}
                    }
                }
            }
        }
    }
}

#[component]
fn Sidebar(name: String, email: String) -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let main = [
        (Route::Dashboard {}, Icon::Dashboard),
        (Route::Interviews {}, Icon::Interviews),
        (Route::sessions(), Icon::Sessions),
        (Route::Practices {}, Icon::Practice),
        (Route::Questions {}, Icon::Question),
        (Route::AnswerBank {}, Icon::Bank),
    ];
    let secondary = [
        (Route::Projects {}, Icon::Folder),
        (Route::settings(""), Icon::Settings),
        (Route::Support {}, Icon::Support),
        (Route::Profile {}, Icon::User),
    ];
    rsx! {
        Link { to: Route::Dashboard {}, class: "flex h-14 shrink-0 items-center border-b border-line px-4", Logo {} }
        nav { class: "flex min-h-0 flex-1 flex-col gap-1 overflow-y-auto p-3", "aria-label": "Main",
            if app.can_somewhere(Permission::ManageInterviews) {
                Link { to: Route::NewInterview {}, class: "mb-2 flex h-10 items-center gap-2.5 rounded-md bg-accent px-3 font-medium text-on-accent transition-colors hover:bg-accent-strong",
                    Glyph { icon: Icon::Plus }
                    "New Interview"
                }
            }
            for (to , icon) in main {
                NavLink { key: "{to}", to, icon }
            }
            span { class: "min-h-6 flex-1" }
            for (to , icon) in secondary {
                NavLink { key: "{to}", to, icon }
            }
        }
        div { class: "border-t border-line p-2",
            Menu {
                label: "Account menu",
                class: "w-full p-2 text-left",
                up: true,
                left: true,
                trigger: rsx! {
                    Avatar { name: name.clone() }
                    span { class: "min-w-0 flex-1 leading-tight",
                        span { class: "block truncate font-medium", "{name}" }
                        span { class: "block truncate text-xs text-soft", "{email}" }
                    }
                    Glyph { icon: Icon::ChevronDown, class: "rotate-180 text-soft" }
                },
                MenuItem { icon: Icon::User, onclick: move |_| { navigator.push(Route::Profile {}); }, "Profile settings" }
                MenuItem { icon: Icon::Link, onclick: move |_| { navigator.push(Route::OpenLink {}); }, "Open a link" }
                MenuItem { icon: Icon::LogOut, onclick: move |_| { spawn(app.sign_out()); }, "Sign out" }
            }
        }
    }
}

#[component]
fn NavLink(to: Route, icon: Icon) -> Element {
    let current = use_route::<Route>().section() == to.section();
    let label = to.section();
    rsx! {
        Link {
            to,
            class: if current { "flex h-9 items-center gap-2.5 rounded-md bg-tint px-3 font-medium text-accent" } else { "flex h-9 items-center gap-2.5 rounded-md px-3 text-ink/90 transition-colors hover:bg-raised" },
            "aria-current": if current { "page" },
            Glyph { icon }
            "{label}"
        }
    }
}

#[component]
fn Breadcrumbs(section: String) -> Element {
    let app = use_app();
    let organizations = app.me().map(|me| me.organizations).unwrap_or_default();
    let org = app.org();
    let org_name = app.membership().map(|membership| membership.name).unwrap_or_default();
    let project = *app.project.read();
    let projects: Vec<_> =
        app.projects.read().iter().filter(|project| !project.is_archived).cloned().collect();
    let project_name =
        projects.iter().find(|p| Some(p.id) == project).map_or("All projects", |p| &p.name).to_owned();
    rsx! {
        nav { class: "flex min-w-0 items-center gap-1 text-soft", "aria-label": "Breadcrumbs",
            Menu {
                label: "Organization: {org_name}",
                class: "h-8 px-2 text-ink",
                left: true,
                trigger: rsx! {
                    span { class: "max-w-28 truncate md:max-w-48", "{org_name}" }
                    Glyph { icon: Icon::ChevronDown, size: 14, class: "text-soft" }
                },
                for item in organizations {
                    MenuItem { key: "{item.id}", selected: item.id == org, onclick: move |_| app.select_org(item.id), "{item.name}" }
                }
            }
            span { "/" }
            Menu {
                label: "Project: {project_name}",
                class: "h-8 px-2 text-ink",
                left: true,
                trigger: rsx! {
                    span { class: "max-w-24 truncate md:max-w-48", "{project_name}" }
                    Glyph { icon: Icon::ChevronDown, size: 14, class: "text-soft" }
                },
                MenuItem { selected: project.is_none(), onclick: move |_| app.select_project(None), "All projects" }
                for item in projects {
                    MenuItem { key: "{item.id}", selected: Some(item.id) == project, onclick: move |_| app.select_project(Some(item.id)), "{item.name}" }
                }
            }
            span { class: "hidden sm:inline", "/" }
            span { class: "hidden truncate px-2 text-ink sm:inline", "{section}" }
        }
    }
}

#[component]
fn Bell() -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let list = use_fetch::<Page<Notification>>(|| "/notifications".into());
    // Notifications are not urgent, so asking once a minute is enough.
    use_future(move || async move {
        loop {
            js::sleep(60_000).await;
            if let Ok(page) = app.api.get("/notifications").await {
                list.set(page);
            }
        }
    });
    let page = list.value().unwrap_or_default();
    let unread = page.total;
    rsx! {
        Menu {
            label: if unread > 0 { "Notifications, {unread} unread" } else { "Notifications" },
            class: "size-9 justify-center text-soft",
            trigger: rsx! {
                span { class: "relative",
                    Glyph { icon: Icon::Bell }
                    if unread > 0 {
                        span { class: "absolute -top-1 -right-1 size-2 rounded-full bg-accent" }
                    }
                }
            },
            div { class: "w-80 max-w-[80vw]",
                if page.items.is_empty() {
                    p { class: "px-3 py-8 text-center text-soft", "You're all caught up." }
                }
                for item in page.items {
                    button {
                        key: "{item.id}",
                        r#type: "button",
                        class: "block w-full rounded-md px-3 py-2 text-left transition-colors hover:bg-raised",
                        onclick: {
                            let link = item.link.clone();
                            move |_| {
                                let link = link.clone();
                                async move {
                                    let _ = app.api.post::<()>(&format!("/notifications/{}/read", item.id), &()).await;
                                    list.reload();
                                    if let Ok(route) = link.parse::<Route>() {
                                        navigator.push(route);
                                    }
                                }
                            }
                        },
                        span { class: "flex items-center gap-2 font-medium",
                            if !item.is_read {
                                span { class: "size-1.5 shrink-0 rounded-full bg-accent", "aria-label": "Unread" }
                            }
                            "{item.title}"
                        }
                        span { class: "block text-xs text-soft", "{item.body}" }
                        span { class: "block text-xs text-soft", {date_time(item.created_at)} }
                    }
                }
                if unread > 0 {
                    MenuItem {
                        icon: Icon::Check,
                        onclick: move |_| {
                            spawn(async move {
                                let _ = app.api.post::<()>("/notifications/read", &()).await;
                                list.reload();
                            });
                        },
                        "Mark all as read"
                    }
                }
            }
        }
    }
}

#[component]
fn VerifyReminder(email: String) -> Element {
    let app = use_app();
    rsx! {
        div { class: "no-print mb-6",
            Notice { shade: Shade::Accent, icon: Icon::Mail,
                div { class: "flex flex-wrap items-center justify-between gap-3",
                    span { "Confirm your email address with the link sent to " strong { "{email}" } "." }
                    Button {
                        look: Look::Secondary,
                        small: true,
                        onclick: move |_| async move {
                            match app.api.post::<()>("/auth/resend-verification", &()).await {
                                Ok(()) => app.toast(Tone::Good, "The email is on its way."),
                                Err(failure) => app.fail(&failure),
                            }
                        },
                        "Send again"
                    }
                }
            }
        }
    }
}
