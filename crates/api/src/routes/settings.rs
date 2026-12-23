//! AI providers, API keys and the audit log.

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use chrono::{Duration, Utc};
use evalora_ai::{ChatMessage, ChatRequest};
use evalora_domain::ProviderKind;
use evalora_domain::api::{
    AiProvider, AiProviderInput, ApiKey, AuditEntry, CreateApiKey, CreatedApiKey, Page, ProviderTest,
};
use evalora_domain::rbac::Permission;
use evalora_security::{hash_token, new_api_key};
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::extract::{Actor, Body, Paging, Person};
use crate::models::key_context;
use crate::openapi::{Endpoint, delete, get, post, put};
use crate::policy::On;
use crate::rate_limit::Bucket;
use crate::state::AppState;

pub fn endpoints() -> Vec<Endpoint> {
    vec![
        get("/orgs/{org}/ai-providers", "List AI providers. Keys are never returned", providers)
            .returns::<Vec<AiProvider>>(),
        post("/orgs/{org}/ai-providers", "Add an AI provider", create_provider)
            .body::<AiProviderInput>()
            .returns::<Vec<AiProvider>>(),
        put("/orgs/{org}/ai-providers/{id}", "Update an AI provider", update_provider)
            .body::<AiProviderInput>()
            .returns::<Vec<AiProvider>>(),
        delete("/orgs/{org}/ai-providers/{id}", "Remove an AI provider", delete_provider),
        post("/orgs/{org}/ai-providers/{id}/test", "Check that a provider answers", test_provider)
            .returns::<ProviderTest>(),
        get("/orgs/{org}/api-keys", "List API keys", api_keys).returns::<Vec<ApiKey>>(),
        post("/orgs/{org}/api-keys", "Create an API key. Its secret is shown once", create_key)
            .body::<CreateApiKey>()
            .returns::<CreatedApiKey>(),
        delete("/orgs/{org}/api-keys/{id}", "Revoke an API key", revoke_key),
        get("/orgs/{org}/audit-log", "Sensitive actions, newest first", audit_log)
            .query::<Paging>()
            .returns::<Page<AuditEntry>>(),
    ]
}

async fn manage(state: &AppState, actor: &Actor, org: Uuid) -> ApiResult<()> {
    state.require(actor, On::Organization(org), Permission::ManageOrganization).await?;
    Ok(())
}

async fn providers(
    State(state): State<AppState>,
    Person(actor): Person,
    Path(org): Path<Uuid>,
) -> ApiResult<Json<Vec<AiProvider>>> {
    manage(&state, &actor, org).await?;
    Ok(Json(state.db().ai_providers(org).await?))
}

async fn save(state: &AppState, org: Uuid, id: Option<Uuid>, mut input: AiProviderInput) -> ApiResult<Uuid> {
    input.validate()?;
    if matches!(input.kind, ProviderKind::Ollama | ProviderKind::OpenAiCompatible) {
        if !input.base_url.trim().is_empty() {
            state.check_provider_url(&input.base_url)?;
        }
    } else {
        // Hosted providers have one address. Storing another would only mislead.
        input.base_url.clear();
    }
    let key = input.api_key.as_deref().map(str::trim).filter(|key| !key.is_empty());
    let sealed = match key {
        Some(key) => {
            Some(state.services().cipher.encrypt(key, &key_context(org)).map_err(ApiError::internal)?)
        }
        None => None,
    };
    Ok(state.db().save_provider(org, id, &input, sealed).await?)
}

async fn create_provider(
    State(state): State<AppState>,
    Person(actor): Person,
    Path(org): Path<Uuid>,
    Body(input): Body<AiProviderInput>,
) -> ApiResult<Json<Vec<AiProvider>>> {
    manage(&state, &actor, org).await?;
    let id = save(&state, org, None, input).await?;
    state.audit(&actor, Some(org), "ai_provider.created", ("ai_provider", Some(id))).await;
    Ok(Json(state.db().ai_providers(org).await?))
}

async fn update_provider(
    State(state): State<AppState>,
    Person(actor): Person,
    Path((org, id)): Path<(Uuid, Uuid)>,
    Body(input): Body<AiProviderInput>,
) -> ApiResult<Json<Vec<AiProvider>>> {
    manage(&state, &actor, org).await?;
    save(&state, org, Some(id), input).await?;
    state.audit(&actor, Some(org), "ai_provider.updated", ("ai_provider", Some(id))).await;
    Ok(Json(state.db().ai_providers(org).await?))
}

async fn delete_provider(
    State(state): State<AppState>,
    Person(actor): Person,
    Path((org, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    manage(&state, &actor, org).await?;
    state.db().delete_provider(org, id).await?;
    state.audit(&actor, Some(org), "ai_provider.deleted", ("ai_provider", Some(id))).await;
    Ok(StatusCode::NO_CONTENT)
}

/// Sends a tiny request, so a wrong key or model name shows up here and not in
/// the middle of an interview.
async fn test_provider(
    State(state): State<AppState>,
    Person(actor): Person,
    Path((org, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<Json<ProviderTest>> {
    manage(&state, &actor, org).await?;
    state.limit(Bucket::Expensive, &org.to_string())?;
    let row = state.db().provider(org, id).await?;
    let models = match state.connect(&row) {
        Ok(models) => models,
        Err(error @ (ApiError::Upstream(_) | ApiError::Invalid(_))) => {
            let fields = error.body().error.fields;
            let message = fields.into_values().next().unwrap_or_else(|| error.to_string());
            return Ok(Json(ProviderTest { ok: false, message }));
        }
        Err(error) => return Err(error),
    };
    let mut results = Vec::new();
    if let Some(chat) = &models.chat {
        let request =
            ChatRequest::new("You are a connection test.", vec![ChatMessage::user("Reply with: OK")]);
        let result = chat.complete(&request.low_latency()).await;
        results.push(("Chat", result.map(|_| ()).map_err(|error| error.to_string())));
    }
    if let Some(speech) = &models.text_to_speech {
        let result = speech.synthesize("Hello.").await;
        results.push(("Text to speech", result.map(|_| ()).map_err(|error| error.to_string())));
    }
    if let Some(speech) = &models.speech_to_text {
        // Half a second of silence. Only the connection matters here.
        let audio = evalora_voice_engine::Audio {
            bytes: evalora_voice_engine::to_wav(&[0; 8_000], evalora_voice_engine::SAMPLE_RATE),
            content_type: "audio/wav".into(),
        };
        let result = speech.transcribe(audio, "en").await;
        results.push(("Speech to text", result.map(|_| ()).map_err(|error| error.to_string())));
    }
    let ok = results.iter().all(|(_, result)| result.is_ok());
    let lines = results.into_iter().map(|(name, result)| match result {
        Ok(()) => format!("{name}: working."),
        Err(error) => format!("{name}: {error}"),
    });
    Ok(Json(ProviderTest { ok, message: lines.collect::<Vec<_>>().join(" ") }))
}

async fn api_keys(
    State(state): State<AppState>,
    Person(actor): Person,
    Path(org): Path<Uuid>,
) -> ApiResult<Json<Vec<ApiKey>>> {
    manage(&state, &actor, org).await?;
    Ok(Json(state.db().api_keys(org).await?))
}

async fn create_key(
    State(state): State<AppState>,
    Person(actor): Person,
    Path(org): Path<Uuid>,
    Body(input): Body<CreateApiKey>,
) -> ApiResult<Json<CreatedApiKey>> {
    manage(&state, &actor, org).await?;
    input.validate()?;
    let secret = new_api_key();
    let prefix: String = secret.chars().take(12).collect();
    let expires_at = input.expires_in_days.map(|days| Utc::now() + Duration::days(days));
    let name = input.name.trim();
    let hash = hash_token(&secret);
    let api_key = state.db().create_api_key(org, actor.user_id, name, &prefix, &hash, expires_at).await?;
    state.audit(&actor, Some(org), "api_key.created", ("api_key", Some(api_key.id))).await;
    Ok(Json(CreatedApiKey { api_key, secret }))
}

async fn revoke_key(
    State(state): State<AppState>,
    Person(actor): Person,
    Path((org, id)): Path<(Uuid, Uuid)>,
) -> ApiResult<StatusCode> {
    manage(&state, &actor, org).await?;
    state.db().revoke_api_key(org, id).await?;
    state.audit(&actor, Some(org), "api_key.revoked", ("api_key", Some(id))).await;
    Ok(StatusCode::NO_CONTENT)
}

async fn audit_log(
    State(state): State<AppState>,
    actor: Actor,
    Path(org): Path<Uuid>,
    Query(paging): Query<Paging>,
) -> ApiResult<Json<Page<AuditEntry>>> {
    manage(&state, &actor, org).await?;
    Ok(Json(state.db().audit_log(org, paging.limit(), paging.offset()).await?))
}
