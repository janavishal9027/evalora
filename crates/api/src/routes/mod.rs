mod answers;
mod auth;
mod candidates;
mod documents;
mod interviews;
mod live;
mod me;
mod oauth;
mod organizations;
mod practice;
mod projects;
mod public;
mod questions;
mod sessions;
mod settings;

use std::convert::Infallible;
use std::time::Duration;

use axum::body::Body as HttpBody;
use axum::extract::{Request, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router, middleware};
use futures::{Stream, StreamExt, stream};
use serde_json::Value;

use crate::error::{ApiError, ApiResult};
use crate::extract::ClientIp;
use crate::openapi::{self, Endpoint};
use crate::rate_limit::Bucket;
use crate::state::AppState;

fn groups() -> Vec<(&'static str, Vec<Endpoint>)> {
    vec![
        ("Authentication", [auth::endpoints(), oauth::endpoints()].into_iter().flatten().collect()),
        ("Account", me::endpoints()),
        ("Organizations", organizations::endpoints()),
        ("Organization settings", settings::endpoints()),
        ("Projects", projects::endpoints()),
        ("Interviews", [interviews::endpoints(), documents::endpoints()].into_iter().flatten().collect()),
        ("Questions", questions::endpoints()),
        ("Candidates", candidates::endpoints()),
        ("Sessions and reports", sessions::endpoints()),
        ("Taking an interview", [public::endpoints(), live::endpoints()].into_iter().flatten().collect()),
        ("Practice", practice::endpoints()),
        ("Answer bank", answers::endpoints()),
    ]
}

pub fn router(state: &AppState) -> Router<AppState> {
    let (router, document) = openapi::build(groups(), &state.config().public_url);
    router
        .route("/openapi.json", get(move || async move { Json(document) }))
        .fallback(|| async { ApiError::NotFound })
        .method_not_allowed_fallback(|| async { (StatusCode::METHOD_NOT_ALLOWED, "Method not allowed") })
        .layer(middleware::from_fn_with_state(state.clone(), general_limit))
        // Responses hold personal data, so no cache may keep them.
        .layer(middleware::map_response(|mut response: Response| async {
            response
                .headers_mut()
                .entry(header::CACHE_CONTROL)
                .or_insert(HeaderValue::from_static("no-store"));
            response
        }))
}

pub fn health() -> Router<AppState> {
    Router::new().route("/healthz", get(|| async { "ok" })).route(
        "/readyz",
        get(|State(state): State<AppState>| async move {
            match state.db().ping().await {
                Ok(()) => (StatusCode::OK, "ready"),
                Err(error) => {
                    tracing::error!(%error, "database is not reachable");
                    (StatusCode::SERVICE_UNAVAILABLE, "database unavailable")
                }
            }
        }),
    )
}

async fn general_limit(
    State(state): State<AppState>,
    ClientIp(ip): ClientIp,
    request: Request,
    next: Next,
) -> Response {
    match state.limit(Bucket::General, &ip) {
        Ok(()) => next.run(request).await,
        Err(error) => error.into_response(),
    }
}

/// Streams a stored file as a download, so a browser never renders it on our origin.
async fn download(state: &AppState, key: &str, content_type: &str, name: &str) -> ApiResult<Response> {
    let (size, stream) = state.services().storage.stream(key).await?;
    Response::builder()
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CONTENT_LENGTH, size)
        .header(header::CONTENT_DISPOSITION, format!("attachment; filename=\"{name}\""))
        .body(HttpBody::from_stream(stream))
        .map_err(ApiError::internal)
}

const JSON_LINES: &str = "application/x-ndjson";

fn wants_lines(headers: &HeaderMap) -> bool {
    headers.get(header::ACCEPT).is_some_and(|accept| accept == JSON_LINES)
}

/// Sends one JSON value per line as they come. An empty line in every quiet
/// stretch keeps proxies from closing the connection.
fn json_lines(values: impl Stream<Item = Value> + Send + 'static) -> Response {
    let lines = stream::unfold(Box::pin(values), |mut values| async {
        let line = match tokio::time::timeout(Duration::from_secs(15), values.next()).await {
            Ok(Some(value)) => format!("{value}\n"),
            Ok(None) => return None,
            Err(_) => "\n".into(),
        };
        Some((Ok::<_, Infallible>(line), values))
    });
    ([(header::CONTENT_TYPE, JSON_LINES)], HttpBody::from_stream(lines)).into_response()
}

/// The first file in a multipart form, with its name.
async fn uploaded_file(form: &mut axum::extract::Multipart) -> ApiResult<(String, axum::body::Bytes)> {
    while let Some(field) = form.next_field().await.map_err(|e| ApiError::bad(e.body_text()))? {
        if let Some(name) = field.file_name().map(str::to_owned) {
            let bytes = field.bytes().await.map_err(|e| ApiError::bad(e.body_text()))?;
            return Ok((name, bytes));
        }
    }
    Err(ApiError::bad("Choose a file to upload."))
}

/// Runs CPU-heavy work without blocking other requests.
async fn blocking<T: Send + 'static>(work: impl FnOnce() -> T + Send + 'static) -> ApiResult<T> {
    tokio::task::spawn_blocking(work).await.map_err(ApiError::internal)
}
