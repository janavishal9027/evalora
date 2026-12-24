//! Provider-independent access to language models.
//!
//! Callers depend on [`ChatModel`]. Providers translate it to their own wire
//! format, and [`FallbackModel`] adds retries and falls back between them.

mod claude;
mod fallback;
mod gemini;
mod http;
mod openai;
mod structured;

use async_trait::async_trait;
use futures::stream::BoxStream;

pub use claude::ClaudeModel;
pub use fallback::FallbackModel;
pub use gemini::GeminiModel;
pub use openai::OpenAiModel;
pub use structured::{Piece, complete_json, extract_json, stream_json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatRole {
    User,
    Assistant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChatMessage {
    pub role: ChatRole,
    pub content: String,
}

impl ChatMessage {
    pub fn user(content: impl Into<String>) -> Self {
        Self { role: ChatRole::User, content: content.into() }
    }

    pub fn assistant(content: impl Into<String>) -> Self {
        Self { role: ChatRole::Assistant, content: content.into() }
    }
}

#[derive(Debug, Clone)]
pub struct ChatRequest {
    pub system: String,
    pub messages: Vec<ChatMessage>,
    /// Includes hidden reasoning on models that think, so leave headroom.
    pub max_tokens: u32,
    /// Ask for a single JSON object.
    pub json: bool,
    /// Prefer a fast reply over a deeper one, for live conversation.
    pub low_latency: bool,
}

impl ChatRequest {
    pub fn new(system: impl Into<String>, messages: Vec<ChatMessage>) -> Self {
        Self { system: system.into(), messages, max_tokens: 16_000, json: false, low_latency: false }
    }

    #[must_use]
    pub fn low_latency(mut self) -> Self {
        self.low_latency = true;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelInfo {
    pub provider: String,
    pub model: String,
}

impl std::fmt::Display for ModelInfo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} / {}", self.provider, self.model)
    }
}

/// Messages are safe to show to the user who configured the provider.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AiError {
    #[error("No AI provider is configured.")]
    NotConfigured,
    #[error(
        "The provider rejected the API key. It may be deleted, disabled or expired. Create a new key there and save it here."
    )]
    Unauthorized,
    #[error("This provider needs an API key.")]
    MissingKey,
    /// With the provider's reason, because a used-up daily limit and a busy
    /// model need different answers.
    #[error("The provider is limiting requests: {0}")]
    RateLimited(String),
    #[error("The provider took too long to answer.")]
    Timeout,
    #[error("The provider could not be reached.")]
    Unreachable,
    #[error("The model declined to answer.")]
    Refused,
    #[error("The model's answer was cut off.")]
    Truncated,
    #[error("The provider returned an error ({status}): {message}")]
    Provider { status: u16, message: String },
    #[error("The model returned an answer in an unexpected format.")]
    InvalidOutput(String),
}

impl AiError {
    pub(crate) fn is_transient(&self) -> bool {
        matches!(self, Self::RateLimited(_) | Self::Timeout | Self::Unreachable)
            || matches!(self, Self::Provider { status, .. } if *status >= 500)
    }
}

pub type TextStream = BoxStream<'static, Result<String, AiError>>;

#[async_trait]
pub trait ChatModel: Send + Sync {
    fn info(&self) -> ModelInfo;

    async fn complete(&self, request: &ChatRequest) -> Result<String, AiError>;

    /// Text as it is generated.
    async fn stream(&self, request: &ChatRequest) -> Result<TextStream, AiError>;
}
