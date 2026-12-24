//! Runs the real server on a free port, with a stand-in for external providers.
#![allow(dead_code, clippy::unwrap_used)]

use std::net::SocketAddr;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use axum::body::Bytes;
use axum::extract::{Request, State};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use evalora_api::{AppDownloads, AppState, Config, Services, SignInHosts};
use evalora_code_runner::{CodeRunner, Output, RunError};
use evalora_database::Db;
use evalora_notify::{Email, MailError, Mailer};
use evalora_security::{Cipher, JwtKeys};
use evalora_storage::Storage;
use reqwest::{Client, Method, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use tokio::net::TcpListener;

/// Keeps every email, so tests can follow the links in them.
#[derive(Default)]
pub struct Inbox(pub Mutex<Vec<(String, Email)>>);

#[async_trait]
impl Mailer for Inbox {
    async fn send(&self, to: &str, email: &Email) -> Result<(), MailError> {
        self.0.lock().unwrap().push((to.to_owned(), email.clone()));
        Ok(())
    }
}

/// Echoes its input, so a test case passes when input and output are equal.
struct EchoRunner;

#[async_trait]
impl CodeRunner for EchoRunner {
    async fn run(&self, _: &str, _: &str, stdin: &str) -> Result<Output, RunError> {
        Ok(Output { stdout: stdin.to_owned(), stderr: String::new(), exit_code: Some(0) })
    }
}

/// Answers like an OpenAI-compatible server. The reply depends on the prompt.
async fn chat(State(seen): State<Arc<Mutex<Vec<Value>>>>, Json(body): Json<Value>) -> Response {
    seen.lock().unwrap().push(body.clone());
    let system = body["messages"][0]["content"].as_str().unwrap_or_default().to_owned();
    let user = body["messages"].as_array().unwrap().last().unwrap()["content"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let content = if system.contains("You design structured interviews") {
        json!({
            "title": "Java Backend Developer", "description": "Spring and Kafka.", "objective": "Assess depth.",
            "instructions": "Find a quiet place.", "kind": "technical", "job_title": "Java Developer",
            "experience_level": "3 years", "skills": ["Spring Boot", "Kafka"], "tone": "friendly",
            "follow_up_depth": "moderate",
            "criteria": [{ "name": "Depth", "description": "Real experience", "weight": 5 }],
            "questions": [
                { "section": "Kafka", "kind": "open_ended", "difficulty": "medium",
                  "text": "Describe a Kafka consumer you built.", "expected_answer": "Offsets", "rubric": "Specifics" },
                { "section": "Design", "kind": "system_design", "difficulty": "hard",
                  "text": "Design an order service.", "expected_answer": "Queues", "rubric": "Trade-offs" },
            ],
        })
        .to_string()
    } else if system.contains("You assess interview transcripts") {
        json!({
            "summary": "Solid.",
            "questions": [{ "number": 1, "score": 8, "feedback": "Specific.", "evidence": ["committed offsets manually", "made up quote"] }],
            "criteria": [{ "name": "Depth", "score": 7.5, "feedback": "Good.", "evidence": [] }],
            "strengths": ["Specific"], "weaknesses": [], "highlights": [], "missing_concepts": [], "improvements": [],
            "recommendation": "yes", "recommendation_why": "Evidence of real work.",
        })
        .to_string()
    } else if system.contains("You are an interview coach") {
        json!({ "score": 6.5, "verdict": "Good start", "summary": "Add numbers.", "improvements": ["Add a metric"] }).to_string()
    } else if system.contains("sample interview answers") {
        json!({ "outline": ["Situation"], "answer": "At [company] I led...", "verify": [] }).to_string()
    } else if user.contains("too vague") {
        "[STAY] What exactly did you do?".into()
    } else {
        "[ADVANCE] Thanks. Let us continue.".into()
    };
    if body["stream"] == true {
        let mut events = String::new();
        for piece in content.split_inclusive(' ') {
            let chunk = json!({ "choices": [{ "delta": { "content": piece } }] });
            events.push_str(&format!("data: {chunk}\n\n"));
        }
        events
            .push_str("data: {\"choices\":[{\"delta\":{},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n");
        return ([("content-type", "text/event-stream")], events).into_response();
    }
    Json(json!({ "choices": [{ "message": { "content": content }, "finish_reason": "stop" }] }))
        .into_response()
}

/// Takes WAV only, like the pickiest speech servers.
async fn transcribe(form: Bytes) -> Response {
    if !form.windows(8).any(|bytes| bytes == b"WAVEfmt ") {
        return StatusCode::UNSUPPORTED_MEDIA_TYPE.into_response();
    }
    Json(json!({ "text": "I committed offsets manually." })).into_response()
}

/// Half a second of a quiet tone that browsers can play.
async fn speak(_: Request) -> impl IntoResponse {
    let tone: Vec<i16> = (0..8_000).map(|i| ((i as f32 * 0.15).sin() * 2000.0) as i16).collect();
    ([("content-type", "audio/wav")], evalora_voice_engine::to_wav(&tone, evalora_voice_engine::SAMPLE_RATE))
}

pub struct App {
    pub url: String,
    pub provider_url: String,
    pub state: AppState,
    pub inbox: Arc<Inbox>,
    /// Requests that reached the stand-in AI provider.
    pub prompts: Arc<Mutex<Vec<Value>>>,
    pub http: Client,
    pub pool: PgPool,
}

async fn listen() -> (TcpListener, String) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    // `localhost` is a secure context in browsers, like HTTPS.
    let url = format!("http://localhost:{}", listener.local_addr().unwrap().port());
    (listener, url)
}

fn serve(listener: TcpListener, app: Router) {
    let service = app.into_make_service_with_connect_info::<SocketAddr>();
    tokio::spawn(async move { axum::serve(listener, service).await.unwrap() });
}

impl App {
    pub async fn start(pool: PgPool) -> Self {
        Self::start_with(pool, |_, _| {}).await
    }

    /// `adjust` receives the configuration and the address the server will have.
    pub async fn start_with(pool: PgPool, adjust: impl FnOnce(&mut Config, &str)) -> Self {
        // A failed test then shows what went wrong in the server.
        let _ = tracing_subscriber::fmt().with_env_filter("error").with_test_writer().try_init();
        let prompts = Arc::<Mutex<Vec<Value>>>::default();
        let provider = Router::new()
            .route("/v1/chat/completions", post(chat))
            .route("/v1/audio/transcriptions", post(transcribe))
            .route("/v1/audio/speech", post(speak))
            .with_state(prompts.clone());
        let (listener, provider_url) = listen().await;
        serve(listener, provider);
        let provider_url = format!("{provider_url}/v1");
        let (listener, url) = listen().await;
        let inbox = Arc::new(Inbox::default());
        let folder = std::env::temp_dir().join(format!("evalora-test-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&folder).unwrap();
        let mut config = Config {
            public_url: "https://evalora.test".into(),
            apps: AppDownloads::default(),
            google: None,
            github: None,
            allow_private_ai_hosts: true,
            trust_proxy: false,
            ice_servers: Vec::new(),
            support_email: Some("help@evalora.test".into()),
            sign_in_hosts: SignInHosts::default(),
        };
        adjust(&mut config, &url);
        let services = Services {
            db: Db::from_pool(pool.clone()),
            storage: Storage::local(&folder).unwrap(),
            mailer: inbox.clone(),
            email_delivery: true,
            code_runner: Some(Arc::new(EchoRunner)),
            jwt: JwtKeys::new(b"test secret that is at least 32 bytes long").unwrap(),
            cipher: Cipher::from_base64("AAECAwQFBgcICQoLDA0ODxAREhMUFRYXGBkaGxwdHh8=").unwrap(),
        };
        let state = AppState::new(config, services).unwrap();
        serve(listener, evalora_api::router(state.clone()));
        let http = Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
        Self { url, provider_url, state, inbox, prompts, http, pool }
    }

    pub fn request(&self, method: Method, path: &str, token: &str) -> reqwest::RequestBuilder {
        let request = self.http.request(method, format!("{}/api/v1{path}", self.url));
        if token.is_empty() { request } else { request.bearer_auth(token) }
    }

    /// Sends JSON and returns the status and body.
    pub async fn call(&self, method: Method, path: &str, token: &str, body: Value) -> (StatusCode, Value) {
        let request = self.request(method, path, token);
        let request = if body.is_null() { request } else { request.json(&body) };
        let response = request.send().await.unwrap();
        let status = response.status();
        let text = response.text().await.unwrap();
        (status, serde_json::from_str(&text).unwrap_or(Value::Null))
    }

    /// Like `call`, but fails the test unless the request succeeds.
    pub async fn ok(&self, method: Method, path: &str, token: &str, body: Value) -> Value {
        let (status, value) = self.call(method, path, token, body).await;
        assert!(status.is_success(), "{path}: {status} {value}");
        value
    }

    pub async fn get(&self, path: &str, token: &str) -> Value {
        self.ok(Method::GET, path, token, Value::Null).await
    }

    pub async fn post(&self, path: &str, token: &str, body: Value) -> Value {
        self.ok(Method::POST, path, token, body).await
    }

    pub async fn put(&self, path: &str, token: &str, body: Value) -> Value {
        self.ok(Method::PUT, path, token, body).await
    }

    pub async fn status(&self, method: Method, path: &str, token: &str, body: Value) -> u16 {
        self.call(method, path, token, body).await.0.as_u16()
    }

    /// Registers a person and returns their account.
    pub async fn register(&self, name: &str) -> Account {
        let email = format!("{}@example.com", name.to_lowercase());
        let body = json!({ "name": name, "email": email, "password": "correct horse battery" });
        let token = self.post("/auth/register", "", body).await["access_token"].as_str().unwrap().to_owned();
        let me = self.get("/me", &token).await;
        let org = me["organizations"][0]["id"].as_str().unwrap().to_owned();
        let project =
            self.get(&format!("/orgs/{org}/projects"), &token).await[0]["id"].as_str().unwrap().to_owned();
        Account { id: me["id"].as_str().unwrap().into(), email, token, org, project }
    }

    /// Adds the stand-in provider for chat and speech.
    pub async fn add_provider(&self, account: &Account) {
        let body = json!({
            "name": "Stand-in", "kind": "openai_compatible", "base_url": self.provider_url, "api_key": "sk-secret",
            "chat_model": "test", "stt_model": "stt", "tts_model": "tts", "tts_voice": "v", "is_enabled": true,
        });
        self.post(&format!("/orgs/{}/ai-providers", account.org), &account.token, body).await;
    }

    /// Creates and publishes an interview from question objects.
    pub async fn interview(&self, account: &Account, questions: Value, settings: Value) -> Value {
        let mut all = json!({
            "ai_name": "Eva", "ai_tone": "friendly", "follow_up_depth": "moderate", "chat_enabled": true,
            "voice_enabled": true, "video_enabled": true,
        });
        all.as_object_mut().unwrap().extend(settings.as_object().cloned().unwrap_or_default());
        let body = json!({
            "project_id": account.project, "title": "Backend", "kind": "technical", "language": "en",
            "settings": all, "criteria": [{ "name": "Depth" }], "questions": questions,
        });
        let created = self.post(&format!("/orgs/{}/interviews", account.org), &account.token, body).await;
        let path = format!("/interviews/{}/status", created["id"].as_str().unwrap());
        self.put(&path, &account.token, json!({ "status": "published" })).await
    }

    /// The last link mailed to an address.
    pub async fn mailed_link(&self, to: &str, marker: &str) -> String {
        evalora_api::work_once(&self.state).await;
        let inbox = self.inbox.0.lock().unwrap();
        let email =
            inbox.iter().rev().find(|(recipient, email)| recipient == to && email.text.contains(marker));
        let text = &email.unwrap_or_else(|| panic!("no mail to {to} with {marker}")).1.text;
        text.split_whitespace().find(|word| word.contains(marker)).unwrap().to_owned()
    }
}

#[derive(Clone)]
pub struct Account {
    pub id: String,
    pub email: String,
    pub token: String,
    pub org: String,
    pub project: String,
}

pub fn question(text: &str) -> Value {
    json!({ "kind": "open_ended", "difficulty": "medium", "text": text })
}

/// Stands in for GitHub: every code belongs to the same person.
pub async fn sign_in_provider() -> String {
    let provider = Router::new()
        .route("/login/access_token", post(|| async { Json(json!({ "access_token": "x" })) }))
        .route("/user", get(|| async { Json(json!({ "id": 7, "login": "ana", "name": "Ana Silva" })) }))
        .route(
            "/user/emails",
            get(|| async {
                Json(json!([{ "email": "ana@example.com", "primary": true, "verified": true }]))
            }),
        );
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(listener, provider).await.unwrap() });
    url
}
