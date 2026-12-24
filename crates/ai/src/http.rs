//! Shared HTTP handling for providers without an SDK.

use futures::{Stream, StreamExt, stream};
use reqwest::{Response, StatusCode};
use serde_json::Value;

use crate::AiError;

impl From<reqwest::Error> for AiError {
    fn from(error: reqwest::Error) -> Self {
        // Without the URL, which can carry a key for some providers.
        tracing::debug!(error = %error.without_url(), "provider request failed");
        AiError::Unreachable
    }
}

pub(crate) fn send_error(error: reqwest::Error) -> AiError {
    if error.is_timeout() { AiError::Timeout } else { error.into() }
}

pub(crate) async fn check(response: Response) -> Result<Response, AiError> {
    let status = response.status();
    if status.is_success() {
        return Ok(response);
    }
    Err(failure(status, &response.text().await.unwrap_or_default()))
}

/// 401 is a key the provider doesn't accept. 403 is a good key that may not do
/// this, for example because its spending limit is reached, so the provider's
/// reason is kept. The words of a 401 are not: they can repeat part of the key.
fn failure(status: StatusCode, body: &str) -> AiError {
    match status {
        StatusCode::UNAUTHORIZED => AiError::Unauthorized,
        StatusCode::TOO_MANY_REQUESTS => AiError::RateLimited(error_message(body)),
        StatusCode::REQUEST_TIMEOUT | StatusCode::GATEWAY_TIMEOUT => AiError::Timeout,
        _ => AiError::Provider { status: status.as_u16(), message: error_message(body) },
    }
}

/// An error sent with status 200, which OpenRouter does once a model has
/// accepted the request. It carries the status that no longer fitted the reply.
pub(crate) fn reply_error(reply: &Value) -> Option<AiError> {
    let code = reply.get("error").filter(|error| !error.is_null())?.get("code").and_then(Value::as_u64);
    let status = code.and_then(|code| StatusCode::from_u16(u16::try_from(code).ok()?).ok());
    Some(failure(status.unwrap_or(StatusCode::BAD_GATEWAY), &reply.to_string()))
}

/// Finds the human-readable part of an error body.
fn error_message(body: &str) -> String {
    let json: Option<Value> = serde_json::from_str(body).ok();
    // Google wraps its errors in a list.
    let json = json.as_ref().map(|v| v.get(0).unwrap_or(v));
    let message = json
        .and_then(|v| v.pointer("/error/message").or_else(|| v.get("error")).or_else(|| v.get("message")))
        .and_then(Value::as_str)
        .unwrap_or(body)
        .trim();
    let message = match json.and_then(|v| v.pointer("/error/metadata")).and_then(upstream_reason) {
        Some(reason) => format!("{message}. {reason}"),
        None => message.to_owned(),
    };
    message.chars().take(300).collect()
}

/// OpenRouter's own message is often only "Provider returned error". What the
/// company that runs the model answered is in the metadata.
fn upstream_reason(metadata: &Value) -> Option<String> {
    let reason = match metadata.get("raw")? {
        Value::String(raw) => error_message(raw),
        Value::Null => return None,
        raw => error_message(&raw.to_string()),
    };
    let provider = metadata.get("provider_name").and_then(Value::as_str).unwrap_or("The model's provider");
    (!reason.is_empty()).then(|| format!("{provider} said: {reason}"))
}

/// The `data:` payloads of a server-sent event stream, as JSON.
pub(crate) fn sse_json(response: Response) -> impl Stream<Item = Result<Value, AiError>> + Send + 'static {
    let bytes = response.bytes_stream().map(|chunk| chunk.map(|c| c.to_vec()).map_err(AiError::from));
    sse_lines(bytes).filter_map(|line| async move {
        let line = match line {
            Ok(line) => line,
            Err(error) => return Some(Err(error)),
        };
        let data = line.strip_prefix("data:")?.trim();
        if data.is_empty() || data == "[DONE]" {
            return None;
        }
        Some(serde_json::from_str(data).map_err(|e| AiError::InvalidOutput(e.to_string())))
    })
}

/// Splits on newlines at byte level, so a character split across two network
/// chunks is decoded only once it is complete.
fn sse_lines(
    bytes: impl Stream<Item = Result<Vec<u8>, AiError>> + Send + 'static,
) -> impl Stream<Item = Result<String, AiError>> + Send + 'static {
    let mut buffer: Vec<u8> = Vec::new();
    bytes.map(Some).chain(stream::iter([None])).flat_map(move |chunk| {
        let mut out = Vec::new();
        match chunk {
            Some(Ok(chunk)) => {
                buffer.extend(chunk);
                while let Some(end) = buffer.iter().position(|b| *b == b'\n') {
                    let line: Vec<u8> = buffer.drain(..=end).collect();
                    out.push(Ok(String::from_utf8_lossy(&line).trim_end().to_owned()));
                }
            }
            Some(Err(error)) => out.push(Err(error)),
            None if !buffer.is_empty() => {
                out.push(Ok(String::from_utf8_lossy(&std::mem::take(&mut buffer)).trim_end().to_owned()));
            }
            None => {}
        }
        stream::iter(out)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn lines_survive_any_chunk_boundary() {
        let text = "data: {\"t\":\"héllo\"}\r\n\ndata: [DONE]";
        for size in 1..text.len() {
            let chunks: Vec<_> = text.as_bytes().chunks(size).map(|c| Ok(c.to_vec())).collect();
            let lines: Vec<_> = sse_lines(stream::iter(chunks)).map(Result::unwrap).collect().await;
            assert_eq!(lines, ["data: {\"t\":\"héllo\"}", "", "data: [DONE]"], "chunk size {size}");
        }
    }

    #[test]
    fn a_rejected_key_differs_from_a_key_without_permission() {
        let body = r#"{"error":{"message":"Key limit exceeded","code":403}}"#;
        let forbidden = failure(StatusCode::FORBIDDEN, body);
        assert_eq!(forbidden, AiError::Provider { status: 403, message: "Key limit exceeded".into() });
        let body = r#"{"error":{"message":"Incorrect API key provided: sk-abc***xyz","code":401}}"#;
        assert_eq!(failure(StatusCode::UNAUTHORIZED, body), AiError::Unauthorized);
        assert!(!AiError::Unauthorized.to_string().contains("sk-"));
    }

    #[test]
    fn finds_the_message_in_common_error_shapes() {
        assert_eq!(error_message(r#"{"error":{"message":"bad model"}}"#), "bad model");
        assert_eq!(error_message(r#"{"error":"model not found"}"#), "model not found");
        assert_eq!(error_message("plain text"), "plain text");
    }

    #[test]
    fn passes_on_the_reason_of_the_company_behind_openrouter() {
        let body = |raw: Value| {
            let metadata = serde_json::json!({ "provider_name": "Google AI Studio", "raw": raw });
            serde_json::json!({ "error": { "message": "Provider returned error", "code": 403, "metadata": metadata } })
        };
        let google = r#"[{"error":{"code":403,"message":"Access denied.","status":"PERMISSION_DENIED"}}]"#;
        let expected = "Provider returned error. Google AI Studio said: Access denied.";
        assert_eq!(error_message(&body(google.into()).to_string()), expected);
        assert_eq!(error_message(&body(serde_json::from_str(google).unwrap()).to_string()), expected);
        assert_eq!(error_message(&body(Value::Null).to_string()), "Provider returned error");
        assert_eq!(error_message(&body("".into()).to_string()), "Provider returned error");
    }

    #[test]
    fn finds_errors_sent_with_status_200() {
        let reply = |text: &str| reply_error(&serde_json::from_str(text).unwrap());
        assert_eq!(reply(r#"{"choices":[{"message":{"content":"OK"}}]}"#), None);
        assert_eq!(reply(r#"{"error":null,"choices":[]}"#), None);
        let limited = AiError::RateLimited("Daily limit reached".into());
        assert!(limited.is_transient());
        assert_eq!(reply(r#"{"error":{"code":429,"message":"Daily limit reached"}}"#), Some(limited));
        let lost = AiError::Provider { status: 502, message: "Provider disconnected".into() };
        assert_eq!(
            reply(r#"{"error":{"code":"server_error","message":"Provider disconnected"}}"#),
            Some(lost.clone())
        );
        assert!(lost.is_transient());
    }
}
