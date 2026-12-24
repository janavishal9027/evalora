//! Links from emails and messages. They are web addresses, whose page hands them
//! to the app as `evalora://open?link=<address>`. People can also paste them.

use std::sync::{LazyLock, Mutex, PoisonError};

use dioxus::prelude::*;
use futures::StreamExt;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use serde::Deserialize;
use url::{Position, Url};

use crate::api::Failure;
use crate::components::Confirm;
use crate::js;
use crate::route::Route;
use crate::state::{Auth, use_app};

/// A link can arrive from another thread, and before the first screen exists.
static WAITING: LazyLock<Waiting> = LazyLock::new(|| {
    let (sender, receiver) = unbounded();
    Waiting { sender, receiver: Mutex::new(Some(receiver)) }
});

struct Waiting {
    sender: UnboundedSender<String>,
    receiver: Mutex<Option<UnboundedReceiver<String>>>,
}

/// Shows what a link points at. The platform apps call this.
pub fn open_link(link: impl Into<String>) {
    // Fails only when the app is closing.
    let _ = WAITING.sender.unbounded_send(link.into());
}

#[derive(Debug, Clone, PartialEq)]
pub struct Link {
    /// The server that sent it, such as `https://evalora.example.com`.
    pub server: String,
    pub path: String,
}

impl Link {
    /// Reads a web address or an app link. `None` when it leads nowhere in Evalora.
    pub fn parse(text: &str) -> Option<Self> {
        let mut url = Url::parse(text.trim()).ok()?;
        if url.scheme() == "evalora" {
            let (_, link) = url.query_pairs().find(|(name, _)| name == "link")?;
            url = Url::parse(&link).ok()?;
        }
        if !matches!(url.scheme(), "https" | "http") {
            return None;
        }
        let path = &url[Position::BeforePath..Position::AfterQuery];
        match path.parse::<Route>() {
            // An interview in progress has no address: its token stays in the app.
            Ok(Route::NotFound { .. } | Route::LiveRoom {}) | Err(_) => None,
            Ok(_) => Some(Self { server: url.origin().ascii_serialization(), path: path.to_owned() }),
        }
    }
}

/// What the system asks of the app through its web view.
#[derive(Deserialize)]
#[serde(rename_all = "snake_case")]
enum System {
    Link(String),
    Back,
}

/// Follows links while the app runs. Everything else is drawn inside.
#[component]
pub fn Links() -> Element {
    let app = use_app();
    let navigator = use_navigator();
    let route = use_route::<Route>();
    let in_interview = use_memo(use_reactive!(|(route,)| matches!(route, Route::LiveRoom {})));
    let (mut link, mut next) = (app.link, app.next);
    let mut asking = use_signal(|| None::<Link>);

    use_future(move || async move {
        let receiver = WAITING.receiver.lock().unwrap_or_else(PoisonError::into_inner).take();
        let Some(mut receiver) = receiver else { return };
        while let Some(text) = receiver.next().await {
            match Link::parse(&text) {
                Some(found) => link.set(Some(found)),
                None => app.fail(&Failure::new("This link can't be opened in Evalora.")),
            }
        }
    });
    // Android's activity can reach the app only through its web view.
    use_future(move || async move {
        let mut heard = js::open("system", ());
        while let Ok(event) = heard.recv::<System>().await {
            match event {
                System::Link(link) => open_link(link),
                System::Back if *in_interview.peek() => {
                    app.fail(&Failure::new("Choose End to finish the interview."));
                }
                System::Back if navigator.can_go_back() => navigator.go_back(),
                System::Back => js::tell("leave", ()),
            }
        }
    });
    let follow = move |target: Link| {
        spawn(async move {
            if *app.api.base.peek() != target.server {
                app.connect(target.server).await;
            }
            if let Ok(route) = target.path.parse::<Route>() {
                let first_sign_in = route.needs_account() && *app.auth.peek() == Auth::SignedOut;
                next.set(first_sign_in.then_some(target.path));
                navigator.push(route);
            }
        });
    };
    use_effect(move || {
        // The saved server is known only after the start.
        let started = app.started.read();
        let Some(target) = link.read().clone().filter(|_| *started) else { return };
        link.set(None);
        if *in_interview.peek() {
            app.fail(&Failure::new("Finish this interview first, then open the link again."));
        } else if *app.api.base.peek() == target.server || !*app.chosen.peek() {
            follow(target);
        } else {
            asking.set(Some(target));
        }
    });
    rsx! {
        Outlet::<Route> {}
        if let Some(target) = asking() {
            // A link could lead to a copy of Evalora that collects passwords.
            Confirm {
                title: "Open another Evalora server?",
                text: "This link belongs to {target.server}. Continue only if you trust whoever sent it. You can come back to {app.api.base} on the sign-in page.",
                action: "Continue",
                onclose: move |()| asking.set(None),
                onconfirm: move |()| { asking.set(None); follow(target.clone()); },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn links_are_read_from_addresses_and_app_links() {
        let expected = Some(Link { server: "https://hire.example.com".into(), path: "/invite/abc".into() });
        assert_eq!(Link::parse(" https://hire.example.com/invite/abc\n"), expected);
        let wrapped = "evalora://open?link=https%3A%2F%2Fhire.example.com%2Finvite%2Fabc";
        assert_eq!(Link::parse(wrapped), expected);
        let local = Link::parse("http://localhost:8080/reset-password?token=a-b").unwrap();
        assert_eq!(
            (local.server.as_str(), local.path.as_str()),
            ("http://localhost:8080", "/reset-password?token=a-b")
        );
    }

    #[test]
    fn other_links_are_refused() {
        for text in [
            "",
            "hello",
            "https://hire.example.com/wp-admin",
            "https://hire.example.com/live",
            "evalora://open",
            "evalora://open?link=javascript%3Aalert(1)",
            "file:///C:/invite/abc",
        ] {
            assert_eq!(Link::parse(text), None, "{text}");
        }
    }
}
