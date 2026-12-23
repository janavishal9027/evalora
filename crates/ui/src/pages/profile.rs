//! The signed-in person's own settings.

use dioxus::prelude::*;
use evalora_domain::Theme;
use evalora_domain::api::{ChangePasswordRequest, Device, Me, UpdateProfile};

use crate::components::{
    Avatar, Button, Card, Confirm, Glyph, Icon, Look, PageHeader, Problem, TextInput, date_time,
};
use crate::js;
use crate::route::Route;
use crate::state::{use_action, use_app, use_fetch};

#[component]
pub fn Profile() -> Element {
    let app = use_app();
    let Some(me) = app.me() else { return rsx! {} };
    rsx! {
        PageHeader { title: "Profile settings", text: "Your name, appearance and sign-in",
            Button { look: Look::Secondary, icon: Icon::LogOut, onclick: move |_| { spawn(app.sign_out()); }, "Sign out" }
        }
        div { class: "grid max-w-3xl gap-6",
            Details { me: me.clone() }
            Password { has_password: me.has_password }
            Devices {}
            DeleteAccount {}
        }
    }
}

#[component]
fn Details(me: Me) -> Element {
    let mut app = use_app();
    let action = use_action();
    let mut form = use_signal(|| UpdateProfile {
        name: me.name.clone(),
        headline: me.headline.clone(),
        theme: me.theme,
    });
    let value = form();
    let save = move || {
        action.run(async move {
            let updated: Me = app.api.put("/me", &*form.peek()).await?;
            js::tell("theme", [updated.theme]);
            app.auth.set(crate::state::Auth::SignedIn(updated));
            app.done("Profile saved.");
            Ok(())
        });
    };
    rsx! {
        Card { title: "About you",
            form { class: "grid gap-5", onsubmit: move |event| { event.prevent_default(); save(); },
                div { class: "flex items-center gap-4",
                    Avatar { name: value.name.clone(), large: true }
                    div { class: "min-w-0",
                        p { class: "truncate font-medium", "{me.email}" }
                        p { class: "text-xs text-soft", if me.email_verified { "Verified email" } else { "This email is not verified yet" } }
                    }
                }
                div { class: "grid gap-4 md:grid-cols-2",
                    TextInput { label: "Name", autocomplete: "name", required: true, error: action.field("name"), value: value.name, oninput: move |text| form.write().name = text }
                    TextInput { label: "Headline", placeholder: "Engineering manager", error: action.field("headline"), value: value.headline, oninput: move |text| form.write().headline = text }
                }
                fieldset {
                    legend { class: "mb-2 font-medium", "Appearance" }
                    div { class: "flex gap-2",
                        for (theme , icon) in [(Theme::Dark, Icon::Moon), (Theme::Light, Icon::Sun)] {
                            button {
                                key: "{theme}",
                                r#type: "button",
                                "aria-pressed": value.theme == theme,
                                class: "flex h-10 items-center gap-2 rounded-md border border-line px-4 transition-colors hover:border-line-strong aria-pressed:border-accent aria-pressed:bg-tint aria-pressed:text-accent",
                                onclick: move |_| { form.write().theme = theme; js::tell("theme", [theme]); },
                                Glyph { icon }
                                "{theme.label()}"
                            }
                        }
                    }
                }
                Problem { message: action.message() }
                div { Button { submit: true, icon: Icon::Check, busy: (action.busy)(), "Save profile" } }
            }
        }
    }
}

#[component]
fn Password(has_password: bool) -> Element {
    let app = use_app();
    let action = use_action();
    let mut current = use_signal(String::new);
    let mut new = use_signal(String::new);
    rsx! {
        Card { title: if has_password { "Change password" } else { "Set a password" }, text: "Changing it signs out your other devices.",
            form {
                class: "grid gap-4",
                onsubmit: move |event| {
                    event.prevent_default();
                    action.run(async move {
                        let request = ChangePasswordRequest { current_password: current.peek().clone(), new_password: new.peek().clone() };
                        app.api.put::<()>("/me/password", &request).await?;
                        current.set(String::new());
                        new.set(String::new());
                        app.done("Password changed.");
                        app.load_me().await
                    });
                },
                div { class: "grid gap-4 md:grid-cols-2",
                    if has_password {
                        TextInput { label: "Current password", kind: "password", autocomplete: "current-password", required: true, error: action.field("current_password"), value: current(), oninput: move |text| current.set(text) }
                    }
                    TextInput { label: "New password", kind: "password", autocomplete: "new-password", required: true, hint: "At least 10 characters", error: action.field("new_password"), value: new(), oninput: move |text| new.set(text) }
                }
                Problem { message: action.message() }
                div { Button { submit: true, look: Look::Secondary, icon: Icon::Lock, busy: (action.busy)(), "Save password" } }
            }
        }
    }
}

/// A short name for a browser or app, from its user agent.
fn device_name(agent: &str) -> String {
    let find = |names: &[(&str, &'static str)]| {
        names.iter().find(|(mark, _)| agent.contains(mark)).map(|(_, name)| *name)
    };
    let program = find(&[
        ("Edg/", "Edge"),
        ("OPR/", "Opera"),
        ("Firefox/", "Firefox"),
        ("Chrome/", "Chrome"),
        ("Safari/", "Safari"),
    ]);
    let system = find(&[
        ("Android", "Android"),
        ("iPhone", "iPhone"),
        ("iPad", "iPad"),
        ("Windows", "Windows"),
        ("Mac OS", "macOS"),
        ("Linux", "Linux"),
    ]);
    match (program, system) {
        (Some(program), Some(system)) => format!("{program} on {system}"),
        (Some(name), None) | (None, Some(name)) => name.to_owned(),
        _ => "Evalora app".to_owned(),
    }
}

#[component]
fn Devices() -> Element {
    let app = use_app();
    let devices = use_fetch::<Vec<Device>>(|| "/me/devices".into());
    rsx! {
        Card { title: "Signed-in devices", text: "Sign out anything you don't recognize, then change your password.",
            {devices.view(move |list| rsx! {
                ul { class: "divide-y divide-line",
                    for device in list {
                        li { key: "{device.id}", class: "flex flex-wrap items-center gap-3 py-3",
                            Glyph { icon: Icon::Monitor, class: "text-soft" }
                            div { class: "min-w-0 flex-1",
                                p { class: "font-medium", {device_name(&device.user_agent)} }
                                p { class: "text-xs text-soft", "{device.ip_address} · last used {date_time(device.last_used_at)}" }
                            }
                            Button {
                                look: Look::Secondary, small: true,
                                onclick: move |_| {
                                    spawn(async move {
                                        match app.api.delete(&format!("/me/devices/{}", device.id)).await {
                                            Ok(()) => devices.reload(),
                                            Err(failure) => app.fail(&failure),
                                        }
                                    });
                                },
                                "Sign out"
                            }
                        }
                    }
                }
            })}
        }
    }
}

#[component]
fn DeleteAccount() -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let action = use_action();
    let mut asking = use_signal(|| false);
    rsx! {
        Card { title: "Delete account", text: "Removes your profile, practice sessions and answer bank. Interviews stay with your organizations.",
            div { class: "grid gap-3",
                Problem { message: action.message() }
                div { Button { look: Look::Danger, icon: Icon::Trash, onclick: move |_| asking.set(true), "Delete my account" } }
            }
            if asking() {
                Confirm {
                    title: "Delete your account?",
                    text: "This can't be undone. Organizations where you are the only member are deleted with everything in them.",
                    action: "Delete account",
                    busy: (action.busy)(),
                    onclose: move |()| asking.set(false),
                    onconfirm: move |()| action.run(async move {
                        asking.set(false);
                        app.api.delete("/me").await?;
                        app.sign_out().await;
                        navigator.push(Route::login());
                        Ok(())
                    }),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn devices_get_readable_names() {
        let edge = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36 Edg/140.0";
        assert_eq!(device_name(edge), "Edge on Windows");
        assert_eq!(device_name(""), "Evalora app");
    }
}
