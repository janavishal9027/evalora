//! What a browser shows for Evalora's links. Mail programs and chats open only
//! web addresses, so every link is one, and these pages hand it to the app.

use axum::Router;
use axum::extract::State;
use axum::http::{StatusCode, Uri, header};
use axum::response::{Html, IntoResponse, Response};
use axum::routing::get;
use url::form_urlencoded;

use crate::error::ApiError;
use crate::state::AppState;

/// The address type that the installed apps register for.
const APP_LINK: &str = "evalora://open?link=";

pub fn router() -> Router<AppState> {
    Router::new().route("/", get(home)).fallback(link)
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// The heading and one sentence for a link, or `None` when it is not one of ours.
fn words(path: &str, query: &str) -> Option<(&'static str, &'static str)> {
    let mut parts = path.trim_start_matches('/').split('/');
    Some(match parts.next()? {
        "i" | "invite" => ("You're invited to an interview", "The interview takes place in the Evalora app."),
        "join" => ("You're invited to a team", "Open Evalora to accept the invitation."),
        "reset-password" => ("Choose a new password", "Open Evalora to set it. The link works once."),
        "verify-email" => ("Confirm your email address", "Open Evalora to finish."),
        "signed-in" if query.starts_with("error=") => {
            ("Signing in didn't work", "Go back to Evalora and try again, or use your email and password.")
        }
        "signed-in" => ("Almost done", "Go back to Evalora to finish signing in."),
        "dashboard" | "interviews" | "sessions" | "candidates" | "practices" | "questions" | "answers"
        | "projects" | "settings" | "support" | "profile" | "login" | "register" => {
            ("Open this in Evalora", "This page is part of the Evalora app.")
        }
        _ => return None,
    })
}

async fn link(State(state): State<AppState>, uri: Uri) -> Response {
    let query = uri.query().unwrap_or_default();
    let Some((title, text)) = words(uri.path(), query) else { return ApiError::NotFound.into_response() };
    let address = state.link(uri.path_and_query().map_or("/", |path| path.as_str()));
    let app_link =
        format!("{APP_LINK}{}", form_urlencoded::byte_serialize(address.as_bytes()).collect::<String>());
    // The app was open a moment ago, so it is certainly there to return to.
    let returning = uri.path() == "/signed-in" && !query.starts_with("error=");
    let refresh = if returning {
        format!(r#"<meta http-equiv="refresh" content="0;url={}">"#, escape(&app_link))
    } else {
        String::new()
    };
    let body = format!(
        r#"<p><a class="button" href="{}">Open in Evalora</a></p>
        {}
        <h2>Nothing happens?</h2>
        <p>Open Evalora yourself, choose <strong>Open a link</strong>, and paste this:</p>
        <code>{}</code>"#,
        escape(&app_link),
        downloads(&state),
        escape(&address)
    );
    page(title, text, &body, &refresh)
}

async fn home(State(state): State<AppState>) -> Response {
    let body = format!(
        "<p>In the app, use this address as the Evalora server:</p><code>{}</code>{}",
        escape(&state.config().public_url),
        downloads(&state)
    );
    page("This is an Evalora server", "Evalora runs on Windows, Android and iPhone.", &body, "")
}

fn downloads(state: &AppState) -> String {
    let apps = &state.config().apps;
    let links: String =
        [("Windows", &apps.windows), ("Android", &apps.android), ("iPhone and iPad", &apps.ios)]
            .into_iter()
            .filter_map(|(name, link)| {
                let link = link.as_deref()?;
                Some(format!(r#"<li><a href="{}">Evalora for {name}</a></li>"#, escape(link)))
            })
            .collect();
    let list = if links.is_empty() {
        "<p>Ask the person who sent you here for it.</p>".into()
    } else {
        format!("<ul>{links}</ul>")
    };
    format!("<h2>Don't have the app yet?</h2>{list}")
}

const STYLE: &str = "\
    :root{color-scheme:dark light;--back:#1d1a16;--card:#262219;--ink:#f1ece3;--soft:#b3a999;--line:#3b3529;--accent:#e8835f;--on:#391810}\
    @media (prefers-color-scheme:light){:root{--back:#f5f2eb;--card:#fff;--ink:#2b2722;--soft:#6b645a;--line:#ddd6c9;--accent:#b04e31;--on:#fff}}\
    body{margin:0;min-height:100vh;display:grid;place-items:center;background:var(--back);color:var(--ink);font:16px/1.5 system-ui,sans-serif}\
    main{box-sizing:border-box;width:min(30rem,100% - 2rem);margin:2rem 0;padding:2rem;background:var(--card);border:1px solid var(--line);border-radius:14px}\
    h1{margin:1.5rem 0 .5rem;font-size:1.5rem;line-height:1.25}h2{margin:2rem 0 .25rem;font-size:1rem}p{margin:.25rem 0}p,li{color:var(--soft)}ul{margin:.25rem 0;padding-left:1.25rem}\
    a{color:var(--accent)}.brand{font-weight:600;color:var(--ink);letter-spacing:.02em}\
    .button{display:block;margin-top:1.5rem;padding:.75rem 1rem;border-radius:8px;background:var(--accent);color:var(--on);text-align:center;font-weight:600;text-decoration:none}\
    a:focus-visible{outline:2px solid var(--accent);outline-offset:3px}\
    code{display:block;margin-top:.5rem;padding:.75rem;border:1px solid var(--line);border-radius:8px;overflow-wrap:anywhere;user-select:all;font-size:.875rem}";

/// The links hold one-time tokens, so no cache may keep the page.
fn page(title: &str, text: &str, body: &str, head: &str) -> Response {
    let html = format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>{title} · Evalora</title>
        <meta name="viewport" content="width=device-width, initial-scale=1"><meta name="robots" content="noindex">
        {head}<style>{STYLE}</style></head>
        <body><main><p class="brand">Evalora</p><h1>{title}</h1><p>{text}</p>{body}</main></body></html>"#
    );
    (StatusCode::OK, [(header::CACHE_CONTROL, "no-store")], Html(html)).into_response()
}
