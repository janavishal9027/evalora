//! Signing in, registering and the links sent by email.

use base64::Engine;
use base64::prelude::BASE64_URL_SAFE_NO_PAD;
use dioxus::prelude::*;
use evalora_domain::api::{
    AuthOptions, CodeRequest, EmailRequest, LoginRequest, RegisterRequest, ResetPasswordRequest,
    TokenRequest, TokenResponse,
};
use reqwest::Method;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::api::{Body, Failure, Outcome};
use crate::components::{Button, Empty, Icon, LinkButton, Look, Notice, Problem, Shade, TextInput};
use crate::js;
use crate::links::{Link as Address, open_link};
use crate::route::Route;
use crate::shell::{Logo, Splash};
use crate::state::{Auth, use_action, use_app};

/// The frame around every screen before sign-in.
#[component]
fn Entrance(title: String, #[props(default)] text: String, children: Element) -> Element {
    rsx! {
        document::Title { "{title} · Evalora" }
        main { class: "grid min-h-dvh place-items-center bg-canvas px-4 py-10",
            div { class: "w-full max-w-sm",
                div { class: "mb-8 text-center",
                    Logo { large: true }
                    p { class: "mt-2 text-soft", "Intelligent Interviews. Smarter Evaluations." }
                }
                section { class: "rounded-xl border border-line bg-surface p-6 shadow-float",
                    h1 { class: "text-xl", "{title}" }
                    if !text.is_empty() {
                        p { class: "mt-1 text-soft", "{text}" }
                    }
                    div { class: "mt-5", {children} }
                }
            }
        }
    }
}

/// Leaves the entrance as soon as someone is signed in.
fn use_leave_when_signed_in() {
    let app = use_app();
    let navigator = use_navigator();
    let mut next = app.next;
    use_effect(move || {
        if matches!(&*app.auth.read(), Auth::SignedIn(_)) {
            let target = next.take().and_then(|path| path.parse::<Route>().ok());
            navigator.replace(target.unwrap_or(Route::Dashboard {}));
        }
    });
}

#[component]
pub fn Login() -> Element {
    let app = use_app();
    let action = use_action();
    let mut form = use_signal(LoginRequest::default);
    use_leave_when_signed_in();
    if *app.auth.read() == Auth::Checking {
        return rsx! { Splash {} };
    }
    rsx! {
        Entrance { title: "Welcome back",
            form {
                class: "grid gap-4",
                onsubmit: move |event| {
                    event.prevent_default();
                    action.run(async move {
                        let body = Body::json(&*form.peek());
                        let tokens: TokenResponse = app.api.live(Method::POST, "/auth/login", None, body).await?;
                        app.api.accept(tokens);
                        app.load_me().await
                    });
                },
                TextInput { label: "Email", kind: "email", autocomplete: "email", required: true, value: form.read().email.clone(), oninput: move |text| form.write().email = text }
                TextInput { label: "Password", kind: "password", autocomplete: "current-password", required: true, value: form.read().password.clone(), oninput: move |text| form.write().password = text }
                Problem { message: action.message() }
                Button { submit: true, busy: (action.busy)(), "Sign in" }
            }
            Providers {}
            p { class: "mt-5 flex justify-between text-soft",
                Link { to: Route::ForgotPassword {}, class: "underline-offset-4 hover:underline", "Forgot password?" }
                Link { to: Route::Register {}, class: "text-accent underline-offset-4 hover:underline", "Create an account" }
            }
            div { class: "mt-5 flex items-center justify-between gap-3 border-t border-line pt-5",
                span { class: "text-soft", "Invited to an interview or a team?" }
                LinkButton { to: Route::OpenLink {}, look: Look::Secondary, small: true, "Open a link" }
            }
            ServerSetting {}
        }
    }
}

/// Google and GitHub, when the server has them. Both open in the system browser,
/// which returns to the app with a link.
#[component]
fn Providers() -> Element {
    let app = use_app();
    let options = use_resource(move || {
        // Asks again when another server is chosen.
        app.api.base.read();
        async move {
            app.api
                .live::<AuthOptions>(Method::GET, "/auth/options", None, Body::Empty)
                .await
                .unwrap_or_default()
        }
    });
    let secret = use_hook(|| format!("{}{}", Uuid::new_v4().simple(), Uuid::new_v4().simple()));
    let mut waiting = use_signal(|| false);
    let options = options.read().clone().unwrap_or_default();
    let offered: Vec<_> = [("google", "Google", options.google), ("github", "GitHub", options.github)]
        .into_iter()
        .filter(|(_, _, on)| *on)
        .collect();
    if offered.is_empty() {
        return rsx! {};
    }
    // The secret stays in the app. The browser carries only its hash.
    let challenge = BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(&secret));
    rsx! {
        div { class: "my-5 flex items-center gap-3 text-xs text-soft",
            span { class: "h-px flex-1 bg-line" }
            "or"
            span { class: "h-px flex-1 bg-line" }
        }
        div { class: "grid gap-2",
            for (id , name , _) in offered {
                a {
                    key: "{id}",
                    class: "inline-flex h-9 items-center justify-center rounded-md border border-line font-medium transition-colors hover:border-line-strong hover:bg-raised",
                    href: app.api.url(&format!("/auth/oauth/{id}/start?challenge={challenge}")),
                    onclick: {
                        let secret = secret.clone();
                        move |_| {
                            js::tell("set", (VERIFIER, &secret));
                            waiting.set(true);
                        }
                    },
                    "Continue with {name}"
                }
            }
        }
        if waiting() {
            p { class: "mt-3 text-soft", role: "status", "Finish in your browser, which brings you back here. If it doesn't, copy the link it shows and choose Open a link." }
        }
    }
}

/// Where the secret waits while the browser is open.
const VERIFIER: &str = "verifier";

/// Exchanges the code from the browser for a sign-in.
#[component]
pub fn SignedIn(code: ReadSignal<String>, error: ReadSignal<String>) -> Element {
    let app = use_app();
    use_leave_when_signed_in();
    let result = use_resource(move || {
        let (code, refused) = (code(), !error.read().is_empty());
        async move {
            let verifier = js::ask::<Option<String>>("get", [VERIFIER]).await.flatten();
            let Some(verifier) = verifier.filter(|_| !refused) else {
                return Err(Failure::new(
                    "Signing in with that provider didn't work. Try again, or use your email and password.",
                ));
            };
            let body = Body::json(&CodeRequest { code, verifier });
            let tokens: TokenResponse = app.api.live(Method::POST, "/auth/oauth/token", None, body).await?;
            js::tell("set", (VERIFIER, ()));
            app.api.accept(tokens);
            app.load_me().await
        }
    });
    let failure: Option<Failure> =
        result.read().as_ref().and_then(|result: &Outcome<()>| result.clone().err());
    rsx! {
        Entrance { title: "Signing in",
            match failure {
                None => rsx! { p { class: "text-soft", role: "status", "Finishing your sign-in…" } },
                Some(failure) => rsx! {
                    Problem { message: failure.message }
                    LinkButton { to: Route::login(), class: "mt-5 w-full", "Back to sign in" }
                },
            }
        }
    }
}

/// For links that the system did not hand over by itself.
#[component]
pub fn OpenLink() -> Element {
    let action = use_action();
    let mut text = use_signal(String::new);
    rsx! {
        Entrance { title: "Open a link", text: "Paste the link from your email or message. It also tells the app which server to use.",
            form {
                class: "grid gap-4",
                onsubmit: move |event| {
                    event.prevent_default();
                    action.clear();
                    if Address::parse(&text.peek()).is_some() {
                        open_link(text.peek().clone());
                    } else {
                        action.reject(Failure::new("This isn't an Evalora link. Copy all of it, from https:// to the end."));
                    }
                },
                TextInput { label: "Link", kind: "url", required: true, placeholder: "https://", value: text(), oninput: move |value| text.set(value) }
                Problem { message: action.message() }
                Button { submit: true, "Open" }
            }
            p { class: "mt-5 text-center",
                Link { to: Route::Dashboard {}, class: "text-soft underline-offset-4 hover:underline", "Back" }
            }
        }
    }
}

/// The app works with any Evalora server.
#[component]
fn ServerSetting() -> Element {
    let app = use_app();
    let mut address = use_signal(|| app.api.base.peek().clone());
    // A link may have chosen another one.
    use_effect(move || address.set(app.api.base.read().clone()));
    rsx! {
        div { class: "mt-5 flex items-end gap-2 border-t border-line pt-5",
            div { class: "flex-1",
                TextInput { label: "Evalora server", kind: "url", value: address(), oninput: move |text| address.set(text) }
            }
            Button {
                look: Look::Secondary,
                onclick: move |_| {
                    let server = address.peek().trim().trim_end_matches('/').to_owned();
                    if server.starts_with("https://") || server.starts_with("http://") {
                        app.done("Server saved.");
                        spawn(app.connect(server));
                    } else {
                        app.fail(&Failure::new("Start the address with https:// or http://."));
                    }
                },
                "Save"
            }
        }
    }
}

#[component]
pub fn Register() -> Element {
    let app = use_app();
    let action = use_action();
    let mut form = use_signal(RegisterRequest::default);
    use_leave_when_signed_in();
    rsx! {
        Entrance { title: "Create your account", text: "Every feature is included. You connect your own AI provider.",
            form {
                class: "grid gap-4",
                onsubmit: move |event| {
                    event.prevent_default();
                    if let Err(fields) = form.peek().validate() {
                        return action.reject(Failure::invalid(fields));
                    }
                    action.run(async move {
                        let body = Body::json(&*form.peek());
                        let tokens: TokenResponse = app.api.live(Method::POST, "/auth/register", None, body).await?;
                        app.api.accept(tokens);
                        app.load_me().await
                    });
                },
                TextInput { label: "Name", autocomplete: "name", required: true, error: action.field("name"), value: form.read().name.clone(), oninput: move |text| form.write().name = text }
                TextInput { label: "Email", kind: "email", autocomplete: "email", required: true, error: action.field("email"), value: form.read().email.clone(), oninput: move |text| form.write().email = text }
                TextInput { label: "Password", kind: "password", autocomplete: "new-password", required: true, hint: "At least 10 characters.", error: action.field("password"), value: form.read().password.clone(), oninput: move |text| form.write().password = text }
                Problem { message: action.message() }
                Button { submit: true, busy: (action.busy)(), "Create account" }
            }
            Providers {}
            p { class: "mt-5 text-center text-soft",
                "Already have an account? "
                Link { to: Route::login(), class: "text-accent underline-offset-4 hover:underline", "Sign in" }
            }
        }
    }
}

#[component]
pub fn ForgotPassword() -> Element {
    let app = use_app();
    let action = use_action();
    let mut email = use_signal(String::new);
    let mut sent = use_signal(|| false);
    rsx! {
        Entrance { title: "Reset your password",
            if sent() {
                Notice { shade: Shade::Good, icon: Icon::Mail, "If that address has an account, a link to choose a new password is on its way." }
            } else {
                form {
                    class: "grid gap-4",
                    onsubmit: move |event| {
                        event.prevent_default();
                        action.run(async move {
                            let body = Body::json(&EmailRequest { email: email.peek().clone() });
                            app.api.live::<()>(Method::POST, "/auth/forgot-password", None, body).await?;
                            sent.set(true);
                            Ok(())
                        });
                    },
                    TextInput { label: "Email", kind: "email", autocomplete: "email", required: true, value: email(), oninput: move |text| email.set(text) }
                    Problem { message: action.message() }
                    Button { submit: true, busy: (action.busy)(), "Send link" }
                }
            }
            p { class: "mt-5 text-center",
                Link { to: Route::login(), class: "text-soft underline-offset-4 hover:underline", "Back to sign in" }
            }
        }
    }
}

#[component]
pub fn ResetPassword(token: String) -> Element {
    let app = use_app();
    let action = use_action();
    let navigator = use_navigator();
    let mut password = use_signal(String::new);
    let token = use_signal(|| token);
    rsx! {
        Entrance { title: "Choose a new password", text: "This signs you out everywhere else.",
            form {
                class: "grid gap-4",
                onsubmit: move |event| {
                    event.prevent_default();
                    action.run(async move {
                        let body = Body::json(&ResetPasswordRequest { token: token.peek().clone(), password: password.peek().clone() });
                        app.api.live::<()>(Method::POST, "/auth/reset-password", None, body).await?;
                        app.done("Password changed. Sign in with the new one.");
                        navigator.replace(Route::login());
                        Ok(())
                    });
                },
                TextInput { label: "New password", kind: "password", autocomplete: "new-password", required: true, hint: "At least 10 characters.", error: action.field("password"), value: password(), oninput: move |text| password.set(text) }
                Problem { message: action.message() }
                Button { submit: true, busy: (action.busy)(), "Change password" }
            }
        }
    }
}

#[component]
pub fn VerifyEmail(token: String) -> Element {
    let app = use_app();
    let result = use_resource(move || {
        let body = Body::json(&TokenRequest { token: token.clone() });
        async move { app.api.live::<()>(Method::POST, "/auth/verify-email", None, body).await }
    });
    let result = result.read().clone();
    rsx! {
        Entrance { title: "Email confirmation",
            match result {
                None => rsx! { p { class: "text-soft", role: "status", "Checking the link…" } },
                Some(Ok(())) => rsx! { Notice { shade: Shade::Good, "Your email address is confirmed." } },
                Some(Err(failure)) => rsx! { Problem { message: failure.message } },
            }
            LinkButton { to: Route::Dashboard {}, class: "mt-5 w-full", "Continue" }
        }
    }
}

/// Accepts a team invitation. The shell asks for sign-in first and returns here.
#[component]
pub fn Join(token: String) -> Element {
    let app = use_app();
    let action = use_action();
    let navigator = use_navigator();
    let token = use_signal(|| token);
    let email = app.me().map(|me| me.email).unwrap_or_default();
    rsx! {
        Empty { icon: Icon::Users, title: "You've been invited to a team", text: "You are signed in as {email}. Accept to see the team's interviews.",
            Button {
                busy: (action.busy)(),
                onclick: move |_| action.run(async move {
                    app.api.post::<serde_json::Value>("/team-invitations/accept", &TokenRequest { token: token.peek().clone() }).await?;
                    app.load_me().await?;
                    app.done("Welcome to the team. Switch organizations at the top of the page.");
                    navigator.replace(Route::Dashboard {});
                    Ok(())
                }),
                "Accept invitation"
            }
        }
        div { class: "mx-auto mt-4 max-w-md", Problem { message: action.message() } }
    }
}

#[component]
pub fn NotFound(path: Vec<String>) -> Element {
    rsx! {
        main { class: "mx-auto max-w-lg px-4 py-24",
            Empty { icon: Icon::Search, title: "Page not found", text: "There is nothing at /{path.join(\"/\")}.",
                LinkButton { to: Route::Dashboard {}, "Go to the dashboard" }
            }
        }
    }
}
