use schemars::JsonSchema;
use serde::de::DeserializeOwned;

use crate::{AiError, ChatMessage, ChatModel, ChatRequest};

/// Asks for a JSON object matching `T` and validates it.
///
/// The schema goes in the prompt rather than a provider's native structured
/// output mode, because those modes accept different JSON Schema subsets and
/// some compatible servers have none. A reply that does not parse is sent back
/// once with the error.
pub async fn complete_json<T: DeserializeOwned + JsonSchema>(
    model: &dyn ChatModel,
    mut request: ChatRequest,
) -> Result<T, AiError> {
    let schema = serde_json::to_string(&schemars::schema_for!(T)).unwrap_or_default();
    request.json = true;
    request.system.push_str(&format!(
        "\n\nReply with one JSON object and nothing else: no Markdown and no commentary. It must match this JSON Schema:\n{schema}"
    ));
    let reply = model.complete(&request).await?;
    let error = match parse::<T>(&reply) {
        Ok(value) => return Ok(value),
        Err(error) => error,
    };
    tracing::warn!(model = %model.info(), %error, "model returned invalid JSON, asking for a correction");
    request.messages.push(ChatMessage::assistant(reply));
    request.messages.push(ChatMessage::user(format!(
        "That reply was not valid: {error}. Send the corrected JSON object only."
    )));
    parse(&model.complete(&request).await?).map_err(AiError::InvalidOutput)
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
