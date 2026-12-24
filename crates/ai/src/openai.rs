use async_trait::async_trait;
use futures::StreamExt;
use serde_json::{Value, json};

use crate::http::{check, reply_error, send_error, sse_json};
use crate::{AiError, ChatModel, ChatRequest, ChatRole, ModelInfo, TextStream};

/// Any server that speaks the OpenAI chat completions API: OpenAI itself,
/// OpenRouter, Hugging Face, Ollama, vLLM, Groq and others.
pub struct OpenAiModel {
    http: reqwest::Client,
    provider: String,
    base_url: String,
    api_key: Option<String>,
    model: String,
    /// OpenAI's own models replaced `max_tokens`; most compatible servers did not.
    new_token_field: bool,
}

impl OpenAiModel {
    pub const OPENAI_URL: &'static str = "https://api.openai.com/v1";
    pub const OPENROUTER_URL: &'static str = "https://openrouter.ai/api/v1";
    pub const HUGGING_FACE_URL: &'static str = "https://router.huggingface.co/v1";
    pub const OLLAMA_URL: &'static str = "http://localhost:11434/v1";

    pub fn new(
        http: reqwest::Client,
        provider: &str,
        base_url: &str,
        api_key: Option<String>,
        model: &str,
    ) -> Self {
        let base_url = base_url.trim_end_matches('/').to_owned();
        Self {
            http,
            provider: provider.into(),
            new_token_field: base_url == Self::OPENAI_URL,
            base_url,
            api_key: api_key.filter(|key| !key.is_empty()),
            model: model.into(),
        }
    }

    fn body(&self, request: &ChatRequest, stream: bool) -> Value {
        let mut messages = vec![json!({ "role": "system", "content": request.system })];
        messages.extend(request.messages.iter().map(|message| {
            let role = match message.role {
                ChatRole::User => "user",
                ChatRole::Assistant => "assistant",
            };
            json!({ "role": role, "content": message.content })
        }));
        let mut body = json!({ "model": self.model, "messages": messages, "stream": stream });
        let limit = if self.new_token_field { "max_completion_tokens" } else { "max_tokens" };
        body[limit] = json!(request.max_tokens);
        if request.json {
            body["response_format"] = json!({ "type": "json_object" });
        }
        body
    }

    async fn send(&self, request: &ChatRequest, stream: bool) -> Result<reqwest::Response, AiError> {
        let mut call =
            self.http.post(format!("{}/chat/completions", self.base_url)).json(&self.body(request, stream));
        if let Some(key) = &self.api_key {
            call = call.bearer_auth(key);
        }
        check(call.send().await.map_err(send_error)?).await
    }
}

fn finish_error(choice: &Value) -> Option<AiError> {
    match choice.get("finish_reason").and_then(Value::as_str) {
        Some("length") => Some(AiError::Truncated),
        Some("content_filter") => Some(AiError::Refused),
        _ => None,
    }
}

#[async_trait]
impl ChatModel for OpenAiModel {
    fn info(&self) -> ModelInfo {
        ModelInfo { provider: self.provider.clone(), model: self.model.clone() }
    }

    async fn complete(&self, request: &ChatRequest) -> Result<String, AiError> {
        let body: Value = self.send(request, false).await?.json().await?;
        let choice = &body["choices"][0];
        if let Some(error) = reply_error(&body).or_else(|| finish_error(choice)) {
            return Err(error);
        }
        match choice.pointer("/message/content").and_then(Value::as_str) {
            Some(text) if !text.trim().is_empty() => Ok(text.to_owned()),
            _ => Err(AiError::InvalidOutput("empty message".into())),
        }
    }

    async fn stream(&self, request: &ChatRequest) -> Result<TextStream, AiError> {
        let events = sse_json(self.send(request, true).await?);
        Ok(events
            .filter_map(|event| async move {
                let event = match event {
                    Ok(event) => event,
                    Err(error) => return Some(Err(error)),
                };
                if let Some(error) = reply_error(&event) {
                    return Some(Err(error));
                }
                let choice = &event["choices"][0];
                if let Some(text) = choice.pointer("/delta/content").and_then(Value::as_str)
                    && !text.is_empty()
                {
                    return Some(Ok(text.to_owned()));
                }
                finish_error(choice).map(Err)
            })
            .boxed())
    }
}
