//! Text from job descriptions and resumes, to write an interview with.

use std::time::Duration;

use axum::Json;
use axum::extract::{DefaultBodyLimit, Multipart, Path, State};
use axum::http::StatusCode;
use axum::http::header::{CONTENT_TYPE, LOCATION};
use evalora_domain::api::{DocumentText, ReadLink};
use evalora_intake::{html_text, pdf_text};
use evalora_security::check_url;
use reqwest::Url;
use uuid::Uuid;

use super::{blocking, uploaded_file};
use crate::error::{ApiError, ApiResult};
use crate::extract::{Actor, Body};
use crate::openapi::{Endpoint, post};
use crate::rate_limit::Bucket;
use crate::state::AppState;

const UPLOAD_LIMIT: usize = 10 * 1024 * 1024;
const PAGE_LIMIT: usize = 5 * 1024 * 1024;
const REDIRECTS: usize = 4;

pub fn endpoints() -> Vec<Endpoint> {
    vec![
        post("/orgs/{org}/documents/text", "Read the text of a PDF. Nothing is saved", read_file)
            .upload("multipart/form-data")
            .returns::<DocumentText>()
            .with(|router| router.layer(DefaultBodyLimit::max(UPLOAD_LIMIT))),
        post("/orgs/{org}/documents/link", "Read the text of a public web page. Nothing is saved", read_link)
            .body::<ReadLink>()
            .returns::<DocumentText>(),
    ]
}

fn document(text: &str) -> Json<DocumentText> {
    Json(DocumentText { text: text.chars().take(DocumentText::MAX).collect() })
}

async fn read_file(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
    mut form: Multipart,
) -> ApiResult<Json<DocumentText>> {
    state.member(&actor, org).await?;
    state.limit(Bucket::Expensive, &actor.user_id.to_string())?;
    let (_, bytes) = uploaded_file(&mut form).await?;
    Ok(document(&blocking(move || pdf_text(&bytes)).await??))
}

async fn read_link(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
    Body(input): Body<ReadLink>,
) -> ApiResult<Json<DocumentText>> {
    state.member(&actor, org).await?;
    state.limit(Bucket::Expensive, &actor.user_id.to_string())?;
    let read = tokio::time::timeout(Duration::from_secs(30), fetch(&state, &input.url)).await;
    let (content_type, bytes) = read.map_err(|_| paste_instead("The page took too long to answer."))??;
    let text = blocking(move || page_text(&content_type, &bytes)).await??;
    Ok(document(&text))
}

/// Many job sites turn programs away, and then only the person can read the page.
fn paste_instead(problem: &str) -> ApiError {
    let advice = "Copy the text from the page and paste it into your description, or upload a PDF.";
    ApiError::field("url", format!("{problem} {advice}"))
}

/// Downloads a page. Anyone can type an address here, so each step must lead
/// to a public one, whatever the server allows for AI providers.
async fn fetch(state: &AppState, address: &str) -> ApiResult<(String, Vec<u8>)> {
    let checked =
        |address: &str| check_url(address, false).map_err(|error| ApiError::field("url", error.to_string()));
    let mut url: Url = checked(address)?;
    for _ in 0..=REDIRECTS {
        let response = state.0.page_http.get(url.clone()).send().await;
        let mut response = response.map_err(|error| {
            tracing::info!(host = url.host_str(), error = %error.without_url(), "could not read a page");
            paste_instead("The page could not be reached.")
        })?;
        let header = |name| response.headers().get(name).and_then(|value| value.to_str().ok());
        if response.status().is_redirection()
            && let Some(next) = header(LOCATION)
        {
            let next = url.join(next).map_err(|_| paste_instead("The page could not be reached."))?;
            url = checked(next.as_str())?;
            continue;
        }
        if response.status() != StatusCode::OK {
            let status = response.status().as_u16();
            return Err(paste_instead(&format!("The site didn't let Evalora read this page ({status}).")));
        }
        let content_type = header(CONTENT_TYPE).unwrap_or("text/html").to_ascii_lowercase();
        let mut bytes = Vec::new();
        while let Some(piece) =
            response.chunk().await.map_err(|_| paste_instead("The page could not be read to its end."))?
        {
            bytes.extend_from_slice(&piece);
            if bytes.len() > PAGE_LIMIT {
                return Err(paste_instead("The page is too large."));
            }
        }
        return Ok((content_type, bytes));
    }
    Err(paste_instead("The page forwards too many times."))
}

fn page_text(content_type: &str, bytes: &[u8]) -> ApiResult<String> {
    let text = match content_type.split(';').next().unwrap_or_default().trim() {
        "text/html" | "application/xhtml+xml" => html_text(&String::from_utf8_lossy(bytes)),
        "text/plain" => String::from_utf8_lossy(bytes).trim().to_owned(),
        "application/pdf" => pdf_text(bytes)?,
        _ => return Err(paste_instead("This address isn't a web page or a PDF.")),
    };
    // Pages built by scripts arrive almost empty.
    if text.chars().count() < 80 {
        return Err(paste_instead("The page has no text that Evalora can read."));
    }
    Ok(text.replace('\0', ""))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_pages_and_explains_the_rest() {
        let posting = "We are looking for a Rust engineer who has built and run services on PostgreSQL. ";
        let page = format!("<body><script>track()</script><p>{posting}</p></body>");
        assert_eq!(page_text("text/html; charset=utf-8", page.as_bytes()).unwrap(), posting.trim());
        assert_eq!(page_text("text/plain", posting.as_bytes()).unwrap(), posting.trim());
        for (kind, body) in [("text/html", "<div id=app></div>"), ("image/png", posting)] {
            let Err(ApiError::Invalid(fields)) = page_text(kind, body.as_bytes()) else { panic!("{kind}") };
            assert!(fields["url"].contains("paste it"));
        }
    }
}
