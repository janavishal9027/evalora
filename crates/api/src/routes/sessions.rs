use axum::Json;
use axum::extract::ws::{Message as Frame, WebSocket};
use axum::extract::{Path, Query, State, WebSocketUpgrade};
use axum::http::StatusCode;
use axum::response::Response;
use evalora_database::SessionFilter;
use evalora_domain::api::{Page, ReviewRequest, SessionDetail, SessionSummary};
use evalora_domain::rbac::Permission;
use evalora_domain::{Channel, SessionStatus};
use futures::{SinkExt, StreamExt};
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc::UnboundedReceiver;
use uuid::Uuid;

use super::download;
use crate::error::{ApiError, ApiResult};
use crate::extract::{Actor, Body, SOCKET_PROTOCOL};
use crate::openapi::{Endpoint, delete, get, post, put};
use crate::policy::{On, scope};
use crate::rooms::Peer;
use crate::state::AppState;

pub fn endpoints() -> Vec<Endpoint> {
    vec![
        get("/orgs/{org}/sessions", "List interview sessions", list)
            .query::<ListQuery>()
            .returns::<Page<SessionSummary>>(),
        get("/sessions/{id}", "Read a session with its transcript, answers and report", read)
            .returns::<SessionDetail>(),
        delete("/sessions/{id}", "Delete a session and its recordings", remove),
        post("/sessions/{id}/evaluate", "Queue a new AI evaluation", evaluate),
        put("/sessions/{id}/review", "Record a person's decision", review)
            .body::<ReviewRequest>()
            .returns::<SessionDetail>(),
        get("/sessions/{id}/recordings/{recording}", "Download a recording segment", recording),
        get(
            "/sessions/{id}/observe",
            "Watch a video interview live (WebSocket signalling for WebRTC)",
            observe,
        ),
    ]
}

#[derive(Deserialize, JsonSchema)]
struct ListQuery {
    #[serde(default)]
    search: String,
    #[serde(default)]
    project_id: Option<Uuid>,
    #[serde(default)]
    interview_id: Option<Uuid>,
    #[serde(default)]
    candidate_id: Option<Uuid>,
    #[serde(default)]
    status: Option<SessionStatus>,
    #[serde(default)]
    channel: Option<Channel>,
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    offset: Option<i64>,
}

async fn list(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
    Query(query): Query<ListQuery>,
) -> ApiResult<Json<Page<SessionSummary>>> {
    state.member(&actor, org).await?;
    let filter = SessionFilter {
        search: query.search,
        project_id: query.project_id,
        interview_id: query.interview_id,
        candidate_id: query.candidate_id,
        status: query.status,
        channel: query.channel,
        limit: query.limit.unwrap_or(20).clamp(1, 100),
        offset: query.offset.unwrap_or(0).max(0),
    };
    Ok(Json(state.db().sessions(scope(&actor, org, Permission::ViewCandidates), &filter).await?))
}

async fn read(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
) -> ApiResult<Json<SessionDetail>> {
    state.require(&actor, On::Session(id), Permission::ViewCandidates).await?;
    Ok(Json(state.db().session_detail(id).await?))
}

async fn remove(State(state): State<AppState>, actor: Actor, Path(id): Path<Uuid>) -> ApiResult<StatusCode> {
    let access = state.require(&actor, On::Session(id), Permission::ManageCandidates).await?;
    let files = state.db().delete_session(id).await?;
    state.services().storage.delete_all(files).await;
    state.audit(&actor, Some(access.organization_id), "session.deleted", ("session", Some(id))).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn evaluate(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
) -> ApiResult<StatusCode> {
    let access = state.require(&actor, On::Session(id), Permission::ReviewSessions).await?;
    state.db().request_evaluation(id).await?;
    state.audit(&actor, Some(access.organization_id), "session.evaluated", ("session", Some(id))).await;
    Ok(StatusCode::ACCEPTED)
}

async fn review(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
    Body(input): Body<ReviewRequest>,
) -> ApiResult<Json<SessionDetail>> {
    let access = state.require(&actor, On::Session(id), Permission::ReviewSessions).await?;
    if input.notes.chars().count() > 5_000 {
        return Err(ApiError::field("notes", "Use 5000 characters or fewer."));
    }
    state.db().review_session(id, actor.user_id, input.decision, input.notes.trim()).await?;
    state.audit(&actor, Some(access.organization_id), "session.reviewed", ("session", Some(id))).await;
    Ok(Json(state.db().session_detail(id).await?))
}

async fn recording(
    State(state): State<AppState>,
    actor: Actor,
    Path((id, recording)): Path<(Uuid, Uuid)>,
) -> ApiResult<Response> {
    let access = state.require(&actor, On::Session(id), Permission::ViewCandidates).await?;
    let stored = state.db().recording(recording).await?;
    if stored.session_id != id {
        return Err(ApiError::NotFound);
    }
    state.audit(&actor, Some(access.organization_id), "recording.viewed", ("session", Some(id))).await;
    let extension = if stored.content_type.ends_with("mp4") { "mp4" } else { "webm" };
    download(&state, &stored.storage_key, &stored.content_type, &format!("recording.{extension}")).await
}

async fn observe(
    State(state): State<AppState>,
    actor: Actor,
    Path(id): Path<Uuid>,
    upgrade: WebSocketUpgrade,
) -> ApiResult<Response> {
    let access = state.require(&actor, On::Session(id), Permission::ViewCandidates).await?;
    state.audit(&actor, Some(access.organization_id), "session.observed", ("session", Some(id))).await;
    Ok(upgrade.protocols([SOCKET_PROTOCOL]).max_message_size(64 * 1024).on_upgrade(
        move |socket| async move {
            let (peer, inbox) = state.0.rooms.join_observer(id);
            signal(&state, id, Peer::Observer(peer), inbox, socket).await;
            state.0.rooms.leave(id, peer);
        },
    ))
}

/// Carries WebRTC signalling for one connection until it closes.
pub async fn signal(
    state: &AppState,
    session: Uuid,
    peer: Peer,
    mut inbox: UnboundedReceiver<Value>,
    socket: WebSocket,
) {
    #[derive(Deserialize)]
    struct Incoming {
        #[serde(default)]
        peer: Option<u64>,
        data: Value,
    }
    let (mut sink, mut stream) = socket.split();
    let ready = json!({ "type": "ready", "ice_servers": state.config().ice_servers });
    if sink.send(Frame::Text(ready.to_string().into())).await.is_err() {
        return;
    }
    let mut ping = tokio::time::interval(std::time::Duration::from_secs(20));
    loop {
        let outgoing = tokio::select! {
            message = inbox.recv() => match message {
                Some(message) => Frame::Text(message.to_string().into()),
                None => break,
            },
            _ = ping.tick() => Frame::Ping(Vec::new().into()),
            frame = stream.next() => match frame {
                Some(Ok(Frame::Text(text))) => {
                    if let Ok(Incoming { peer: to, data }) = serde_json::from_str(&text) {
                        state.0.rooms.relay(session, peer, to, data);
                    }
                    continue;
                }
                Some(Ok(Frame::Close(_)) | Err(_)) | None => break,
                Some(Ok(_)) => continue,
            },
        };
        if sink.send(outgoing).await.is_err() {
            break;
        }
    }
}
