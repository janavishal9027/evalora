use std::sync::Arc;

use async_trait::async_trait;

use crate::{Audio, SpeechError, SpeechToText, TextToSpeech};

/// Tries speech providers in order until one answers. Each gets a single attempt,
/// because someone is waiting in a conversation.
pub struct FallbackSpeech<T: ?Sized>(Vec<Arc<T>>);

impl<T: ?Sized> FallbackSpeech<T> {
    /// `None` when there is nothing to call.
    pub fn new(providers: Vec<Arc<T>>) -> Option<Self> {
        (!providers.is_empty()).then_some(Self(providers))
    }

    async fn first<R, F>(&self, call: impl Fn(Arc<T>) -> F) -> Result<R, SpeechError>
    where
        F: Future<Output = Result<R, SpeechError>>,
    {
        let mut last = SpeechError::Unreachable;
        for (position, provider) in self.0.iter().enumerate() {
            match call(provider.clone()).await {
                Ok(value) => return Ok(value),
                Err(error) => {
                    tracing::warn!(position, %error, "speech provider failed");
                    last = error;
                }
            }
        }
        Err(last)
    }
}

#[async_trait]
impl SpeechToText for FallbackSpeech<dyn SpeechToText> {
    async fn transcribe(&self, audio: Audio, language: &str) -> Result<String, SpeechError> {
        self.first(|provider| {
            let audio = audio.clone();
            async move { provider.transcribe(audio, language).await }
        })
        .await
    }
}

#[async_trait]
impl TextToSpeech for FallbackSpeech<dyn TextToSpeech> {
    async fn synthesize(&self, text: &str) -> Result<Audio, SpeechError> {
        self.first(|provider| async move { provider.synthesize(text).await }).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Hears(Result<&'static str, SpeechError>);

    #[async_trait]
    impl SpeechToText for Hears {
        async fn transcribe(&self, _: Audio, _: &str) -> Result<String, SpeechError> {
            self.0.clone().map(str::to_owned)
        }
    }

    async fn transcribe(replies: Vec<Result<&'static str, SpeechError>>) -> Result<String, SpeechError> {
        let providers = replies.into_iter().map(|reply| Arc::new(Hears(reply)) as Arc<dyn SpeechToText>);
        let audio = Audio { bytes: Default::default(), content_type: "audio/wav".into() };
        FallbackSpeech::new(providers.collect()).unwrap().transcribe(audio, "en").await
    }

    #[tokio::test]
    async fn the_next_provider_takes_over() {
        let limited = || Err(SpeechError::RateLimited);
        assert_eq!(transcribe(vec![Ok("first"), Ok("second")]).await, Ok("first".into()));
        assert_eq!(transcribe(vec![limited(), Ok("second")]).await, Ok("second".into()));
        assert_eq!(
            transcribe(vec![limited(), Err(SpeechError::Unauthorized)]).await,
            Err(SpeechError::Unauthorized)
        );
        assert!(FallbackSpeech::<dyn SpeechToText>::new(vec![]).is_none());
    }
}
