//! The journeys in the requirements, over real HTTP and WebSockets.
#![allow(clippy::unwrap_used)]

mod support;

use std::time::Duration;

use futures::{SinkExt, StreamExt};
use reqwest::Method;
use serde_json::{Value, json};
use sqlx::PgPool;
use support::{App, question};
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn from_registration_to_a_reviewed_report(pool: PgPool) {
    let app = App::start(pool).await;
    let ana = app.register("Ana").await;
    app.add_provider(&ana).await;

    // Verify the email address, then sign in again.
    let link = app.mailed_link(&ana.email, "/verify-email?token=").await;
    let token = link.split("token=").nth(1).unwrap();
    app.post("/auth/verify-email", "", json!({ "token": token })).await;
    let login = json!({ "email": "ANA@example.com ", "password": "correct horse battery" });
    let token = app.post("/auth/login", "", login).await["access_token"].as_str().unwrap().to_owned();
    assert_eq!(app.get("/me", &token).await["email_verified"], true);

    // Generate, review and save an interview.
    let brief =
        json!({ "project_id": ana.project, "brief": "Java backend, 3 years, Kafka", "language": "en" });
    let draft = app.post(&format!("/orgs/{}/interviews/generate", ana.org), &token, brief).await;
    assert_eq!(draft["questions"].as_array().unwrap().len(), 2);
    let interviews = format!("/orgs/{}/interviews", ana.org);
    assert_eq!(app.get(&interviews, &token).await["total"], 0, "generation saves nothing");
    let interview = app.post(&interviews, &token, draft).await;
    let id = interview["id"].as_str().unwrap();
    let invite = json!({ "candidate_ids": [], "expires_in_days": 7 });
    assert_eq!(app.status(Method::POST, &format!("/interviews/{id}/invitations"), &token, invite).await, 422);
    app.put(&format!("/interviews/{id}/status"), &token, json!({ "status": "published" })).await;

    // Invite a candidate by email.
    let candidate = json!({ "name": "Cam", "email": "cam@example.com" });
    let candidate = app.post(&format!("/orgs/{}/candidates", ana.org), &token, candidate).await;
    let invite = json!({ "candidate_ids": [candidate["id"]], "expires_in_days": 7, "send_email": true });
    let invitations = app.post(&format!("/interviews/{id}/invitations"), &token, invite).await;
    let link = app.mailed_link("cam@example.com", "/invite/").await;
    assert_eq!(invitations[0]["link"], link);
    let secret = link.rsplit('/').next().unwrap();
    let page = app.get(&format!("/public/invitations/{secret}"), "").await;
    assert_eq!((&page["candidate_name"], &page["resumable"]), (&json!("Cam"), &json!(false)));

    // Take the interview.
    let start = json!({ "channel": "chat" });
    let access = app.post(&format!("/public/invitations/{secret}/sessions"), "", start.clone()).await;
    let session = access["token"].as_str().unwrap();
    let state = app.post("/live/turns", session, json!({})).await;
    assert_eq!((&state["phase"], state["messages"].as_array().unwrap().len()), (&json!("asking"), 1));
    assert!(state["question"].get("expected_answer").is_none() && !state.to_string().contains("Offsets"));
    let state = app.post("/live/turns", session, json!({ "content": "It was too vague" })).await;
    assert_eq!((&state["question_index"], &state["messages"][2]["is_follow_up"]), (&json!(0), &json!(true)));
    let state = app.post("/live/turns", session, json!({ "content": "I committed offsets manually." })).await;
    assert_eq!(state["question_index"], 1);

    // Losing the connection and opening the link again resumes in place, and ends the old token.
    let access = app.post(&format!("/public/invitations/{secret}/sessions"), "", start.clone()).await;
    assert_eq!(app.status(Method::GET, "/live", session, Value::Null).await, 401);
    let session = access["token"].as_str().unwrap();
    assert_eq!(app.get("/live", session).await["question_index"], 1);

    let board = json!({ "whiteboard": { "shapes": [] }, "code": "" });
    app.put("/live/answer", session, board).await;
    app.post("/live/turns", session, json!({ "action": "next" })).await;
    let state = app.post("/live/turns", session, json!({ "content": "Nothing to add" })).await;
    assert_eq!(state["status"], "completed");
    assert_eq!(app.status(Method::POST, "/live/turns", session, json!({ "content": "x" })).await, 409);
    let (status, _) =
        app.call(Method::POST, &format!("/public/invitations/{secret}/sessions"), "", start).await;
    assert_eq!(status, 409, "an invitation works for one interview");

    // The worker evaluates it.
    evalora_api::work_once(&app.state).await;
    let path = format!("/sessions/{}", access["session_id"].as_str().unwrap());
    let detail = app.get(&path, &token).await;
    let report = &detail["report"];
    assert_eq!((&report["status"], &report["overall_score"]), (&json!("ready"), &json!(7.5)));
    assert_eq!(report["scores"][1]["evidence"], json!(["committed offsets manually"]), "{report}");
    let review = json!({ "decision": "advance", "notes": "Strong" });
    let detail = app.put(&format!("{path}/review"), &token, review).await;
    assert_eq!(detail["report"]["reviewed_by"], "Ana");
    let candidate = app.get(&format!("/candidates/{}", candidate["id"].as_str().unwrap()), &token).await;
    assert_eq!(candidate["invitations"][0]["status"], "reviewed");
    app.mailed_link(&ana.email, &path).await;
    assert!(app.get("/notifications", &token).await["total"].as_i64().unwrap() >= 2);

    let dashboard = app.get(&format!("/orgs/{}/dashboard", ana.org), &token).await;
    assert_eq!((&dashboard["sessions"], &dashboard["average_score"]), (&json!(1), &json!(7.5)));

    // Practise the same interview.
    let practice = json!({ "interview_id": id, "channel": "chat", "resume_text": "Built Kafka consumers" });
    let practice = app.post("/practice-sessions", &token, practice).await;
    let path = format!("/practice-sessions/{}", practice["summary"]["id"].as_str().unwrap());
    let answer = json!({ "question_id": practice["questions"][0]["id"], "answer": "I built one." });
    let attempt = app.post(&format!("{path}/attempts"), &token, answer).await;
    assert_eq!(attempt["feedback"]["score"], 6.5);
    let suggest = json!({ "question_id": practice["questions"][0]["id"], "instruction": "shorter" });
    app.post(&format!("{path}/suggest"), &token, suggest).await;
    assert_eq!(app.get(&path, &token).await["summary"]["average_score"], 6.5);
    let dashboard = app.get(&format!("/orgs/{}/dashboard", ana.org), &token).await;
    assert_eq!(dashboard["sessions"], 1, "practice is not counted as an interview");
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn without_a_provider_the_script_runs_and_nothing_is_invented(pool: PgPool) {
    let app = App::start(pool).await;
    let ana = app.register("Ana").await;
    let interview = app.interview(&ana, json!([question("First?"), question("Second?")]), json!({})).await;
    let slug = interview["public_slug"].as_str().unwrap();
    let start = json!({ "name": "Cam", "channel": "chat" });
    let access = app.post(&format!("/public/interviews/{slug}/sessions"), "", start).await;
    let session = access["token"].as_str().unwrap();
    let state = app.post("/live/turns", session, json!({})).await;
    assert_eq!(state["scripted"], true);
    assert!(state["messages"][0]["content"].as_str().unwrap().contains("First?"));
    let state = app.post("/live/turns", session, json!({ "content": "An answer" })).await;
    assert!(state["messages"][2]["content"].as_str().unwrap().contains("Second?"));
    assert_eq!(app.status(Method::POST, "/live/turns", session, json!({ "content": "  " })).await, 422);
    let state = app.post("/live/turns", session, json!({ "action": "previous" })).await;
    assert_eq!(state["question_index"], 0);
    app.post("/live/complete", session, Value::Null).await;

    evalora_api::work_once(&app.state).await;
    let detail = app.get(&format!("/sessions/{}", access["session_id"].as_str().unwrap()), &ana.token).await;
    let report = &detail["report"];
    assert_eq!((&report["status"], &report["overall_score"]), (&json!("failed"), &Value::Null));
    assert!(report["error"].as_str().unwrap().contains("No AI provider"));

    let brief = json!({ "project_id": ana.project, "brief": "x", "language": "en" });
    let generate = format!("/orgs/{}/interviews/generate", ana.org);
    assert_eq!(app.status(Method::POST, &generate, &ana.token, brief).await, 503);
    let practice = json!({ "interview_id": interview["id"], "channel": "chat" });
    let practice = app.post("/practice-sessions", &ana.token, practice).await;
    assert_eq!(practice["coaching_available"], false);
    let answer = json!({ "question_id": practice["questions"][0]["id"], "answer": "Hi" });
    let path = format!("/practice-sessions/{}/attempts", practice["summary"]["id"].as_str().unwrap());
    assert_eq!(app.post(&path, &ana.token, answer).await["score"], Value::Null);
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn a_turn_streams_words_then_the_new_state(pool: PgPool) {
    let app = App::start(pool).await;
    let ana = app.register("Ana").await;
    app.add_provider(&ana).await;
    let interview = app.interview(&ana, json!([question("First?")]), json!({})).await;
    let path = format!("/interviews/{}/preview", interview["id"].as_str().unwrap());
    let access = app.post(&path, &ana.token, json!({ "channel": "chat" })).await;
    let request = app.request(Method::POST, "/live/turns", access["token"].as_str().unwrap());
    let response = request.header("accept", "application/x-ndjson").json(&json!({})).send().await.unwrap();
    let body = response.text().await.unwrap();
    let lines: Vec<Value> = body.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    let said: String = lines.iter().filter_map(|line| line["delta"].as_str()).collect();
    assert!(lines.len() > 3, "{body}");
    assert_eq!(said.trim(), "Thanks. Let us continue.");
    assert_eq!(lines.last().unwrap()["session"]["phase"], "asking");
    let sessions = app.get(&format!("/orgs/{}/sessions", ana.org), &ana.token).await;
    assert_eq!(sessions["total"], 0, "previews are not listed");
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn a_draft_streams_while_the_model_writes(pool: PgPool) {
    let app = App::start(pool).await;
    let ana = app.register("Ana").await;
    app.add_provider(&ana).await;
    let settings = json!({
        "ai_name": "Evalora", "ai_tone": "formal", "follow_up_depth": "light", "chat_enabled": true,
        "voice_enabled": false, "video_enabled": false, "invite_only": true, "anti_cheating_enabled": true,
    });
    let brief = json!({
        "project_id": ana.project, "brief": "Java backend", "language": "en", "target_minutes": 20,
        "resume_text": "Built a ledger at Acme", "settings": settings,
    });
    let generate = format!("/orgs/{}/interviews/generate", ana.org);
    let request = app.request(Method::POST, &generate, &ana.token);
    let response = request.header("accept", "application/x-ndjson").json(&brief).send().await.unwrap();
    assert_eq!(response.headers()["content-type"], "application/x-ndjson");
    let body = response.text().await.unwrap();
    let lines: Vec<Value> = body.lines().map(|line| serde_json::from_str(line).unwrap()).collect();
    let written: String = lines.iter().filter_map(|line| line["delta"].as_str()).collect();
    assert!(serde_json::from_str::<Value>(&written).unwrap()["questions"].is_array(), "{written}");
    let draft = &lines.last().unwrap()["interview"];
    assert_eq!(draft["title"], "Java Backend Developer");
    for (setting, value) in [
        ("ai_tone", json!("formal")),
        ("follow_up_depth", json!("light")),
        ("target_minutes", json!(20)),
        ("voice_enabled", json!(false)),
        ("anti_cheating_enabled", json!(true)),
    ] {
        assert_eq!(draft["settings"][setting], value, "the chosen settings are kept");
    }
    assert!(app.prompts.lock().unwrap().iter().any(|p| p.to_string().contains("Built a ledger at Acme")));

    let mut no_channel = brief.clone();
    no_channel["settings"]["chat_enabled"] = json!(false);
    assert_eq!(app.status(Method::POST, &generate, &ana.token, no_channel).await, 422);
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn people_are_added_and_followed_on_the_interview(pool: PgPool) {
    let app = App::start(pool).await;
    let ana = app.register("Ana").await;
    let mut optional = question("Anything else?");
    optional["is_required"] = json!(false);
    let interview = app.interview(&ana, json!([question("Q"), optional]), json!({})).await;
    assert_eq!(
        (&interview["questions"][0]["is_required"], &interview["questions"][1]["is_required"]),
        (&json!(true), &json!(false))
    );
    let id = interview["id"].as_str().unwrap();
    let known = json!({ "name": "Cam", "email": "cam@example.com" });
    let known = app.post(&format!("/orgs/{}/candidates", ana.org), &ana.token, known).await;

    // One new person, and one who is a candidate already.
    let people =
        json!([{ "name": "Dee", "email": "dee@example.com" }, { "name": "C.", "email": "CAM@example.com" }]);
    let add = json!({ "people": people, "expires_in_days": 7, "send_email": true });
    let invitations = app.post(&format!("/interviews/{id}/invitations"), &ana.token, add.clone()).await;
    assert_eq!(invitations.as_array().unwrap().len(), 2);
    app.mailed_link("dee@example.com", "/invite/").await;
    let bad = json!({ "people": [{ "name": "", "email": "nope" }], "expires_in_days": 7 });
    let (status, body) =
        app.call(Method::POST, &format!("/interviews/{id}/invitations"), &ana.token, bad).await;
    assert_eq!(status, 422);
    assert!(body["error"]["fields"]["people[0].email"].is_string(), "{body}");

    // Someone else uses the public link and finishes.
    let sessions = format!("/public/interviews/{}/sessions", interview["public_slug"].as_str().unwrap());
    let access = app.post(&sessions, "", json!({ "name": "Walter", "channel": "chat" })).await;
    app.post("/live/complete", access["token"].as_str().unwrap(), Value::Null).await;

    let path = format!("/interviews/{id}/participants");
    let list = app.get(&path, &ana.token).await;
    assert_eq!((&list["sessions"], &list["completed"], &list["total"]), (&json!(3), &json!(1), &json!(3)));
    assert_eq!(
        (&list["items"][0]["name"], &list["items"][0]["status"]),
        (&json!("Walter"), &json!("completed"))
    );
    assert_eq!(list["items"][0]["session"]["id"], access["session_id"]);
    assert_eq!(list["items"][0]["invitation"], Value::Null);
    let waiting = app.get(&format!("{path}?status=not_started&search=cam&days=7"), &ana.token).await;
    assert_eq!(
        (&waiting["total"], &waiting["sessions"]),
        (&json!(1), &json!(3)),
        "totals ignore the filters"
    );
    let cam = &waiting["items"][0];
    assert_eq!((&cam["name"], &cam["session"]), (&json!("Cam"), &Value::Null));
    assert_eq!(cam["invitation"]["candidate_id"], known["id"]);
    let link = cam["invitation"]["link"].as_str().unwrap();
    app.get(&format!("/public/invitations/{}", link.rsplit('/').next().unwrap()), "").await;

    let listed = app.get(&format!("/orgs/{}/interviews?sort=-sessions&days=1", ana.org), &ana.token).await;
    assert_eq!((&listed["total"], &listed["items"][0]["sessions"]), (&json!(1), &json!(3)));
    let invite_only = app.get(&format!("/orgs/{}/interviews?invite_only=true", ana.org), &ana.token).await;
    assert_eq!(invite_only["total"], 0);

    // Practice stays with the interview it belongs to.
    let practice = json!({ "interview_id": id, "channel": "chat" });
    app.post("/practice-sessions", &ana.token, practice).await;
    let practised = app.get(&format!("/practice-sessions?interview_id={id}"), &ana.token).await;
    assert_eq!(practised["total"], 1);
    let other = app.interview(&ana, json!([question("Q")]), json!({})).await;
    let other = format!("/practice-sessions?interview_id={}", other["id"].as_str().unwrap());
    assert_eq!(app.get(&other, &ana.token).await["total"], 0);
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn anti_cheating_is_announced_and_recorded(pool: PgPool) {
    let app = App::start(pool).await;
    let ana = app.register("Ana").await;
    let settings = json!({ "anti_cheating_enabled": true, "recording_enabled": true });
    let interview = app.interview(&ana, json!([question("Q")]), settings).await;
    let public = format!("/public/interviews/{}", interview["public_slug"].as_str().unwrap());
    let page = app.get(&public, "").await;
    assert_eq!((&page["anti_cheating_enabled"], &page["integrity_enabled"]), (&json!(true), &json!(true)));
    let start = |consent: bool| json!({ "name": "Cam", "channel": "chat", "consent": consent });
    let sessions = format!("{public}/sessions");
    assert_eq!(app.status(Method::POST, &sessions, "", start(false)).await, 422, "even for typed answers");
    let access = app.post(&sessions, "", start(true)).await;
    let session = access["token"].as_str().unwrap();
    app.post("/live/turns", session, json!({})).await;
    for kind in ["paste_blocked", "multiple_screens"] {
        app.post("/live/events", session, json!({ "kind": kind })).await;
    }
    let upload = app
        .request(Method::POST, "/live/recordings?kind=screen", session)
        .header("content-type", "video/webm")
        .body(&b"\x1a\x45\xdf\xa3data"[..]);
    assert_eq!(upload.send().await.unwrap().status(), 201);
    let path = format!("/sessions/{}", access["session_id"].as_str().unwrap());
    let detail = app.get(&path, &ana.token).await;
    assert_eq!(detail["events"].as_array().unwrap().len(), 2);
    assert_eq!(detail["recordings"][0]["kind"], "screen");
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn coding_choices_events_and_recordings(pool: PgPool) {
    let app = App::start(pool).await;
    let ana = app.register("Ana").await;
    let questions = json!([
        { "kind": "coding", "difficulty": "easy", "text": "Echo", "test_cases": [
            { "input": "1", "expected_output": "1" }, { "input": "2", "expected_output": "3", "is_hidden": true }] },
        { "kind": "single_choice", "difficulty": "easy", "text": "Pick",
          "options": [{ "label": "a", "is_correct": true }, { "label": "b" }] },
    ]);
    let settings = json!({ "integrity_enabled": true, "recording_enabled": true });
    let interview = app.interview(&ana, questions, settings).await;
    let sessions = format!("/public/interviews/{}/sessions", interview["public_slug"].as_str().unwrap());
    let start = |consent: bool| json!({ "name": "Cam", "channel": "video", "consent": consent });
    assert_eq!(app.status(Method::POST, &sessions, "", start(false)).await, 422, "consent comes first");
    let access = app.post(&sessions, "", start(true)).await;
    let session = access["token"].as_str().unwrap();
    let state = app.post("/live/turns", session, json!({})).await;
    assert_eq!(state["question"]["sample_cases"], json!([["1", "1"]]), "hidden cases stay hidden");

    let run = app.post("/live/run-code", session, json!({ "code": "x", "language": "python" })).await;
    assert_eq!((&run["cases"][0]["passed"], &run["cases"][1]["passed"]), (&json!(true), &json!(false)));
    assert_eq!(run["cases"][1]["actual_output"], "");
    // An answer on screen is enough. No message is needed.
    let state = app.post("/live/turns", session, json!({})).await;
    assert_eq!(state["question_index"], 1);
    assert!(!state.to_string().contains("is_correct"));
    let pick = |i: i32| json!({ "selected_options": [i] });
    assert_eq!(app.status(Method::PUT, "/live/answer", session, pick(7)).await, 422);
    app.put("/live/answer", session, pick(0)).await;
    // Autosaving may finish after the interviewer has moved on. The answer names its question.
    let late = format!("/live/answer?question={}", interview["questions"][0]["id"].as_str().unwrap());
    app.put(&late, session, json!({ "code": "late", "code_language": "python" })).await;
    let stranger = format!("/live/answer?question={}", uuid::Uuid::now_v7());
    assert_eq!(app.status(Method::PUT, &stranger, session, json!({})).await, 400);

    app.post("/live/events", session, json!({ "kind": "paste", "detail": "20 characters" })).await;
    let upload = |bytes: &'static [u8]| {
        app.request(Method::POST, "/live/recordings?kind=video", session)
            .header("content-type", "video/webm;codecs=vp9")
            .body(bytes)
            .send()
    };
    assert_eq!(upload(b"<html>").await.unwrap().status(), 400, "content is checked, not just its label");
    assert_eq!(upload(b"\x1a\x45\xdf\xa3data").await.unwrap().status(), 201);
    app.post("/live/complete", session, Value::Null).await;
    let path = format!("/sessions/{}", access["session_id"].as_str().unwrap());
    let detail = app.get(&path, &ana.token).await;
    assert_eq!(detail["events"][0]["kind"], "paste");
    assert_eq!(detail["answers"][0]["answer"]["code"], "late");
    assert_eq!(detail["answers"][0]["answer"]["execution"], Value::Null, "old results don't fit new code");
    assert_eq!(detail["answers"][1]["answer"]["selected_options"], json!([0]));
    let recording = format!("{path}/recordings/{}", detail["recordings"][0]["id"].as_str().unwrap());
    let file = app.request(Method::GET, &recording, &ana.token).send().await.unwrap();
    assert_eq!(file.headers()["content-disposition"], "attachment; filename=\"recording.webm\"");
    assert_eq!(file.bytes().await.unwrap().as_ref(), b"\x1a\x45\xdf\xa3data");
}

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

async fn connect(app: &App, path: &str, token: &str) -> Socket {
    let url = format!("{}/api/v1{path}", app.url.replace("http://", "ws://"));
    let mut request = url.into_client_request().unwrap();
    request.headers_mut().insert("sec-websocket-protocol", format!("evalora, {token}").parse().unwrap());
    let (socket, response) = tokio_tungstenite::connect_async(request).await.unwrap();
    assert_eq!(response.headers()["sec-websocket-protocol"], "evalora", "the token is not echoed");
    socket
}

/// Reads until a JSON message of the wanted type arrives, collecting everything before it.
async fn until(socket: &mut Socket, wanted: &str) -> (Value, Vec<Message>) {
    let mut before = Vec::new();
    let search = async {
        loop {
            let message = socket.next().await.unwrap().unwrap();
            if let Message::Text(text) = &message {
                let value: Value = serde_json::from_str(text).unwrap();
                if value["type"] == wanted {
                    return value;
                }
            }
            before.push(message);
        }
    };
    let found = tokio::time::timeout(Duration::from_secs(20), search).await;
    (found.unwrap_or_else(|_| panic!("no {wanted} message")), before)
}

/// 16 kHz PCM: a loud tone or silence.
fn pcm(milliseconds: usize, loud: bool) -> Message {
    let samples =
        (0..milliseconds * 16).map(|i| if loud { ((i as f32 * 0.3).sin() * 9000.0) as i16 } else { 0 });
    Message::Binary(samples.flat_map(i16::to_le_bytes).collect::<Vec<u8>>().into())
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn a_spoken_conversation(pool: PgPool) {
    let app = App::start(pool).await;
    let ana = app.register("Ana").await;
    app.add_provider(&ana).await;
    let interview = app.interview(&ana, json!([question("First?"), question("Second?")]), json!({})).await;
    let path = format!("/interviews/{}/preview", interview["id"].as_str().unwrap());
    let access = app.post(&path, &ana.token, json!({ "channel": "voice" })).await;
    let mut socket = connect(&app, "/live/voice", access["token"].as_str().unwrap()).await;

    let (state, _) = until(&mut socket, "state").await;
    assert_eq!(state["session"]["speech_to_text"], true);
    let (state, before) = until(&mut socket, "state").await;
    assert_eq!(state["session"]["phase"], "asking");
    assert!(
        before.iter().any(|m| matches!(m, Message::Binary(b) if b.starts_with(b"RIFF"))),
        "greeting is spoken"
    );

    // Speaking over the interviewer stops playback.
    socket.send(Message::text(json!({ "type": "playback", "playing": true }).to_string())).await.unwrap();
    for _ in 0..10 {
        socket.send(pcm(100, true)).await.unwrap();
    }
    until(&mut socket, "interrupt").await;
    for _ in 0..15 {
        socket.send(pcm(100, false)).await.unwrap();
    }
    let (transcript, _) = until(&mut socket, "transcript").await;
    assert_eq!(transcript["text"], "I committed offsets manually.");
    let (state, before) = until(&mut socket, "state").await;
    assert_eq!(state["session"]["question_index"], 1);
    let spoken = before.iter().filter(|m| m.to_text().is_ok_and(|t| t.contains("\"speak\""))).count();
    assert!(spoken >= 1);
    assert_eq!(state["session"]["messages"][1]["source"], "voice");
    socket.close(None).await.unwrap();
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn an_observer_and_a_candidate_exchange_signals(pool: PgPool) {
    let app = App::start(pool).await;
    let ana = app.register("Ana").await;
    let interview = app.interview(&ana, json!([question("First?")]), json!({})).await;
    let path = format!("/interviews/{}/preview", interview["id"].as_str().unwrap());
    let access = app.post(&path, &ana.token, json!({ "channel": "video" })).await;
    let mut candidate = connect(&app, "/live/signal", access["token"].as_str().unwrap()).await;
    until(&mut candidate, "ready").await;
    let observe = format!("/sessions/{}/observe", access["session_id"].as_str().unwrap());
    let mut observer = connect(&app, &observe, &ana.token).await;
    until(&mut observer, "candidate_online").await;
    let (joined, _) = until(&mut candidate, "observer_joined").await;
    let offer = json!({ "peer": joined["peer"], "data": { "sdp": "offer" } });
    candidate.send(Message::text(offer.to_string())).await.unwrap();
    assert_eq!(until(&mut observer, "signal").await.0["data"]["sdp"], "offer");
    observer.send(Message::text(json!({ "data": { "sdp": "answer" } }).to_string())).await.unwrap();
    assert_eq!(until(&mut candidate, "signal").await.0["data"]["sdp"], "answer");
    observer.close(None).await.unwrap();
    until(&mut candidate, "observer_left").await;
}

#[sqlx::test(migrator = "evalora_database::MIGRATOR")]
async fn support_messages_reach_the_configured_address(pool: PgPool) {
    let app = App::start(pool).await;
    let ana = app.register("Ana").await;
    app.post("/support", &ana.token, json!({ "topic": "Login", "message": "see https://x.test/help" })).await;
    assert_eq!(app.mailed_link("help@evalora.test", "x.test").await, "https://x.test/help");
}
