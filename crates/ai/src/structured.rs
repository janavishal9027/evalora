use futures::StreamExt;
use schemars::JsonSchema;
use serde::de::DeserializeOwned;

use crate::{AiError, ChatMessage, ChatModel, ChatRequest};

/// What [`stream_json`] reports while the model writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Piece<'a> {
    Text(&'a str),
    /// The text so far was no good. What follows replaces it.
    Again,
}

type Report<'a> = &'a (dyn Fn(Piece<'_>) + Send + Sync);

/// Asks for a JSON object matching `T` and validates it.
///
/// The schema goes in the prompt rather than a provider's native structured
/// output mode, because those modes accept different JSON Schema subsets and
/// some compatible servers have none. A reply that does not parse is sent back
/// once with the error.
pub async fn complete_json<T: DeserializeOwned + JsonSchema>(
    model: &dyn ChatModel,
    request: ChatRequest,
) -> Result<T, AiError> {
    json_reply(model, request, None).await
}

/// Like [`complete_json`], but passes on the text while the model writes it.
pub async fn stream_json<T: DeserializeOwned + JsonSchema>(
    model: &dyn ChatModel,
    request: ChatRequest,
    report: Report<'_>,
) -> Result<T, AiError> {
    json_reply(model, request, Some(report)).await
}

async fn json_reply<T: DeserializeOwned + JsonSchema>(
    model: &dyn ChatModel,
    mut request: ChatRequest,
    report: Option<Report<'_>>,
) -> Result<T, AiError> {
    let schema = serde_json::to_string(&schemars::schema_for!(T)).unwrap_or_default();
    request.json = true;
    request.system.push_str(&format!(
        "\n\nReply with one JSON object and nothing else: no Markdown and no commentary. It must match this JSON Schema:\n{schema}"
    ));
    let reply = ask(model, &request, report).await?;
    let error = match parse::<T>(&reply) {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };
    tracing::warn!(model = %model.info(), %error, "model returned invalid JSON, asking for a correction");
    request.messages.push(ChatMessage::assistant(reply));
    request.messages.push(ChatMessage::user(format!(
        "That reply was not valid: {error}. Send the corrected JSON object only."
    )));
    if let Some(report) = report {
        report(Piece::Again);
    }
    parse(&ask(model, &request, report).await?).map_err(AiError::InvalidOutput)
}

/// The whole reply. A stream that breaks off is asked for once more, without
/// streaming, because that way the model's own retries apply.
async fn ask(
    model: &dyn ChatModel,
    request: &ChatRequest,
    report: Option<Report<'_>>,
) -> Result<String, AiError> {
    let Some(report) = report else { return model.complete(request).await };
    let mut stream = model.stream(request).await?;
    let mut text = String::new();
    while let Some(piece) = stream.next().await {
        match piece {
            Ok(piece) => {
                report(Piece::Text(&piece));
                text.push_str(&piece);
            }
            Err(error) if error.is_transient() => {
                tracing::warn!(model = %model.info(), %error, "the stream broke off, asking again");
                report(Piece::Again);
                return model.complete(request).await;
            }
            Err(error) => return Err(error),
        }
    }
    Ok(text)
}

fn parse<T: DeserializeOwned>(reply: &str) -> Result<T, String> {
    let json = extract_json(reply).ok_or("no JSON object found")?;
    serde_json::from_str(json).map_err(|error| error.to_string())
}

/// The first complete JSON object in a reply, ignoring code fences and prose.
pub fn extract_json(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let (mut depth, mut in_string, mut escaped) = (0_usize, false, false);
    for (offset, byte) in text[start..].bytes().enumerate() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' if in_string => escaped = true,
            b'"' => in_string = !in_string,
            b'{' if !in_string => depth += 1,
            b'}' if !in_string => {
                depth -= 1;
                if depth == 0 {
                    return Some(&text[start..=start + offset]);
                }
            }
            _ => {}
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_json_among_other_text() {
        assert_eq!(extract_json("```json\n{\"a\": 1}\n```"), Some("{\"a\": 1}"));
        assert_eq!(extract_json("Sure! {\"a\": \"}\\\"{\"} hope it helps {}"), Some("{\"a\": \"}\\\"{\"}"));
        assert_eq!(extract_json("{\"a\": {\"b\": 2}}"), Some("{\"a\": {\"b\": 2}}"));
        assert_eq!(extract_json("{\"cut\": "), None);
        assert_eq!(extract_json("none"), None);
    }
}
