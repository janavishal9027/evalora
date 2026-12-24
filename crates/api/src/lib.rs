//! The Evalora HTTP and WebSocket API.

mod error;
mod extract;
mod live;
mod models;
mod openapi;
mod pages;
mod policy;
mod rate_limit;
mod rooms;
mod routes;
mod state;
mod worker;

use std::time::Duration;

use axum::Router;
use axum::extract::{DefaultBodyLimit, Request};
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tracing::Level;

pub use state::{AppDownloads, AppState, Config, Credentials, IceServer, Services, SignInHosts};
pub use worker::{run_worker, work_once};

const BODY_LIMIT: usize = 2 * 1024 * 1024;

/// The few pages the server shows need nothing but their own styles.
const CONTENT_SECURITY_POLICY: &str = "default-src 'none'; style-src 'unsafe-inline'; frame-ancestors 'none'; base-uri 'none'; form-action 'none'";

pub fn router(state: AppState) -> Router {
    let config = state.config();
    let request_id = HeaderName::from_static("x-request-id");
    let security = [
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::CONTENT_SECURITY_POLICY, CONTENT_SECURITY_POLICY),
    ];

    // Pages of other sites can't read answers, because no origin is allowed to.
    let mut app = Router::new()
        .nest("/api/v1", routes::router(&state))
        .merge(routes::health())
        .merge(pages::router())
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .with_state(state.clone());
    for (name, value) in security {
        app = app.layer(SetResponseHeaderLayer::if_not_present(name, HeaderValue::from_static(value)));
    }
    if config.public_url.starts_with("https://") {
        app = app.layer(SetResponseHeaderLayer::if_not_present(
            header::STRICT_TRANSPORT_SECURITY,
            HeaderValue::from_static("max-age=31536000"),
        ));
    }
    // Compressing a stream would hold words back, and media is compressed already.
    let compressible = DefaultPredicate::new()
        .and(NotForContentType::const_new("application/x-ndjson"))
        .and(NotForContentType::const_new("video/"))
        .and(NotForContentType::const_new("audio/"));
    app.layer(CompressionLayer::new().compress_when(compressible))
        // Generation and evaluation wait for a language model, so this is generous.
        .layer(TimeoutLayer::with_status_code(StatusCode::GATEWAY_TIMEOUT, Duration::from_secs(300)))
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(|request: &Request| {
                    let id =
                        request.headers().get("x-request-id").and_then(|v| v.to_str().ok()).unwrap_or("");
                    // Only the path: query strings can hold one-time tokens.
                    tracing::info_span!("http", method = %request.method(), path = request.uri().path(), id)
                })
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        )
        .layer(PropagateRequestIdLayer::new(request_id.clone()))
        .layer(SetRequestIdLayer::new(request_id, MakeRequestUuid))
}
