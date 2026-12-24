//! State shared by every screen, and the hooks that load and save data.

use std::future::Future;
use std::sync::atomic::{AtomicU32, Ordering};

use base64::Engine;
use base64::prelude::BASE64_STANDARD;
use dioxus::prelude::*;
use evalora_domain::api::{Me, Membership, Project};
use evalora_domain::rbac::Permission;
use evalora_domain::{Role, Theme, ValidationErrors};
use serde::de::DeserializeOwned;
use uuid::Uuid;

use crate::api::{Api, Failure, Outcome};
use crate::components::{Button, Empty, Icon, Look, Skeleton};
use crate::js;
use crate::links::Link;

#[derive(Clone, PartialEq)]
pub enum Auth {
    /// Asking the server whether this device is still signed in.
    Checking,
    SignedOut,
    SignedIn(Me),
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Good,
    Bad,
}

#[derive(Clone, PartialEq)]
pub struct Toast {
    pub id: u32,
    pub tone: Tone,
    pub text: String,
}

#[derive(Clone, Copy, PartialEq)]
pub struct App {
    pub api: Api,
    pub auth: Signal<Auth>,
    org: Signal<Option<Uuid>>,
    /// The project that lists and totals are limited to.
    pub project: Signal<Option<Uuid>>,
    pub projects: Signal<Vec<Project>>,
    pub toasts: Signal<Vec<Toast>>,
    /// Where to go after signing in.
    pub next: Signal<Option<String>>,
    /// A link to follow.
    pub link: Signal<Option<Link>>,
    /// Set once the previous visit is restored.
    pub started: Signal<bool>,
    /// Whether anyone ever chose a server, or it is still the built-in suggestion.
    pub chosen: Signal<bool>,
}

impl App {
    pub fn new() -> Self {
        Self {
            api: Api::new(),
            auth: Signal::new(Auth::Checking),
            org: Signal::new(None),
            project: Signal::new(None),
            projects: Signal::new(Vec::new()),
            // `toast` changes it from the root scope.
            toasts: Signal::new_in_scope(Vec::new(), ScopeId::ROOT),
            next: Signal::new(None),
            link: Signal::new(None),
            started: Signal::new(false),
            chosen: Signal::new(false),
        }
    }

    /// Restores the previous visit: theme, organization, project and sign-in.
    pub async fn start(mut self) {
        let saved =
            |key: &'static str| async move { js::ask::<Option<String>>("get", [key]).await.flatten() };
        if let Some(theme) = saved("theme").await {
            js::tell("theme", [theme]);
        }
        if let Some(server) = saved("server").await {
            self.api.base.set(server);
            self.chosen.set(true);
        }
        self.org.set(saved("org").await.and_then(|id| id.parse().ok()));
        self.project.set(saved("project").await.and_then(|id| id.parse().ok()));
        // A link may lead elsewhere, so it does not wait for this server's answer.
        self.started.set(true);
        self.restore().await;
    }

    /// Uses the sign-in that this device has for the current server, if any.
    async fn restore(mut self) {
        let server = self.api.base.peek().clone();
        let restored = self.api.renew(None).await;
        if *self.api.base.peek() != server {
            return;
        }
        match restored {
            Ok(true) => {
                if let Err(failure) = self.load_me().await {
                    self.auth.set(Auth::SignedOut);
                    self.fail(&failure);
                }
            }
            Ok(false) => self.auth.set(Auth::SignedOut),
            Err(failure) => {
                self.auth.set(Auth::SignedOut);
                self.fail(&failure);
            }
        }
    }

    /// Moves to another server. Its own sign-in is used again.
    pub async fn connect(mut self, server: String) {
        self.auth.set(Auth::Checking);
        self.projects.set(Vec::new());
        self.api.connect(server);
        self.chosen.set(true);
        self.restore().await;
    }

    pub async fn load_me(mut self) -> Outcome<()> {
        let me: Me = self.api.get("/me").await?;
        js::tell("theme", [me.theme]);
        let selected = *self.org.peek();
        if !me.organizations.iter().any(|org| Some(org.id) == selected) {
            self.org.set(me.organizations.first().map(|org| org.id));
            self.project.set(None);
        }
        // First the projects: once signed in, the screen that waits for this is gone,
        // and its unfinished work with it.
        let projects = self.load_projects().await;
        self.auth.set(Auth::SignedIn(me));
        projects
    }

    pub async fn load_projects(mut self) -> Outcome<()> {
        let org = self.org.peek().unwrap_or_default();
        let projects: Vec<Project> = self.api.get(&format!("/orgs/{org}/projects")).await?;
        let selected = *self.project.peek();
        if selected.is_some() && !projects.iter().any(|project| Some(project.id) == selected) {
            self.project.set(None);
        }
        self.projects.set(projects);
        Ok(())
    }

    pub async fn sign_out(mut self) {
        self.api.sign_out().await;
        self.projects.set(Vec::new());
        self.next.set(Some("/dashboard".into()));
        self.auth.set(Auth::SignedOut);
    }

    /// The signed-in person. Screens inside the shell always have one.
    pub fn me(self) -> Option<Me> {
        match &*self.auth.read() {
            Auth::SignedIn(me) => Some(me.clone()),
            _ => None,
        }
    }

    pub fn org(self) -> Uuid {
        self.org.read().unwrap_or_default()
    }

    pub fn membership(self) -> Option<Membership> {
        let org = self.org();
        self.me()?.organizations.into_iter().find(|membership| membership.id == org)
    }

    pub fn select_org(mut self, id: Uuid) {
        self.org.set(Some(id));
        self.select_project(None);
        self.projects.set(Vec::new());
        js::tell("set", ("org", id));
        spawn(async move {
            if let Err(failure) = self.load_projects().await {
                self.fail(&failure);
            }
        });
    }

    /// The selected project for a query string, or nothing for all of them.
    pub fn project_filter(self) -> String {
        (*self.project.read()).map(|id| id.to_string()).unwrap_or_default()
    }

    pub fn select_project(mut self, id: Option<Uuid>) {
        self.project.set(id);
        js::tell("set", ("project", id));
    }

    /// Whether to show a control. The server checks again and has the last word.
    pub fn can(self, permission: Permission) -> bool {
        self.membership().is_some_and(|membership| membership.role.can(permission))
    }

    pub fn role(self) -> Role {
        self.membership().map_or(Role::Member, |membership| membership.role)
    }

    /// The same as `can`, or a role in one of the projects that allows it.
    pub fn can_somewhere(self, permission: Permission) -> bool {
        self.can(permission) || self.projects.read().iter().any(|project| project.role.can(permission))
    }

    pub fn is_dark(self) -> bool {
        self.me().is_none_or(|me| me.theme == Theme::Dark)
    }

    pub fn toast(mut self, tone: Tone, text: impl Into<String>) {
        static NEXT: AtomicU32 = AtomicU32::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        self.toasts.write().push(Toast { id, tone, text: text.into() });
        // Tied to the root, so leaving a screen does not keep its toast forever.
        dioxus::core::Runtime::current().spawn(ScopeId::ROOT, async move {
            js::sleep(if tone == Tone::Bad { 9_000 } else { 4_000 }).await;
            self.toasts.write().retain(|toast| toast.id != id);
        });
    }

    pub fn done(self, text: impl Into<String>) {
        self.toast(Tone::Good, text);
    }

    pub fn fail(self, failure: &Failure) {
        self.toast(Tone::Bad, failure.message.clone());
    }

    /// Gives the person a file in the way their system does that.
    pub fn save(self, name: &'static str, kind: impl Into<String>, bytes: impl AsRef<[u8]>) {
        let file = (name, kind.into(), BASE64_STANDARD.encode(bytes));
        spawn(async move {
            match js::ask::<String>("save", file).await {
                Some(done) if done.is_empty() => {}
                Some(done) => self.done(done),
                None => self.toast(Tone::Bad, "The file could not be saved on this device."),
            }
        });
    }

    pub fn copy(self, text: String, what: &'static str) {
        spawn(async move {
            match js::ask::<bool>("copy", [text]).await {
                Some(true) => self.done(format!("{what} copied.")),
                _ => self.toast(Tone::Bad, "Copying is blocked here. Select the text and copy it instead."),
            }
        });
    }
}

pub fn use_app() -> App {
    use_context::<App>()
}

/// Data from the server that reloads when anything its path reads changes.
pub struct Fetch<T: 'static>(Resource<Outcome<T>>);

impl<T> Clone for Fetch<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Fetch<T> {}

impl<T> PartialEq for Fetch<T> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

pub fn use_fetch<T: DeserializeOwned + 'static>(path: impl Fn() -> String + 'static) -> Fetch<T> {
    let app = use_app();
    Fetch(use_resource(move || {
        let path = path();
        async move { app.api.get(&path).await }
    }))
}

impl<T: Clone + 'static> Fetch<T> {
    pub fn reload(mut self) {
        self.0.restart();
    }

    pub fn value(self) -> Option<T> {
        self.0.read().as_ref().and_then(|result| result.as_ref().ok()).cloned()
    }

    /// Shows a changed value without asking the server again.
    pub fn set(self, value: T) {
        let mut resource = self.0;
        resource.set(Some(Ok(value)));
    }

    /// Placeholders while loading, an explanation after a failure, and the data otherwise.
    pub fn view(self, show: impl FnOnce(T) -> Element) -> Element {
        let state = self.0.read().clone();
        match state {
            None => rsx! { Skeleton {} },
            Some(Ok(value)) => show(value),
            Some(Err(failure)) => rsx! {
                Empty { icon: Icon::Alert, title: "This could not be loaded", text: failure.message,
                    Button { look: Look::Secondary, icon: Icon::Refresh, onclick: move |_| self.reload(), "Try again" }
                }
            },
        }
    }
}

/// One form or button action: it runs once at a time and keeps its errors.
#[derive(Clone, Copy, PartialEq)]
pub struct Action {
    pub busy: Signal<bool>,
    failure: Signal<Option<Failure>>,
}

pub fn use_action() -> Action {
    Action { busy: use_signal(|| false), failure: use_signal(|| None) }
}

impl Action {
    pub fn run(mut self, work: impl Future<Output = Outcome<()>> + 'static) {
        if *self.busy.peek() {
            return;
        }
        self.busy.set(true);
        self.failure.set(None);
        spawn(async move {
            let result = work.await;
            self.busy.set(false);
            if let Err(failure) = result {
                self.failure.set(Some(failure));
            }
        });
    }

    pub fn reject(mut self, failure: Failure) {
        self.failure.set(Some(failure));
    }

    pub fn errors(self) -> ValidationErrors {
        self.failure.read().as_ref().map(|failure| failure.fields.clone()).unwrap_or_default()
    }

    pub fn field(self, name: &str) -> Option<String> {
        self.failure.read().as_ref().and_then(|failure| failure.fields.get(name)).cloned()
    }

    /// The message to show next to the action itself.
    pub fn message(self) -> Option<String> {
        self.failure.read().as_ref().map(|failure| failure.message.clone())
    }

    pub fn clear(mut self) {
        self.failure.set(None);
    }
}

/// Edits a value owned by a parent, which hears about every change.
pub struct Editing<T: 'static> {
    value: CopyValue<T>,
    onchange: EventHandler<T>,
}

impl<T> Clone for Editing<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for Editing<T> {}

pub fn use_editing<T: Clone>(value: &T, onchange: EventHandler<T>) -> Editing<T> {
    let mut latest = use_hook(|| CopyValue::new(value.clone()));
    latest.set(value.clone());
    Editing { value: latest, onchange }
}

impl<T: Clone> Editing<T> {
    pub fn change(self, edit: impl FnOnce(&mut T)) {
        let mut value = self.value.peek().clone();
        edit(&mut value);
        self.onchange.call(value);
    }
}
