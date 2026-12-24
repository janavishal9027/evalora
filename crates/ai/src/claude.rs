use std::time::Duration;

use anthropic::types::messages::{
    EffortLevel, Message, MessageCreateParams, MessageParam, OutputConfig, StopReason,
};
use anthropic::{ApiErrorKind, CallError, Client};
use async_trait::async_trait;
use futures::StreamExt;
use futures::channel::mpsc;

use crate::{AiError, ChatModel, ChatRequest, ChatRole, ModelInfo, TextStream};

/// Anthropic Claude through the official SDK.
pub struct ClaudeModel {
    client: Client,
    model: String,
}

impl ClaudeModel {
    pub fn new(api_key: &str, model: &str) -> Result<Self, AiError> {
        // Retries belong to `FallbackModel`, so every provider behaves the same.
        let client = Client::builder()
            .api_key(api_key)
            .max_retries(0)
            .timeout(Duration::from_secs(180))
            .build()
            .map_err(|_| AiError::Unauthorized)?;
        Ok(Self { client, model: model.into() })
    }

    fn params(&self, request: &ChatRequest) -> MessageCreateParams {
        let messages: Vec<_> = request
            .messages
            .iter()
            .map(|message| match message.role {
                ChatRole::User => MessageParam::user(message.content.as_str()),
                ChatRole::Assistant => MessageParam::assistant(message.content.as_str()),
            })
            .collect();
        let params = MessageCreateParams::new(self.model.as_str(), messages, request.max_tokens.into())
            .system(request.system.as_str());
        // Models older than Claude 4.6 reject effort, so it is sent only when latency matters.
        if request.low_latency && !is_older_model(&self.model) {
            params.output_config(OutputConfig::new().effort(EffortLevel::Low))
        } else {
            params
        }
    }
}

fn is_older_model(model: &str) -> bool {
    [
        "claude-3",
        "claude-haiku-4",
        "claude-sonnet-4-5",
        "claude-sonnet-4-2",
        "claude-opus-4-1",
        "claude-opus-4-2",
    ]
    .iter()
    .any(|prefix| model.starts_with(prefix))
}

fn short(error: &impl ToString) -> String {
    error.to_string().chars().take(300).collect()
}

fn translate(error: CallError) -> AiError {
    match error {
        CallError::Api(error) => match error.kind() {
            ApiErrorKind::Authentication => AiError::Unauthorized,
            ApiErrorKind::RateLimit => AiError::RateLimited(short(&error)),
            _ => AiError::Provider { status: error.status().as_u16(), message: short(&error) },
        },
        CallError::Timeout(_) => AiError::Timeout,
        _ => AiError::Unreachable,
    }
}

fn stop_error(message: &Message) -> Option<AiError> {
    match message.stop_reason {
        Some(StopReason::Refusal) => Some(AiError::Refused),
        Some(StopReason::MaxTokens) => Some(AiError::Truncated),
        _ => None,
    }
}

#[async_trait]
impl ChatModel for ClaudeModel {
    fn info(&self) -> ModelInfo {
        ModelInfo { provider: "Anthropic Claude".into(), model: self.model.clone() }
    }

    async fn complete(&self, request: &ChatRequest) -> Result<String, AiError> {
        let message = self.client.messages().create(self.params(request)).await.map_err(translate)?;
        if let Some(error) = stop_error(&message) {
            return Err(error);
        }
        let text = message.text().to_string();
        if text.trim().is_empty() { Err(AiError::InvalidOutput("empty message".into())) } else { Ok(text) }
    }

    async fn stream(&self, request: &ChatRequest) -> Result<TextStream, AiError> {
        let mut events = self
            .client
            .messages()
            .create_stream(self.params(request))
            .accumulate()
            .await
            .map_err(translate)?;
        let (sender, receiver) = mpsc::unbounded();
        // Dropping the receiver makes the next send fail, which ends the task and the request.
        tokio::spawn(async move {
            loop {
                let item = match events.try_next().await {
                    Ok(Some(event)) => match event.text_delta() {
                        Some(text) => Ok(text.to_string()),
                        None if sender.is_closed() => return,
                        None => continue,
                    },
                    Ok(None) => break,
                    Err(error) => {
                        tracing::warn!(%error, "Claude stream failed");
                        Err(AiError::Unreachable)
                    }
                };
                let failed = item.is_err();
                if sender.unbounded_send(item).is_err() || failed {
                    return;
                }
            }
            if let Ok(message) = events.final_message().await
                && let Some(error) = stop_error(&message)
            {
                let _ = sender.unbounded_send(Err(error));
            }
        });
        Ok(receiver.boxed())
    }
}
