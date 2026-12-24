//! The HTTP client. It keeps the access token in memory and renews it when needed.

use std::rc::Rc;

use dioxus::prelude::*;
use evalora_domain::ValidationErrors;
use evalora_domain::api::{
    ErrorBody, GenerateRequest, InterviewInput, LiveSession, RefreshRequest, TokenResponse, TurnRequest,
};
use futures::StreamExt;
use futures::lock::Mutex;
use reqwest::header::{ACCEPT, CONTENT_TYPE};
use reqwest::multipart::{Form, Part};
use reqwest::{Client, Method, Response};
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use uuid::Uuid;

use crate::js;

const JSON_LINES: &str = "application/x-ndjson";

/// Why a request failed, in words that can be shown.
#[derive(Debug, Clone, PartialEq)]
pub struct Failure {
    pub code: String,
    pub message: String,
    pub fields: ValidationErrors,
}

impl Failure {
    pub fn new(message: impl Into<String>) -> Self {
        Self { code: String::new(), message: message.into(), fields: ValidationErrors::new() }
    }

    pub fn invalid(fields: ValidationErrors) -> Self {
        Self { code: "invalid".into(), message: "Check the highlighted fields.".into(), fields }
    }

    fn offline() -> Self {
        let message = "Evalora's server can't be reached. Check your connection and try again.";
        Self { code: "offline".into(), ..Self::new(message) }
    }

    fn outdated() -> Self {
        Self::new("The server sent an answer this version of the app can't read. Update the app.")
    }
}

pub type Outcome<T> = Result<T, Failure>;

#[derive(Clone)]
pub enum Body {
    Empty,
    Json(Value),
    File { name: String, bytes: Vec<u8> },
    Raw { content_type: String, bytes: Vec<u8> },
}

impl Body {
    pub fn json(value: &impl Serialize) -> Self {
        serde_json::to_value(value).map_or(Self::Empty, Self::Json)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub struct Api {
    client: CopyValue<Client>,
    /// Scheme and host, such as `https://evalora.example.com`.
    pub base: Signal<String>,
    token: Signal<Option<String>>,
    /// Lets one request renew the token while the others wait for it.
    renewing: CopyValue<Rc<Mutex<()>>>,
}

impl Api {
    /// Call once, from the root component.
    pub fn new() -> Self {
        Self {
            client: CopyValue::new(client()),
            base: Signal::new(default_base()),
            token: Signal::new(None),
            renewing: CopyValue::new(Rc::default()),
        }
    }

    pub fn url(self, path: &str) -> String {
        format!("{}/api/v1{path}", self.base.peek())
    }

    pub fn socket_url(self, path: &str) -> String {
        // `http` becomes `ws`, and `https` becomes `wss`.
        self.url(path).replacen("http", "ws", 1)
    }

    pub fn token(self) -> String {
        self.token.peek().clone().unwrap_or_default()
    }

    async fn send(
        self,
        method: Method,
        path: &str,
        body: Body,
        token: Option<&str>,
        accept: &'static str,
    ) -> Outcome<Response> {
        let mut request = self.client.peek().request(method, self.url(path)).header(ACCEPT, accept);
        if let Some(token) = token {
            request = request.bearer_auth(token);
        }
        request = match body {
            Body::Empty => request,
            Body::Json(value) => request.json(&value),
            Body::File { name, bytes } => {
                request.multipart(Form::new().part("file", Part::bytes(bytes).file_name(name)))
            }
            Body::Raw { content_type, bytes } => request.header(CONTENT_TYPE, content_type).body(bytes),
        };
        let response = request.send().await.map_err(|_| Failure::offline())?;
        if response.status().is_success() {
            return Ok(response);
        }
        let status = response.status();
        let text = response.text().await.unwrap_or_default();
        Err(match serde_json::from_str::<ErrorBody>(&text) {
            Ok(ErrorBody { error }) => {
                Failure { code: error.code, message: error.message, fields: error.fields }
            }
            Err(_) => Failure::new(format!("The server answered with an error ({}).", status.as_u16())),
        })
    }

    /// Sends a request as the signed-in person, renewing the token if it has expired.
    async fn send_signed(
        self,
        method: Method,
        path: &str,
        body: Body,
        accept: &'static str,
    ) -> Outcome<Response> {
        let token = self.token.peek().clone();
        let first = self.send(method.clone(), path, body.clone(), token.as_deref(), accept).await;
        match first {
            Err(failure) if failure.code == "unauthorized" && token.is_some() => {
                if !self.renew(token).await? {
                    return Err(failure);
                }
                let token = self.token.peek().clone();
                self.send(method, path, body, token.as_deref(), accept).await
            }
            result => result,
        }
    }

    pub async fn call<T: DeserializeOwned>(self, method: Method, path: &str, body: Body) -> Outcome<T> {
        read(self.send_signed(method, path, body, "application/json").await?).await
    }

    pub async fn get<T: DeserializeOwned>(self, path: &str) -> Outcome<T> {
        self.call(Method::GET, path, Body::Empty).await
    }

    pub async fn post<T: DeserializeOwned>(self, path: &str, body: &impl Serialize) -> Outcome<T> {
        self.call(Method::POST, path, Body::json(body)).await
    }

    pub async fn put<T: DeserializeOwned>(self, path: &str, body: &impl Serialize) -> Outcome<T> {
        self.call(Method::PUT, path, Body::json(body)).await
    }

    pub async fn delete(self, path: &str) -> Outcome<()> {
        self.call(Method::DELETE, path, Body::Empty).await
    }

    /// Downloads a file and its content type.
    pub async fn file(self, method: Method, path: &str, body: Body) -> Outcome<(String, Vec<u8>)> {
        let response = self.send_signed(method, path, body, "*/*").await?;
        let content_type = response.headers().get(CONTENT_TYPE).and_then(|value| value.to_str().ok());
        let content_type = content_type.unwrap_or("application/octet-stream").to_owned();
        let bytes = response.bytes().await.map_err(|_| Failure::offline())?;
        Ok((content_type, bytes.to_vec()))
    }

    /// Sends a request with a session token, or with none.
    pub async fn live<T: DeserializeOwned>(
        self,
        method: Method,
        path: &str,
        token: Option<&str>,
        body: Body,
    ) -> Outcome<T> {
        read(self.send(method, path, body, token, "application/json").await?).await
    }

    /// Takes a turn, passing on the interviewer's words as they arrive.
    pub async fn stream_turn(
        self,
        token: &str,
        turn: &TurnRequest,
        mut on_words: impl FnMut(&str),
    ) -> Outcome<LiveSession> {
        let response =
            self.send(Method::POST, "/live/turns", Body::json(turn), Some(token), JSON_LINES).await?;
        last_line(response, "session", |line| on_words(line["delta"].as_str().unwrap_or_default())).await
    }

    /// Drafts an interview. `on_text` gets all the text the AI has written so far.
    pub async fn stream_draft(
        self,
        organization: Uuid,
        request: &GenerateRequest,
        mut on_text: impl FnMut(&str),
    ) -> Outcome<InterviewInput> {
        let path = format!("/orgs/{organization}/interviews/generate");
        let response = self.send_signed(Method::POST, &path, Body::json(request), JSON_LINES).await?;
        let mut text = String::new();
        last_line(response, "interview", |line| {
            // The AI may start over, and then what it wrote before counts no more.
            if line["again"] == true {
                text.clear();
            }
            text.push_str(line["delta"].as_str().unwrap_or_default());
            on_text(&text);
        })
        .await
    }

    /// Points the app at a server. Sign-ins stay with the server they belong to.
    pub fn connect(mut self, server: String) {
        js::tell("set", ("server", &server));
        self.base.set(server);
        self.token.set(None);
    }

    /// Keeps the tokens from signing in.
    pub fn accept(self, tokens: TokenResponse) {
        self.keep(&self.base.peek(), tokens);
    }

    fn keep(mut self, server: &str, tokens: TokenResponse) {
        js::tell("set", (refresh_key(server), tokens.refresh_token));
        // A slow answer from the previous server is no token for this one.
        if *self.base.peek() == server {
            self.token.set(Some(tokens.access_token));
        }
    }

    async fn refresh_request(server: &str) -> Option<RefreshRequest> {
        let refresh_token = js::ask::<Option<String>>("get", [refresh_key(server)]).await.flatten()?;
        Some(RefreshRequest { refresh_token })
    }

    /// Exchanges the refresh token for a new access token. `Ok(false)` means the
    /// person has to sign in again. `Err` means the server could not be asked.
    pub async fn renew(self, expired: Option<String>) -> Outcome<bool> {
        let lock = self.renewing.peek().clone();
        let _guard = lock.lock().await;
        if *self.token.peek() != expired {
            return Ok(true);
        }
        let server = self.base.peek().clone();
        let Some(request) = Self::refresh_request(&server).await else { return Ok(false) };
        match self.live(Method::POST, "/auth/refresh", None, Body::json(&request)).await {
            Ok(tokens) => {
                self.keep(&server, tokens);
                Ok(true)
            }
            Err(failure) if failure.code == "unauthorized" => {
                self.forget(&server);
                Ok(false)
            }
            Err(failure) => Err(failure),
        }
    }

    fn forget(mut self, server: &str) {
        self.token.set(None);
        js::tell("set", (refresh_key(server), ()));
    }

    pub async fn sign_out(self) {
        let server = self.base.peek().clone();
        if let Some(request) = Self::refresh_request(&server).await {
            let _: Outcome<()> = self.live(Method::POST, "/auth/logout", None, Body::json(&request)).await;
        }
        self.forget(&server);
    }
}

/// Reads one JSON value per line until the one that holds `field` or an error.
async fn last_line<T: DeserializeOwned>(
    response: Response,
    field: &str,
    mut on_line: impl FnMut(&Value),
) -> Outcome<T> {
    let mut stream = response.bytes_stream();
    let mut buffer = Vec::new();
    while let Some(chunk) = stream.next().await {
        buffer.extend_from_slice(&chunk.map_err(|_| Failure::offline())?);
        while let Some(end) = buffer.iter().position(|byte| *byte == b'\n') {
            let line: Vec<u8> = buffer.drain(..=end).collect();
            // Empty lines only keep the connection open.
            let Ok(mut line) = serde_json::from_slice::<Value>(&line) else { continue };
            if line.get("error").is_some() {
                let ErrorBody { error } = serde_json::from_value(line).map_err(|_| Failure::offline())?;
                return Err(Failure { code: error.code, message: error.message, fields: error.fields });
            }
            match line.get_mut(field) {
                Some(value) => return serde_json::from_value(value.take()).map_err(|_| Failure::outdated()),
                None => on_line(&line),
            }
        }
    }
    Err(Failure::offline())
}

fn refresh_key(server: &str) -> String {
    format!("refresh.{server}")
}

/// Shown in the list of signed-in devices.
fn client_name() -> String {
    format!("Evalora/{} ({})", env!("CARGO_PKG_VERSION"), std::env::consts::OS)
}

#[cfg(not(target_os = "android"))]
fn client() -> Client {
    Client::builder().user_agent(client_name()).build().unwrap_or_default()
}

/// The default client asks Android's certificate store, which works only with a
/// Java library that `dx` does not add to the app, and panics without it.
#[cfg(target_os = "android")]
fn client() -> Client {
    with_bundled_roots().unwrap_or_default()
}

/// Trusts Mozilla's root certificates, compiled into the app.
#[cfg(any(target_os = "android", test))]
fn with_bundled_roots() -> reqwest::Result<Client> {
    let roots: reqwest::Result<Vec<_>> = webpki_root_certs::TLS_SERVER_ROOT_CERTS
        .iter()
        .map(|certificate| reqwest::Certificate::from_der(certificate))
        .collect();
    Client::builder().user_agent(client_name()).tls_certs_only(roots?).build()
}

async fn read<T: DeserializeOwned>(response: Response) -> Outcome<T> {
    let text = response.text().await.map_err(|_| Failure::offline())?;
    // Empty answers read as `()`.
    let text = if text.is_empty() { "null" } else { &text };
    serde_json::from_str(text).map_err(|_| Failure::outdated())
}

/// Until a link or a person names a server.
fn default_base() -> String {
    option_env!("EVALORA_SERVER_URL").unwrap_or("http://localhost:8080").to_owned()
}

/// Builds a path with a query string, leaving out empty values.
pub fn with_query(path: &str, values: &[(&str, &str)]) -> String {
    let mut query = url::form_urlencoded::Serializer::new(String::new());
    for (name, value) in values.iter().filter(|(_, value)| !value.is_empty()) {
        query.append_pair(name, value);
    }
    let query = query.finish();
    if query.is_empty() { path.to_owned() } else { format!("{path}?{query}") }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_android_client_accepts_its_bundled_certificates() {
        assert!(with_bundled_roots().is_ok());
    }

    #[test]
    fn queries_are_encoded_and_skip_empty_values() {
        let path = with_query("/x", &[("search", "C# & Rust"), ("status", ""), ("limit", "20")]);
        assert_eq!(path, "/x?search=C%23+%26+Rust&limit=20");
        assert_eq!(with_query("/x", &[("a", "")]), "/x");
    }
}
