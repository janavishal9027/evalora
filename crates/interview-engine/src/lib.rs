//! Everything Evalora asks a language model to do: design interviews, conduct
//! them, evaluate them and coach people who practise.

mod evaluate;
mod generate;
mod practice;
mod prompt;
mod resume;
mod turn;

pub use evalora_ai::Piece;
pub use evaluate::{Evaluation, EvaluationInput, TranscriptLine, describe_answer, evaluate};
pub use generate::generate_interview;
pub use practice::{PracticeContext, coach, suggest_answer};
pub use resume::parse_resume;
pub use turn::{TurnContext, TurnResult, take_turn};

#[cfg(test)]
pub(crate) mod testing {
    use std::sync::Mutex;

    use async_trait::async_trait;
    use evalora_ai::{AiError, ChatModel, ChatRequest, ModelInfo, TextStream};
    use futures::{StreamExt, stream};

    /// Returns queued replies and records what it was asked.
    pub struct FakeModel {
        replies: Mutex<Vec<Result<String, AiError>>>,
        pub requests: Mutex<Vec<ChatRequest>>,
    }

    impl FakeModel {
        pub fn new<const N: usize>(replies: [Result<&str, AiError>; N]) -> Self {
            let replies = replies.into_iter().rev().map(|r| r.map(str::to_owned)).collect();
            Self { replies: Mutex::new(replies), requests: Mutex::default() }
        }
    }

    #[async_trait]
    impl ChatModel for FakeModel {
        fn info(&self) -> ModelInfo {
            ModelInfo { provider: "fake".into(), model: "fake-1".into() }
        }

        async fn complete(&self, request: &ChatRequest) -> Result<String, AiError> {
            self.requests.lock().unwrap().push(request.clone());
            self.replies.lock().unwrap().pop().unwrap_or(Err(AiError::Unreachable))
        }

        /// Streams one character at a time, the hardest case for parsing.
        /// A `¶` in the reply becomes a failure part-way through.
        async fn stream(&self, request: &ChatRequest) -> Result<TextStream, AiError> {
            let text = self.complete(request).await?;
            let pieces: Vec<_> = text
                .chars()
                .map(|c| if c == '¶' { Err(AiError::Unreachable) } else { Ok(c.to_string()) })
                .collect();
            Ok(stream::iter(pieces).boxed())
        }
    }
}
