use axum::Json;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use evalora_ai::AiError;
use evalora_code_runner::RunError;
use evalora_database::DbError;
use evalora_domain::ValidationErrors;
use evalora_domain::api::{ErrorBody, ErrorDetail};
use evalora_intake::IntakeError;
use evalora_storage::StorageError;
use evalora_voice_engine::SpeechError;

pub type ApiResult<T> = Result<T, ApiError>;

#[derive(Debug, thiserror::Error)]
pub enum ApiError {
    #[error("Sign in to continue.")]
    Unauthorized,
    #[error("Your role doesn't allow this.")]
    Forbidden,
    #[error("Not found. It may have been deleted, or you may not have access.")]
    NotFound,
    #[error("{0}")]
    BadRequest(String),
    #[error("{0}")]
    Conflict(String),
    #[error("Check the highlighted fields.")]
    Invalid(ValidationErrors),
    #[error("Too many requests. Try again in {0} seconds.")]
    RateLimited(u64),
    /// A provider the organization configured failed. The text is safe to show.
    #[error("{0}")]
    Upstream(String),
    #[error("{0}")]
    Unavailable(&'static str),
    #[error("Something went wrong. Please try again.")]
    Internal(#[source] Box<dyn std::error::Error + Send + Sync>),
}

impl ApiError {
    pub fn bad(message: impl Into<String>) -> Self {
        Self::BadRequest(message.into())
    }

    pub fn field(name: &str, message: impl Into<String>) -> Self {
        Self::Invalid(ValidationErrors::from([(name.to_owned(), message.into())]))
    }

    pub fn internal(error: impl std::error::Error + Send + Sync + 'static) -> Self {
        Self::Internal(Box::new(error))
    }

    const fn parts(&self) -> (StatusCode, &'static str) {
        match self {
            Self::Unauthorized => (StatusCode::UNAUTHORIZED, "unauthorized"),
            Self::Forbidden => (StatusCode::FORBIDDEN, "forbidden"),
            Self::NotFound => (StatusCode::NOT_FOUND, "not_found"),
            Self::BadRequest(_) => (StatusCode::BAD_REQUEST, "bad_request"),
            Self::Conflict(_) => (StatusCode::CONFLICT, "conflict"),
            Self::Invalid(_) => (StatusCode::UNPROCESSABLE_ENTITY, "invalid"),
            Self::RateLimited(_) => (StatusCode::TOO_MANY_REQUESTS, "rate_limited"),
            Self::Upstream(_) => (StatusCode::BAD_GATEWAY, "provider_error"),
            Self::Unavailable(_) => (StatusCode::SERVICE_UNAVAILABLE, "unavailable"),
            Self::Internal(_) => (StatusCode::INTERNAL_SERVER_ERROR, "internal"),
        }
    }

    pub fn body(&self) -> ErrorBody {
        let fields = if let Self::Invalid(fields) = self { fields.clone() } else { ValidationErrors::new() };
        ErrorBody { error: ErrorDetail { code: self.parts().1.into(), message: self.to_string(), fields } }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        if let Self::Internal(cause) = &self {
            tracing::error!(error = %cause, "request failed");
        }
        let mut response = (self.parts().0, Json(self.body())).into_response();
        if let Self::RateLimited(seconds) = self
            && let Ok(value) = HeaderValue::from_str(&seconds.to_string())
        {
            response.headers_mut().insert(header::RETRY_AFTER, value);
        }
        response
    }
}

impl From<DbError> for ApiError {
    fn from(error: DbError) -> Self {
        match error {
            DbError::NotFound => Self::NotFound,
            DbError::Conflict(message) => Self::Conflict(message.into()),
            DbError::Sqlx(error) => Self::internal(error),
        }
    }
}

impl From<ValidationErrors> for ApiError {
    fn from(errors: ValidationErrors) -> Self {
        Self::Invalid(errors)
    }
}

impl From<AiError> for ApiError {
    fn from(error: AiError) -> Self {
        if let AiError::InvalidOutput(detail) = &error {
            tracing::warn!(detail, "model output did not match the schema");
        }
        match error {
            AiError::NotConfigured => {
                Self::Unavailable("This needs an AI provider with a chat model. Add one in Project Settings.")
            }
            other => Self::Upstream(other.to_string()),
        }
    }
}

impl From<SpeechError> for ApiError {
    fn from(error: SpeechError) -> Self {
        Self::Upstream(error.to_string())
    }
}

impl From<RunError> for ApiError {
    fn from(error: RunError) -> Self {
        match error {
            RunError::UnsupportedLanguage(_) => Self::BadRequest(error.to_string()),
            _ => Self::Upstream(error.to_string()),
        }
    }
}

impl From<IntakeError> for ApiError {
    fn from(error: IntakeError) -> Self {
        Self::BadRequest(error.to_string())
    }
}

impl From<StorageError> for ApiError {
    fn from(error: StorageError) -> Self {
        match error {
            StorageError::NotFound => Self::NotFound,
            other => Self::internal(other),
        }
    }
}
