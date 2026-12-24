//! Server-side voice processing.
//!
//! The apps stream 16 kHz mono PCM. [`Vad`] turns it into utterances, a
//! [`SpeechToText`] provider transcribes them, and [`SentenceSplitter`] feeds the
//! interviewer's reply to a [`TextToSpeech`] provider one sentence at a time, so
//! speech starts before the whole reply exists.

mod fallback;
mod providers;
mod sentences;
mod vad;
mod wav;

use async_trait::async_trait;
use bytes::Bytes;

pub use fallback::FallbackSpeech;
pub use providers::{OpenAiSpeechToText, OpenAiTextToSpeech, SpeechEndpoint};
pub use sentences::SentenceSplitter;
pub use vad::{Vad, VadConfig, VadEvent};
pub use wav::{pcm_from_bytes, to_wav};

pub const SAMPLE_RATE: u32 = 16_000;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SpeechError {
    #[error("The speech provider rejected the API key.")]
    Unauthorized,
    #[error("The speech provider is rate limiting requests.")]
    RateLimited,
    #[error("The speech provider could not be reached.")]
    Unreachable,
    #[error("The speech provider returned an error ({status}).")]
    Provider { status: u16, message: String },
}

impl SpeechError {
    /// With the provider's own words. They can be about billing, so they are for
    /// the people who set the provider up and not for candidates.
    pub fn details(&self) -> String {
        match self {
            Self::Provider { status, message } if !message.is_empty() => {
                format!("The speech provider returned an error ({status}): {message}")
            }
            _ => self.to_string(),
        }
    }
}

/// Encoded audio a web view can play.
#[derive(Debug, Clone)]
pub struct Audio {
    pub bytes: Bytes,
    pub content_type: String,
}

#[async_trait]
pub trait SpeechToText: Send + Sync {
    /// Transcribes one utterance. `language` is an ISO 639-1 code.
    async fn transcribe(&self, audio: Audio, language: &str) -> Result<String, SpeechError>;
}

#[async_trait]
pub trait TextToSpeech: Send + Sync {
    async fn synthesize(&self, text: &str) -> Result<Audio, SpeechError>;
}
