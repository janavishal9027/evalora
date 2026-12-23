use async_trait::async_trait;
use futures::StreamExt;
use serde_json::{Value, json};

use crate::http::{check, send_error, sse_json};
use crate::{AiError, ChatModel, ChatRequest, ChatRole, ModelInfo, TextStream};

/// Google Gemini through its native `generateContent` API.
pub struct GeminiModel {
    http: reqwest::Client,
    base_url: String,
    api_key: String,
    model: String,
}

impl GeminiModel {
    pub const URL: &'static str = "https://generativelanguage.googleapis.com/v1beta";

    pub fn new(http: reqwest::Client, base_url: &str, api_key: String, model: &str) -> Self {
        let model = model.trim_start_matches("models/").to_owned();
        Self { http, base_url: base_url.trim_end_matches('/').into(), api_key, model }
    }

    fn body(request: &ChatRequest) -> Value {
        let contents: Vec<_> = request
            .messages
            .iter()
            .map(|message| {
                let role = match message.role {
                    ChatRole::User => "user",
                    ChatRole::Assistant => "model",
                };
                json!({ "role": role, "parts": [{ "text": message.content }] })
            })
            .collect();
        let mut config = json!({ "maxOutputTokens": request.max_tokens });
        if request.json {
            config["responseMimeType"] = json!("application/json");
        }
        json!({
            "systemInstruction": { "parts": [{ "text": request.system }] },
            "contents": contents,
            "generationConfig": config,
        })
    }

    async fn send(&self, method: &str, request: &ChatRequest) -> Result<reqwest::Response, AiError> {
        let response = self
            .http
            .post(format!("{}/models/{}:{method}", self.base_url, self.model))
            // In a header rather than the query string, so it stays out of logs.
            .header("x-goog-api-key", &self.api_key)
            .json(&Self::body(request))
            .send()
            .await
            .map_err(send_error)?;
        check(response).await
    }
}

/// The visible text of a response chunk, or why there is none.
fn read(chunk: &Value) -> Result<String, AiError> {
    if chunk.pointer("/promptFeedback/blockReason").is_some() {
        return Err(AiError::Refused);
    }
    let candidate = &chunk["candidates"][0];
    let text: String = candidate
        .pointer("/content/parts")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter(|part| part.get("thought").and_then(Value::as_bool) != Some(true))
        .filter_map(|part| part.get("text").and_then(Value::as_str))
        .collect();
    match candidate.get("finishReason").and_then(Value::as_str) {
        _ if !text.is_empty() => Ok(text),
        Some("MAX_TOKENS") => Err(AiError::Truncated),
        Some("SAFETY" | "PROHIBITED_CONTENT" | "BLOCKLIST" | "RECITATION") => Err(AiError::Refused),
        _ => Ok(text),
    }
}

#[async_trait]
impl ChatModel for GeminiModel {
    fn info(&self) -> ModelInfo {
        ModelInfo { provider: "Google Gemini".into(), model: self.model.clone() }
    }

    async fn complete(&self, request: &ChatRequest) -> Result<String, AiError> {
        let body: Value = self.send("generateContent", request).await?.json().await?;
        if body.pointer("/candidates/0/finishReason").and_then(Value::as_str) == Some("MAX_TOKENS") {
            return Err(AiError::Truncated);
        }
        let text = read(&body)?;
        if text.trim().is_empty() { Err(AiError::InvalidOutput("empty message".into())) } else { Ok(text) }
    }

    async fn stream(&self, request: &ChatRequest) -> Result<TextStream, AiError> {
        let events = sse_json(self.send("streamGenerateContent?alt=sse", request).await?);
        Ok(events
            .filter_map(|event| async move {
                match event.and_then(|chunk| read(&chunk)) {
                    Ok(text) if text.is_empty() => None,
                    other => Some(other),
                }
            })
            .boxed())
    }
}
