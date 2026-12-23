//! The Evalora HTTP and WebSocket API.

mod error;
mod extract;
mod live;
mod models;
mod openapi;
mod policy;
mod rate_limit;
mod rooms;
mod routes;
mod state;
mod worker;

use std::time::Duration;

use axum::extract::{DefaultBodyLimit, Request};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::Response;
use axum::{Router, middleware};
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};
use tower_http::cors::CorsLayer;
use tower_http::request_id::{MakeRequestUuid, PropagateRequestIdLayer, SetRequestIdLayer};
use tower_http::services::{ServeDir, ServeFile};
use tower_http::set_header::SetResponseHeaderLayer;
use tower_http::timeout::TimeoutLayer;
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tracing::Level;

pub use state::{AppState, Config, Credentials, IceServer, Services};
pub use worker::{run_worker, work_once};

const BODY_LIMIT: usize = 2 * 1024 * 1024;

/// What the web app may load. `unsafe-eval` is needed by Dioxus' JavaScript
/// bridge, `wasm-unsafe-eval` by WebAssembly, and jsDelivr serves the Monaco editor.
const CONTENT_SECURITY_POLICY: &str = "default-src 'self'; \
    script-src 'self' 'wasm-unsafe-eval' 'unsafe-eval' https://cdn.jsdelivr.net; \
    style-src 'self' 'unsafe-inline' https://cdn.jsdelivr.net; \
    font-src 'self' data: https://cdn.jsdelivr.net; img-src 'self' data: blob:; media-src 'self' blob:; \
    worker-src 'self' blob:; connect-src 'self' ws: wss: https://cdn.jsdelivr.net; \
    frame-ancestors 'none'; base-uri 'self'; form-action 'self'; object-src 'none'";

/// Names in `/assets` contain a hash of the content, so those files never change.
/// Browsers check everything else again, or a page could outlive its files.
async fn cache_rules(request: Request, next: Next) -> Response {
    let hashed = request.uri().path().starts_with("/assets/");
    let mut response = next.run(request).await;
    let rule = if hashed && response.status().is_success() {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    response.headers_mut().entry(header::CACHE_CONTROL).or_insert(HeaderValue::from_static(rule));
    response
}

pub fn router(state: AppState) -> Router {
    let config = state.config();
    let origins: Vec<HeaderValue> = config.allowed_origins.iter().filter_map(|o| o.parse().ok()).collect();
    let cors = CorsLayer::new()
        .allow_origin(origins)
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::DELETE])
        .allow_headers([header::AUTHORIZATION, header::CONTENT_TYPE, header::ACCEPT]);
    let request_id = HeaderName::from_static("x-request-id");
    let security = [
        (header::X_CONTENT_TYPE_OPTIONS, "nosniff"),
        (header::REFERRER_POLICY, "no-referrer"),
        (header::X_FRAME_OPTIONS, "DENY"),
        (header::CONTENT_SECURITY_POLICY, CONTENT_SECURITY_POLICY),
        (
            HeaderName::from_static("permissions-policy"),
            "camera=(self), microphone=(self), display-capture=(self), geolocation=()",
        ),
    ];

    let mut app = Router::new()
        .nest("/api/v1", routes::router(&state))
        .merge(routes::health())
        .layer(DefaultBodyLimit::max(BODY_LIMIT))
        .layer(cors)
        .with_state(state.clone());
    if let Some(directory) = &config.static_dir {
        // Unknown paths belong to the client-side router.
        let index = ServeFile::new(directory.join("index.html"));
        app = app.fallback_service(ServeDir::new(directory).precompressed_br().fallback(index));
        // A missing file is an error here, not a page. Old tabs ask for files of an earlier release.
        for folder in ["assets", "wasm"] {
            let files = ServeDir::new(directory.join(folder)).precompressed_br();
            app = app.nest_service(&format!("/{folder}"), files);
        }
        app = app.layer(middleware::from_fn(cache_rules));
    }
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
