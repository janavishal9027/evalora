//! Turns an organization's stored provider settings into clients.

use std::io;
use std::sync::Arc;

use evalora_ai::{AiError, ChatModel, ClaudeModel, FallbackModel, GeminiModel, OpenAiModel};
use evalora_database::ProviderRow;
use evalora_domain::ProviderKind;
use evalora_security::{check_url, is_public_ip};
use evalora_voice_engine::{
    FallbackSpeech, OpenAiSpeechToText, OpenAiTextToSpeech, SpeechEndpoint, SpeechToText, TextToSpeech,
};
use reqwest::dns::{Addrs, Name, Resolve, Resolving};
use uuid::Uuid;

use crate::error::{ApiError, ApiResult};
use crate::state::AppState;

/// Resolves names, but only to public addresses. This closes the gap between
/// checking a URL and connecting to it, where DNS could give a different answer.
pub struct PublicOnlyResolver;

impl Resolve for PublicOnlyResolver {
    fn resolve(&self, name: Name) -> Resolving {
        Box::pin(async move {
            let found = tokio::net::lookup_host((name.as_str(), 0)).await?;
            let public: Vec<_> = found.filter(|address| is_public_ip(address.ip())).collect();
            if public.is_empty() {
                return Err(io::Error::new(io::ErrorKind::PermissionDenied, "not a public address").into());
            }
            Ok(Box::new(public.into_iter()) as Addrs)
        })
    }
}

/// The providers of one organization, in the order they are tried.
#[derive(Clone, Default)]
pub struct Models {
    pub chat: Option<Arc<dyn ChatModel>>,
    pub speech_to_text: Option<Arc<dyn SpeechToText>>,
    pub text_to_speech: Option<Arc<dyn TextToSpeech>>,
}

impl Models {
    pub fn chat(&self) -> Result<&dyn ChatModel, AiError> {
        self.chat.as_deref().ok_or(AiError::NotConfigured)
    }
}

/// Ties a sealed provider key to its row, so ciphertext cannot be moved between rows.
pub fn key_context(organization: Uuid) -> String {
    format!("provider:{organization}")
}

impl AppState {
    pub(crate) async fn models(&self, organization: Uuid) -> ApiResult<Models> {
        let mut chat: Vec<Arc<dyn ChatModel>> = Vec::new();
        let mut hearing: Vec<Arc<dyn SpeechToText>> = Vec::new();
        let mut speaking: Vec<Arc<dyn TextToSpeech>> = Vec::new();
        for provider in self.db().active_providers(organization).await? {
            let loaded = match self.connect(&provider) {
                Ok(loaded) => loaded,
                Err(error) => {
                    // One broken provider must not take the others down.
                    tracing::warn!(provider = %provider.id, %error, "skipping an unusable AI provider");
                    continue;
                }
            };
            chat.extend(loaded.chat);
            hearing.extend(loaded.speech_to_text);
            speaking.extend(loaded.text_to_speech);
        }
        Ok(Models {
            chat: FallbackModel::new(chat).map(|model| Arc::new(model) as _),
            speech_to_text: FallbackSpeech::new(hearing).map(|speech| Arc::new(speech) as _),
            text_to_speech: FallbackSpeech::new(speaking).map(|speech| Arc::new(speech) as _),
        })
    }

    /// Builds the clients of a single provider.
    pub(crate) fn connect(&self, row: &ProviderRow) -> ApiResult<Models> {
        let inner = &self.0;
        let key = match &row.api_key_cipher {
            Some(sealed) => {
                let context = key_context(row.organization_id);
                Some(inner.services.cipher.decrypt(sealed, &context).map_err(ApiError::internal)?)
            }
            None => None,
        };
        let (http, base_url) = match row.kind {
            ProviderKind::OpenAi => (&inner.http, OpenAiModel::OPENAI_URL.to_owned()),
            ProviderKind::OpenRouter => (&inner.http, OpenAiModel::OPENROUTER_URL.to_owned()),
            ProviderKind::HuggingFace => (&inner.http, OpenAiModel::HUGGING_FACE_URL.to_owned()),
            ProviderKind::Gemini => (&inner.http, GeminiModel::URL.to_owned()),
            ProviderKind::Claude => (&inner.http, String::new()),
            ProviderKind::Ollama | ProviderKind::OpenAiCompatible => {
                let url = if row.base_url.is_empty() { OpenAiModel::OLLAMA_URL } else { &row.base_url };
                self.check_provider_url(url)?;
                (&inner.custom_http, url.to_owned())
            }
        };
        let required_key = || key.clone().ok_or_else(|| ApiError::from(AiError::Unauthorized));
        let mut models = Models::default();
        if !row.chat_model.is_empty() {
            models.chat = Some(match row.kind {
                ProviderKind::Claude => Arc::new(ClaudeModel::new(&required_key()?, &row.chat_model)?),
                ProviderKind::Gemini => {
                    Arc::new(GeminiModel::new(http.clone(), &base_url, required_key()?, &row.chat_model))
                }
                _ => Arc::new(OpenAiModel::new(
                    http.clone(),
                    &row.name,
                    &base_url,
                    key.clone(),
                    &row.chat_model,
                )),
            });
        }
        let endpoint = |model: &str| SpeechEndpoint {
            http: http.clone(),
            base_url: base_url.clone(),
            api_key: key.clone(),
            model: model.to_owned(),
        };
        if !row.stt_model.is_empty() {
            models.speech_to_text = Some(Arc::new(OpenAiSpeechToText(endpoint(&row.stt_model))));
        }
        if !row.tts_model.is_empty() {
            let voice = row.tts_voice.clone();
            models.text_to_speech =
                Some(Arc::new(OpenAiTextToSpeech { endpoint: endpoint(&row.tts_model), voice }));
        }
        Ok(models)
    }

    pub(crate) fn check_provider_url(&self, url: &str) -> ApiResult<()> {
        check_url(url, self.config().allow_private_ai_hosts)
            .map(|_| ())
            .map_err(|error| ApiError::field("base_url", error.to_string()))
    }
}
