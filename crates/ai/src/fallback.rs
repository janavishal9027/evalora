use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;

use crate::{AiError, ChatModel, ChatRequest, ModelInfo, TextStream};

/// Tries models in order. Each gets a few attempts at transient failures before
/// the next takes over.
pub struct FallbackModel {
    models: Vec<Arc<dyn ChatModel>>,
    backoff: Duration,
}

impl FallbackModel {
    const ATTEMPTS: u32 = 3;

    /// `None` when there is nothing to call.
    pub fn new(models: Vec<Arc<dyn ChatModel>>) -> Option<Self> {
        (!models.is_empty()).then_some(Self { models, backoff: Duration::from_millis(400) })
    }

    async fn attempt<T, F>(&self, call: impl Fn(Arc<dyn ChatModel>) -> F) -> Result<T, AiError>
    where
        F: Future<Output = Result<T, AiError>>,
    {
        let mut last = AiError::NotConfigured;
        for model in &self.models {
            for attempt in 1..=Self::ATTEMPTS {
                match call(model.clone()).await {
                    Ok(value) => return Ok(value),
                    Err(error) => {
                        tracing::warn!(model = %model.info(), attempt, %error, "AI request failed");
                        let retry = error.is_transient() && attempt < Self::ATTEMPTS;
                        last = error;
                        if !retry {
                            break;
                        }
                        tokio::time::sleep(self.backoff * 3_u32.pow(attempt - 1)).await;
                    }
                }
            }
        }
        Err(last)
    }
}

#[async_trait]
impl ChatModel for FallbackModel {
    fn info(&self) -> ModelInfo {
        self.models[0].info()
    }

    async fn complete(&self, request: &ChatRequest) -> Result<String, AiError> {
        self.attempt(|model| async move { model.complete(request).await }).await
    }

    /// Falls back only until a stream opens. After that, text may already have
    /// been spoken, so starting over would repeat it.
    async fn stream(&self, request: &ChatRequest) -> Result<TextStream, AiError> {
        self.attempt(|model| async move { model.stream(request).await }).await
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;

    use futures::{StreamExt, stream};

    use super::*;

    struct Scripted(Mutex<Vec<Result<String, AiError>>>, &'static str);

    impl Scripted {
        fn model(name: &'static str, mut replies: Vec<Result<&str, AiError>>) -> Arc<dyn ChatModel> {
            replies.reverse();
            Arc::new(Self(Mutex::new(replies.into_iter().map(|r| r.map(str::to_owned)).collect()), name))
        }
    }

    #[async_trait]
    impl ChatModel for Scripted {
        fn info(&self) -> ModelInfo {
            ModelInfo { provider: self.1.into(), model: "test".into() }
        }
        async fn complete(&self, _: &ChatRequest) -> Result<String, AiError> {
            self.0.lock().unwrap().pop().unwrap_or(Err(AiError::Unreachable))
        }
        async fn stream(&self, request: &ChatRequest) -> Result<TextStream, AiError> {
            let text = self.complete(request).await?;
            Ok(stream::iter([Ok(text)]).boxed())
        }
    }

    fn chain(models: Vec<Arc<dyn ChatModel>>) -> FallbackModel {
        FallbackModel { backoff: Duration::ZERO, ..FallbackModel::new(models).unwrap() }
    }

    fn request() -> ChatRequest {
        ChatRequest::new("s", vec![crate::ChatMessage::user("hi")])
    }

    #[tokio::test]
    async fn retries_transient_errors_on_the_same_model() {
        let model = chain(vec![Scripted::model(
            "a",
            vec![Err(AiError::RateLimited("busy".into())), Err(AiError::Timeout), Ok("done")],
        )]);
        assert_eq!(model.complete(&request()).await, Ok("done".into()));
    }

    #[tokio::test]
    async fn moves_on_at_once_when_retrying_cannot_help() {
        let first = Scripted::model("a", vec![Err(AiError::Unauthorized), Ok("should not be reached")]);
        let model = chain(vec![first, Scripted::model("b", vec![Ok("from b")])]);
        assert_eq!(model.complete(&request()).await, Ok("from b".into()));
    }

    #[tokio::test]
    async fn reports_the_last_error_when_everything_fails() {
        let model =
            chain(vec![Scripted::model("a", vec![]), Scripted::model("b", vec![Err(AiError::Unauthorized)])]);
        assert_eq!(model.complete(&request()).await, Err(AiError::Unauthorized));
    }

    #[test]
    fn needs_at_least_one_model() {
        assert!(FallbackModel::new(vec![]).is_none());
    }
}
