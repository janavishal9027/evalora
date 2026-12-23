use axum::Json;
use axum::extract::State;
use axum::http::header::{ORIGIN, SET_COOKIE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use chrono::{Duration, Utc};
use evalora_database::{NewRefreshToken, NewUser, OneTimePurpose, Rotation};
use evalora_domain::Validator;
use evalora_domain::api::{
    AuthOptions, EmailRequest, LoginRequest, RefreshRequest, RegisterRequest, ResetPasswordRequest,
    TokenRequest, TokenResponse,
};
use evalora_domain::validate::normalize_email;
use evalora_security::{JwtKeys, hash_password, hash_token, new_token, verify_password};
use uuid::Uuid;

use super::blocking;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Body, ClientIp, Person, cookie, user_agent};
use crate::openapi::{Auth, Endpoint, get, post};
use crate::rate_limit::Bucket;
use crate::state::AppState;
use crate::worker::mail;

const REFRESH_COOKIE: &str = "evalora_refresh";
pub const COOKIE_PATH: &str = "/api/v1/auth";
const REFRESH_DAYS: i64 = 30;

pub fn endpoints() -> Vec<Endpoint> {
    vec![
        get("/auth/options", "Sign-in methods this server offers", options)
            .auth(Auth::None)
            .returns::<AuthOptions>(),
        post("/auth/register", "Create an account", register)
            .auth(Auth::None)
            .body::<RegisterRequest>()
            .returns::<TokenResponse>(),
        post("/auth/login", "Sign in with email and password", login)
            .auth(Auth::None)
            .body::<LoginRequest>()
            .returns::<TokenResponse>(),
        post("/auth/refresh", "Exchange a refresh token for new tokens", refresh)
            .auth(Auth::None)
            .body::<RefreshRequest>()
            .returns::<TokenResponse>(),
        post("/auth/logout", "Sign out this device", logout).auth(Auth::None).body::<RefreshRequest>(),
        post("/auth/verify-email", "Confirm an email address", verify_email)
            .auth(Auth::None)
            .body::<TokenRequest>(),
        post("/auth/resend-verification", "Send the confirmation email again", resend_verification),
        post("/auth/forgot-password", "Email a password reset link", forgot_password)
            .auth(Auth::None)
            .body::<EmailRequest>(),
        post("/auth/reset-password", "Choose a new password with an emailed token", reset_password)
            .auth(Auth::None)
            .body::<ResetPasswordRequest>(),
    ]
}

async fn options(State(state): State<AppState>) -> Json<AuthOptions> {
    let config = state.config();
    Json(AuthOptions {
        google: config.google.is_some(),
        github: config.github.is_some(),
        email_delivery: state.services().email_delivery,
    })
}

/// Desktop and mobile apps have no cookie jar, so they say who they are and
/// receive the refresh token in the body. Browsers are never given it in a form
/// that scripts can read: this header is refused by CORS and ignored on refresh.
fn is_native(headers: &HeaderMap) -> bool {
    headers.get("x-evalora-client").is_some_and(|value| value == "native")
}

impl AppState {
    fn refresh_cookie(&self, token: &str, max_age: i64) -> ApiResult<HeaderValue> {
        let secure = if self.config().public_url.starts_with("https://") { "; Secure" } else { "" };
        let cookie = format!(
            "{REFRESH_COOKIE}={token}; Path={COOKIE_PATH}; Max-Age={max_age}; HttpOnly; SameSite=Strict{secure}"
        );
        HeaderValue::from_str(&cookie).map_err(ApiError::internal)
    }

    /// Signs in a device and returns the cookie for its refresh token.
    pub(super) async fn sign_in_cookie(
        &self,
        user: Uuid,
        headers: &HeaderMap,
        ip: &str,
    ) -> ApiResult<HeaderValue> {
        let token = new_token();
        self.db().start_refresh_family(user, new_refresh(&token, headers, ip)).await?;
        self.refresh_cookie(&token, REFRESH_DAYS * 86_400)
    }

    async fn sign_in(&self, user: Uuid, headers: &HeaderMap, ip: &str) -> ApiResult<Response> {
        let token = new_token();
        let family = self.db().start_refresh_family(user, new_refresh(&token, headers, ip)).await?;
        self.tokens(user, family, token, is_native(headers))
    }

    fn tokens(&self, user: Uuid, family: Uuid, refresh: String, native: bool) -> ApiResult<Response> {
        let access_token = self.services().jwt.access(user, family).map_err(ApiError::internal)?;
        let expires_in = JwtKeys::ACCESS_SECONDS;
        if native {
            return Ok(Json(TokenResponse { access_token, expires_in, refresh_token: Some(refresh) })
                .into_response());
        }
        let cookie = self.refresh_cookie(&refresh, REFRESH_DAYS * 86_400)?;
        let body = TokenResponse { access_token, expires_in, refresh_token: None };
        Ok(([(SET_COOKIE, cookie)], Json(body)).into_response())
    }

    /// The cookie is sent automatically, so the request must come from our own pages.
    fn check_origin(&self, headers: &HeaderMap) -> ApiResult<()> {
        let origin = headers.get(ORIGIN).and_then(|value| value.to_str().ok()).ok_or(ApiError::Forbidden)?;
        let config = self.config();
        let trusted =
            config.public_url == origin || config.allowed_origins.iter().any(|allowed| allowed == origin);
        if trusted { Ok(()) } else { Err(ApiError::Forbidden) }
    }

    async fn send_verification(&self, user: Uuid, name: &str, email: &str) -> ApiResult<()> {
        let token = new_token();
        let message = evalora_notify::templates::verify_email(
            name,
            &self.link(&format!("/verify-email?token={token}")),
        );
        let (purpose, hash) = (OneTimePurpose::VerifyEmail, hash_token(&token));
        self.db()
            .create_one_time_token(user, purpose, &hash, Duration::hours(24), &mail(email, message))
            .await?;
        Ok(())
    }
}

fn new_refresh<'a>(token: &str, headers: &'a HeaderMap, ip: &'a str) -> NewRefreshToken<'a> {
    NewRefreshToken {
        hash: hash_token(token),
        user_agent: user_agent(headers),
        ip_address: ip,
        expires_at: Utc::now() + Duration::days(REFRESH_DAYS),
    }
}

pub async fn hash(password: String) -> ApiResult<String> {
    blocking(move || hash_password(&password))
        .await?
        .map_err(|error| ApiError::Internal(error.to_string().into()))
}

async fn register(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Body(input): Body<RegisterRequest>,
) -> ApiResult<Response> {
    state.limit(Bucket::Credentials, &ip)?;
    input.validate()?;
    let email = normalize_email(&input.email);
    let password_hash = hash(input.password).await?;
    let name = input.name.trim();
    let user = NewUser { email: &email, name, password_hash: Some(&password_hash), email_verified: false };
    let id = state.db().create_user(user).await?;
    state.send_verification(id, name, &email).await?;
    state.sign_in(id, &headers, &ip).await
}

async fn login(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Body(input): Body<LoginRequest>,
) -> ApiResult<Response> {
    let email = normalize_email(&input.email);
    state.limit(Bucket::Credentials, &ip)?;
    // Also by account, so guessing one password from many addresses is slow too.
    state.limit(Bucket::Credentials, &email)?;
    let login = state.db().find_login(&email).await?;
    let stored = login.as_ref().and_then(|login| login.password_hash.clone());
    // Runs even for unknown accounts, so timing does not reveal which emails exist.
    let correct = blocking(move || verify_password(&input.password, stored.as_deref())).await?;
    match login.filter(|_| correct) {
        Some(login) => state.sign_in(login.id, &headers, &ip).await,
        None => Err(ApiError::bad("The email or password is wrong.")),
    }
}

async fn refresh(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    headers: HeaderMap,
    Body(input): Body<RefreshRequest>,
) -> ApiResult<Response> {
    let (token, native) = match (input.refresh_token, cookie(&headers, REFRESH_COOKIE)) {
        (Some(token), _) => (token, true),
        (None, Some(token)) => {
            state.check_origin(&headers)?;
            (token.to_owned(), false)
        }
        (None, None) => return Err(ApiError::Unauthorized),
    };
    let next = new_token();
    match state.db().rotate_refresh(&hash_token(&token), new_refresh(&next, &headers, &ip)).await? {
        Rotation::Rotated { user, family } => state.tokens(user, family, next, native),
        Rotation::Replayed { user } => {
            tracing::warn!(%user, "a used refresh token was replayed, so its sign-in was revoked");
            Err(ApiError::Unauthorized)
        }
        Rotation::Invalid => Err(ApiError::Unauthorized),
    }
}

async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
    Body(input): Body<RefreshRequest>,
) -> ApiResult<Response> {
    let token = match (input.refresh_token, cookie(&headers, REFRESH_COOKIE)) {
        (Some(token), _) => Some(token),
        (None, Some(token)) => {
            state.check_origin(&headers)?;
            Some(token.to_owned())
        }
        (None, None) => None,
    };
    if let Some(token) = token {
        state.db().revoke_family_by_token(&hash_token(&token)).await?;
    }
    Ok((StatusCode::NO_CONTENT, [(SET_COOKIE, state.refresh_cookie("", 0)?)]).into_response())
}

async fn verify_email(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Body(input): Body<TokenRequest>,
) -> ApiResult<StatusCode> {
    state.limit(Bucket::Credentials, &ip)?;
    let user =
        state.db().consume_one_time_token(OneTimePurpose::VerifyEmail, &hash_token(&input.token)).await?;
    state.db().mark_verified(user.ok_or_else(expired_link)?).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn expired_link() -> ApiError {
    ApiError::bad("This link has expired or was already used. Request a new one.")
}

async fn resend_verification(State(state): State<AppState>, Person(actor): Person) -> ApiResult<StatusCode> {
    state.limit(Bucket::Credentials, &actor.user_id.to_string())?;
    let me = state.db().me(actor.user_id).await?.ok_or(ApiError::Unauthorized)?;
    if !me.email_verified {
        state.send_verification(me.id, &me.name, &me.email).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Always succeeds, so the response does not reveal which emails have accounts.
async fn forgot_password(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Body(input): Body<EmailRequest>,
) -> ApiResult<StatusCode> {
    state.limit(Bucket::Credentials, &ip)?;
    let email = normalize_email(&input.email);
    state.limit(Bucket::Credentials, &email)?;
    if let Some(login) = state.db().find_login(&email).await? {
        let token = new_token();
        let link = state.link(&format!("/reset-password?token={token}"));
        let message = mail(&email, evalora_notify::templates::reset_password(&login.name, &link));
        let (purpose, hash) = (OneTimePurpose::ResetPassword, hash_token(&token));
        state.db().create_one_time_token(login.id, purpose, &hash, Duration::hours(1), &message).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn reset_password(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    Body(input): Body<ResetPasswordRequest>,
) -> ApiResult<StatusCode> {
    state.limit(Bucket::Credentials, &ip)?;
    let mut validator = Validator::new();
    validator.password(&input.password, "password");
    validator.finish()?;
    let user =
        state.db().consume_one_time_token(OneTimePurpose::ResetPassword, &hash_token(&input.token)).await?;
    let user = user.ok_or_else(expired_link)?;
    state.db().set_password(user, &hash(input.password).await?, None).await?;
    // Receiving the email proves ownership of the address.
    state.db().mark_verified(user).await?;
    Ok(StatusCode::NO_CONTENT)
}
