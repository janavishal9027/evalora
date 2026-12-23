//! Endpoints a candidate's session token can reach. The token identifies the
//! session, so none of these paths contain an ID.

use axum::Json;
use axum::body::Bytes;
use axum::extract::{DefaultBodyLimit, Query, State, WebSocketUpgrade};
use axum::http::header::{ACCEPT, CONTENT_TYPE};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Response};
use evalora_domain::api::{Answer, ExecutionResult, LiveSession, ReportEvent, RunCode, TurnRequest};
use evalora_domain::{Channel, MessageSource, Phase, RecordingKind};
use futures::channel::mpsc::unbounded;
use futures::{StreamExt, stream};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

use super::sessions::signal;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Body, SOCKET_PROTOCOL};
use crate::live::{Live, voice};
use crate::openapi::{Auth, Endpoint, get, post, put};
use crate::rooms::Peer;
use crate::state::AppState;

const RECORDING_LIMIT: usize = 64 * 1024 * 1024;

pub fn endpoints() -> Vec<Endpoint> {
    let endpoints = vec![
        get("/live", "The session's current state and transcript", view).returns::<LiveSession>(),
        post(
            "/live/turns",
            "Reply, skip or go back. Send `Accept: application/x-ndjson` to stream the interviewer's words",
            turn,
        )
        .body::<TurnRequest>()
        .returns::<LiveSession>(),
        put("/live/answer", "Save choices, code or a drawing for a question", save_answer)
            .query::<AnswerQuery>()
            .body::<Answer>(),
        post("/live/run-code", "Run code in the sandbox", run_code)
            .body::<RunCode>()
            .returns::<ExecutionResult>(),
        post("/live/events", "Report an integrity event", event).body::<ReportEvent>(),
        post("/live/recordings", "Upload the next recording segment", record)
            .query::<RecordingQuery>()
            .upload("video/webm")
            .with(|router| router.layer(DefaultBodyLimit::max(RECORDING_LIMIT))),
        post("/live/complete", "End the interview", complete).returns::<LiveSession>(),
        get("/live/voice", "Talk with the interviewer (WebSocket)", voice),
        get("/live/signal", "WebRTC signalling for live observers (WebSocket)", signalling),
    ];
    endpoints.into_iter().map(|endpoint| endpoint.auth(Auth::Session)).collect()
}

async fn view(State(state): State<AppState>, live: Live) -> ApiResult<Json<LiveSession>> {
    Ok(Json(state.live_view(&live).await?))
}

/// Streams one JSON object per line: `{"delta": "..."}` while the interviewer
/// speaks, then `{"session": {...}}` or `{"error": {...}}`.
async fn turn(
    State(state): State<AppState>,
    live: Live,
    headers: HeaderMap,
    Body(request): Body<TurnRequest>,
) -> ApiResult<Response> {
    let wants_stream = headers.get(ACCEPT).is_some_and(|accept| accept == "application/x-ndjson");
    if !wants_stream {
        state.turn(&live, &request, MessageSource::Text, None).await?;
        return Ok(Json(state.live_view(&live).await?).into_response());
    }
    let (sender, deltas) = unbounded();
    let (done, result) = tokio::sync::oneshot::channel();
    // Detached, so a candidate who loses the connection still gets their turn recorded.
    tokio::spawn(async move {
        let outcome = state.turn(&live, &request, MessageSource::Text, Some(&sender)).await;
        drop(sender);
        let line = match outcome {
            Ok(()) => match state.live_view(&live).await {
                Ok(session) => json!({ "session": session }),
                Err(error) => json!(error.body()),
            },
            Err(error) => {
                tracing::warn!(?error, "turn failed");
                json!(error.body())
            }
        };
        let _ = done.send(line);
    });
    let last =
        stream::once(async move { result.await.unwrap_or_else(|_| json!(ApiError::Unauthorized.body())) });
    let lines = deltas
        .map(|text| json!({ "delta": text }))
        .chain(last)
        .map(|line| Ok::<_, std::convert::Infallible>(format!("{line}\n")));
    Ok(([(CONTENT_TYPE, "application/x-ndjson")], axum::body::Body::from_stream(lines)).into_response())
}

#[derive(Deserialize, JsonSchema)]
struct AnswerQuery {
    /// The question the answer belongs to. The interviewer may have moved on since it was written.
    question: Option<Uuid>,
}

async fn save_answer(
    State(state): State<AppState>,
    live: Live,
    Query(query): Query<AnswerQuery>,
    Body(answer): Body<Answer>,
) -> ApiResult<StatusCode> {
    answer.validate()?;
    let id = match query.question {
        Some(id) => id,
        None => {
            let current = state.live_view(&live).await?.question;
            current.ok_or_else(|| ApiError::bad("There is no question to answer right now."))?.id
        }
    };
    let interview = state.db().interview(live.session.interview_id).await?.content;
    let question = interview.questions.iter().find(|question| question.id == Some(id));
    let options =
        question.ok_or_else(|| ApiError::bad("This question is not in the interview."))?.options.len();
    if answer.selected_options.iter().any(|i| usize::try_from(*i).map_or(true, |i| i >= options)) {
        return Err(ApiError::field("selected_options", "Unknown option."));
    }
    state.db().save_answer(live.session.id, id, &answer).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn run_code(
    State(state): State<AppState>,
    live: Live,
    Body(request): Body<RunCode>,
) -> ApiResult<Json<ExecutionResult>> {
    Ok(Json(state.run_code(&live, &request).await?))
}

/// Stored only when the candidate was told about monitoring and agreed to it.
async fn event(
    State(state): State<AppState>,
    live: Live,
    Body(event): Body<ReportEvent>,
) -> ApiResult<StatusCode> {
    let interview = state.db().interview(live.session.interview_id).await?;
    if interview.content.settings.integrity_enabled
        && live.session.monitoring_consent
        && live.session.phase != Phase::Completed
    {
        state.db().add_event(live.session.id, event.kind, &event.detail).await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, JsonSchema)]
struct RecordingQuery {
    kind: RecordingKind,
}

async fn record(
    State(state): State<AppState>,
    live: Live,
    Query(query): Query<RecordingQuery>,
    headers: HeaderMap,
    bytes: Bytes,
) -> ApiResult<StatusCode> {
    let interview = state.db().interview(live.session.interview_id).await?;
    if !interview.content.settings.recording_enabled || !live.session.monitoring_consent {
        return Err(ApiError::Forbidden);
    }
    let content_type = headers.get(CONTENT_TYPE).and_then(|value| value.to_str().ok()).unwrap_or_default();
    let container = content_type.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    let is_webm = bytes.starts_with(&[0x1a, 0x45, 0xdf, 0xa3]);
    let is_mp4 = bytes.get(4..8) == Some(b"ftyp");
    let genuine = match container.as_str() {
        "video/webm" | "audio/webm" => is_webm,
        "video/mp4" | "audio/mp4" => is_mp4,
        _ => false,
    };
    if !genuine {
        return Err(ApiError::bad("Recordings must be WebM or MP4."));
    }
    let id = live.session.id;
    let size = i64::try_from(bytes.len()).unwrap_or(i64::MAX);
    let segment = state.db().next_segment(id, query.kind).await?;
    let key = state.services().storage.put("recordings", bytes).await?;
    let saved = state.db().add_recording(id, query.kind, &key, &container, size, segment).await;
    if saved.is_err() {
        state.services().storage.delete_all(vec![key]).await;
    }
    saved?;
    Ok(StatusCode::CREATED)
}

async fn complete(State(state): State<AppState>, live: Live) -> ApiResult<Json<LiveSession>> {
    state.finish(&live).await?;
    Ok(Json(state.live_view(&live).await?))
}

async fn signalling(
    State(state): State<AppState>,
    live: Live,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    if live.session.channel != Channel::Video {
        return Err(ApiError::bad("Only video interviews can be observed."));
    }
    let session = live.session.id;
    Ok(upgrade.protocols([SOCKET_PROTOCOL]).max_message_size(64 * 1024).on_upgrade(
        move |socket| async move {
            let (id, inbox) = state.0.rooms.join_candidate(session);
            signal(&state, session, Peer::Candidate, inbox, socket).await;
            state.0.rooms.leave(session, id);
        },
    ))
}
