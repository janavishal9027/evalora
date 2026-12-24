//! Speech providers that follow OpenAI's audio API. Hosted services and
//! self-hosted servers (faster-whisper, Kokoro, LocalAI) implement the same
//! endpoints, so no single vendor is required.

use std::time::Duration;

use async_trait::async_trait;
use reqwest::multipart::{Form, Part};
use reqwest::{Response, StatusCode};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::{Audio, SpeechError, SpeechToText, TextToSpeech};

#[derive(Clone)]
pub struct SpeechEndpoint {
    pub http: reqwest::Client,
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
}

impl SpeechEndpoint {
    fn post(&self, path: &str) -> reqwest::RequestBuilder {
        let call = self
            .http
            .post(format!("{}{path}", self.base_url.trim_end_matches('/')))
            .timeout(Duration::from_secs(45));
        match self.api_key.as_deref().filter(|key| !key.is_empty()) {
            Some(key) => call.bearer_auth(key),
            None => call,
        }
    }
}

fn unreachable(error: reqwest::Error) -> SpeechError {
    tracing::warn!(error = %error.without_url(), "speech request failed");
    SpeechError::Unreachable
}

async fn check(response: Response) -> Result<Response, SpeechError> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    let message = error_message(&response.text().await.unwrap_or_default());
    tracing::warn!(%status, message, "speech provider returned an error");
    Err(match status {
        StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => SpeechError::Unauthorized,
        StatusCode::TOO_MANY_REQUESTS => SpeechError::RateLimited,
        _ => SpeechError::Provider { status: status.as_u16(), message },
    })
}

fn error_message(body: &str) -> String {
    let json: Option<Value> = serde_json::from_str(body).ok();
    let message = json
        .as_ref()
        .and_then(|v| v.pointer("/error/message").or_else(|| v.get("error")).or_else(|| v.get("message")))
        .and_then(Value::as_str)
        .unwrap_or(body);
    message.trim().chars().take(300).collect()
}

pub struct OpenAiSpeechToText(pub SpeechEndpoint);

#[async_trait]
impl SpeechToText for OpenAiSpeechToText {
    async fn transcribe(&self, audio: Audio, language: &str) -> Result<String, SpeechError> {
        #[derive(Deserialize)]
        struct Reply {
            text: String,
        }
        // The file name's extension is how the API recognizes the format.
        let name = match audio.content_type.split(';').next().unwrap_or_default() {
            "audio/webm" | "video/webm" => "audio.webm",
            "audio/mp4" | "video/mp4" => "audio.mp4",
            "audio/ogg" => "audio.ogg",
            "audio/mpeg" => "audio.mp3",
            _ => "audio.wav",
        };
        let file = Part::stream(audio.bytes).file_name(name);
        let mut form = Form::new().part("file", file).text("model", self.0.model.clone());
        if let Some(code) = language.split('-').next().filter(|code| code.len() == 2) {
            form = form.text("language", code.to_owned());
        }
        let response =
            self.0.post("/audio/transcriptions").multipart(form).send().await.map_err(unreachable)?;
        let reply: Reply = check(response).await?.json().await.map_err(unreachable)?;
        // Some servers put each phrase on a line of its own.
        Ok(reply.text.split_whitespace().collect::<Vec<_>>().join(" "))
    }
}

pub struct OpenAiTextToSpeech {
    pub endpoint: SpeechEndpoint,
    pub voice: String,
}

#[async_trait]
impl TextToSpeech for OpenAiTextToSpeech {
    async fn synthesize(&self, text: &str) -> Result<Audio, SpeechError> {
        let voice = if self.voice.is_empty() { "alloy" } else { &self.voice };
        let body =
            json!({ "model": self.endpoint.model, "voice": voice, "input": text, "response_format": "mp3" });
        let response = self.endpoint.post("/audio/speech").json(&body).send().await.map_err(unreachable)?;
        let bytes = check(response).await?.bytes().await.map_err(unreachable)?;
        Ok(Audio { bytes, content_type: "audio/mpeg".into() })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_details_repeat_what_the_provider_said() {
        let body = r#"{"error":{"message":"This request requires at least $0.50 in balance","code":402}}"#;
        let error = SpeechError::Provider { status: 402, message: error_message(body) };
        assert_eq!(error.to_string(), "The speech provider returned an error (402).");
        assert_eq!(
            error.details(),
            "The speech provider returned an error (402): This request requires at least $0.50 in balance"
        );
        assert_eq!(error_message("Bad gateway\n"), "Bad gateway");
    }
}
