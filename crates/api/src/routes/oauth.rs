//! Google and GitHub sign-in with the authorization code flow and PKCE.
//!
//! The PKCE verifier and nonce stay in a signed, `HttpOnly` cookie, and only the
//! nonce travels through the provider. A callback is accepted only by the
//! browser that started it.
//!
//! The apps use the system browser for this. They send a challenge along, and the
//! browser ends on a link with a code that only the same app can exchange.

use axum::extract::{Path, Query, State};
use axum::http::header::{ACCEPT, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue};
use axum::response::{IntoResponse, Redirect, Response};
use evalora_database::NewUser;
use evalora_domain::validate::normalize_email;
use evalora_security::new_token;
use schemars::JsonSchema;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use url::Url;

use super::auth::challenge;
use crate::error::{ApiError, ApiResult};
use crate::extract::{ClientIp, cookie};
use crate::openapi::{Auth, Endpoint, get};
use crate::rate_limit::Bucket;
use crate::state::{AppState, Credentials};

const STATE_COOKIE: &str = "evalora_oauth";
const PATH: &str = "/api/v1/auth/oauth";

pub fn endpoints() -> Vec<Endpoint> {
    vec![
        get("/auth/oauth/{provider}/start", "Redirect to Google or GitHub to sign in", start)
            .query::<Start>()
            .auth(Auth::None),
        get("/auth/oauth/{provider}/callback", "Where Google or GitHub returns to", callback)
            .auth(Auth::None),
    ]
}

struct Provider<'a> {
    credentials: &'a Credentials,
    authorize: String,
    token: String,
    scope: &'static str,
}

fn provider<'a>(state: &'a AppState, name: &str) -> ApiResult<Provider<'a>> {
    let config = state.config();
    let hosts = &config.sign_in_hosts;
    let found = match name {
        "google" => config.google.as_ref().map(|credentials| Provider {
            credentials,
            authorize: hosts.google_authorize.clone(),
            token: hosts.google_token.clone(),
            scope: "openid email profile",
        }),
        "github" => config.github.as_ref().map(|credentials| Provider {
            credentials,
            authorize: format!("{}/authorize", hosts.github),
            token: format!("{}/access_token", hosts.github),
            scope: "read:user user:email",
        }),
        _ => None,
    };
    found.ok_or(ApiError::NotFound)
}

fn callback_url(state: &AppState, name: &str) -> String {
    state.link(&format!("{PATH}/{name}/callback"))
}

#[derive(Deserialize, JsonSchema)]
struct Start {
    /// The unpadded URL-safe Base64 of the SHA-256 of a secret that the app keeps.
    #[serde(default)]
    challenge: String,
}

async fn start(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Path(name): Path<String>,
    Query(query): Query<Start>,
) -> ApiResult<Response> {
    state.limit(Bucket::Credentials, &ip)?;
    let provider = provider(&state, &name)?;
    // 43 characters are 32 bytes in Base64.
    if query.challenge.len() != 43 {
        return Err(ApiError::bad("Start signing in from the Evalora app."));
    }
    let (nonce, verifier) = (new_token(), new_token());
    let mut url = Url::parse(&provider.authorize).map_err(ApiError::internal)?;
    url.query_pairs_mut()
        .append_pair("client_id", &provider.credentials.client_id)
        .append_pair("redirect_uri", &callback_url(&state, &name))
        .append_pair("response_type", "code")
        .append_pair("scope", provider.scope)
        .append_pair("state", &nonce)
        .append_pair("code_challenge", &challenge(&verifier))
        .append_pair("code_challenge_method", "S256");
    let signed = state.services().jwt.state(&name, &nonce, &verifier, &query.challenge);
    let cookie = state_cookie(&state, &signed.map_err(ApiError::internal)?, 600)?;
    Ok(([(SET_COOKIE, cookie)], Redirect::to(url.as_str())).into_response())
}

/// `Lax`, because the browser arrives at the callback from another site.
fn state_cookie(state: &AppState, value: &str, max_age: i64) -> ApiResult<HeaderValue> {
    let secure = if state.config().public_url.starts_with("https://") { "; Secure" } else { "" };
    let cookie =
        format!("{STATE_COOKIE}={value}; Path={PATH}; Max-Age={max_age}; HttpOnly; SameSite=Lax{secure}");
    HeaderValue::from_str(&cookie).map_err(ApiError::internal)
}

#[derive(Deserialize)]
struct Callback {
    #[serde(default)]
    code: String,
    #[serde(default)]
    state: String,
}

async fn callback(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Path(name): Path<String>,
    Query(query): Query<Callback>,
    headers: HeaderMap,
) -> ApiResult<Response> {
    state.limit(Bucket::Credentials, &ip)?;
    let clear = state_cookie(&state, "", 0)?;
    let target = match complete(&state, &name, &query, &headers).await {
        Ok(code) => format!("/signed-in?code={code}"),
        Err(error) => {
            tracing::warn!(?error, provider = name, "OAuth sign-in failed");
            "/signed-in?error=oauth".into()
        }
    };
    Ok(([(SET_COOKIE, clear)], Redirect::to(&state.link(&target))).into_response())
}

/// Finds or creates the person, and returns the code for their app.
async fn complete(state: &AppState, name: &str, query: &Callback, headers: &HeaderMap) -> ApiResult<String> {
    let claims = cookie(headers, STATE_COOKIE).and_then(|value| state.services().jwt.verify_state(value));
    let claims = claims
        .filter(|claims| claims.provider == name && claims.nonce == query.state && !query.code.is_empty())
        .ok_or(ApiError::Forbidden)?;
    let identity = identify(state, name, &query.code, &claims.verifier).await?;

    let db = state.db();
    let user = match db.find_oauth_user(name, &identity.id).await? {
        Some(user) => user,
        None => {
            let email = normalize_email(&identity.email);
            let user = match db.find_login(&email).await? {
                Some(existing) => {
                    if !existing.email_verified {
                        db.claim_unverified(existing.id).await?;
                    }
                    existing.id
                }
                None => {
                    let user = NewUser {
                        email: &email,
                        name: &identity.name,
                        password_hash: None,
                        email_verified: true,
                    };
                    db.create_user(user).await?
                }
            };
            db.link_oauth(user, name, &identity.id).await?;
            user
        }
    };
    state.app_code(user, &claims.challenge).await
}

struct Identity {
    id: String,
    /// Verified by the provider.
    email: String,
    name: String,
}

async fn identify(state: &AppState, name: &str, code: &str, verifier: &str) -> ApiResult<Identity> {
    #[derive(Deserialize)]
    struct Token {
        access_token: String,
    }
    #[derive(Deserialize)]
    struct Google {
        sub: String,
        email: String,
        email_verified: bool,
        name: Option<String>,
    }
    #[derive(Deserialize)]
    struct Github {
        id: u64,
        login: String,
        name: Option<String>,
    }
    #[derive(Deserialize)]
    struct GithubEmail {
        email: String,
        primary: bool,
        verified: bool,
    }

    let provider = provider(state, name)?;
    let http = &state.0.http;
    let form = [
        ("client_id", provider.credentials.client_id.as_str()),
        ("client_secret", &provider.credentials.client_secret),
        ("code", code),
        ("code_verifier", verifier),
        ("grant_type", "authorization_code"),
        ("redirect_uri", &callback_url(state, name)),
    ];
    let token: Token =
        fetch(http.post(&provider.token).header(ACCEPT, "application/json").form(&form)).await?;
    let hosts = &state.config().sign_in_hosts;
    if name == "google" {
        let user: Google = fetch(http.get(&hosts.google_user).bearer_auth(&token.access_token)).await?;
        if !user.email_verified {
            return Err(ApiError::Forbidden);
        }
        let name = user.name.unwrap_or_else(|| user.email.clone());
        return Ok(Identity { id: user.sub, email: user.email, name });
    }
    let user: Github =
        fetch(http.get(format!("{}/user", hosts.github_api)).bearer_auth(&token.access_token)).await?;
    let emails: Vec<GithubEmail> =
        fetch(http.get(format!("{}/user/emails", hosts.github_api)).bearer_auth(&token.access_token)).await?;
    let email = emails.into_iter().find(|e| e.primary && e.verified).ok_or(ApiError::Forbidden)?.email;
    Ok(Identity { id: user.id.to_string(), email, name: user.name.unwrap_or(user.login) })
}

async fn fetch<T: DeserializeOwned>(request: reqwest::RequestBuilder) -> ApiResult<T> {
    let failed = |error: reqwest::Error| ApiError::internal(error.without_url());
    request
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(failed)?
        .json()
        .await
        .map_err(failed)
}
